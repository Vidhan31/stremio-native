use crate::routes::{compat, parse_range};
use crate::state::AppState;
use axum::{
    body::Body,
    extract::{Path, RawQuery, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};

use axum::http::HeaderMap;
use enginefs::backend::{HotFilePriorityPlan, TorrentHandle, priorities::PlaybackIntent};
use futures_util::Stream;
use std::path::Path as FsPath;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

static NEXT_STREAM_ID: AtomicU64 = AtomicU64::new(1);

/// Guard that calls `on_stream_end` when dropped.
struct StreamLifecycleGuard {
    engine: Arc<enginefs::EngineFS>,
    info_hash: String,
    file_idx: usize,
    stream_id: u64,
    notified: bool,
}

impl StreamLifecycleGuard {
    fn new(
        engine: Arc<enginefs::EngineFS>,
        info_hash: String,
        file_idx: usize,
        stream_id: u64,
    ) -> Self {
        crate::diagnostics::logging::direct_stream_started();
        Self {
            engine,
            info_hash,
            file_idx,
            stream_id,
            notified: false,
        }
    }

    fn notify_end(&mut self) {
        if self.notified {
            return;
        }
        self.notified = true;
        crate::diagnostics::logging::direct_stream_ended();

        let engine = Arc::clone(&self.engine);
        let info_hash = self.info_hash.clone();
        let file_idx = self.file_idx;
        let stream_id = self.stream_id;

        tokio::spawn(async move {
            engine.on_stream_end(&info_hash, file_idx).await;
            tracing::debug!(
                stream_id,
                info_hash = %info_hash,
                file_idx,
                "Stream lifecycle guard notified stream end"
            );
        });
    }
}

impl Drop for StreamLifecycleGuard {
    fn drop(&mut self) {
        self.notify_end();
    }
}

/// Guard that keeps the stream lifecycle alive for the response body.
struct StreamGuard<S> {
    inner: S,
    _lifecycle: StreamLifecycleGuard,
}

impl<S: Stream + Unpin> Stream for StreamGuard<S> {
    type Item = S::Item;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.inner).poll_next(cx)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

/// Counts a request as active while its magnet metadata and automatic file
/// selection are being resolved. A normal `FileHandle` takes over this count
/// once streaming begins.
struct MetadataResolutionGuard {
    active_readers: Arc<AtomicUsize>,
}

impl MetadataResolutionGuard {
    async fn acquire<H: TorrentHandle>(engine: &Arc<enginefs::engine::Engine<H>>) -> Self {
        let active_readers = Arc::clone(&engine.active_streams);
        active_readers.fetch_add(1, Ordering::SeqCst);
        let guard = Self { active_readers };

        engine.touch();
        if !engine.handle.manages_playback_lifecycle() && engine.idle_paused.load(Ordering::SeqCst)
        {
            if let Err(error) = engine.handle.resume_torrent().await {
                tracing::warn!(
                    info_hash = %engine.info_hash,
                    %error,
                    "Failed to resume torrent while resolving stream metadata"
                );
            } else {
                engine.idle_paused.store(false, Ordering::SeqCst);
                tracing::info!(
                    info_hash = %engine.info_hash,
                    "torrent_resumed_for_metadata_resolution"
                );
            }
        }

        guard
    }
}

impl Drop for MetadataResolutionGuard {
    fn drop(&mut self) {
        let previous = self.active_readers.fetch_sub(1, Ordering::SeqCst);
        debug_assert!(previous > 0, "metadata activity counter underflowed");
    }
}

fn parse_trackers(query_str: Option<&str>) -> Vec<String> {
    compat::normalize_tracker_sources(compat::query_values(query_str, "tr"))
}

#[derive(Default)]
struct PlaybackQuery {
    download: bool,
    hls: bool,
    filters: Vec<String>,
}

impl PlaybackQuery {
    fn parse(query: Option<&str>) -> Self {
        let mut parsed = Self::default();
        let Some(query) = query else {
            return parsed;
        };

        for field in query.split('&') {
            let (key, raw_value) = field.split_once('=').unwrap_or((field, ""));
            match key {
                "download" => parsed.download = query_value_is_true(raw_value),
                "hls" => parsed.hls = query_value_is_true(raw_value),
                "enginefs-intent" if raw_value.eq_ignore_ascii_case("hls") => {
                    parsed.hls = true;
                }
                "f" => {
                    if let Some((_, value)) = url::form_urlencoded::parse(field.as_bytes()).next() {
                        parsed.filters.push(value.into_owned());
                    }
                }
                // Tracker values can be numerous and heavily escaped. They are
                // decoded lazily only if this request must create an engine.
                _ => {}
            }
        }
        parsed
    }
}

fn query_value_is_true(value: &str) -> bool {
    value == "1" || value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("yes")
}

#[derive(Clone, Copy)]
struct StreamRequestFlags {
    is_hls: bool,
    is_download: bool,
    is_partial: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DiskCheckScope {
    Partial,
    Full,
}

fn playback_intent_for_request(
    flags: StreamRequestFlags,
    priority: u8,
    start: u64,
    requested_len: u64,
    file_size: u64,
) -> PlaybackIntent {
    if priority == 255 {
        return PlaybackIntent::InternalProbe;
    }
    if priority == 0 {
        return PlaybackIntent::Background;
    }
    if flags.is_download && (!flags.is_partial || requested_len >= file_size.saturating_sub(start))
    {
        return PlaybackIntent::DownloadFull;
    }
    if flags.is_download && flags.is_partial {
        return PlaybackIntent::DownloadRange;
    }
    if enginefs::backend::priorities::is_container_metadata_request(start, requested_len, file_size)
    {
        return PlaybackIntent::ContainerMetadata;
    }

    match (flags.is_hls, start == 0) {
        (true, true) => PlaybackIntent::HlsInitial,
        (true, false) => PlaybackIntent::HlsSeek,
        (false, true) => PlaybackIntent::DirectInitial,
        (false, false) => PlaybackIntent::DirectSeek,
    }
}

fn content_type_for_name(name: &str) -> &'static str {
    let ext = std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("mp4") => "video/mp4",
        Some("mkv") => "video/x-matroska",
        Some("ts") => "video/mp2t",
        Some("avi") => "video/x-msvideo",
        Some("mov") => "video/quicktime",
        Some("wmv") => "video/x-ms-wmv",
        Some("webm") => "video/webm",
        Some("mp3") => "audio/mpeg",
        Some("m4a") => "audio/mp4",
        Some("aac") => "audio/aac",
        Some("flac") => "audio/flac",
        Some("wav") => "audio/wav",
        Some("ogg") => "audio/ogg",
        Some("opus") => "audio/opus",
        Some("ac3") => "audio/ac3",
        Some("eac3" | "ec3") => "audio/eac3",
        _ => "application/octet-stream",
    }
}

// Refreshing the full disk list is a relatively expensive syscall sweep over
// every mounted volume. A player fires a burst of probe requests at stream
// start, each of which would otherwise re-run it on a tokio worker thread.
// Free space does not change meaningfully between those, so cache the result
// per root with a short TTL.
type DiskSpaceCache =
    std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, (Instant, Option<u64>)>>;
static DISK_SPACE_CACHE: std::sync::OnceLock<DiskSpaceCache> = std::sync::OnceLock::new();
const DISK_SPACE_CACHE_TTL: Duration = Duration::from_secs(3);

fn available_space_for_path(path: &FsPath) -> Option<u64> {
    let cache =
        DISK_SPACE_CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    if let Ok(map) = cache.lock()
        && let Some((at, value)) = map.get(path)
        && at.elapsed() < DISK_SPACE_CACHE_TTL
    {
        return *value;
    }

    let value = available_space_for_path_uncached(path);
    if let Ok(mut map) = cache.lock() {
        map.insert(path.to_path_buf(), (Instant::now(), value));
    }
    value
}

fn available_space_for_path_uncached(path: &FsPath) -> Option<u64> {
    let disks = sysinfo::Disks::new_with_refreshed_list().ok()?;
    let mut best_match_len = 0usize;
    let mut best_available = None;

    for disk in &disks {
        let mount = disk.mount_point();
        if path.starts_with(mount) {
            let len = mount.as_os_str().len();
            if len >= best_match_len {
                best_match_len = len;
                best_available = Some(disk.available_space());
            }
        }
    }

    best_available
}

fn ensure_download_disk_ready(
    root: &FsPath,
    file_name: &str,
    file_size: u64,
    requested_len: u64,
    scope: DiskCheckScope,
) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|e| {
        format!(
            "download cache path is not writable: {} ({})",
            root.display(),
            e
        )
    })?;

    let probe_path = root.join(".write-test");
    std::fs::write(&probe_path, b"ok").map_err(|e| {
        format!(
            "download cache path is not writable: {} ({})",
            root.display(),
            e
        )
    })?;
    let _ = std::fs::remove_file(&probe_path);

    let existing_len = root
        .join(file_name)
        .metadata()
        .map_or(0, |metadata| metadata.len().min(file_size));
    let remaining = file_size.saturating_sub(existing_len);
    let safety_margin = 512 * 1024 * 1024u64;
    let required = match scope {
        DiskCheckScope::Partial => requested_len.min(safety_margin),
        DiskCheckScope::Full => remaining.saturating_add(safety_margin),
    };

    let available = available_space_for_path(root).ok_or_else(|| {
        format!(
            "could not determine available disk space for download cache: {}",
            root.display()
        )
    })?;

    if available < required {
        return Err(format!(
            "insufficient download cache space: available={} required={} root={}",
            available,
            required,
            root.display()
        ));
    }

    Ok(())
}

fn disk_space_check_scope(flags: StreamRequestFlags) -> DiskCheckScope {
    if !flags.is_download || flags.is_partial {
        DiskCheckScope::Partial
    } else {
        DiskCheckScope::Full
    }
}

struct PreparedStreamTarget {
    engine: Arc<enginefs::engine::Engine<enginefs::backend::libtorrent::LibtorrentTorrentHandle>>,
    _metadata_resolution: MetadataResolutionGuard,
    idx: usize,
    size: u64,
    name: String,
    start: u64,
    end: u64,
    is_partial: bool,
    requested_content_length: u64,
}

async fn prepare_stream_target(
    engine_fs: &Arc<enginefs::EngineFS>,
    info_hash: &str,
    requested_idx: &str,
    query_str: Option<&str>,
    filters: &[String],
    range_header: Option<&str>,
) -> Result<PreparedStreamTarget, Box<Response>> {
    let engine = if let Some(e) = engine_fs.get_engine(info_hash).await {
        e
    } else {
        let trackers = parse_trackers(query_str);
        let magnet = format!("magnet:?xt=urn:btih:{info_hash}");
        let source = enginefs::backend::TorrentSource::Url(magnet);
        engine_fs
            .add_torrent(source, Some(trackers))
            .await
            .map_err(|e| {
                tracing::error!("Failed to create engine: {e}");
                Box::new(
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        format!("Failed to create engine: {e}"),
                    )
                        .into_response(),
                )
            })?
    };

    let metadata_resolution = MetadataResolutionGuard::acquire(&engine).await;
    let files = engine.handle.get_files().await;
    let candidates = files
        .iter()
        .enumerate()
        .map(|(index, file)| compat::FileCandidate {
            index,
            name: file.name.clone(),
            length: file.length,
        })
        .collect::<Vec<_>>();
    let idx = compat::resolve_file_idx(requested_idx, &candidates, filters).map_err(|err| {
        tracing::warn!(
            info_hash = %info_hash,
            requested_idx = %requested_idx,
            error = %err,
            "could not resolve file index"
        );
        Box::new((StatusCode::NOT_FOUND, err).into_response())
    })?;
    let Some(file_info) = files.get(idx) else {
        return Err(Box::new(
            (StatusCode::NOT_FOUND, "File not found").into_response(),
        ));
    };
    let size = file_info.length;
    let name = file_info.name.clone();

    let (start, end, is_partial) = if let Some(range) = range_header {
        let Some((start, end)) = parse_range(range, size) else {
            return Err(Box::new(
                (StatusCode::RANGE_NOT_SATISFIABLE, "Range Not Satisfiable").into_response(),
            ));
        };
        (start, end, true)
    } else {
        (0, size.saturating_sub(1), false)
    };
    let requested_content_length = if size == 0 {
        0
    } else {
        end.saturating_sub(start) + 1
    };

    Ok(PreparedStreamTarget {
        engine,
        _metadata_resolution: metadata_resolution,
        idx,
        size,
        name,
        start,
        end,
        is_partial,
        requested_content_length,
    })
}

fn build_stream_headers(
    name: &str,
    content_length: u64,
    start: u64,
    end: u64,
    size: u64,
    flags: StreamRequestFlags,
) -> header::HeaderMap {
    let mut res_headers = header::HeaderMap::new();
    let content_type = header::HeaderValue::try_from(content_type_for_name(name))
        .unwrap_or(header::HeaderValue::from_static("application/octet-stream"));
    res_headers.insert(header::CONTENT_TYPE, content_type);
    res_headers.insert(header::CONTENT_LENGTH, content_length.into());
    res_headers.insert(
        header::ACCEPT_RANGES,
        header::HeaderValue::from_static("bytes"),
    );
    if flags.is_partial
        && let Ok(range_val) = header::HeaderValue::try_from(format!("bytes {start}-{end}/{size}"))
    {
        res_headers.insert(header::CONTENT_RANGE, range_val);
    }
    if flags.is_download {
        res_headers.insert(
            header::CONTENT_DISPOSITION,
            compat::content_disposition_attachment(name),
        );
    }
    compat::add_dlna_headers(&mut res_headers);
    res_headers
}

pub(crate) async fn head_stream_video(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((info_hash, requested_idx)): Path<(String, String)>,
    RawQuery(query_str): RawQuery,
) -> Response {
    let request_start = Instant::now();
    let info_hash = info_hash.to_lowercase();
    let query = PlaybackQuery::parse(query_str.as_deref());
    let engine_fs = if state.download_engine_disk_backed {
        Arc::clone(&state.download_engine)
    } else {
        Arc::clone(&state.engine)
    };
    let range_header = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok());

    let target = match prepare_stream_target(
        &engine_fs,
        &info_hash,
        &requested_idx,
        query_str.as_deref(),
        &query.filters,
        range_header,
    )
    .await
    {
        Ok(target) => target,
        Err(resp) => return *resp,
    };

    let flags = StreamRequestFlags {
        is_hls: query.hls,
        is_download: query.download,
        is_partial: target.is_partial,
    };
    let res_headers = build_stream_headers(
        &target.name,
        target.requested_content_length,
        target.start,
        target.end,
        target.size,
        flags,
    );

    tracing::debug!(
        "head_stream_video: Responded in {:?} for {} idx={} range {}-{}",
        request_start.elapsed(),
        info_hash,
        target.idx,
        target.start,
        target.end
    );

    if target.is_partial {
        (StatusCode::PARTIAL_CONTENT, res_headers, Body::empty()).into_response()
    } else {
        (StatusCode::OK, res_headers, Body::empty()).into_response()
    }
}

pub(crate) async fn stream_video(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((info_hash, requested_idx)): Path<(String, String)>,
    RawQuery(query_str): RawQuery,
) -> Response {
    let request_start = Instant::now();
    let info_hash = info_hash.to_lowercase();
    let stream_id = NEXT_STREAM_ID.fetch_add(1, Ordering::Relaxed);
    let query = PlaybackQuery::parse(query_str.as_deref());
    let prefer_disk_stream = state.download_engine_disk_backed;
    let mut engine_fs = if prefer_disk_stream {
        Arc::clone(&state.download_engine)
    } else {
        Arc::clone(&state.engine)
    };
    let mut download_storage_mode = if prefer_disk_stream {
        "diskBacked"
    } else {
        "memoryOnly"
    };

    tracing::debug!(
        stream_id,
        info_hash = %info_hash,
        file_idx = %requested_idx,
        "stream_video request"
    );

    let range_header = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok());
    let mut target = match prepare_stream_target(
        &engine_fs,
        &info_hash,
        &requested_idx,
        query_str.as_deref(),
        &query.filters,
        range_header,
    )
    .await
    {
        Ok(target) => target,
        Err(resp) => return *resp,
    };

    if prefer_disk_stream {
        let download_dir = engine_fs.download_dir.clone();
        let check_name = target.name.clone();
        let scope = disk_space_check_scope(StreamRequestFlags {
            is_hls: query.hls,
            is_download: query.download,
            is_partial: target.is_partial,
        });
        let check_res = tokio::task::spawn_blocking(move || {
            ensure_download_disk_ready(
                &download_dir,
                &check_name,
                target.size,
                target.requested_content_length,
                scope,
            )
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));

        if let Err(err) = check_res {
            tracing::warn!(
                stream_id,
                info_hash = %info_hash,
                file_idx = target.idx,
                error = %err,
                "disk-backed stream unavailable; switching this request to memory-only mode"
            );
            engine_fs = Arc::clone(&state.engine);
            download_storage_mode = "memoryOnlyLowDiskFallback";
            target = match prepare_stream_target(
                &engine_fs,
                &info_hash,
                &requested_idx,
                query_str.as_deref(),
                &query.filters,
                range_header,
            )
            .await
            {
                Ok(target) => target,
                Err(resp) => return *resp,
            };
        }
    }

    serve_prepared_stream(
        &engine_fs,
        target,
        &info_hash,
        stream_id,
        &headers,
        &query,
        download_storage_mode,
        request_start,
    )
    .await
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal stream helper passing request context"
)]
async fn serve_prepared_stream(
    engine_fs: &Arc<enginefs::EngineFS>,
    target: PreparedStreamTarget,
    info_hash: &str,
    stream_id: u64,
    headers: &HeaderMap,
    query: &PlaybackQuery,
    download_storage_mode: &str,
    request_start: Instant,
) -> Response {
    let PreparedStreamTarget {
        engine,
        _metadata_resolution: _,
        idx,
        size,
        name,
        start,
        end,
        is_partial,
        requested_content_length,
    } = target;

    let priority: u8 = headers
        .get("enginefs-prio")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let flags = StreamRequestFlags {
        is_hls: query.hls,
        is_download: query.download,
        is_partial,
    };
    let playback_intent =
        playback_intent_for_request(flags, priority, start, requested_content_length, size);
    let lifecycle_mode = if engine.handle.manages_playback_lifecycle() {
        LifecycleMode::Native
    } else {
        LifecycleMode::Manual
    };
    let lifecycle = notify_stream_start(
        engine_fs,
        info_hash,
        idx,
        stream_id,
        start,
        priority,
        playback_intent,
        flags,
        lifecycle_mode,
    )
    .await;

    let Some(mut file) = engine
        .get_file_with_intent(idx, start, priority, playback_intent)
        .await
    else {
        tracing::warn!(
            stream_id,
            info_hash = %info_hash,
            file_idx = idx,
            "stream_video get_file returned none after stream start"
        );
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Failed to open stream reader",
        )
            .into_response();
    };

    let size = file.size;
    let name = if file.name.is_empty() {
        name
    } else {
        file.name.clone()
    };

    if start >= size {
        return (StatusCode::RANGE_NOT_SATISFIABLE, "Range Not Satisfiable").into_response();
    }

    if start > 0
        && let Err(e) = file.seek(std::io::SeekFrom::Start(start)).await
    {
        tracing::warn!(stream_id, info_hash = %info_hash, file_idx = idx, error = %e, "stream_video seek error");
        return (StatusCode::INTERNAL_SERVER_ERROR, "Seek failed").into_response();
    }

    let res_headers =
        build_stream_headers(&name, requested_content_length, start, end, size, flags);
    let reader = file.take(requested_content_length);
    let base_stream = tokio_util::io::ReaderStream::with_capacity(reader, 262_144);
    let body = Body::from_stream(StreamGuard {
        inner: base_stream,
        _lifecycle: lifecycle,
    });

    log_stream_ready(
        stream_id,
        info_hash,
        idx,
        request_start,
        start,
        end,
        flags,
        download_storage_mode,
    );

    if is_partial {
        (StatusCode::PARTIAL_CONTENT, res_headers, body).into_response()
    } else {
        (StatusCode::OK, res_headers, body).into_response()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LifecycleMode {
    Native,
    Manual,
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal lifecycle helper passing stream start metadata"
)]
async fn notify_stream_start(
    engine_fs: &Arc<enginefs::EngineFS>,
    info_hash: &str,
    idx: usize,
    stream_id: u64,
    start: u64,
    priority: u8,
    playback_intent: PlaybackIntent,
    flags: StreamRequestFlags,
    lifecycle_mode: LifecycleMode,
) -> StreamLifecycleGuard {
    if !flags.is_download && !flags.is_partial && start == 0 {
        tracing::info!(
            stream_id,
            info_hash = %info_hash,
            file_idx = idx,
            intent = ?playback_intent,
            "playback request without Range; treating as direct initial, not full download"
        );
    }
    engine_fs.on_stream_start(info_hash, idx).await;
    if flags.is_hls {
        engine_fs
            .refresh_hls_playback(info_hash, idx, "hls-loopback")
            .await;
    }
    if lifecycle_mode == LifecycleMode::Manual {
        engine_fs
            .activate_multifile_file_for_playback(
                info_hash,
                idx,
                Some(HotFilePriorityPlan {
                    file_idx: idx,
                    start_offset: start,
                    priority,
                    intent: playback_intent,
                    bitrate_bytes_per_sec: None,
                }),
                "stream-read",
            )
            .await;
    }
    let lifecycle =
        StreamLifecycleGuard::new(Arc::clone(engine_fs), info_hash.to_owned(), idx, stream_id);
    if lifecycle_mode == LifecycleMode::Manual {
        engine_fs.focus_torrent(info_hash).await;
    }
    lifecycle
}

#[expect(
    clippy::too_many_arguments,
    reason = "Structured logging helper for direct stream readiness"
)]
fn log_stream_ready(
    stream_id: u64,
    info_hash: &str,
    idx: usize,
    request_start: Instant,
    start: u64,
    end: u64,
    flags: StreamRequestFlags,
    download_storage_mode: &str,
) {
    let response_elapsed_ms =
        u64::try_from(request_start.elapsed().as_millis()).unwrap_or(u64::MAX);
    if response_elapsed_ms >= 100 {
        tracing::info!(
            stream_id,
            info_hash = %info_hash,
            file_idx = idx,
            elapsed_ms = response_elapsed_ms,
            range_start = start,
            range_end = end,
            partial = flags.is_partial,
            download_storage_mode,
            stage = "http_response_ready",
            "startup: direct stream response ready"
        );
    } else {
        tracing::debug!(
            stream_id,
            info_hash = %info_hash,
            file_idx = idx,
            elapsed_ms = response_elapsed_ms,
            range_start = start,
            range_end = end,
            partial = flags.is_partial,
            download_storage_mode,
            stage = "http_response_ready",
            "startup: direct stream response ready"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_resolution_guard_balances_the_active_reader_count() {
        let active_readers = Arc::new(AtomicUsize::new(0));
        {
            let _guard = MetadataResolutionGuard {
                active_readers: Arc::clone(&active_readers),
            };
            active_readers.fetch_add(1, Ordering::SeqCst);
            assert_eq!(active_readers.load(Ordering::SeqCst), 1);
        }
        assert_eq!(active_readers.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn parses_standard_ranges() {
        assert_eq!(parse_range("bytes=0-0", 10), Some((0, 0)));
        assert_eq!(parse_range("bytes=5-", 10), Some((5, 9)));
        assert_eq!(parse_range("bytes=-4", 10), Some((6, 9)));
    }

    #[test]
    fn rejects_invalid_ranges() {
        assert_eq!(parse_range("items=0-1", 10), None);
        assert_eq!(parse_range("bytes=9-1", 10), None);
        assert_eq!(parse_range("bytes=10-11", 10), None);
        assert_eq!(parse_range("bytes=0-0", 0), None);
    }

    #[test]
    fn accepts_small_partial_download_when_cache_root_is_writable() {
        let temp = tempfile::tempdir().expect("temp dir");
        ensure_download_disk_ready(
            temp.path(),
            "movie.mkv",
            10 * 1024 * 1024,
            1,
            DiskCheckScope::Partial,
        )
        .expect("writable temp dir should pass partial request safety check");
    }

    #[test]
    fn normal_playback_uses_partial_disk_space_policy() {
        let scope = |is_download, is_partial| {
            disk_space_check_scope(StreamRequestFlags {
                is_hls: false,
                is_download,
                is_partial,
            })
        };
        assert_eq!(scope(false, false), DiskCheckScope::Partial);
        assert_eq!(scope(false, true), DiskCheckScope::Partial);
        assert_eq!(scope(true, true), DiskCheckScope::Partial);
        assert_eq!(scope(true, false), DiskCheckScope::Full);
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "Test fixture helper constructing StreamRequestFlags"
    )]
    const fn flags(is_download: bool, is_partial: bool) -> StreamRequestFlags {
        StreamRequestFlags {
            is_hls: false,
            is_download,
            is_partial,
        }
    }

    #[test]
    fn full_download_uses_download_full_intent() {
        assert_eq!(
            playback_intent_for_request(flags(true, false), 1, 0, 10_000, 10_000),
            PlaybackIntent::DownloadFull
        );
    }

    #[test]
    fn ranged_download_uses_download_range_intent() {
        assert_eq!(
            playback_intent_for_request(flags(true, true), 1, 500, 1, 10_000),
            PlaybackIntent::DownloadRange
        );
    }

    #[test]
    fn full_file_range_download_uses_download_full_intent() {
        assert_eq!(
            playback_intent_for_request(flags(true, true), 1, 0, 10_000, 10_000),
            PlaybackIntent::DownloadFull
        );
    }

    #[test]
    fn resumed_full_remaining_download_uses_download_full_intent() {
        assert_eq!(
            playback_intent_for_request(flags(true, true), 1, 5_000, 5_000, 10_000),
            PlaybackIntent::DownloadFull
        );
    }

    #[test]
    fn playback_without_range_is_direct_initial_not_download() {
        assert_eq!(
            playback_intent_for_request(flags(false, false), 1, 0, 10_000, 10_000),
            PlaybackIntent::DirectInitial
        );
    }

    #[test]
    fn tail_playback_range_is_container_metadata() {
        let file_size = 100 * 1024 * 1024;
        let tail = enginefs::backend::priorities::container_metadata_start(file_size);
        assert_eq!(
            playback_intent_for_request(flags(false, true), 1, tail, 1024, file_size),
            PlaybackIntent::ContainerMetadata
        );
    }

    #[test]
    fn large_tail_playback_range_stays_direct_seek() {
        let file_size = 100 * 1024 * 1024;
        let tail = enginefs::backend::priorities::container_metadata_start(file_size);
        assert_eq!(
            playback_intent_for_request(
                flags(false, true),
                1,
                tail,
                enginefs::backend::priorities::MAX_CONTAINER_METADATA_WINDOW_BYTES + 1,
                file_size,
            ),
            PlaybackIntent::DirectSeek
        );
    }

    #[test]
    fn small_file_non_tail_range_stays_direct_seek() {
        let file_size = 8 * 1024 * 1024;
        assert_eq!(
            playback_intent_for_request(flags(false, true), 1, 1024 * 1024, 1024, file_size),
            PlaybackIntent::DirectSeek
        );
    }

    #[test]
    fn playback_query_extracts_controls_without_decoding_trackers() {
        let query = PlaybackQuery::parse(Some(
            "tr=udp%3A%2F%2Fone&tr=https%3A%2F%2Ftwo&f=Episode+02&download=1&hls=true",
        ));

        assert!(query.download);
        assert!(query.hls);
        assert_eq!(query.filters, ["Episode 02"]);
    }
}
