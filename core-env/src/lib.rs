//! Desktop `stremio-core` environment implementation (`Env`), storage, and HTTP cache.

use chrono::{DateTime, Utc};
use futures::{FutureExt, future};
use http::Request;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::ops::{Deref, DerefMut};
use std::pin::Pin;
use std::sync::{
    Arc, LazyLock, OnceLock, RwLock,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, SyncSender, TrySendError},
};
use tokio::runtime::Handle;
use tokio::sync::Mutex as AsyncMutex;

use stremio_core::{
    constants::PROFILE_STORAGE_KEY,
    models::{ctx::Ctx, streaming_server::StreamingServer},
    runtime::{Env, EnvError, EnvFuture, TryEnvFuture},
    types::remote_config::ClientInfo,
};

mod http_cache;

static HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
static TOKIO_HANDLE: RwLock<Option<Handle>> = RwLock::new(None);
#[cfg(feature = "in-process")]
static IN_PROCESS_ROUTER: OnceLock<axum::Router> = OnceLock::new();
type SequentialFuture = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;
const SEQUENTIAL_QUEUE_CAPACITY: usize = 64;
const SEQUENTIAL_WORKER_STACK_BYTES: usize = 512 * 1024;
static SEQUENTIAL_EXECUTOR: RwLock<Option<SequentialExecutor>> = RwLock::new(None);
static SEQUENTIAL_SATURATED: AtomicBool = AtomicBool::new(false);

struct SequentialExecutor {
    sender: SyncSender<SequentialFuture>,
    cancel_tx: tokio::sync::watch::Sender<bool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl SequentialExecutor {
    fn stop_and_join(mut self) {
        let _ = self.cancel_tx.send(true);
        let _ = self.sender.try_send(Box::pin(async {}));
        drop(self.sender);
        if let Some(worker) = self.worker.take()
            && worker.thread().id() != std::thread::current().id()
            && let Err(panic_payload) = worker.join()
        {
            tracing::error!(?panic_payload, "sequential core executor worker panicked");
        }
    }
}

fn take_sequential_executor() -> Option<SequentialExecutor> {
    SEQUENTIAL_EXECUTOR
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
}

/// Registers the application runtime so core work can be scheduled safely from
/// native callback threads such as the libmpv actor.
///
/// Replaces any previously installed runtime handle and sequential executor so
/// restarting a session on a new Tokio runtime never schedules work on a
/// stopped runtime or leaks queued effects into a later session.
pub fn install_runtime_handle(handle: Handle) {
    if let Some(previous) = take_sequential_executor() {
        previous.stop_and_join();
    }
    let next_executor = start_sequential_executor(&handle);
    {
        let mut slot = TOKIO_HANDLE
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *slot = Some(handle);
    }
    let previous = {
        let mut executor_slot = SEQUENTIAL_EXECUTOR
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        executor_slot.replace(next_executor)
    };
    if let Some(previous) = previous {
        previous.stop_and_join();
    }
}

/// Clears the registered runtime handle and cancels and joins the sequential
/// executor worker thread during session shutdown.
pub fn clear_runtime_handle() {
    {
        let mut slot = TOKIO_HANDLE
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *slot = None;
    }
    if let Some(previous) = take_sequential_executor() {
        previous.stop_and_join();
    }
}

/// Waits until every sequential effect queued so far has run, by queueing a
/// barrier behind them. Shutdown uses this to land the final queued storage
/// writes before the database connection is taken for checkpointing.
/// Must not be called from a sequential effect itself: the barrier queues
/// behind the calling effect, which cannot finish while it waits.
pub async fn flush_sequential_executor() {
    let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
    let Some(sender) = sequential_executor() else {
        return;
    };
    let barrier: SequentialFuture = Box::pin(async move {
        let _ = done_tx.send(());
    });
    if submit_sequential(&sender, barrier).is_err() {
        return;
    }
    let _ = done_rx.await;
}

/// Spawns a future onto the registered Tokio runtime, or the current runtime if available.
pub fn spawn_on_runtime(future: impl Future<Output = ()> + Send + 'static) {
    let installed = TOKIO_HANDLE
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    if let Some(handle) = installed {
        drop(handle.spawn(future));
    } else if let Ok(handle) = Handle::try_current() {
        drop(handle.spawn(future));
    } else {
        tracing::error!("cannot schedule core future because no Tokio runtime is registered");
    }
}

fn start_sequential_executor(handle: &Handle) -> SequentialExecutor {
    let (sender, receiver) = std::sync::mpsc::sync_channel(SEQUENTIAL_QUEUE_CAPACITY);
    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
    let handle = handle.clone();
    let worker = match std::thread::Builder::new()
        .name("stremio-core-sequential".to_owned())
        .stack_size(SEQUENTIAL_WORKER_STACK_BYTES)
        .spawn(move || run_sequential_until_cancelled(&handle, &receiver, cancel_rx))
    {
        Ok(worker) => Some(worker),
        Err(error) => {
            tracing::error!(%error, "could not start sequential core executor");
            None
        }
    };
    SequentialExecutor {
        sender,
        cancel_tx,
        worker,
    }
}

fn sequential_executor() -> Option<SyncSender<SequentialFuture>> {
    if let Some(sender) = SEQUENTIAL_EXECUTOR
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .map(|executor| executor.sender.clone())
    {
        return Some(sender);
    }

    let handle = TOKIO_HANDLE
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .or_else(|| Handle::try_current().ok())?;

    let mut slot = SEQUENTIAL_EXECUTOR
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(executor) = slot.as_ref() {
        return Some(executor.sender.clone());
    }
    let executor = start_sequential_executor(&handle);
    let sender = executor.sender.clone();
    *slot = Some(executor);
    Some(sender)
}

#[cfg(test)]
fn run_sequential(handle: &Handle, receiver: &Receiver<SequentialFuture>) {
    let (_cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
    run_sequential_until_cancelled(handle, receiver, cancel_rx);
}

fn run_sequential_until_cancelled(
    handle: &Handle,
    receiver: &Receiver<SequentialFuture>,
    mut cancel_rx: tokio::sync::watch::Receiver<bool>,
) {
    while !*cancel_rx.borrow_and_update() {
        let Ok(future) = receiver.recv() else {
            break;
        };
        if *cancel_rx.borrow_and_update() {
            break;
        }
        handle.block_on(async {
            tokio::select! {
                biased;
                changed = cancel_rx.changed() => {
                    let _ = changed;
                }
                () = future => {}
            }
        });
    }
}

fn submit_sequential(
    sender: &SyncSender<SequentialFuture>,
    future: SequentialFuture,
) -> Result<(), SequentialFuture> {
    match sender.try_send(future) {
        Ok(()) => Ok(()),
        Err(TrySendError::Full(future)) => {
            if SEQUENTIAL_SATURATED
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
            {
                tracing::warn!(
                    capacity = SEQUENTIAL_QUEUE_CAPACITY,
                    "sequential core executor saturated; applying producer backpressure"
                );
            }
            let result = sender.send(future).map_err(|error| error.0);
            SEQUENTIAL_SATURATED.store(false, Ordering::Release);
            result
        }
        Err(TrySendError::Disconnected(future)) => Err(future),
    }
}

fn get_http_client() -> &'static reqwest::Client {
    HTTP_CLIENT.get_or_init(|| {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            "Origin",
            reqwest::header::HeaderValue::from_static("https://app.strem.io"),
        );
        headers.insert(
            "Referer",
            reqwest::header::HeaderValue::from_static("https://app.strem.io/"),
        );

        reqwest::Client::builder()
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Stremio/4.4.168 Chrome/110.0.0.0 Safari/537.36")
            .default_headers(headers)
            .timeout(std::time::Duration::from_secs(15))
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("Failed to build HTTP client")
    })
}

pub(crate) fn sanitized_url_for_log(raw: &str) -> String {
    let Ok(parsed) = url::Url::parse(raw) else {
        return "<invalid-url>".to_owned();
    };
    let origin = parsed.origin().ascii_serialization();
    if parsed.path() == "/" {
        format!("{origin}/")
    } else {
        format!("{origin}/<redacted>")
    }
}

/// Desktop implementation of [`stremio_core::runtime::Env`].
#[derive(Debug)]
pub struct DesktopEnv;

impl DesktopEnv {
    #[cfg(feature = "in-process")]
    async fn fetch_in_process<IN, OUT>(request: Request<IN>) -> Result<OUT, EnvError>
    where
        IN: Serialize + Send + 'static,
        for<'de> OUT: Deserialize<'de> + Send + 'static,
    {
        use tower::ServiceExt;

        let router = in_process_router()?;

        // Construct the Tower request
        let (parts, body) = request.into_parts();
        let body_bytes = if matches!(parts.method, http::Method::GET | http::Method::HEAD) {
            Vec::new()
        } else {
            serde_json::to_vec(&body).map_err(|e| EnvError::Serde(e.to_string()))?
        };
        let axum_req = Request::from_parts(parts, axum::body::Body::from(body_bytes));

        // Call the router in-memory
        let Ok(response) = router.oneshot(axum_req).await;

        // Extract the body
        let body_data = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .map_err(|e| EnvError::Fetch(e.to_string()))?;

        let result: OUT =
            serde_json::from_slice(&body_data).map_err(|e| EnvError::Serde(e.to_string()))?;

        Ok(result)
    }

    async fn fetch_http<IN, OUT>(request: Request<IN>) -> Result<OUT, EnvError>
    where
        IN: Serialize + Send + 'static,
        for<'de> OUT: Deserialize<'de> + Send + 'static,
    {
        let (parts, body) = request.into_parts();
        let client = get_http_client();
        if let Some(cache_request) = http_cache::CacheRequest::classify(&parts) {
            return http_cache::fetch(cache_request, client.clone()).await;
        }
        let method = match parts.method {
            http::Method::POST => reqwest::Method::POST,
            http::Method::PUT => reqwest::Method::PUT,
            http::Method::DELETE => reqwest::Method::DELETE,
            http::Method::HEAD => reqwest::Method::HEAD,
            _ => reqwest::Method::GET,
        };

        let url_str = parts.uri.to_string();
        let log_url = sanitized_url_for_log(&url_str);
        tracing::debug!(method = ?parts.method, url = %log_url, "Sending Core API request");

        let mut req_builder = client.request(method, &url_str);

        for (key, val) in &parts.headers {
            req_builder = req_builder.header(key.as_str(), val.as_bytes());
        }

        if parts.method != http::Method::GET {
            req_builder = req_builder.json(&body);
        }

        let start = std::time::Instant::now();
        let resp = req_builder.send().await.map_err(|error| {
            let error = error.without_url();
            tracing::error!(url = %log_url, error = %error, "Core API request failed");
            EnvError::Fetch(error.to_string())
        })?;

        let elapsed = start.elapsed().as_millis();
        if elapsed > 300 {
            tracing::warn!(
                url = %log_url,
                status = %resp.status(),
                elapsed_ms = elapsed,
                "Core API request took longer than threshold"
            );
        } else {
            tracing::debug!(
                url = %log_url,
                status = %resp.status(),
                elapsed_ms = elapsed,
                "Core API request completed"
            );
        }

        let val: OUT = resp
            .json()
            .await
            .map_err(|error| EnvError::Fetch(error.without_url().to_string()))?;

        Ok(val)
    }
}

static DB: LazyLock<RwLock<Option<turso::Database>>> = LazyLock::new(|| RwLock::new(None));
static DB_CONNECTION: RwLock<Option<turso::Connection>> = RwLock::new(None);
static DB_CONNECTION_OP: AsyncMutex<()> = AsyncMutex::const_new(());
static CREDENTIAL_STORE: OnceLock<Arc<dyn credential_store::CredentialStore>> = OnceLock::new();
/// Placeholder stored in the `profile` row instead of the auth key,
/// which lives in the OS vault. Backup restore checks archived rows
/// against it to learn which vault slots the profile actually uses.
pub const AUTH_VAULT_SENTINEL: &str = "__STREMIO_NATIVE_OS_VAULT__";
/// Placeholder stored in the `profile` row instead of the master
/// key; see [`AUTH_VAULT_SENTINEL`].
pub const MASTER_KEY_VAULT_SENTINEL: &str = "__STREMIO_NATIVE_OS_VAULT_MASTER__";

/// Installs the OS credential store implementation used for profile auth secrets.
pub fn install_credential_store(store: Arc<dyn credential_store::CredentialStore>) {
    let _ = CREDENTIAL_STORE.set(store);
}

/// Loads and rehydrates the single stored upstream profile.
///
/// Upstream `stremio-core` keeps one `Profile` per device: the master
/// account, any active cloud sub-profile, `master_key`, and every
/// other profile's archived settings (`inactive_settings`) all live
/// inside that single value, so storage is not partitioned by profile.
///
/// # Errors
///
/// Returns an error if the database query, vault rehydration, or JSON deserialization fails.
pub async fn load_profile() -> Result<Option<stremio_core::types::profile::Profile>, EnvError> {
    let raw = read_profile_storage_json(PROFILE_STORAGE_KEY).await?;
    raw.map(|value| {
        serde_json::from_value(value).map_err(|error| EnvError::Serde(error.to_string()))
    })
    .transpose()
}

async fn query_storage_value(key: &str) -> Result<Option<String>, EnvError> {
    let conn = get_db_conn().await?;
    let mut rows = conn
        .query("SELECT value FROM core_storage WHERE key = ?", [key])
        .await
        .map_err(|error| EnvError::StorageReadError(error.to_string()))?;
    let value = rows
        .next()
        .await
        .map_err(|error| EnvError::StorageReadError(error.to_string()))?
        .map(|row| row.get::<String>(0))
        .transpose()
        .map_err(|error| EnvError::StorageReadError(error.to_string()))?;
    drop(rows);
    Ok(value)
}

async fn read_profile_storage_json(key: &str) -> Result<Option<serde_json::Value>, EnvError> {
    read_profile_storage_json_with(key, credential_store().as_ref()).await
}

async fn read_profile_storage_json_with(
    key: &str,
    store: &dyn credential_store::CredentialStore,
) -> Result<Option<serde_json::Value>, EnvError> {
    if key != PROFILE_STORAGE_KEY {
        let Some(value) = query_storage_value(key).await? else {
            return Ok(None);
        };
        return serde_json::from_str(&value)
            .map(Some)
            .map_err(|error| EnvError::Serde(error.to_string()));
    }

    // Serialize against profile writes and plaintext migrations (both take
    // this lock), but release the database operation guard before awaiting
    // the credential store so unrelated work (e.g. HTTP cache reads) is not
    // blocked behind a vault prompt.
    let _credential_guard = profile_credential_lock().lock().await;
    let Some(value) = query_storage_value(key).await? else {
        return Ok(None);
    };
    let mut raw: serde_json::Value =
        serde_json::from_str(&value).map_err(|error| EnvError::Serde(error.to_string()))?;
    rehydrate_profile_from_vault_with(store, &mut raw).await?;
    Ok(Some(raw))
}

/// Ensures upstream storage schema migrations have run (or are safely
/// stamped) before profile storage is read at startup.
///
/// Desktop builds historically never recorded `schema_version`, even
/// though the stored profile was written by current `stremio-core`.
/// Running the full upstream chain against such data would be wrong:
/// the v1 step deletes the profile and library buckets. So a missing
/// or zero version with an existing profile is stamped at the current
/// version, while a genuinely older stamped version runs the upstream
/// migration chain and a fresh install (no profile) runs it too.
///
/// # Errors
///
/// Returns an error if storage cannot be read or migrated.
pub async fn ensure_storage_schema_current() -> Result<(), EnvError> {
    use stremio_core::constants::{SCHEMA_VERSION, SCHEMA_VERSION_STORAGE_KEY};

    let version = DesktopEnv::get_storage::<u32>(SCHEMA_VERSION_STORAGE_KEY).await?;
    match version {
        Some(version) if version > SCHEMA_VERSION => Err(EnvError::StorageSchemaVersionDowngrade(
            version,
            SCHEMA_VERSION,
        )),
        Some(version) if version >= SCHEMA_VERSION => Ok(()),
        Some(version) if version > 0 => DesktopEnv::migrate_storage_schema().await,
        _ => {
            // Raw existence only: deserializing the profile here would
            // hydrate it from the credential vault (and could fail on a
            // locked vault) just to decide whether to stamp the version.
            let profile_exists = query_storage_value(PROFILE_STORAGE_KEY).await?.is_some();
            if profile_exists {
                DesktopEnv::set_storage(SCHEMA_VERSION_STORAGE_KEY, Some(&SCHEMA_VERSION)).await
            } else {
                DesktopEnv::migrate_storage_schema().await
            }
        }
    }
}

/// Reads and deserializes a key from the single account storage scope.
///
/// # Errors
///
/// Returns an error if the database query, vault rehydration, or JSON deserialization fails.
pub async fn get_profile_storage<T: for<'de> Deserialize<'de> + Send + 'static>(
    key: &str,
) -> Result<Option<T>, EnvError> {
    let Some(json) = read_profile_storage_json(key).await? else {
        return Ok(None);
    };
    serde_json::from_value(json)
        .map(Some)
        .map_err(|error| EnvError::Serde(error.to_string()))
}

/// Serializes and writes (or deletes when `value` is `None`) a key in
/// the single account storage scope.
///
/// # Errors
///
/// Returns an error if JSON serialization, vault storage, or database persistence fails.
pub async fn set_profile_storage<T: Serialize>(
    key: &str,
    value: Option<&T>,
) -> Result<(), EnvError> {
    let value_json = match value {
        Some(v) => Some(serde_json::to_value(v).map_err(|e| EnvError::Serde(e.to_string()))?),
        None => None,
    };
    set_profile_storage_json(key, value_json).await
}

async fn set_profile_storage_json(
    key: &str,
    value_json: Option<serde_json::Value>,
) -> Result<(), EnvError> {
    if key == PROFILE_STORAGE_KEY {
        // Serialize vault and database work for the profile credentials without holding the
        // database operation lock while the credential store is awaited.
        let _credential_guard = profile_credential_lock().lock().await;
        drop(get_db_conn().await?);
        let store = credential_store().as_ref();
        if let Some(mut value) = value_json {
            // Stage replacements in separate vault slots first; the
            // live entries stay untouched until the profile row has
            // committed, so a database failure cannot strand the row
            // paired with new secrets (or vice versa).
            let old_auth = capture_final_secret(store, &auth_vault_reference()).await?;
            let old_master = capture_final_secret(store, &master_key_vault_reference()).await?;
            let old_row = query_storage_value(key).await?;
            let staged = stage_profile_for_storage(store, &mut value).await?;
            let conn = get_db_conn().await?;
            let write_result = write_profile_storage_row(&conn, key, Some(value)).await;
            drop(conn);
            if let Err(error) = write_result {
                discard_staged_profile_write(store, &staged).await;
                return Err(error);
            }
            if let Err(error) = publish_staged_profile_write(store, &staged).await {
                rollback_profile_write(
                    store,
                    key,
                    old_row.as_deref(),
                    old_auth,
                    old_master,
                    &staged,
                )
                .await;
                return Err(error);
            }
            return Ok(());
        }
        // Deletion commits the row removal first: a vault failure
        // afterwards only orphans secrets (retriable by deleting
        // again), never a row pointing at missing credentials.
        let conn = get_db_conn().await?;
        write_profile_storage_row(&conn, key, None).await?;
        drop(conn);
        delete_profile_secrets(store).await?;
        if let Some(legacy_id) = legacy_active_profile_id().await
            && let Ok(legacy_reference) = legacy_vault_reference(&legacy_id)
        {
            let _ = store.delete(&legacy_reference).await;
        }
        return Ok(());
    }

    let conn = get_db_conn().await?;
    write_profile_storage_row(&conn, key, value_json).await
}

async fn write_profile_storage_row(
    conn: &turso::Connection,
    key: &str,
    value_json: Option<serde_json::Value>,
) -> Result<(), EnvError> {
    if let Some(value) = value_json {
        let val =
            serde_json::to_string(&value).map_err(|error| EnvError::Serde(error.to_string()))?;
        conn.execute(
            "INSERT INTO core_storage (key, value) VALUES (?, ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            (key, val),
        )
        .await
        .map_err(|e| EnvError::StorageWriteError(e.to_string()))?;
    } else {
        conn.execute("DELETE FROM core_storage WHERE key = ?", [key])
            .await
            .map_err(|e| EnvError::StorageWriteError(e.to_string()))?;
    }
    Ok(())
}

fn credential_store() -> &'static Arc<dyn credential_store::CredentialStore> {
    CREDENTIAL_STORE.get_or_init(|| Arc::new(credential_store::PlatformCredentialStore::default()))
}

fn profile_auth_key(value: &mut serde_json::Value) -> Option<&mut serde_json::Value> {
    value
        .as_object_mut()?
        .get_mut("auth")?
        .as_object_mut()?
        .get_mut("key")
}

fn credential_error(operation: &str, error: &credential_store::CredentialError) -> EnvError {
    let message = match error {
        credential_store::CredentialError::Missing => "profile credential is missing",
        credential_store::CredentialError::Locked => "operating-system credential vault is locked",
        credential_store::CredentialError::Unavailable => {
            "operating-system credential vault is unavailable"
        }
        _ => "operating-system credential vault operation failed",
    };
    EnvError::Other(format!("{operation}: {message}"))
}

fn auth_vault_reference() -> credential_store::CredentialRef {
    credential_store::CredentialRef::stremio_auth_account()
}

fn master_key_vault_reference() -> credential_store::CredentialRef {
    credential_store::CredentialRef::stremio_master_key()
}

/// Legacy per-local-profile vault reference, used only to migrate
/// credentials written before the single-account storage scope.
fn legacy_vault_reference(profile_id: &str) -> Result<credential_store::CredentialRef, EnvError> {
    credential_store::CredentialRef::stremio_auth(profile_id)
        .map_err(|error| credential_error("credential reference", &error))
}

fn profile_master_key(value: &mut serde_json::Value) -> Option<&mut serde_json::Value> {
    let master_key = value.as_object_mut()?.get_mut("masterKey")?;
    if master_key.is_null() {
        None
    } else {
        Some(master_key)
    }
}

static PROFILE_CREDENTIAL_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

fn profile_credential_lock() -> &'static tokio::sync::Mutex<()> {
    PROFILE_CREDENTIAL_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

async fn delete_profile_secrets(
    store: &dyn credential_store::CredentialStore,
) -> Result<(), EnvError> {
    // Master key first, then auth, attempting every slot: callers
    // delete the profile row before this runs, so a failure here only
    // orphans entries instead of leaving a row bound to missing
    // credentials. Staged replacements are deleted too (a missing
    // staged entry is success, like a missing live entry), so no
    // staged secret from the signed-out profile can be promoted by a
    // later write.
    let mut first_error: Option<EnvError> = None;
    for reference in [
        master_key_vault_reference(),
        auth_vault_reference(),
        credential_store::CredentialRef::stremio_master_key_staged(),
        credential_store::CredentialRef::stremio_auth_account_staged(),
    ] {
        match store.delete(&reference).await {
            Ok(()) | Err(credential_store::CredentialError::Missing) => {}
            Err(error) => {
                first_error
                    .get_or_insert_with(|| credential_error("delete profile credential", &error));
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Snapshot of one live vault entry taken before a staged replacement,
/// for rollback if publishing after the row commit fails.
async fn capture_final_secret(
    store: &dyn credential_store::CredentialStore,
    reference: &credential_store::CredentialRef,
) -> Result<Option<Vec<u8>>, EnvError> {
    match store.get(reference).await {
        Ok(secret) => Ok(Some(secret.into_bytes())),
        Err(credential_store::CredentialError::Missing) => Ok(None),
        Err(error) => Err(credential_error("read profile credential", &error)),
    }
}

/// What publishing one staged slot must do to its live vault entry.
enum StagedSlot {
    /// The value already held the sentinel: keep the live entry.
    Unchanged,
    /// A replacement secret staged in a separate vault slot.
    Replace {
        reference: credential_store::CredentialRef,
        staged_reference: credential_store::CredentialRef,
        secret: Vec<u8>,
    },
    /// The slot was absent: delete the live entry on publish.
    Delete {
        reference: credential_store::CredentialRef,
    },
}

impl StagedSlot {
    fn staged_reference(&self) -> Option<&credential_store::CredentialRef> {
        match self {
            Self::Replace {
                staged_reference, ..
            } => Some(staged_reference),
            Self::Unchanged | Self::Delete { .. } => None,
        }
    }
}

struct StagedProfileWrite {
    auth: StagedSlot,
    master: StagedSlot,
}

/// Stages one secret slot into its staging vault entry (without
/// touching the live entry) and replaces the slot with `sentinel`.
/// A failure of the staging write leaves the live entry untouched.
async fn stage_slot_for_write(
    store: &dyn credential_store::CredentialStore,
    reference: credential_store::CredentialRef,
    staged_reference: credential_store::CredentialRef,
    slot: Option<&mut serde_json::Value>,
    sentinel: &str,
    operation: &str,
) -> Result<StagedSlot, EnvError> {
    match slot {
        Some(slot_value) if slot_value.as_str() == Some(sentinel) => Ok(StagedSlot::Unchanged),
        Some(slot_value) => {
            let secret = serde_json::to_vec(slot_value)
                .map_err(|error| EnvError::Serde(error.to_string()))?;
            store
                .put(
                    &staged_reference,
                    credential_store::SecretKind::StremioAuth,
                    credential_store::SecretValue::new(secret.clone()),
                )
                .await
                .map_err(|error| credential_error(operation, &error))?;
            *slot_value = serde_json::Value::String(sentinel.to_owned());
            Ok(StagedSlot::Replace {
                reference,
                staged_reference,
                secret,
            })
        }
        None => Ok(StagedSlot::Delete { reference }),
    }
}

/// Stages both slots of a profile value and rewrites them to their
/// sentinels. Live vault entries are not modified; if staging the
/// second slot fails, the first staged entry is cleaned up.
async fn stage_profile_for_storage(
    store: &dyn credential_store::CredentialStore,
    value: &mut serde_json::Value,
) -> Result<StagedProfileWrite, EnvError> {
    let auth = stage_slot_for_write(
        store,
        auth_vault_reference(),
        credential_store::CredentialRef::stremio_auth_account_staged(),
        profile_auth_key(value),
        AUTH_VAULT_SENTINEL,
        "store profile credential",
    )
    .await?;
    let master = match stage_slot_for_write(
        store,
        master_key_vault_reference(),
        credential_store::CredentialRef::stremio_master_key_staged(),
        profile_master_key(value),
        MASTER_KEY_VAULT_SENTINEL,
        "store profile master key",
    )
    .await
    {
        Ok(master) => master,
        Err(error) => {
            if let Some(staged_reference) = auth.staged_reference() {
                let _ = store.delete(staged_reference).await;
            }
            return Err(error);
        }
    };
    Ok(StagedProfileWrite { auth, master })
}

/// Promotes staged replacements to their live vault entries (and
/// deletes entries for absent slots). Staging slots are cleared after
/// their replacement lands.
async fn publish_staged_profile_write(
    store: &dyn credential_store::CredentialStore,
    staged: &StagedProfileWrite,
) -> Result<(), EnvError> {
    for slot in [&staged.auth, &staged.master] {
        match slot {
            StagedSlot::Unchanged => {}
            StagedSlot::Replace {
                reference,
                staged_reference,
                secret,
            } => {
                store
                    .put(
                        reference,
                        credential_store::SecretKind::StremioAuth,
                        credential_store::SecretValue::new(secret.clone()),
                    )
                    .await
                    .map_err(|error| credential_error("store profile credential", &error))?;
                let _ = store.delete(staged_reference).await;
            }
            StagedSlot::Delete { reference } => match store.delete(reference).await {
                Ok(()) | Err(credential_store::CredentialError::Missing) => {}
                Err(error) => {
                    return Err(credential_error("delete profile credential", &error));
                }
            },
        }
    }
    Ok(())
}

/// Removes staged replacements without touching live entries.
async fn discard_staged_profile_write(
    store: &dyn credential_store::CredentialStore,
    staged: &StagedProfileWrite,
) {
    for slot in [&staged.auth, &staged.master] {
        if let Some(staged_reference) = slot.staged_reference() {
            let _ = store.delete(staged_reference).await;
        }
    }
}

/// Best-effort restoration of the pre-write row and live vault
/// entries after publishing failed against an already-committed row.
async fn rollback_profile_write(
    store: &dyn credential_store::CredentialStore,
    key: &str,
    old_row: Option<&str>,
    old_auth: Option<Vec<u8>>,
    old_master: Option<Vec<u8>>,
    staged: &StagedProfileWrite,
) {
    for (reference, old_secret) in [
        (auth_vault_reference(), old_auth),
        (master_key_vault_reference(), old_master),
    ] {
        match old_secret {
            Some(secret) => {
                let _ = store
                    .put(
                        &reference,
                        credential_store::SecretKind::StremioAuth,
                        credential_store::SecretValue::new(secret),
                    )
                    .await;
            }
            None => {
                let _ = store.delete(&reference).await;
            }
        }
    }
    if let Ok(conn) = get_db_conn().await {
        match old_row {
            Some(raw_row) => {
                let _ = conn
                    .execute(
                        "INSERT INTO core_storage (key, value) VALUES (?, ?)
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                        (key, raw_row),
                    )
                    .await;
            }
            None => {
                let _ = conn
                    .execute("DELETE FROM core_storage WHERE key = ?", [key])
                    .await;
            }
        }
    }
    discard_staged_profile_write(store, staged).await;
}

#[cfg(test)]
async fn prepare_profile_for_storage(
    store: &dyn credential_store::CredentialStore,
    value: &mut serde_json::Value,
) -> Result<(), EnvError> {
    let staged = stage_profile_for_storage(store, value).await?;
    if let Err(error) = publish_staged_profile_write(store, &staged).await {
        discard_staged_profile_write(store, &staged).await;
        return Err(error);
    }
    Ok(())
}

/// Reads the active local profile id recorded by pre-migration builds,
/// if the legacy `app_state` table is present.
async fn legacy_active_profile_id() -> Option<String> {
    let conn = get_db_conn().await.ok()?;
    let mut rows = conn
        .query(
            "SELECT value FROM app_state WHERE key = 'active_profile_id'",
            (),
        )
        .await
        .ok()?;
    let value = rows
        .next()
        .await
        .ok()
        .flatten()
        .and_then(|row| row.get::<String>(0).ok());
    drop(rows);
    value
}

/// Gets the account auth secret, falling back to the active legacy
/// per-local-profile vault entry (and copying it forward) when the
/// single-account entry has not been written yet.
async fn get_auth_secret(
    store: &dyn credential_store::CredentialStore,
) -> Result<credential_store::SecretValue, EnvError> {
    let reference = auth_vault_reference();
    match store.get(&reference).await {
        Ok(secret) => Ok(secret),
        Err(credential_store::CredentialError::Missing) => {
            let Some(legacy_id) = legacy_active_profile_id().await else {
                return Err(credential_error(
                    "read profile credential",
                    &credential_store::CredentialError::Missing,
                ));
            };
            let legacy_reference = legacy_vault_reference(&legacy_id)?;
            let secret = store
                .get(&legacy_reference)
                .await
                .map_err(|error| credential_error("read profile credential", &error))?;
            store
                .put(
                    &reference,
                    credential_store::SecretKind::StremioAuth,
                    credential_store::SecretValue::new(secret.expose().to_vec()),
                )
                .await
                .map_err(|error| {
                    credential_error("migrate profile credential to account vault", &error)
                })?;
            Ok(secret)
        }
        Err(error) => Err(credential_error("read profile credential", &error)),
    }
}

/// Rehydrates a profile value from `store`. Callers must hold
/// `profile_credential_lock()` so the vault wait and any migration write stay
/// ordered against profile writes; no database guard is held across the wait.
async fn rehydrate_profile_from_vault_with(
    store: &dyn credential_store::CredentialStore,
    raw: &mut serde_json::Value,
) -> Result<(), EnvError> {
    // Capture plaintext slots before sentinel hydration: secrets just
    // restored from the vault look plaintext too, but only slots that
    // were plaintext in storage need the one-time migration below.
    let auth_plaintext = profile_auth_key(raw)
        .filter(|key| key.as_str() != Some(AUTH_VAULT_SENTINEL))
        .map(|key| key.clone());
    let master_plaintext = profile_master_key(raw)
        .filter(|key| key.as_str() != Some(MASTER_KEY_VAULT_SENTINEL))
        .map(|key| key.clone());

    if let Some(key) = profile_auth_key(raw)
        && key.as_str() == Some(AUTH_VAULT_SENTINEL)
    {
        let secret = get_auth_secret(store).await?;
        *key = serde_json::from_slice(secret.expose())
            .map_err(|error| EnvError::Serde(error.to_string()))?;
    }
    if let Some(key) = profile_master_key(raw)
        && key.as_str() == Some(MASTER_KEY_VAULT_SENTINEL)
    {
        let reference = master_key_vault_reference();
        let secret = store
            .get(&reference)
            .await
            .map_err(|error| credential_error("read profile master key", &error))?;
        *key = serde_json::from_slice(secret.expose())
            .map_err(|error| EnvError::Serde(error.to_string()))?;
    }

    // One-time plaintext migration: write any plaintext secrets to the
    // vault first, then replace the SQLite value within a transaction
    // before returning hydrated data. The database guard is only taken
    // for the transaction below, never held across the vault writes.
    // This covers rows copied from legacy per-profile storage, where
    // `masterKey` was stored in plaintext (only `auth.key` was vaulted).
    if auth_plaintext.is_none() && master_plaintext.is_none() {
        return Ok(());
    }
    if let Some(plaintext) = &auth_plaintext {
        let secret =
            serde_json::to_vec(plaintext).map_err(|error| EnvError::Serde(error.to_string()))?;
        store
            .put(
                &auth_vault_reference(),
                credential_store::SecretKind::StremioAuth,
                credential_store::SecretValue::new(secret),
            )
            .await
            .map_err(|error| credential_error("migrate profile credential", &error))?;
    }
    if let Some(plaintext) = &master_plaintext {
        let secret =
            serde_json::to_vec(plaintext).map_err(|error| EnvError::Serde(error.to_string()))?;
        store
            .put(
                &master_key_vault_reference(),
                credential_store::SecretKind::StremioAuth,
                credential_store::SecretValue::new(secret),
            )
            .await
            .map_err(|error| credential_error("migrate profile master key", &error))?;
    }
    // Redact a copy for the stored row; `raw` keeps the original
    // hydrated plaintext values for the caller. Mutating `raw` here
    // would also clobber a slot that was only hydrated from the vault
    // (its plaintext was never captured above) with its sentinel.
    let mut redacted_value = raw.clone();
    if let Some(key) = profile_auth_key(&mut redacted_value) {
        *key = serde_json::Value::String(AUTH_VAULT_SENTINEL.to_owned());
    }
    if let Some(key) = profile_master_key(&mut redacted_value) {
        *key = serde_json::Value::String(MASTER_KEY_VAULT_SENTINEL.to_owned());
    }
    let redacted = serde_json::to_string(&redacted_value)
        .map_err(|error| EnvError::Serde(error.to_string()))?;
    let mut conn = get_db_conn().await?;
    let transaction = conn
        .transaction()
        .await
        .map_err(|error| EnvError::StorageWriteError(error.to_string()))?;
    transaction
        .execute(
            "UPDATE core_storage SET value = ? WHERE key = ?",
            (redacted, PROFILE_STORAGE_KEY),
        )
        .await
        .map_err(|error| EnvError::StorageWriteError(error.to_string()))?;
    transaction
        .commit()
        .await
        .map_err(|error| EnvError::StorageWriteError(error.to_string()))?;
    Ok(())
}

#[cfg(feature = "in-process")]
fn in_process_router() -> Result<axum::Router, EnvError> {
    if let Some(router) = IN_PROCESS_ROUTER.get() {
        return Ok(router.clone());
    }

    let app_state = {
        let guard = stream_server::GLOBAL_STATE
            .read()
            .map_err(|e| EnvError::Other(format!("Failed to read GLOBAL_STATE lock: {e}")))?;
        guard.clone().ok_or_else(|| {
            EnvError::Other("stream-server AppState is not initialized".to_owned())
        })?
    };
    let router = stream_server::build_router(app_state);
    let _ = IN_PROCESS_ROUTER.set(router);
    Ok(IN_PROCESS_ROUTER
        .get()
        .expect("in-process router was just initialized")
        .clone())
}

/// Returned when a database is installed after core storage has already
/// initialized its database handle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DatabaseAlreadyInstalled;

impl std::fmt::Display for DatabaseAlreadyInstalled {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("core database is already installed")
    }
}

impl std::error::Error for DatabaseAlreadyInstalled {}

/// Shares the application's Turso database and its internal connection pool
/// with the Stremio core storage environment.
///
/// # Errors
///
/// Returns [`DatabaseAlreadyInstalled`] if a database was already installed.
pub fn install_database(database: turso::Database) -> Result<(), DatabaseAlreadyInstalled> {
    let mut slot = DB
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if slot.is_some() {
        return Err(DatabaseAlreadyInstalled);
    }
    *slot = Some(database);
    Ok(())
}

pub(crate) struct DbConnectionGuard {
    // Serialize operations on the shared Turso connection; cloned Connection handles fail
    // concurrently with "concurrent use forbidden".
    _op_guard: tokio::sync::MutexGuard<'static, ()>,
    conn: turso::Connection,
}

impl Deref for DbConnectionGuard {
    type Target = turso::Connection;

    fn deref(&self) -> &Self::Target {
        &self.conn
    }
}

impl DerefMut for DbConnectionGuard {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.conn
    }
}

pub(crate) async fn get_db_conn() -> Result<DbConnectionGuard, EnvError> {
    let op_guard = DB_CONNECTION_OP.lock().await;
    if let Some(conn) = read_database_slot(&DB_CONNECTION) {
        return Ok(DbConnectionGuard {
            _op_guard: op_guard,
            conn,
        });
    }

    let db = read_database_slot(&DB).ok_or_else(|| {
        EnvError::Other(
            "application database must be installed before core storage is used".to_owned(),
        )
    })?;
    let conn = db.connect().map_err(|e| EnvError::Other(e.to_string()))?;
    conn.execute_batch(
        "PRAGMA synchronous = NORMAL;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -10000;
         PRAGMA busy_timeout = 1000;",
    )
    .await
    .map_err(|e| EnvError::Other(e.to_string()))?;
    *DB_CONNECTION
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(conn.clone());

    Ok(DbConnectionGuard {
        _op_guard: op_guard,
        conn,
    })
}

fn read_database_slot<T: Clone>(slot: &RwLock<Option<T>>) -> Option<T> {
    slot.read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Prevents new core-storage database work and releases its retained handles.
pub async fn shutdown_database() {
    let _credential_guard = profile_credential_lock().lock().await;
    let _op_guard = DB_CONNECTION_OP.lock().await;
    DB_CONNECTION
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    DB.write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
}

/// Runs bounded age/LRU maintenance for the shared HTTP response cache.
///
/// # Errors
///
/// Returns an error if cache maintenance fails.
pub async fn maintain_http_cache() -> Result<(), EnvError> {
    http_cache::maintain().await.map_err(EnvError::Other)
}

impl Env for DesktopEnv {
    fn fetch<IN, OUT>(request: Request<IN>) -> TryEnvFuture<OUT>
    where
        IN: Serialize + Send + 'static,
        for<'de> OUT: Deserialize<'de> + Send + 'static,
    {
        #[cfg(feature = "in-process")]
        {
            let uri = request.uri().clone();
            let is_local = uri.host() == Some("127.0.0.1") || uri.host() == Some("localhost");
            if is_local {
                return Self::fetch_in_process(request).boxed();
            }
        }

        Self::fetch_http(request).boxed()
    }

    fn get_storage<T: for<'de> Deserialize<'de> + Send + 'static>(
        key: &str,
    ) -> TryEnvFuture<Option<T>> {
        let key = key.to_owned();
        async move { get_profile_storage(&key).await }.boxed()
    }

    fn set_storage<T: Serialize>(key: &str, value: Option<&T>) -> TryEnvFuture<()> {
        let key = key.to_owned();
        let value_json = match value {
            Some(v) => match serde_json::to_value(v) {
                Ok(value) => Some(value),
                Err(e) => return future::ready(Err(EnvError::Serde(e.to_string()))).boxed(),
            },
            None => None,
        };
        async move { set_profile_storage_json(&key, value_json).await }.boxed()
    }

    fn exec_concurrent<F: Future<Output = ()> + Send + 'static>(future: F) {
        spawn_on_runtime(future);
    }

    fn exec_sequential<F: Future<Output = ()> + Send + 'static>(future: F) {
        let future: SequentialFuture = Box::pin(future);
        match sequential_executor() {
            Some(sender) => {
                if let Err(future) = submit_sequential(&sender, future) {
                    tracing::error!(
                        "sequential core executor stopped; scheduling the pending effect directly"
                    );
                    spawn_on_runtime(future);
                }
            }
            None => {
                tracing::error!(
                    "cannot schedule sequential core future because no Tokio runtime is registered"
                );
            }
        }
    }

    fn now() -> DateTime<Utc> {
        Utc::now()
    }

    fn flush_analytics() -> EnvFuture<'static, ()> {
        future::ready(()).boxed()
    }

    fn client_info() -> ClientInfo {
        ClientInfo {
            platform: "desktop".to_owned(),
            os: Some(std::env::consts::OS.to_owned()),
            ..ClientInfo::default()
        }
    }

    fn analytics_context(
        _ctx: &Ctx,
        _streaming_server: &StreamingServer,
        _path: &str,
    ) -> serde_json::Value {
        serde_json::Value::Null
    }

    #[cfg(debug_assertions)]
    fn log(message: String) {
        tracing::info!("{}", message);
    }
}

#[cfg(test)]
mod tests {
    use super::{SequentialFuture, run_sequential, sanitized_url_for_log, submit_sequential};
    use std::{
        sync::{Arc, Mutex, mpsc},
        time::Duration,
    };

    static DATABASE_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[tokio::test]
    async fn sequential_executor_awaits_each_effect_in_submission_order() {
        let (sender, receiver) = mpsc::sync_channel::<SequentialFuture>(2);
        let order = Arc::new(Mutex::new(Vec::new()));
        let handle = tokio::runtime::Handle::current();
        let worker = std::thread::spawn(move || run_sequential(&handle, &receiver));

        let first_order = Arc::clone(&order);
        assert!(
            sender
                .send(Box::pin(async move {
                    tokio::task::yield_now().await;
                    first_order.lock().unwrap().push(1);
                }))
                .is_ok()
        );
        let second_order = Arc::clone(&order);
        assert!(
            sender
                .send(Box::pin(async move {
                    second_order.lock().unwrap().push(2);
                }))
                .is_ok()
        );
        drop(sender);

        worker.join().unwrap();
        assert_eq!(*order.lock().unwrap(), vec![1, 2]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn bounded_executor_blocks_the_third_producer_without_dropping_work() {
        let (sender, receiver) = mpsc::sync_channel::<SequentialFuture>(1);
        let handle = tokio::runtime::Handle::current();
        let worker = std::thread::spawn(move || run_sequential(&handle, &receiver));
        let (started_sender, started_receiver) = mpsc::sync_channel(0);
        let (release_sender, release_receiver) = tokio::sync::oneshot::channel();
        assert!(
            sender
                .send(Box::pin(async move {
                    started_sender.send(()).expect("started receiver");
                    release_receiver.await.expect("release");
                }))
                .is_ok()
        );
        started_receiver
            .recv_timeout(Duration::from_secs(1))
            .expect("first effect started");
        assert!(sender.send(Box::pin(async {})).is_ok());

        let third_sender = sender.clone();
        let (submitted_sender, submitted_receiver) = mpsc::sync_channel(0);
        let producer = std::thread::spawn(move || {
            assert!(submit_sequential(&third_sender, Box::pin(async {})).is_ok());
            submitted_sender.send(()).expect("submission receiver");
        });

        assert!(
            submitted_receiver
                .recv_timeout(Duration::from_millis(50))
                .is_err()
        );
        release_sender.send(()).expect("release worker");
        submitted_receiver
            .recv_timeout(Duration::from_secs(1))
            .expect("producer unblocked");
        producer.join().expect("producer");
        drop(sender);
        worker.join().expect("worker");
    }

    #[tokio::test]
    async fn stopped_worker_returns_the_effect_for_direct_runtime_fallback() {
        let (sender, receiver) = mpsc::sync_channel::<SequentialFuture>(1);
        drop(receiver);
        let ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ran_in_future = Arc::clone(&ran);
        let future = submit_sequential(
            &sender,
            Box::pin(async move {
                ran_in_future.store(true, std::sync::atomic::Ordering::SeqCst);
            }),
        )
        .expect_err("disconnected worker");

        future.await;
        assert!(ran.load(std::sync::atomic::Ordering::SeqCst));
    }

    static TEST_RUNTIME_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn clear_runtime_handle_cancels_in_flight_and_queued_effects_and_joins_worker() {
        let _guard = TEST_RUNTIME_LOCK.lock().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");

        super::install_runtime_handle(runtime.handle().clone());
        let sender = super::sequential_executor().expect("installed sequential executor");

        let (started_tx, started_rx) = mpsc::sync_channel(0);
        let queued_ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let queued_ran_flag = Arc::clone(&queued_ran);

        assert!(
            submit_sequential(
                &sender,
                Box::pin(async move {
                    let _ = started_tx.send(());
                    std::future::pending::<()>().await;
                }),
            )
            .is_ok(),
            "in-flight effect submitted"
        );

        started_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("in-flight effect started");

        assert!(
            submit_sequential(
                &sender,
                Box::pin(async move {
                    queued_ran_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                }),
            )
            .is_ok(),
            "queued effect submitted"
        );

        super::clear_runtime_handle();

        assert!(
            !queued_ran.load(std::sync::atomic::Ordering::SeqCst),
            "queued effect from cleared session must not run"
        );
        assert!(
            submit_sequential(&sender, Box::pin(async {})).is_err(),
            "old sender must be disconnected after clear_runtime_handle"
        );
    }

    #[test]
    fn flush_sequential_executor_runs_after_queued_effects() {
        let _guard = TEST_RUNTIME_LOCK.lock().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");

        super::install_runtime_handle(runtime.handle().clone());
        let sender = super::sequential_executor().expect("installed sequential executor");

        let effect_ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let effect_flag = Arc::clone(&effect_ran);
        assert!(
            submit_sequential(
                &sender,
                Box::pin(async move {
                    effect_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                }),
            )
            .is_ok(),
            "effect submitted"
        );

        runtime.block_on(super::flush_sequential_executor());

        assert!(
            effect_ran.load(std::sync::atomic::Ordering::SeqCst),
            "queued effect must have run before the flush barrier completed"
        );
        super::clear_runtime_handle();
    }

    #[test]
    fn install_runtime_handle_stops_previous_worker_before_starting_next() {
        let _guard = TEST_RUNTIME_LOCK.lock().unwrap();
        let first_runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("first runtime");
        let second_runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("second runtime");

        super::install_runtime_handle(first_runtime.handle().clone());
        let first_sender = super::sequential_executor().expect("first sequential executor");

        let (started_tx, started_rx) = mpsc::sync_channel(0);
        let stale_ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stale_ran_flag = Arc::clone(&stale_ran);

        assert!(
            submit_sequential(
                &first_sender,
                Box::pin(async move {
                    let _ = started_tx.send(());
                    std::future::pending::<()>().await;
                }),
            )
            .is_ok(),
            "first session in-flight effect"
        );
        started_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("first session effect started");
        assert!(
            submit_sequential(
                &first_sender,
                Box::pin(async move {
                    stale_ran_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                }),
            )
            .is_ok(),
            "first session queued effect"
        );

        super::install_runtime_handle(second_runtime.handle().clone());

        assert!(
            !stale_ran.load(std::sync::atomic::Ordering::SeqCst),
            "stale effect from replaced session must not run"
        );
        assert!(
            submit_sequential(&first_sender, Box::pin(async {})).is_err(),
            "replaced session sender must be disconnected"
        );

        let second_sender = super::sequential_executor().expect("second sequential executor");
        let (done_tx, done_rx) = mpsc::sync_channel(0);
        assert!(
            submit_sequential(
                &second_sender,
                Box::pin(async move {
                    let _ = done_tx.send(());
                }),
            )
            .is_ok(),
            "second session effect submitted"
        );
        done_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("second session effect completed");

        super::clear_runtime_handle();
    }

    #[test]
    fn logged_urls_hide_credentials_paths_and_queries() {
        let logged = sanitized_url_for_log(
            "https://user:secret@example.com/addon/token/manifest.json?auth=private",
        );

        assert_eq!(logged, "https://example.com/<redacted>");
        assert!(!logged.contains("secret") && !logged.contains("private"));
    }

    #[test]
    fn invalid_logged_urls_do_not_echo_input() {
        assert_eq!(
            sanitized_url_for_log("definitely not a URL"),
            "<invalid-url>"
        );
    }

    struct BlockingCredentialStore {
        inner: credential_store::MemoryCredentialStore,
        entered: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
    }

    impl credential_store::CredentialStore for BlockingCredentialStore {
        fn put<'life0, 'life1, 'async_trait>(
            &'life0 self,
            reference: &'life1 credential_store::CredentialRef,
            kind: credential_store::SecretKind,
            value: credential_store::SecretValue,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<(), credential_store::CredentialError>>
                    + Send
                    + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(self.inner.put(reference, kind, value))
        }

        fn get<'life0, 'life1, 'async_trait>(
            &'life0 self,
            reference: &'life1 credential_store::CredentialRef,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = Result<
                            credential_store::SecretValue,
                            credential_store::CredentialError,
                        >,
                    > + Send
                    + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async move {
                self.entered.notify_one();
                self.release.notified().await;
                self.inner.get(reference).await
            })
        }

        fn delete<'life0, 'life1, 'async_trait>(
            &'life0 self,
            reference: &'life1 credential_store::CredentialRef,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<(), credential_store::CredentialError>>
                    + Send
                    + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(self.inner.delete(reference))
        }
    }

    #[tokio::test]
    async fn concurrent_db_connection_guards_serialize_cleanly() {
        let _test_guard = DATABASE_TEST_LOCK.lock().await;
        let db = turso::Builder::new_local(":memory:")
            .build()
            .await
            .expect("build db");
        let _ = super::install_database(db);
        {
            let conn = super::get_db_conn().await.expect("initial db guard");
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS kv (k TEXT PRIMARY KEY, v TEXT NOT NULL);",
            )
            .await
            .expect("create table");
        }

        let mut tasks = Vec::new();
        for idx in 0..8 {
            tasks.push(tokio::spawn(async move {
                let conn = super::get_db_conn().await.expect("db guard");
                conn.execute(
                    "INSERT OR REPLACE INTO kv (k, v) VALUES (?, ?)",
                    (format!("k{idx}"), format!("v{idx}")),
                )
                .await
                .expect("concurrent write should serialize instead of failing");
            }));
        }
        for task in tasks {
            task.await.expect("task joined");
        }

        super::shutdown_database().await;
    }

    #[tokio::test]
    async fn profile_storage_does_not_change_vault_after_database_shutdown() {
        use credential_store::{CredentialError, CredentialStore, MemoryCredentialStore};

        let _test_guard = DATABASE_TEST_LOCK.lock().await;
        let store: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        super::install_credential_store(Arc::clone(&store));
        super::shutdown_database().await;

        let result = super::set_profile_storage_json(
            stremio_core::constants::PROFILE_STORAGE_KEY,
            Some(serde_json::json!({"auth": {"key": "profile-auth-secret"}})),
        )
        .await;

        assert!(
            matches!(
                result,
                Err(super::EnvError::Other(message))
                    if message.contains("application database must be installed")
            ),
            "storage writes must fail because the database is unavailable"
        );
        let reference = super::auth_vault_reference();
        assert_eq!(
            store.get(&reference).await,
            Err(CredentialError::Missing),
            "database failure must not leave a changed vault credential"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn profile_read_releases_db_guard_during_blocked_vault_read() {
        use credential_store::{CredentialStore as _, SecretKind, SecretValue};

        let _test_guard = DATABASE_TEST_LOCK.lock().await;
        let db = turso::Builder::new_local(":memory:")
            .build()
            .await
            .expect("build db");
        let _ = super::install_database(db);
        {
            let conn = super::get_db_conn().await.expect("db guard");
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS core_storage (
                     key TEXT PRIMARY KEY,
                     value TEXT NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS http_cache (
                     cache_key TEXT PRIMARY KEY,
                     resource_kind TEXT NOT NULL,
                     status INTEGER NOT NULL,
                     body BLOB NOT NULL,
                     etag TEXT,
                     last_modified TEXT,
                     stored_at INTEGER NOT NULL,
                     validated_at INTEGER NOT NULL
                 );",
            )
            .await
            .expect("create tables");
        }

        {
            let conn = super::get_db_conn().await.expect("db guard");
            conn.execute(
                "INSERT OR REPLACE INTO core_storage (key, value) VALUES (?, ?)",
                (
                    stremio_core::constants::PROFILE_STORAGE_KEY,
                    serde_json::json!({"auth": {"key": super::AUTH_VAULT_SENTINEL}}).to_string(),
                ),
            )
            .await
            .expect("insert sentinel profile");
        }

        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let store = Arc::new(BlockingCredentialStore {
            inner: credential_store::MemoryCredentialStore::default(),
            entered: Arc::clone(&entered),
            release: Arc::clone(&release),
        });
        let reference = super::auth_vault_reference();
        store
            .inner
            .put(
                &reference,
                SecretKind::StremioAuth,
                SecretValue::new(
                    serde_json::to_vec(&serde_json::json!("secret-token"))
                        .expect("serialize secret"),
                ),
            )
            .await
            .expect("seed secret");

        let read_store = Arc::clone(&store);
        let mut read_task = tokio::spawn(async move {
            super::read_profile_storage_json_with(
                stremio_core::constants::PROFILE_STORAGE_KEY,
                read_store.as_ref(),
            )
            .await
        });

        tokio::time::timeout(Duration::from_secs(1), entered.notified())
            .await
            .expect("vault read should be entered");

        // The HTTP cache path acquires the same database guard; it must not
        // wait behind the blocked credential-store read.
        let cache_entry = tokio::time::timeout(
            Duration::from_secs(1),
            super::http_cache::read_entry("missing-cache-key"),
        )
        .await
        .expect("cache read must not block behind the vault read")
        .expect("cache read succeeds");
        assert!(cache_entry.is_none());

        release.notify_one();
        let raw = tokio::time::timeout(Duration::from_secs(1), &mut read_task)
            .await
            .expect("profile read should finish after vault release")
            .expect("profile read task")
            .expect("profile read");
        let raw = raw.expect("profile value");
        assert_eq!(raw["auth"]["key"], serde_json::json!("secret-token"));

        super::shutdown_database().await;
    }

    #[tokio::test]
    async fn master_key_and_auth_key_round_trip_through_vault() {
        use credential_store::{CredentialStore as _, MemoryCredentialStore};

        let store = MemoryCredentialStore::default();
        let mut value = serde_json::json!({
            "auth": {"key": "auth-secret"},
            "masterKey": "master-secret",
            "inactiveSettings": {"u1": {"shareCode": "kept"}},
        });

        super::prepare_profile_for_storage(&store, &mut value)
            .await
            .expect("prepare profile for storage");
        assert_eq!(value["auth"]["key"], super::AUTH_VAULT_SENTINEL);
        assert_eq!(value["masterKey"], super::MASTER_KEY_VAULT_SENTINEL);
        let stored = serde_json::to_string(&value).expect("serialize redacted profile");
        assert!(
            !stored.contains("auth-secret"),
            "auth key leaked into storage"
        );
        assert!(
            !stored.contains("master-secret"),
            "master key leaked into storage"
        );
        assert!(
            store.get(&super::auth_vault_reference()).await.is_ok(),
            "auth secret should be in the vault"
        );
        assert!(
            store
                .get(&super::master_key_vault_reference())
                .await
                .is_ok(),
            "master secret should be in the vault"
        );

        super::rehydrate_profile_from_vault_with(&store, &mut value)
            .await
            .expect("rehydrate profile");
        assert_eq!(value["auth"]["key"], serde_json::json!("auth-secret"));
        assert_eq!(value["masterKey"], serde_json::json!("master-secret"));
        assert_eq!(
            value["inactiveSettings"]["u1"]["shareCode"],
            serde_json::json!("kept"),
            "inactive settings must survive the vault round trip"
        );
    }

    #[tokio::test]
    async fn staging_leaves_live_vault_entries_untouched_until_publish() {
        use credential_store::{
            CredentialStore as _, MemoryCredentialStore, SecretKind, SecretValue,
        };

        let store = MemoryCredentialStore::default();
        store
            .put(
                &super::auth_vault_reference(),
                SecretKind::StremioAuth,
                SecretValue::new(
                    serde_json::to_vec(&serde_json::json!("old-auth")).expect("serialize old auth"),
                ),
            )
            .await
            .expect("seed live auth entry");

        let mut value = serde_json::json!({
            "auth": {"key": "new-auth"},
            "masterKey": "new-master",
        });
        let staged = super::stage_profile_for_storage(&store, &mut value)
            .await
            .expect("stage replacements");
        assert_eq!(value["auth"]["key"], super::AUTH_VAULT_SENTINEL);
        assert_eq!(value["masterKey"], super::MASTER_KEY_VAULT_SENTINEL);

        let live_auth = store
            .get(&super::auth_vault_reference())
            .await
            .expect("read live auth");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(live_auth.expose())
                .expect("parse live auth"),
            serde_json::json!("old-auth"),
            "staging must not overwrite the live entry"
        );
        assert!(
            store
                .get(&credential_store::CredentialRef::stremio_auth_account_staged())
                .await
                .is_ok(),
            "the replacement is staged separately"
        );

        super::discard_staged_profile_write(&store, &staged).await;
        assert!(
            store
                .get(&credential_store::CredentialRef::stremio_auth_account_staged())
                .await
                .is_err(),
            "discarding removes the staged entry"
        );
        assert!(
            store
                .get(&credential_store::CredentialRef::stremio_master_key_staged())
                .await
                .is_err(),
            "discarding removes the staged master key"
        );

        let mut value = serde_json::json!({
            "auth": {"key": "new-auth"},
            "masterKey": "new-master",
        });
        let staged = super::stage_profile_for_storage(&store, &mut value)
            .await
            .expect("stage replacements");
        super::publish_staged_profile_write(&store, &staged)
            .await
            .expect("publish replacements");
        let live_auth = store
            .get(&super::auth_vault_reference())
            .await
            .expect("read live auth");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(live_auth.expose())
                .expect("parse live auth"),
            serde_json::json!("new-auth")
        );
        assert!(
            store
                .get(&super::master_key_vault_reference())
                .await
                .is_ok(),
            "publish promotes the staged master key"
        );
        assert!(
            store
                .get(&credential_store::CredentialRef::stremio_auth_account_staged())
                .await
                .is_err(),
            "publish clears the staging slot"
        );
    }

    #[tokio::test]
    async fn deleting_profile_secrets_clears_live_and_staged_slots() {
        use credential_store::{
            CredentialError, CredentialRef, CredentialStore as _, MemoryCredentialStore,
            SecretKind, SecretValue,
        };

        let store = MemoryCredentialStore::default();
        let references = [
            super::auth_vault_reference(),
            super::master_key_vault_reference(),
            CredentialRef::stremio_auth_account_staged(),
            CredentialRef::stremio_master_key_staged(),
        ];
        for reference in &references {
            store
                .put(
                    reference,
                    SecretKind::StremioAuth,
                    SecretValue::new(b"secret".to_vec()),
                )
                .await
                .expect("seed credential slot");
        }

        super::delete_profile_secrets(&store)
            .await
            .expect("delete profile secrets");
        for reference in &references {
            assert_eq!(
                store.get(reference).await,
                Err(CredentialError::Missing),
                "{} must be cleared on sign-out",
                reference.expose_id()
            );
        }
        super::delete_profile_secrets(&store)
            .await
            .expect("missing live and staged entries are success");
    }

    #[tokio::test]
    async fn legacy_sentinel_auth_with_plaintext_master_key_redacts_only_the_stored_copy() {
        use credential_store::{
            CredentialStore as _, MemoryCredentialStore, SecretKind, SecretValue,
        };

        let _test_guard = DATABASE_TEST_LOCK.lock().await;
        let db = turso::Builder::new_local(":memory:")
            .build()
            .await
            .expect("build db");
        let _ = super::install_database(db);
        let store = MemoryCredentialStore::default();
        store
            .put(
                &super::auth_vault_reference(),
                SecretKind::StremioAuth,
                SecretValue::new(
                    serde_json::to_vec(&serde_json::json!("auth-secret-token"))
                        .expect("serialize auth secret"),
                ),
            )
            .await
            .expect("seed auth vault entry");

        let legacy_row = serde_json::json!({
            "auth": {"key": super::AUTH_VAULT_SENTINEL},
            "masterKey": "master-plaintext",
        });
        {
            let conn = super::get_db_conn().await.expect("db guard");
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS core_storage (
                     key TEXT PRIMARY KEY,
                     value TEXT NOT NULL
                 );",
            )
            .await
            .expect("create core_storage");
            conn.execute(
                "INSERT OR REPLACE INTO core_storage (key, value) VALUES (?, ?)",
                (
                    stremio_core::constants::PROFILE_STORAGE_KEY,
                    legacy_row.to_string(),
                ),
            )
            .await
            .expect("seed legacy profile row");
        }

        let returned = super::read_profile_storage_json_with(
            stremio_core::constants::PROFILE_STORAGE_KEY,
            &store,
        )
        .await
        .expect("read legacy profile")
        .expect("profile value");
        assert_eq!(
            returned["auth"]["key"],
            serde_json::json!("auth-secret-token"),
            "the hydrated auth key must survive in the returned value"
        );
        assert_eq!(
            returned["masterKey"],
            serde_json::json!("master-plaintext"),
            "the plaintext master key must survive in the returned value"
        );

        let stored_raw = super::query_storage_value(stremio_core::constants::PROFILE_STORAGE_KEY)
            .await
            .expect("read stored row")
            .expect("stored profile row");
        let stored: serde_json::Value =
            serde_json::from_str(&stored_raw).expect("parse stored row");
        assert_eq!(stored["auth"]["key"], super::AUTH_VAULT_SENTINEL);
        assert_eq!(stored["masterKey"], super::MASTER_KEY_VAULT_SENTINEL);
        assert!(
            store
                .get(&super::master_key_vault_reference())
                .await
                .is_ok(),
            "the plaintext master key is migrated into the vault"
        );

        super::shutdown_database().await;
    }

    #[tokio::test]
    async fn two_sentinel_profile_round_trips_through_storage() {
        use credential_store::MemoryCredentialStore;

        let _test_guard = DATABASE_TEST_LOCK.lock().await;
        let db = turso::Builder::new_local(":memory:")
            .build()
            .await
            .expect("build db");
        let _ = super::install_database(db);
        {
            let conn = super::get_db_conn().await.expect("db guard");
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS core_storage (
                     key TEXT PRIMARY KEY,
                     value TEXT NOT NULL
                 );",
            )
            .await
            .expect("create core_storage");
        }

        let store = MemoryCredentialStore::default();
        let mut value = serde_json::json!({
            "auth": {"key": "round-trip-auth"},
            "masterKey": "round-trip-master",
        });
        super::prepare_profile_for_storage(&store, &mut value)
            .await
            .expect("prepare profile for storage");
        {
            let conn = super::get_db_conn().await.expect("db guard");
            conn.execute(
                "INSERT OR REPLACE INTO core_storage (key, value) VALUES (?, ?)",
                (
                    stremio_core::constants::PROFILE_STORAGE_KEY,
                    value.to_string(),
                ),
            )
            .await
            .expect("store redacted profile row");
        }

        let returned = super::read_profile_storage_json_with(
            stremio_core::constants::PROFILE_STORAGE_KEY,
            &store,
        )
        .await
        .expect("read redacted profile")
        .expect("profile value");
        assert_eq!(
            returned["auth"]["key"],
            serde_json::json!("round-trip-auth")
        );
        assert_eq!(
            returned["masterKey"],
            serde_json::json!("round-trip-master")
        );

        let stored_raw = super::query_storage_value(stremio_core::constants::PROFILE_STORAGE_KEY)
            .await
            .expect("read stored row")
            .expect("stored profile row");
        let stored: serde_json::Value =
            serde_json::from_str(&stored_raw).expect("parse stored row");
        assert_eq!(stored["auth"]["key"], super::AUTH_VAULT_SENTINEL);
        assert_eq!(stored["masterKey"], super::MASTER_KEY_VAULT_SENTINEL);

        super::shutdown_database().await;
    }

    #[tokio::test]
    async fn ensure_storage_schema_current_stamps_existing_profile_without_wiping_it() {
        let _test_guard = DATABASE_TEST_LOCK.lock().await;
        let db = turso::Builder::new_local(":memory:")
            .build()
            .await
            .expect("build db");
        let _ = super::install_database(db);
        {
            let conn = super::get_db_conn().await.expect("db guard");
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS core_storage (
                     key TEXT PRIMARY KEY,
                     value TEXT NOT NULL
                 );",
            )
            .await
            .expect("create core_storage");
            conn.execute(
                "INSERT INTO core_storage (key, value) VALUES (?, ?)",
                (
                    stremio_core::constants::PROFILE_STORAGE_KEY,
                    serde_json::json!({"auth": null}).to_string(),
                ),
            )
            .await
            .expect("seed existing profile");
        }

        super::ensure_storage_schema_current()
            .await
            .expect("schema stamp");

        let version =
            super::get_profile_storage::<u32>(stremio_core::constants::SCHEMA_VERSION_STORAGE_KEY)
                .await
                .expect("read schema version");
        assert_eq!(
            version,
            Some(stremio_core::constants::SCHEMA_VERSION),
            "existing profile data is current-format and must be stamped, not wiped"
        );
        let profile = super::get_profile_storage::<serde_json::Value>(
            stremio_core::constants::PROFILE_STORAGE_KEY,
        )
        .await
        .expect("read profile");
        assert!(profile.is_some(), "profile must survive the schema stamp");

        super::shutdown_database().await;
    }

    #[tokio::test]
    async fn ensure_storage_schema_current_runs_full_chain_on_fresh_storage() {
        let _test_guard = DATABASE_TEST_LOCK.lock().await;
        let db = turso::Builder::new_local(":memory:")
            .build()
            .await
            .expect("build db");
        let _ = super::install_database(db);
        {
            let conn = super::get_db_conn().await.expect("db guard");
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS core_storage (
                     key TEXT PRIMARY KEY,
                     value TEXT NOT NULL
                 );",
            )
            .await
            .expect("create core_storage");
        }

        super::ensure_storage_schema_current()
            .await
            .expect("fresh storage migrates to current schema");

        let version =
            super::get_profile_storage::<u32>(stremio_core::constants::SCHEMA_VERSION_STORAGE_KEY)
                .await
                .expect("read schema version");
        assert_eq!(
            version,
            Some(stremio_core::constants::SCHEMA_VERSION),
            "fresh storage must reach SCHEMA_VERSION (v31)"
        );

        super::shutdown_database().await;
    }
}
