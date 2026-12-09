use futures::StreamExt;
use moka::sync::Cache;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::{Semaphore, oneshot};
use url::Url;

use crate::ui::{RgbaImage, UiEvent, UiHandle};

type ImageEntry = RgbaImage;
type RefreshFn = Arc<dyn Fn(Vec<String>) + Send + Sync>;
type PendingImageWaiters = Mutex<HashMap<String, Vec<oneshot::Sender<Result<ImageEntry, String>>>>>;

#[derive(Clone)]
enum DownloadState {
    InProgress,
    Failed { attempts: u32, retry_at: Instant },
}

static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
static IMAGE_CACHE: OnceLock<Cache<String, ImageEntry>> = OnceLock::new();
static REQUIRED_IMAGE_CACHE: OnceLock<Cache<String, ImageEntry>> = OnceLock::new();
static DOWNLOAD_STATE: OnceLock<Cache<String, DownloadState>> = OnceLock::new();
static FETCH_QUEUE: OnceLock<Mutex<FetchQueue>> = OnceLock::new();
static NETWORK_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();
static DISK_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();
static DECODE_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();
static REFRESH_CALLBACK: OnceLock<RefreshFn> = OnceLock::new();
static UI_HANDLE: OnceLock<Mutex<Option<UiHandle>>> = OnceLock::new();
static REFRESH_URLS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static PENDING_IMAGE_WAITERS: OnceLock<PendingImageWaiters> = OnceLock::new();
static READY_CACHE_DIRS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
static REFRESH_PENDING: AtomicBool = AtomicBool::new(false);
static MAINTENANCE_STARTED: AtomicBool = AtomicBool::new(false);

const MEMORY_CAPACITY_BYTES: u64 = 32 * 1024 * 1024;
const REQUIRED_IMAGE_CAPACITY_BYTES: u64 = 64 * 1024 * 1024;
const REQUIRED_IMAGE_IDLE_TTL: Duration = Duration::from_secs(60);
const DISK_CAPACITY_BYTES: u64 = 1536 * 1024 * 1024;
const DISK_TTL: Duration = Duration::from_hours(30 * 24);
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const MAX_RESPONSE_BYTES_U64: u64 = 16 * 1024 * 1024;
const MAX_DECODE_WIDTH: u32 = 1920;
const MAX_DECODE_HEIGHT: u32 = 1920;
const MAX_CONCURRENT_DOWNLOADS: usize = 8;
const MAX_CONCURRENT_DISK_READS: usize = 4;
const MAX_CONCURRENT_DECODES: usize = 3;
const MAX_FETCH_WORKERS: usize = 16;
const MAX_RETRY_ATTEMPTS: u32 = 3;

struct FetchJob {
    url: String,
    previous_attempts: u32,
}

#[derive(Default)]
struct FetchQueue {
    jobs: VecDeque<FetchJob>,
    active_workers: usize,
}

pub fn set_refresh_callback(f: impl Fn(Vec<String>) + Send + Sync + 'static) {
    let _ = REFRESH_CALLBACK.set(Arc::new(f));
}

pub fn set_ui_handle(ui: UiHandle) {
    let slot = UI_HANDLE.get_or_init(|| Mutex::new(None));
    *slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(ui);
}

pub fn get_poster_image(url: Option<&Url>) -> Option<RgbaImage> {
    url.and_then(|url| get_image(url.as_str(), CacheMissBehavior::FetchOnMiss))
}

/// Returns an already-decoded image without initiating I/O.
#[cfg_attr(feature = "profiling", hotpath::measure)]
pub fn get_cached_image(url: Option<&Url>) -> Option<RgbaImage> {
    url.and_then(|url| get_image(url.as_str(), CacheMissBehavior::CachedOnly))
}

pub fn get_cached_image_url(url: &str) -> Option<RgbaImage> {
    if url.is_empty() {
        None
    } else {
        get_image(url, CacheMissBehavior::CachedOnly)
    }
}

pub fn request_image(url: &str) {
    if !url.is_empty() {
        let _ = get_image(url, CacheMissBehavior::FetchOnMiss);
    }
}

/// Loads `url` from the shared decoded/disk cache or fetches it asynchronously.
pub async fn request_image_async(url: String) -> Result<RgbaImage, String> {
    if url.is_empty() {
        return Err("empty image URL".to_owned());
    }
    if let Some(buffer) = get_image(&url, CacheMissBehavior::CachedOnly) {
        return Ok(buffer);
    }
    let (tx, rx) = oneshot::channel();
    {
        let mut waiters = PENDING_IMAGE_WAITERS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(buffer) = get_image(&url, CacheMissBehavior::CachedOnly) {
            return Ok(buffer);
        }
        if let Some(DownloadState::Failed { retry_at, .. }) = download_state().get(&url)
            && retry_at > Instant::now()
        {
            return Err("image request failed recently".to_owned());
        }
        waiters.entry(url.clone()).or_default().push(tx);
    }
    schedule_fetch(url.clone());

    match rx.await {
        Ok(result) => result,
        Err(_) => get_image(&url, CacheMissBehavior::CachedOnly)
            .ok_or_else(|| "image request cancelled".to_owned()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CacheMissBehavior {
    FetchOnMiss,
    CachedOnly,
}

fn get_image(url: &str, on_miss: CacheMissBehavior) -> Option<RgbaImage> {
    if let Some(buffer) = required_image_cache().get(url) {
        crate::performance::counters().record_image_memory_hit();
        return Some(buffer);
    }
    if let Some(buffer) = image_cache().get(url) {
        crate::performance::counters().record_image_memory_hit();
        if on_miss == CacheMissBehavior::FetchOnMiss {
            required_image_cache().insert(url.to_owned(), buffer.clone());
        }
        return Some(buffer);
    }

    if on_miss == CacheMissBehavior::FetchOnMiss {
        schedule_fetch(url.to_owned());
    }

    None
}

/// Holds the currently requested decoded working set. It starts empty and
/// grows beyond the 32 MiB base cache only while images continue to be used.
fn required_image_cache() -> &'static Cache<String, ImageEntry> {
    REQUIRED_IMAGE_CACHE.get_or_init(|| {
        Cache::builder()
            .max_capacity(REQUIRED_IMAGE_CAPACITY_BYTES)
            .weigher(|_key: &String, value: &ImageEntry| {
                value.width.saturating_mul(value.height).saturating_mul(4)
            })
            .time_to_idle(REQUIRED_IMAGE_IDLE_TTL)
            .build()
    })
}

fn image_cache() -> &'static Cache<String, ImageEntry> {
    IMAGE_CACHE.get_or_init(|| {
        Cache::builder()
            .max_capacity(MEMORY_CAPACITY_BYTES)
            .weigher(|_key: &String, value: &ImageEntry| {
                value.width.saturating_mul(value.height).saturating_mul(4)
            })
            .time_to_idle(Duration::from_mins(10))
            .build()
    })
}

fn download_state() -> &'static Cache<String, DownloadState> {
    DOWNLOAD_STATE.get_or_init(|| {
        Cache::builder()
            .max_capacity(10_000)
            .time_to_idle(Duration::from_mins(30))
            .build()
    })
}

fn client() -> &'static reqwest::Client {
    CLIENT.get_or_init(|| {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            "Origin",
            "https://app.strem.io".parse().expect("valid Origin"),
        );
        headers.insert(
            "Referer",
            "https://app.strem.io/".parse().expect("valid Referer"),
        );
        headers.insert(
            reqwest::header::ACCEPT,
            "image/avif,image/webp,image/apng,image/*,*/*;q=0.8"
                .parse()
                .expect("valid Accept"),
        );

        reqwest::Client::builder()
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36")
            .default_headers(headers)
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(8))
            .pool_max_idle_per_host(4)
            .build()
            .unwrap_or_default()
    })
}

fn network_semaphore() -> &'static Arc<Semaphore> {
    NETWORK_SEMAPHORE.get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_DOWNLOADS)))
}

fn disk_semaphore() -> &'static Arc<Semaphore> {
    DISK_SEMAPHORE.get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_DISK_READS)))
}

fn decode_semaphore() -> &'static Arc<Semaphore> {
    DECODE_SEMAPHORE.get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_DECODES)))
}

fn schedule_fetch(url: String) {
    let now = Instant::now();
    let previous_attempts = match download_state().get(&url) {
        Some(DownloadState::InProgress) => return,
        Some(DownloadState::Failed { retry_at, .. }) if retry_at > now => return,
        Some(DownloadState::Failed { attempts, .. }) => attempts,
        None => 0,
    };

    download_state().insert(url.clone(), DownloadState::InProgress);
    start_disk_maintenance_once();

    let workers_to_start = {
        let mut queue = fetch_queue()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        queue.jobs.push_back(FetchJob {
            url,
            previous_attempts,
        });
        let available_workers = MAX_FETCH_WORKERS.saturating_sub(queue.active_workers);
        let workers_to_start = available_workers.min(queue.jobs.len());
        queue.active_workers += workers_to_start;
        workers_to_start
    };
    for _ in 0..workers_to_start {
        // Create the abandon guard before spawning and move it into
        // the worker future: if shutdown drops the worker before
        // its first poll, the guard still fails every queued job
        // and frees the reserved worker slot.
        let accounted = Arc::new(AtomicBool::new(false));
        let mut _worker_guard = FetchWorkerAbandonGuard {
            settled: false,
            accounted: Arc::clone(&accounted),
        };
        tokio::spawn(async move {
            fetch_worker(accounted).await;
            _worker_guard.settled = true;
        });
    }
}

fn fetch_queue() -> &'static Mutex<FetchQueue> {
    FETCH_QUEUE.get_or_init(|| Mutex::new(FetchQueue::default()))
}

async fn fetch_worker(accounted: Arc<AtomicBool>) {
    loop {
        let job = {
            let mut queue = fetch_queue()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(job) = queue.jobs.pop_front() else {
                queue.active_workers = queue.active_workers.saturating_sub(1);
                return;
            };
            job
        };
        // If this worker is dropped mid-job (session runtime shutdown),
        // the guard's Drop fails the URL, resolves its waiters, drains
        // the queue, and frees the worker slot — none of which the
        // cancelled future would otherwise ever do.
        let mut guard = FetchAbandonGuard {
            url: job.url.clone(),
            previous_attempts: job.previous_attempts,
            settled: false,
            accounted: Some(Arc::clone(&accounted)),
        };
        process_fetch(job).await;
        guard.settled = true;
    }
}

/// Marks a dropped fetch worker's URL failed and resolves its waiters
/// with an error, mirroring the failure path in `process_fetch`.
fn fail_abandoned_fetch(url: &str, previous_attempts: u32) {
    crate::performance::counters().record_image_failure();
    let attempts = previous_attempts.saturating_add(1);
    let backoff_seconds = 2_u64.saturating_pow(attempts.min(6)).max(2);
    download_state().insert(
        url.to_owned(),
        DownloadState::Failed {
            attempts,
            retry_at: Instant::now() + Duration::from_secs(backoff_seconds),
        },
    );
    resolve_pending_waiters(url, &Err("image fetch worker stopped".to_owned()));
}

/// Fails every still-queued job: their workers are gone with the
/// runtime, so no completion will ever arrive for them either.
fn abandon_queued_fetches() {
    let jobs = {
        let mut queue = fetch_queue()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        queue.jobs.drain(..).collect::<Vec<_>>()
    };
    for queued in jobs {
        fail_abandoned_fetch(&queued.url, queued.previous_attempts);
    }
}

/// Drop guard for one in-flight fetch job. Workers run on the session
/// runtime; when it shuts down, a dropped worker future never reaches
/// `process_fetch`'s completion paths, which would leave the URL
/// `InProgress` forever (blocking later requests for it), its waiters
/// unresolved, and its worker slot leaked. Dropping the future drops
/// this guard, which performs that cleanup synchronously.
struct FetchAbandonGuard {
    url: String,
    previous_attempts: u32,
    settled: bool,
    /// Shared with the owning worker's guard: whoever frees the
    /// worker slot first (this per-job guard on a mid-fetch drop, or
    /// the worker guard when the worker never started) marks it
    /// accounted so the slot is freed exactly once.
    accounted: Option<Arc<AtomicBool>>,
}

impl Drop for FetchAbandonGuard {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        fail_abandoned_fetch(&self.url, self.previous_attempts);
        abandon_queued_fetches();
        if self
            .accounted
            .as_ref()
            .is_none_or(|accounted| !accounted.swap(true, Ordering::SeqCst))
        {
            let mut queue = fetch_queue()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            queue.active_workers = queue.active_workers.saturating_sub(1);
        }
    }
}

/// Worker-scoped abandon guard, created before the worker is
/// spawned and moved into its future. If the future is dropped
/// before its first poll, no per-job guard was ever created, so
/// this guard fails every queued job and frees the reserved
/// worker slot; a mid-fetch drop is accounted by the per-job guard
/// instead (exactly once, via the shared flag).
struct FetchWorkerAbandonGuard {
    settled: bool,
    accounted: Arc<AtomicBool>,
}

impl Drop for FetchWorkerAbandonGuard {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        abandon_queued_fetches();
        if !self.accounted.swap(true, Ordering::SeqCst) {
            let mut queue = fetch_queue()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            queue.active_workers = queue.active_workers.saturating_sub(1);
        }
    }
}

async fn process_fetch(job: FetchJob) {
    let result = match load_from_disk(&job.url).await {
        Some(buffer) => {
            crate::performance::counters().record_image_disk_hit();
            Ok(buffer)
        }
        None => download_and_cache(&job.url).await,
    };

    match result {
        Ok(buffer) => {
            required_image_cache().insert(job.url.clone(), buffer.clone());
            image_cache().insert(job.url.clone(), buffer.clone());
            download_state().invalidate(&job.url);
            resolve_pending_waiters(&job.url, &Ok(buffer));
            notify_ui_refresh(job.url);
        }
        Err(error) => {
            crate::performance::counters().record_image_failure();
            let attempts = job.previous_attempts.saturating_add(1);
            let backoff_seconds = 2_u64.saturating_pow(attempts.min(6)).max(2);
            download_state().insert(
                job.url.clone(),
                DownloadState::Failed {
                    attempts,
                    retry_at: Instant::now() + Duration::from_secs(backoff_seconds),
                },
            );
            resolve_pending_waiters(&job.url, &Err(error.clone()));
            tracing::warn!(
                url = %sanitized_url_for_log(&job.url),
                %error,
                attempts,
                "image request failed"
            );
        }
    }
}

fn sanitized_url_for_log(raw: &str) -> String {
    url::Url::parse(raw).map_or_else(
        |_| "<invalid-url>".to_owned(),
        |parsed| format!("{}/<redacted>", parsed.origin().ascii_serialization()),
    )
}

#[tracing::instrument(skip_all)]
async fn load_from_disk(url: &str) -> Option<ImageEntry> {
    let _permit = Arc::clone(disk_semaphore()).acquire_owned().await.ok()?;
    let path = cache_path(url);
    let bytes = tokio::task::spawn_blocking(move || {
        let mut file = std::fs::File::open(&path).ok()?;
        let metadata = file.metadata().ok()?;
        let age = metadata.modified().ok()?.elapsed().ok()?;
        if age > DISK_TTL || metadata.len() > MAX_RESPONSE_BYTES_U64 {
            drop(file);
            let _ = std::fs::remove_file(&path);
            return None;
        }
        let length = usize::try_from(metadata.len()).ok()?;
        let mut bytes = Vec::with_capacity(length);
        file.read_to_end(&mut bytes).ok()?;
        Some(bytes)
    })
    .await
    .ok()
    .flatten()?;

    decode(bytes).await.ok().map(|(decoded, _bytes)| decoded)
}

#[tracing::instrument(skip_all)]
async fn download_and_cache(url: &str) -> Result<ImageEntry, String> {
    let _permit = Arc::clone(network_semaphore())
        .acquire_owned()
        .await
        .map_err(|_| "image network queue closed".to_owned())?;
    let bytes = download_with_retry(url).await?;
    crate::performance::counters().record_image_download();

    let (decoded, bytes) = decode(bytes).await?;
    let path = cache_path(url);
    match tokio::task::spawn_blocking(move || write_cache_file(&path, &bytes)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::warn!(%error, "image cache write failed"),
        Err(error) => tracing::warn!(%error, "image cache writer stopped"),
    }
    Ok(decoded)
}

async fn download_with_retry(url: &str) -> Result<Vec<u8>, String> {
    let mut last_error = "request was not attempted".to_owned();

    for attempt in 0..MAX_RETRY_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(250 * 2_u64.pow(attempt - 1))).await;
        }

        let response = match client().get(url).send().await {
            Ok(response) => response,
            Err(error) => {
                last_error = error.without_url().to_string();
                continue;
            }
        };

        if !response.status().is_success() {
            last_error = format!("HTTP {}", response.status());
            if response.status().is_client_error() {
                break;
            }
            continue;
        }

        if response
            .content_length()
            .is_some_and(|size| size > MAX_RESPONSE_BYTES_U64)
        {
            return Err(format!("image exceeds {MAX_RESPONSE_BYTES} byte limit"));
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if content_type.contains("text/html") || content_type.contains("svg") {
            return Err(format!("unsupported image content type: {content_type}"));
        }

        let initial_cap = response
            .content_length()
            .and_then(|len| usize::try_from(len).ok())
            .unwrap_or(0)
            .min(MAX_RESPONSE_BYTES);
        let mut body = Vec::with_capacity(initial_cap);
        let mut stream = response.bytes_stream();
        let mut failed = None;
        while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(chunk) if body.len().saturating_add(chunk.len()) <= MAX_RESPONSE_BYTES => {
                    body.extend_from_slice(&chunk);
                }
                Ok(_) => {
                    failed = Some(format!("image exceeds {MAX_RESPONSE_BYTES} byte limit"));
                    break;
                }
                Err(error) => {
                    failed = Some(error.without_url().to_string());
                    break;
                }
            }
        }
        if let Some(error) = failed {
            last_error = error;
            continue;
        }
        if !body.is_empty() {
            return Ok(body);
        }
        "empty image response".clone_into(&mut last_error);
    }

    Err(last_error)
}

#[tracing::instrument(skip_all, fields(size = bytes.len()))]
async fn decode(bytes: Vec<u8>) -> Result<(ImageEntry, Vec<u8>), String> {
    let _permit = Arc::clone(decode_semaphore())
        .acquire_owned()
        .await
        .map_err(|_| "image decode queue closed".to_owned())?;
    tokio::task::spawn_blocking(move || {
        let decoded = decode_image(&bytes)?;
        Ok((decoded, bytes))
    })
    .await
    .map_err(|error| format!("image decoder stopped: {error}"))?
}

fn decode_image(bytes: &[u8]) -> Result<ImageEntry, String> {
    use image::ImageDecoder as _;

    let reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let decoder = reader.into_decoder().map_err(|error| error.to_string())?;
    let (width, height) = decoder.dimensions();

    // Decode posters straight into Slint's backing allocation instead of building
    // an intermediate `DynamicImage` and copying out of it. Posters are already
    // small, so only the oversized fallback below needs to resize.
    if width <= MAX_DECODE_WIDTH
        && height <= MAX_DECODE_HEIGHT
        && let (Ok(w), Ok(h)) = (usize::try_from(width), usize::try_from(height))
    {
        let pixel_count = w * h;
        match decoder.color_type() {
            image::ColorType::Rgba8 => {
                let mut rgba = vec![0u8; pixel_count * 4];
                decoder
                    .read_image(&mut rgba)
                    .map_err(|error| error.to_string())?;
                return Ok(RgbaImage::from_rgba8(width, height, rgba));
            }
            // Opaque art — the common case, including lossy WebP/JPEG posters —
            // decodes as RGB. Read it into a tight RGB buffer and widen to RGBA in
            // one pass, avoiding the generic decode path's alpha-conversion and its
            // extra full-image copy.
            image::ColorType::Rgb8 => {
                let mut rgb = vec![0u8; pixel_count * 3];
                decoder
                    .read_image(&mut rgb)
                    .map_err(|error| error.to_string())?;
                let mut rgba = vec![0u8; pixel_count * 4];
                let (src_chunks, src_rem) = rgb.as_chunks::<3>();
                debug_assert_eq!(src_rem.len(), 0);
                let (dst_chunks, dst_rem) = rgba.as_chunks_mut::<4>();
                debug_assert_eq!(dst_rem.len(), 0);
                for (src, dst) in src_chunks.iter().zip(dst_chunks) {
                    dst[..3].copy_from_slice(src);
                    dst[3] = 255;
                }
                return Ok(RgbaImage::from_rgba8(width, height, rgba));
            }
            _ => {}
        }
    }

    let image = image::load_from_memory(bytes).map_err(|error| error.to_string())?;
    let image = if image.width() > MAX_DECODE_WIDTH || image.height() > MAX_DECODE_HEIGHT {
        image.resize(
            MAX_DECODE_WIDTH,
            MAX_DECODE_HEIGHT,
            image::imageops::FilterType::Triangle,
        )
    } else {
        image
    };
    let rgba = image.into_rgba8();
    Ok(RgbaImage::from_rgba8(
        rgba.width(),
        rgba.height(),
        rgba.into_raw(),
    ))
}

fn cache_root() -> PathBuf {
    crate::paths::get().image_cache().to_path_buf()
}

pub fn cache_path(url: &str) -> PathBuf {
    cache_path_in(&cache_root(), url)
}

pub fn cache_path_in(root: &Path, url: &str) -> PathBuf {
    let hash = blake3::hash(url.as_bytes()).to_hex();
    root.join(&hash[..2]).join(format!("{hash}.jpg"))
}

fn cover_art_path(url: &str) -> PathBuf {
    let hash = blake3::hash(url.as_bytes()).to_hex();
    // Share the sharded poster directory so disk maintenance prunes these too.
    cache_root()
        .join(&hash[..2])
        .join(format!("{hash}.smtc.png"))
}

/// Returns an already-generated OS-media-controls cover for `url`, if present.
/// Cheap synchronous existence check for the fast path.
pub fn cover_art_cached(url: &str) -> Option<PathBuf> {
    let path = cover_art_path(url);
    path.exists().then_some(path)
}

/// Produces a cover image for `url` in a format the OS media controls can always
/// decode, returning its path.
///
/// Posters are cached in whatever the server sent — often WebP or AVIF, which
/// Windows SMTC (decoding thumbnails through WIC) cannot render without optional
/// codecs. This decodes the poster and re-encodes it as PNG in the shared cache.
/// Returns `None` if the image cannot be fetched or decoded.
pub async fn cover_art_file(url: String) -> Option<PathBuf> {
    let png_path = cover_art_path(&url);
    if png_path.exists() {
        return Some(png_path);
    }

    // Reuse the poster bytes already on disk when possible; otherwise fetch them.
    let source = match read_file_bytes(cache_path(&url)).await {
        Some(bytes) => bytes,
        None => download_with_retry(&url).await.ok()?,
    };

    let output = png_path.clone();
    tokio::task::spawn_blocking(move || -> Option<()> {
        use image::ImageEncoder as _;
        let decoded = decode_image(&source).ok()?;
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                decoded.pixels.as_ref(),
                decoded.width,
                decoded.height,
                image::ExtendedColorType::Rgba8,
            )
            .ok()?;
        write_cache_file(&output, &png).ok()
    })
    .await
    .ok()
    .flatten()?;

    Some(png_path)
}

async fn read_file_bytes(path: PathBuf) -> Option<Vec<u8>> {
    tokio::task::spawn_blocking(move || std::fs::read(&path).ok())
        .await
        .ok()
        .flatten()
}

fn write_cache_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    ensure_cache_dir(parent)?;
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&temporary, bytes)?;
    match std::fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(_error) if path.exists() => {
            let _ = std::fs::remove_file(temporary);
            Ok(())
        }
        Err(error) => {
            let _ = std::fs::remove_file(temporary);
            Err(error)
        }
    }
}

fn ensure_cache_dir(path: &Path) -> std::io::Result<()> {
    let ready_dirs = READY_CACHE_DIRS.get_or_init(|| Mutex::new(HashSet::new()));
    if ready_dirs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains(path)
    {
        return Ok(());
    }

    std::fs::create_dir_all(path)?;
    ready_dirs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(path.to_owned());
    Ok(())
}

fn start_disk_maintenance_once() {
    if MAINTENANCE_STARTED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        return;
    }

    tokio::task::spawn_blocking(|| {
        if let Err(error) = maintain_disk_cache() {
            tracing::warn!(%error, "image cache maintenance failed");
        }
    });
}

fn maintain_disk_cache() -> std::io::Result<()> {
    let root = cache_root();
    std::fs::create_dir_all(&root)?;
    let mut files = Vec::new();
    let now = SystemTime::now();

    for shard in std::fs::read_dir(&root)?.flatten() {
        if !shard.path().is_dir() {
            continue;
        }
        for file in std::fs::read_dir(shard.path())?.flatten() {
            let path = file.path();
            let Ok(metadata) = file.metadata() else {
                continue;
            };
            let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            if now.duration_since(modified).unwrap_or_default() > DISK_TTL {
                let _ = std::fs::remove_file(path);
            } else {
                files.push((modified, metadata.len(), path));
            }
        }
    }

    let mut total = files.iter().map(|(_, size, _)| *size).sum::<u64>();
    if total <= DISK_CAPACITY_BYTES {
        return Ok(());
    }
    files.sort_unstable_by_key(|(modified, _, _)| *modified);
    for (_, size, path) in files {
        if total <= DISK_CAPACITY_BYTES {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
    Ok(())
}

fn resolve_pending_waiters(url: &str, result: &Result<ImageEntry, String>) {
    let waiters = PENDING_IMAGE_WAITERS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(url);
    if let Some(waiters) = waiters {
        for waiter in waiters {
            let _ = waiter.send(result.clone());
        }
    }
}

fn notify_ui_refresh(url: String) {
    REFRESH_URLS
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(url);

    if REFRESH_PENDING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        return;
    }

    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        dispatch_ui_refresh();
    });
}

fn dispatch_ui_refresh() {
    let urls = drain_refresh_urls();
    if urls.is_empty() {
        finish_ui_refresh();
        return;
    }
    let ui = UI_HANDLE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    if let Some(ui) = ui {
        ui.emit(UiEvent::ImagesRefreshed(urls));
        finish_ui_refresh();
        return;
    }
    if let Some(callback) = REFRESH_CALLBACK.get().cloned() {
        callback(urls);
    }
    finish_ui_refresh();
}

fn drain_refresh_urls() -> Vec<String> {
    REFRESH_URLS
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .drain()
        .collect()
}

fn finish_ui_refresh() {
    REFRESH_PENDING.store(false, Ordering::Release);
    let has_pending_urls = !REFRESH_URLS
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_empty();
    if has_pending_urls
        && REFRESH_PENDING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    {
        dispatch_ui_refresh();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_RESPONSE_BYTES, MEMORY_CAPACITY_BYTES, REQUIRED_IMAGE_CAPACITY_BYTES,
        REQUIRED_IMAGE_IDLE_TTL, cache_path_in, decode_image, required_image_cache,
        sanitized_url_for_log,
    };
    use image::ImageEncoder as _;

    #[test]
    fn cache_path_is_stable_and_sharded() {
        let root = std::path::Path::new("test-image-cache");
        let first = cache_path_in(root, "https://example.com/poster.jpg");
        let second = cache_path_in(root, "https://example.com/poster.jpg");
        assert_eq!(first, second);
        assert!(first.parent().and_then(|path| path.file_name()).is_some());
    }

    #[test]
    fn response_limit_is_not_unbounded() {
        const { assert!(MAX_RESPONSE_BYTES <= 32 * 1024 * 1024) }
    }

    #[test]
    fn decoded_cache_has_a_small_base_and_temporary_growth_window() {
        assert_eq!(MEMORY_CAPACITY_BYTES, 32 * 1024 * 1024);
        assert_eq!(REQUIRED_IMAGE_CAPACITY_BYTES, 64 * 1024 * 1024);
        assert!(!REQUIRED_IMAGE_IDLE_TTL.is_zero());
    }

    #[test]
    fn required_decoded_image_cache_uses_the_balanced_policy() {
        let policy = required_image_cache().policy();

        assert_eq!(policy.max_capacity(), Some(REQUIRED_IMAGE_CAPACITY_BYTES));
        assert_eq!(policy.time_to_idle(), Some(REQUIRED_IMAGE_IDLE_TTL));
    }

    #[test]
    fn rgba_images_decode_directly_into_rgba_buffer() {
        let source = [255, 0, 0, 255, 0, 128, 255, 64];
        let mut encoded = Vec::new();
        image::codecs::png::PngEncoder::new(&mut encoded)
            .write_image(&source, 2, 1, image::ExtendedColorType::Rgba8)
            .expect("encode fixture");

        let decoded = decode_image(&encoded).expect("decode fixture");
        assert_eq!((decoded.width, decoded.height), (2, 1));
        assert_eq!(decoded.pixels.as_ref(), source);
    }

    #[test]
    fn opaque_rgb_images_widen_to_rgba_with_full_alpha() {
        let source = [255, 0, 0, 0, 128, 255];
        let mut encoded = Vec::new();
        image::codecs::png::PngEncoder::new(&mut encoded)
            .write_image(&source, 2, 1, image::ExtendedColorType::Rgb8)
            .expect("encode fixture");

        let decoded = decode_image(&encoded).expect("decode fixture");
        assert_eq!((decoded.width, decoded.height), (2, 1));
        // RGB pixels are preserved and every alpha byte is opaque.
        assert_eq!(decoded.pixels.as_ref(), [255, 0, 0, 255, 0, 128, 255, 255]);
    }

    // The abandon-guard tests manipulate the global fetch queue's
    // worker count; serialize them against each other.
    static FETCH_GUARD_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn dropped_fetch_worker_fails_url_and_resolves_waiters() {
        use super::{
            DownloadState, FETCH_QUEUE, FetchAbandonGuard, PENDING_IMAGE_WAITERS, download_state,
            fetch_queue,
        };
        use std::sync::Mutex as StdMutex;
        use tokio::sync::oneshot;

        let _lock = FETCH_GUARD_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        let url = "https://example.com/abandoned-worker-drop.jpg";
        download_state().invalidate(url);
        let (tx, rx) = oneshot::channel();
        PENDING_IMAGE_WAITERS
            .get_or_init(|| StdMutex::new(std::collections::HashMap::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(url.to_owned())
            .or_default()
            .push(tx);

        let workers_before = fetch_queue()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active_workers;
        drop(FetchAbandonGuard {
            url: url.to_owned(),
            previous_attempts: 0,
            settled: false,
            accounted: None,
        });

        // The URL must not stay InProgress (which would block every
        // later request for it), and the waiter must be released.
        assert!(
            matches!(
                download_state().get(url),
                Some(DownloadState::Failed { .. })
            ),
            "dropped worker must mark its URL failed"
        );
        let resolved = rx.blocking_recv();
        assert!(
            matches!(resolved, Ok(Err(ref error)) if error.contains("worker stopped")),
            "waiter must receive the abandonment error, got {resolved:?}"
        );
        let workers_after = fetch_queue()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active_workers;
        assert_eq!(
            workers_after,
            workers_before.saturating_sub(1),
            "dropped worker must free its slot"
        );
        let _ = FETCH_QUEUE.get();
    }

    #[test]
    fn dropped_unpolled_fetch_worker_fails_queued_url_and_frees_slot() {
        use super::{
            DownloadState, FetchJob, FetchWorkerAbandonGuard, PENDING_IMAGE_WAITERS,
            download_state, fetch_queue,
        };
        use std::sync::{Arc, Mutex as StdMutex, atomic::AtomicBool};
        use tokio::sync::oneshot;

        let _lock = FETCH_GUARD_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        let url = "https://example.com/unpolled-worker-drop.jpg";
        download_state().invalidate(url);
        download_state().insert(url.to_owned(), DownloadState::InProgress);
        let (tx, rx) = oneshot::channel();
        PENDING_IMAGE_WAITERS
            .get_or_init(|| StdMutex::new(std::collections::HashMap::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(url.to_owned())
            .or_default()
            .push(tx);

        let workers_before = {
            let mut queue = fetch_queue()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            queue.jobs.push_back(FetchJob {
                url: url.to_owned(),
                previous_attempts: 0,
            });
            queue.active_workers += 1;
            queue.active_workers
        };

        // The worker future is dropped before its first poll: the
        // pre-spawn worker guard fails the queued job and frees
        // the reserved slot.
        drop(FetchWorkerAbandonGuard {
            settled: false,
            accounted: Arc::new(AtomicBool::new(false)),
        });

        assert!(
            matches!(
                download_state().get(url),
                Some(DownloadState::Failed { .. })
            ),
            "queued URL must not stay InProgress"
        );
        let resolved = rx.blocking_recv();
        assert!(
            matches!(resolved, Ok(Err(ref error)) if error.contains("worker stopped")),
            "waiter must receive the abandonment error, got {resolved:?}"
        );
        let workers_after = fetch_queue()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active_workers;
        assert_eq!(workers_after, workers_before - 1, "slot freed exactly once");
    }

    #[test]
    fn dropped_mid_fetch_worker_frees_slot_exactly_once() {
        use super::{FetchAbandonGuard, FetchWorkerAbandonGuard, fetch_queue};
        use std::sync::{Arc, atomic::AtomicBool};

        let _lock = FETCH_GUARD_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        let url = "https://example.com/mid-fetch-drop.jpg";
        let accounted = Arc::new(AtomicBool::new(false));
        let workers_before = {
            let mut queue = fetch_queue()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            queue.active_workers += 1;
            queue.active_workers
        };

        // Mid-fetch drop: the per-job guard accounts the slot; the
        // worker guard dropping afterwards must not free it again.
        drop(FetchAbandonGuard {
            url: url.to_owned(),
            previous_attempts: 0,
            settled: false,
            accounted: Some(Arc::clone(&accounted)),
        });
        drop(FetchWorkerAbandonGuard {
            settled: false,
            accounted,
        });

        let workers_after = fetch_queue()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active_workers;
        assert_eq!(workers_after, workers_before - 1, "slot freed exactly once");
    }

    #[test]
    fn logged_image_urls_hide_paths_and_queries() {
        let logged = sanitized_url_for_log(
            "https://user:secret@example.com/poster/account-id.jpg?token=private",
        );

        assert_eq!(logged, "https://example.com/<redacted>");
        assert!(!logged.contains("secret") && !logged.contains("private"));
    }
}
