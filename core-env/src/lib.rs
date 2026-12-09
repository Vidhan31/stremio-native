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
use std::time::{Duration, Instant};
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
static ACTIVE_PROFILE_ID: LazyLock<RwLock<String>> =
    LazyLock::new(|| RwLock::new("default".to_owned()));
const AUTH_VAULT_SENTINEL: &str = "__STREMIO_NATIVE_OS_VAULT__";

/// Installs the OS credential store implementation used for profile auth secrets.
pub fn install_credential_store(store: Arc<dyn credential_store::CredentialStore>) {
    let _ = CREDENTIAL_STORE.set(store);
}

/// Sets the active profile scope ID used to partition storage lookups.
pub fn set_active_profile_scope(profile_id: impl Into<String>) {
    *ACTIVE_PROFILE_ID
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = profile_id.into();
}

/// Loads and rehydrates a profile from scoped storage.
///
/// # Errors
///
/// Returns an error if the database query, vault rehydration, or JSON deserialization fails.
pub async fn load_profile_scope(
    profile_id: &str,
) -> Result<Option<stremio_core::types::profile::Profile>, EnvError> {
    let raw = read_profile_storage_json(profile_id, PROFILE_STORAGE_KEY).await?;
    raw.map(|value| {
        serde_json::from_value(value).map_err(|error| EnvError::Serde(error.to_string()))
    })
    .transpose()
}

async fn query_profile_storage_value(
    profile_id: &str,
    key: &str,
) -> Result<Option<String>, EnvError> {
    let conn = get_db_conn().await?;
    let mut rows = conn
        .query(
            "SELECT value FROM profile_core_storage WHERE profile_id = ? AND key = ?",
            (profile_id, key),
        )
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

async fn read_profile_storage_json(
    profile_id: &str,
    key: &str,
) -> Result<Option<serde_json::Value>, EnvError> {
    read_profile_storage_json_with(profile_id, key, credential_store().as_ref()).await
}

async fn read_profile_storage_json_with(
    profile_id: &str,
    key: &str,
    store: &dyn credential_store::CredentialStore,
) -> Result<Option<serde_json::Value>, EnvError> {
    if key != PROFILE_STORAGE_KEY {
        let Some(value) = query_profile_storage_value(profile_id, key).await? else {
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
    let _profile_guard = profile_storage_lock().lock().await;
    let Some(value) = query_profile_storage_value(profile_id, key).await? else {
        return Ok(None);
    };
    let mut raw: serde_json::Value =
        serde_json::from_str(&value).map_err(|error| EnvError::Serde(error.to_string()))?;
    rehydrate_profile_from_vault_with(store, profile_id, &mut raw).await?;
    Ok(Some(raw))
}

/// Returns the currently active profile scope ID.
pub fn active_profile_scope() -> String {
    ACTIVE_PROFILE_ID
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Reads and deserializes a key from profile-scoped storage.
///
/// # Errors
///
/// Returns an error if the database query, vault rehydration, or JSON deserialization fails.
pub async fn get_profile_storage<T: for<'de> Deserialize<'de> + Send + 'static>(
    profile_id: &str,
    key: &str,
) -> Result<Option<T>, EnvError> {
    let Some(json) = read_profile_storage_json(profile_id, key).await? else {
        return Ok(None);
    };
    serde_json::from_value(json)
        .map(Some)
        .map_err(|error| EnvError::Serde(error.to_string()))
}

/// Serializes and writes (or deletes when `value` is `None`) a key in profile-scoped storage.
///
/// # Errors
///
/// Returns an error if JSON serialization, vault storage, or database persistence fails.
pub async fn set_profile_storage<T: Serialize>(
    profile_id: &str,
    key: &str,
    value: Option<&T>,
) -> Result<(), EnvError> {
    let value_json = match value {
        Some(v) => Some(serde_json::to_value(v).map_err(|e| EnvError::Serde(e.to_string()))?),
        None => None,
    };
    set_profile_storage_json(profile_id, key, value_json).await
}

async fn set_profile_storage_json(
    profile_id: &str,
    key: &str,
    mut value_json: Option<serde_json::Value>,
) -> Result<(), EnvError> {
    if key == PROFILE_STORAGE_KEY {
        // Serialize vault and database work for the profile credential without holding the
        // database operation lock while the credential store is awaited.
        let _profile_guard = profile_storage_lock().lock().await;
        drop(get_db_conn().await?);
        if let Some(value) = value_json.as_mut() {
            prepare_profile_for_storage(profile_id, value).await?;
        } else {
            let reference = vault_reference(profile_id)?;
            credential_store()
                .delete(&reference)
                .await
                .map_err(|error| credential_error("delete profile credential", &error))?;
        }
        let conn = get_db_conn().await?;
        return write_profile_storage_row(&conn, profile_id, key, value_json).await;
    }

    let conn = get_db_conn().await?;
    write_profile_storage_row(&conn, profile_id, key, value_json).await
}

async fn write_profile_storage_row(
    conn: &turso::Connection,
    profile_id: &str,
    key: &str,
    value_json: Option<serde_json::Value>,
) -> Result<(), EnvError> {
    if let Some(value) = value_json {
        let val =
            serde_json::to_string(&value).map_err(|error| EnvError::Serde(error.to_string()))?;
        conn.execute(
            "INSERT INTO profile_core_storage (profile_id, key, value) VALUES (?, ?, ?)
             ON CONFLICT(profile_id, key) DO UPDATE SET value = excluded.value",
            (profile_id, key, val),
        )
        .await
        .map_err(|e| EnvError::StorageWriteError(e.to_string()))?;
    } else {
        conn.execute(
            "DELETE FROM profile_core_storage WHERE profile_id = ? AND key = ?",
            (profile_id, key),
        )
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

fn vault_reference(profile_id: &str) -> Result<credential_store::CredentialRef, EnvError> {
    credential_store::CredentialRef::stremio_auth(profile_id)
        .map_err(|error| credential_error("credential reference", &error))
}

/// Storage key for queued profile credential deletions awaiting OS vault availability.
pub const PENDING_CREDENTIAL_DELETES_KEY: &str = "pending_credential_deletes";
static PENDING_CREDENTIAL_DELETE_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
static PROFILE_DELETE_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
static PROFILE_STORAGE_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

fn pending_credential_delete_lock() -> &'static tokio::sync::Mutex<()> {
    PENDING_CREDENTIAL_DELETE_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn profile_storage_lock() -> &'static tokio::sync::Mutex<()> {
    PROFILE_STORAGE_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// Shared lock synchronizing profile deletion with deferred credential cleanup recovery.
pub fn profile_delete_lock() -> &'static tokio::sync::Mutex<()> {
    PROFILE_DELETE_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

async fn profile_exists_in_db(
    conn: &turso::Connection,
    profile_id: &str,
) -> Result<bool, EnvError> {
    let mut rows = conn
        .query(
            "SELECT 1 FROM local_profiles WHERE id = ? LIMIT 1",
            [profile_id],
        )
        .await
        .map_err(|error| EnvError::StorageReadError(error.to_string()))?;
    let exists = rows
        .next()
        .await
        .map_err(|error| EnvError::StorageReadError(error.to_string()))?
        .is_some();
    Ok(exists)
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct PendingCredentialDelete {
    profile_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    references: Vec<credential_store::CredentialRef>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredPendingCredentialDelete {
    Legacy(String),
    Entry(PendingCredentialDelete),
}

fn push_unique_ref(
    references: &mut Vec<credential_store::CredentialRef>,
    reference: credential_store::CredentialRef,
) {
    if !references.iter().any(|existing| existing == &reference) {
        references.push(reference);
    }
}

async fn read_pending_credential_deletes(
    conn: &turso::Connection,
) -> Result<Vec<PendingCredentialDelete>, EnvError> {
    let mut rows = conn
        .query(
            "SELECT value FROM app_state WHERE key = ?",
            [PENDING_CREDENTIAL_DELETES_KEY],
        )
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
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let entries: Vec<StoredPendingCredentialDelete> =
        serde_json::from_str(&value).map_err(|error| EnvError::Serde(error.to_string()))?;
    Ok(entries
        .into_iter()
        .map(|entry| match entry {
            StoredPendingCredentialDelete::Legacy(profile_id) => PendingCredentialDelete {
                references: vault_reference(&profile_id).into_iter().collect(),
                profile_id,
            },
            StoredPendingCredentialDelete::Entry(mut entry) => {
                if let Ok(account_ref) = vault_reference(&entry.profile_id)
                    && entry.references.is_empty()
                {
                    entry.references.push(account_ref);
                }
                entry
            }
        })
        .collect())
}

async fn write_pending_credential_deletes(
    conn: &turso::Connection,
    pending: &[PendingCredentialDelete],
) -> Result<(), EnvError> {
    if pending.is_empty() {
        conn.execute(
            "DELETE FROM app_state WHERE key = ?",
            [PENDING_CREDENTIAL_DELETES_KEY],
        )
        .await
        .map_err(|error| EnvError::StorageWriteError(error.to_string()))?;
    } else {
        let serialized =
            serde_json::to_string(pending).map_err(|error| EnvError::Serde(error.to_string()))?;
        conn.execute(
            "INSERT OR REPLACE INTO app_state (key, value) VALUES (?, ?)",
            (PENDING_CREDENTIAL_DELETES_KEY, serialized.as_str()),
        )
        .await
        .map_err(|error| EnvError::StorageWriteError(error.to_string()))?;
    }
    Ok(())
}

async fn queue_profile_credential_delete_locked(
    conn: &turso::Connection,
    profile_id: &str,
    extra_refs: &[credential_store::CredentialRef],
) -> Result<bool, EnvError> {
    let mut pending = read_pending_credential_deletes(conn).await?;
    let account_ref = vault_reference(profile_id)?;
    if let Some(entry) = pending
        .iter_mut()
        .find(|entry| entry.profile_id == profile_id)
    {
        let before = entry.references.len();
        push_unique_ref(&mut entry.references, account_ref);
        for reference in extra_refs {
            push_unique_ref(&mut entry.references, reference.clone());
        }
        if entry.references.len() != before {
            write_pending_credential_deletes(conn, &pending).await?;
        }
        Ok(false)
    } else {
        let mut references = Vec::with_capacity(1 + extra_refs.len());
        references.push(account_ref);
        for reference in extra_refs {
            push_unique_ref(&mut references, reference.clone());
        }
        pending.push(PendingCredentialDelete {
            profile_id: profile_id.to_owned(),
            references,
        });
        write_pending_credential_deletes(conn, &pending).await?;
        Ok(true)
    }
}

#[cfg(test)]
async fn queue_profile_credential_delete_with(
    conn: &turso::Connection,
    profile_id: &str,
    extra_refs: &[credential_store::CredentialRef],
) -> Result<bool, EnvError> {
    let _guard = pending_credential_delete_lock().lock().await;
    queue_profile_credential_delete_locked(conn, profile_id, extra_refs).await
}

/// Queues a profile's OS vault credential references for deferred deletion.
///
/// # Errors
///
/// Returns an error if the database connection or queue update fails.
pub async fn queue_profile_credential_delete(
    profile_id: &str,
    extra_refs: &[credential_store::CredentialRef],
) -> Result<bool, EnvError> {
    let _guard = pending_credential_delete_lock().lock().await;
    let conn = get_db_conn().await?;
    queue_profile_credential_delete_locked(&conn, profile_id, extra_refs).await
}

async fn resolve_pending_credential_refs_locked(
    conn: &turso::Connection,
    profile_id: &str,
    resolved: &[credential_store::CredentialRef],
) -> Result<(), EnvError> {
    if resolved.is_empty() {
        return Ok(());
    }
    let mut pending = read_pending_credential_deletes(conn).await?;
    let mut changed = false;
    pending.retain_mut(|entry| {
        if entry.profile_id != profile_id {
            return true;
        }
        let before = entry.references.len();
        entry
            .references
            .retain(|reference| !resolved.iter().any(|done| done == reference));
        if entry.references.len() != before {
            changed = true;
        }
        !entry.references.is_empty()
    });
    if changed {
        write_pending_credential_deletes(conn, &pending).await?;
    }
    Ok(())
}

#[cfg(test)]
async fn resolve_pending_credential_refs_with(
    conn: &turso::Connection,
    profile_id: &str,
    resolved: &[credential_store::CredentialRef],
) -> Result<(), EnvError> {
    let _guard = pending_credential_delete_lock().lock().await;
    resolve_pending_credential_refs_locked(conn, profile_id, resolved).await
}

/// Marks specific credential references as deleted in the pending-delete queue.
///
/// # Errors
///
/// Returns an error if the database connection or queue update fails.
pub async fn resolve_pending_credential_refs(
    profile_id: &str,
    resolved: &[credential_store::CredentialRef],
) -> Result<(), EnvError> {
    let _guard = pending_credential_delete_lock().lock().await;
    let conn = get_db_conn().await?;
    resolve_pending_credential_refs_locked(&conn, profile_id, resolved).await
}

/// Removes a profile from the pending credential-delete queue.
///
/// # Errors
///
/// Returns an error if the database connection or queue update fails.
pub async fn dequeue_profile_credential_delete(profile_id: &str) -> Result<(), EnvError> {
    let _guard = pending_credential_delete_lock().lock().await;
    let conn = get_db_conn().await?;
    let mut pending = read_pending_credential_deletes(&conn).await?;
    let before = pending.len();
    pending.retain(|entry| entry.profile_id != profile_id);
    if pending.len() != before {
        write_pending_credential_deletes(&conn, &pending).await?;
    }
    Ok(())
}

async fn filter_orphaned_pending_entries(
    conn: &turso::Connection,
    pending: Vec<PendingCredentialDelete>,
) -> Vec<PendingCredentialDelete> {
    let mut orphaned = Vec::new();
    for entry in pending {
        match profile_exists_in_db(conn, &entry.profile_id).await {
            Ok(true) => {
                // Keep the pending entry when the profile exists (e.g. after a restore)
                // so a later restore that omits the profile still cleans up the vault.
            }
            Ok(false) => orphaned.push(entry),
            Err(error) => {
                tracing::warn!(
                    %error,
                    profile_id = entry.profile_id.as_str(),
                    "skipping pending credential cleanup because profile existence could not be verified"
                );
            }
        }
    }
    orphaned
}

async fn delete_orphaned_credentials(
    orphaned: Vec<PendingCredentialDelete>,
    store: &dyn credential_store::CredentialStore,
) -> Vec<(String, Vec<credential_store::CredentialRef>)> {
    let mut resolved_by_profile = Vec::new();
    for entry in orphaned {
        let mut resolved_refs = Vec::new();
        for reference in entry.references {
            match store.delete(&reference).await {
                Ok(()) | Err(credential_store::CredentialError::Missing) => {
                    resolved_refs.push(reference);
                }
                Err(_) => {}
            }
        }
        if !resolved_refs.is_empty() {
            resolved_by_profile.push((entry.profile_id, resolved_refs));
        }
    }
    resolved_by_profile
}

async fn commit_resolved_pending_deletes(
    conn: &turso::Connection,
    resolved_by_profile: &[(String, Vec<credential_store::CredentialRef>)],
) -> bool {
    if let Ok(mut current) = read_pending_credential_deletes(conn).await {
        let mut changed = false;
        current.retain_mut(|entry| {
            if let Some((_, resolved_refs)) = resolved_by_profile
                .iter()
                .find(|(id, _)| id == &entry.profile_id)
            {
                let before = entry.references.len();
                entry
                    .references
                    .retain(|reference| !resolved_refs.iter().any(|done| done == reference));
                if entry.references.len() != before {
                    changed = true;
                }
            }
            if entry.references.is_empty() {
                changed = true;
                false
            } else {
                true
            }
        });
        if changed && let Err(error) = write_pending_credential_deletes(conn, &current).await {
            tracing::warn!(
                %error,
                "failed to persist updated pending credential delete queue"
            );
            return true;
        }
        !current.is_empty()
    } else {
        true
    }
}

#[cfg(test)]
async fn flush_pending_credential_deletes_with(
    conn: &turso::Connection,
    store: &dyn credential_store::CredentialStore,
) -> bool {
    let _delete_guard = profile_delete_lock().lock().await;
    let pending = {
        let _guard = pending_credential_delete_lock().lock().await;
        let Ok(pending) = read_pending_credential_deletes(conn).await else {
            return true;
        };
        pending
    };
    if pending.is_empty() {
        return false;
    }
    let orphaned = filter_orphaned_pending_entries(conn, pending).await;
    let resolved_by_profile = delete_orphaned_credentials(orphaned, store).await;
    if resolved_by_profile.is_empty() {
        return true;
    }
    let _guard = pending_credential_delete_lock().lock().await;
    commit_resolved_pending_deletes(conn, &resolved_by_profile).await
}

/// Returns whether any pending profile credential deletions remain in storage.
pub async fn has_pending_credential_deletes() -> bool {
    let _guard = pending_credential_delete_lock().lock().await;
    let Ok(conn) = get_db_conn().await else {
        return true;
    };
    match read_pending_credential_deletes(&conn).await {
        Ok(pending) => !pending.is_empty(),
        Err(_) => true,
    }
}

/// Attempts to delete any queued profile credentials and returns whether pending entries remain.
pub async fn flush_pending_credential_deletes() -> bool {
    let _delete_guard = profile_delete_lock().lock().await;
    let orphaned = {
        let _guard = pending_credential_delete_lock().lock().await;
        let Ok(conn) = get_db_conn().await else {
            return true;
        };
        let Ok(pending) = read_pending_credential_deletes(&conn).await else {
            return true;
        };
        if pending.is_empty() {
            return false;
        }
        filter_orphaned_pending_entries(&conn, pending).await
    };
    let resolved_by_profile =
        delete_orphaned_credentials(orphaned, credential_store().as_ref()).await;
    if resolved_by_profile.is_empty() {
        return true;
    }
    let _guard = pending_credential_delete_lock().lock().await;
    let Ok(conn) = get_db_conn().await else {
        return true;
    };
    commit_resolved_pending_deletes(&conn, &resolved_by_profile).await
}

/// Deletes a profile's auth credential from the OS vault and resolves its pending queue entry.
///
/// # Errors
///
/// Returns an error if the OS credential store deletion or pending-queue update fails.
pub async fn delete_profile_credential(profile_id: &str) -> Result<(), EnvError> {
    let reference = vault_reference(profile_id)?;
    match credential_store().delete(&reference).await {
        Ok(()) | Err(credential_store::CredentialError::Missing) => {
            resolve_pending_credential_refs(profile_id, std::slice::from_ref(&reference)).await
        }
        Err(error) => Err(credential_error("delete profile credential", &error)),
    }
}

async fn prepare_profile_for_storage(
    profile_id: &str,
    value: &mut serde_json::Value,
) -> Result<(), EnvError> {
    let reference = vault_reference(profile_id)?;
    match profile_auth_key(value) {
        Some(key) if key.as_str() == Some(AUTH_VAULT_SENTINEL) => Ok(()),
        Some(key) => {
            let secret =
                serde_json::to_vec(key).map_err(|error| EnvError::Serde(error.to_string()))?;
            credential_store()
                .put(
                    &reference,
                    credential_store::SecretKind::StremioAuth,
                    credential_store::SecretValue::new(secret),
                )
                .await
                .map_err(|error| credential_error("store profile credential", &error))?;
            *key = serde_json::Value::String(AUTH_VAULT_SENTINEL.to_owned());
            Ok(())
        }
        None => credential_store()
            .delete(&reference)
            .await
            .map_err(|error| credential_error("delete profile credential", &error)),
    }
}

/// Rehydrates a profile value from `store`. Callers must hold
/// `profile_storage_lock()` so the vault wait and any migration write stay
/// ordered against profile writes; no database guard is held across the wait.
async fn rehydrate_profile_from_vault_with(
    store: &dyn credential_store::CredentialStore,
    profile_id: &str,
    raw: &mut serde_json::Value,
) -> Result<(), EnvError> {
    let Some(key) = profile_auth_key(raw) else {
        return Ok(());
    };
    let reference = vault_reference(profile_id)?;
    if key.as_str() == Some(AUTH_VAULT_SENTINEL) {
        let secret = store
            .get(&reference)
            .await
            .map_err(|error| credential_error("read profile credential", &error))?;
        *key = serde_json::from_slice(secret.expose())
            .map_err(|error| EnvError::Serde(error.to_string()))?;
        return Ok(());
    }

    // One-time plaintext migration: write the native vault first, then replace
    // the SQLite value within a transaction before returning hydrated data.
    // The database guard is only taken for the transaction below, never held
    // across the vault write.
    let plaintext = key.clone();
    let secret =
        serde_json::to_vec(&plaintext).map_err(|error| EnvError::Serde(error.to_string()))?;
    store
        .put(
            &reference,
            credential_store::SecretKind::StremioAuth,
            credential_store::SecretValue::new(secret),
        )
        .await
        .map_err(|error| credential_error("migrate profile credential", &error))?;
    *key = serde_json::Value::String(AUTH_VAULT_SENTINEL.to_owned());
    let redacted =
        serde_json::to_string(raw).map_err(|error| EnvError::Serde(error.to_string()))?;
    let mut conn = get_db_conn().await?;
    let transaction = conn
        .transaction()
        .await
        .map_err(|error| EnvError::StorageWriteError(error.to_string()))?;
    transaction
        .execute(
            "UPDATE profile_core_storage SET value = ? WHERE profile_id = ? AND key = ?",
            (redacted.clone(), profile_id, PROFILE_STORAGE_KEY),
        )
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
    if let Some(key) = profile_auth_key(raw) {
        *key = plaintext;
    }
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
    let _profile_guard = profile_storage_lock().lock().await;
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

/// One-shot suppressions of core's remote session deletion, keyed by
/// auth key: a local profile switch to a guest profile resets core's
/// in-memory profile through its Logout action, but must not delete
/// the previously selected profile's server session (that account
/// stays saved locally and may be switched back to). Entries expire
/// quickly so a suppression whose logout request never ran cannot
/// swallow a later explicit sign-out for the same account.
static SUPPRESSED_SESSION_DELETIONS: LazyLock<std::sync::Mutex<Vec<(String, Instant)>>> =
    LazyLock::new(|| std::sync::Mutex::new(Vec::new()));
const SUPPRESSED_SESSION_DELETION_TTL: Duration = Duration::from_secs(30);

/// Registers a one-shot suppression of the remote session deletion
/// for `auth_key`'s next core Logout request.
pub fn suppress_session_deletion_for_guest_logout(auth_key: &str) {
    let mut entries = SUPPRESSED_SESSION_DELETIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = Instant::now();
    entries.retain(|(_, registered_at)| {
        now.duration_since(*registered_at) < SUPPRESSED_SESSION_DELETION_TTL
    });
    if !entries.iter().any(|(key, _)| key == auth_key) {
        entries.push((auth_key.to_owned(), now));
    }
}

fn take_suppressed_session_deletion(auth_key: &str) -> bool {
    let mut entries = SUPPRESSED_SESSION_DELETIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = Instant::now();
    entries.retain(|(_, registered_at)| {
        now.duration_since(*registered_at) < SUPPRESSED_SESSION_DELETION_TTL
    });
    if let Some(position) = entries.iter().position(|(key, _)| key == auth_key) {
        entries.remove(position);
        true
    } else {
        false
    }
}

/// Extracts the auth key from a core `Logout` API request (path
/// ending in `/logout` with a `{"type":"Logout","authKey":…}` body),
/// or `None` for any other request.
fn suppressed_logout_auth_key(path: &str, body: &serde_json::Value) -> Option<String> {
    if !path.ends_with("/logout")
        || body.get("type").and_then(|value| value.as_str()) != Some("Logout")
    {
        return None;
    }
    body.get("authKey")
        .and_then(|value| value.as_str())
        .map(ToOwned::to_owned)
}

impl Env for DesktopEnv {
    fn fetch<IN, OUT>(request: Request<IN>) -> TryEnvFuture<OUT>
    where
        IN: Serialize + Send + 'static,
        for<'de> OUT: Deserialize<'de> + Send + 'static,
    {
        // A guest profile switch resets core locally through its
        // Logout action; honor a registered one-shot suppression by
        // answering the session-deletion request locally instead of
        // deleting the previously selected profile's server session.
        // Explicit sign-out never registers a suppression, so its
        // remote deletion is preserved.
        let logout_auth_key = request
            .uri()
            .path()
            .ends_with("/logout")
            .then(|| {
                suppressed_logout_auth_key(
                    request.uri().path(),
                    &serde_json::to_value(request.body()).unwrap_or_default(),
                )
            })
            .flatten();
        if let Some(auth_key) = logout_auth_key
            && take_suppressed_session_deletion(&auth_key)
        {
            return async {
                serde_json::from_slice::<OUT>(br#"{"success":true}"#)
                    .map_err(|error| EnvError::Serde(error.to_string()))
            }
            .boxed();
        }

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
        async move {
            let profile_id = active_profile_scope();
            get_profile_storage(&profile_id, &key).await
        }
        .boxed()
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
        async move {
            let profile_id = active_profile_scope();
            set_profile_storage_json(&profile_id, &key, value_json).await
        }
        .boxed()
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
    fn suppressed_logout_matches_only_logout_requests_and_is_one_shot() {
        use super::{
            suppress_session_deletion_for_guest_logout, suppressed_logout_auth_key,
            take_suppressed_session_deletion,
        };

        let logout_body = serde_json::json!({"type": "Logout", "authKey": "guest-switch-key"});
        assert_eq!(
            suppressed_logout_auth_key("/api/logout", &logout_body).as_deref(),
            Some("guest-switch-key")
        );
        assert_eq!(
            suppressed_logout_auth_key("/api/logout", &serde_json::json!({"type": "Auth"})),
            None
        );
        assert_eq!(
            suppressed_logout_auth_key("/api/loginWithToken", &logout_body),
            None
        );

        suppress_session_deletion_for_guest_logout("guest-switch-key");
        assert!(take_suppressed_session_deletion("guest-switch-key"));
        assert!(!take_suppressed_session_deletion("guest-switch-key"));
        assert!(!take_suppressed_session_deletion("other-key"));
    }

    #[test]
    fn invalid_logged_urls_do_not_echo_input() {
        assert_eq!(
            sanitized_url_for_log("definitely not a URL"),
            "<invalid-url>"
        );
    }

    struct FlakyCredentialStore {
        inner: credential_store::MemoryCredentialStore,
        fail_delete: Mutex<std::collections::HashSet<credential_store::CredentialRef>>,
    }

    impl FlakyCredentialStore {
        fn new() -> Self {
            Self {
                inner: credential_store::MemoryCredentialStore::default(),
                fail_delete: Mutex::new(std::collections::HashSet::new()),
            }
        }
    }

    impl credential_store::CredentialStore for FlakyCredentialStore {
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
            Box::pin(self.inner.get(reference))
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
            let should_fail = self
                .fail_delete
                .lock()
                .expect("fail_delete lock")
                .contains(reference);
            Box::pin(async move {
                if should_fail {
                    return Err(credential_store::CredentialError::Unavailable);
                }
                self.inner.delete(reference).await
            })
        }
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

    async fn setup_pending_cleanup_db() -> turso::Connection {
        let db = turso::Builder::new_local(":memory:")
            .build()
            .await
            .expect("build in-memory db");
        let conn = db.connect().expect("connect in-memory db");
        conn.execute_batch(
            "CREATE TABLE app_state (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE local_profiles (id TEXT PRIMARY KEY);",
        )
        .await
        .expect("create tables");
        conn
    }

    #[tokio::test]
    async fn pending_cleanup_retains_failed_integration_refs_until_flushed() {
        use credential_store::{
            CredentialError, CredentialRef, CredentialStore, SecretKind, SecretValue,
        };

        let conn = setup_pending_cleanup_db().await;
        let store = FlakyCredentialStore::new();
        let profile_id = "profile-1";
        let account_ref = super::vault_reference(profile_id).expect("account ref");
        let debrid_ref = CredentialRef::new("debrid/profile-1/realdebrid").expect("debrid ref");
        let tidb_ref = CredentialRef::new("provider/profile-1/theintrodb").expect("tidb ref");
        let download_ref = CredentialRef::new("download/profile-1/job-1").expect("download ref");

        for (reference, kind) in [
            (&account_ref, SecretKind::StremioAuth),
            (&debrid_ref, SecretKind::DebridCredential),
            (&tidb_ref, SecretKind::ProviderApiKey),
            (&download_ref, SecretKind::DownloadSource),
        ] {
            store
                .put(reference, kind, SecretValue::new(b"secret".to_vec()))
                .await
                .expect("seed secret");
        }

        let newly_queued = super::queue_profile_credential_delete_with(
            &conn,
            profile_id,
            &[debrid_ref.clone(), tidb_ref.clone(), download_ref.clone()],
        )
        .await
        .expect("queue delete");
        assert!(newly_queued);

        // Resolving only the account ref leaves the integration, TheIntroDB, and download refs.
        super::resolve_pending_credential_refs_with(
            &conn,
            profile_id,
            std::slice::from_ref(&account_ref),
        )
        .await
        .expect("resolve account ref");
        let pending = super::read_pending_credential_deletes(&conn)
            .await
            .expect("read pending");
        assert_eq!(pending.len(), 1);
        assert_eq!(
            pending[0].references,
            vec![debrid_ref.clone(), tidb_ref.clone(), download_ref.clone()]
        );

        // Fail deletion for debrid_ref while tidb_ref and download_ref succeed.
        store
            .fail_delete
            .lock()
            .expect("fail_delete lock")
            .insert(debrid_ref.clone());
        super::flush_pending_credential_deletes_with(&conn, &store).await;

        assert_eq!(
            store.get(&tidb_ref).await,
            Err(CredentialError::Missing),
            "tidb ref should be deleted"
        );
        assert_eq!(
            store.get(&download_ref).await,
            Err(CredentialError::Missing),
            "download ref should be deleted"
        );
        assert!(
            store.get(&debrid_ref).await.is_ok(),
            "failed debrid ref should still exist in vault"
        );
        let pending = super::read_pending_credential_deletes(&conn)
            .await
            .expect("read pending after partial flush");
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].references, vec![debrid_ref.clone()]);

        // Once the vault recovers, the next flush deletes debrid_ref and clears the queue.
        store
            .fail_delete
            .lock()
            .expect("fail_delete lock")
            .remove(&debrid_ref);
        super::flush_pending_credential_deletes_with(&conn, &store).await;

        assert_eq!(store.get(&debrid_ref).await, Err(CredentialError::Missing));
        let pending = super::read_pending_credential_deletes(&conn)
            .await
            .expect("read pending after full flush");
        assert_eq!(pending, Vec::new());
    }

    #[tokio::test]
    async fn legacy_pending_cleanup_entries_flush_account_credential() {
        use credential_store::{CredentialError, CredentialStore, SecretKind, SecretValue};

        let conn = setup_pending_cleanup_db().await;
        let store = FlakyCredentialStore::new();
        let profile_id = "legacy-profile";
        let account_ref = super::vault_reference(profile_id).expect("account ref");
        store
            .put(
                &account_ref,
                SecretKind::StremioAuth,
                SecretValue::new(b"secret".to_vec()),
            )
            .await
            .expect("seed legacy secret");

        conn.execute(
            "INSERT INTO app_state (key, value) VALUES (?, ?)",
            (
                super::PENDING_CREDENTIAL_DELETES_KEY,
                r#"["legacy-profile"]"#,
            ),
        )
        .await
        .expect("insert legacy entry");

        super::flush_pending_credential_deletes_with(&conn, &store).await;

        assert_eq!(store.get(&account_ref).await, Err(CredentialError::Missing));
        assert_eq!(
            super::read_pending_credential_deletes(&conn)
                .await
                .expect("read pending"),
            Vec::new()
        );
    }

    #[tokio::test]
    async fn pending_cleanup_waits_for_profile_delete_lock() {
        use credential_store::{CredentialStore, SecretKind, SecretValue};

        let conn = setup_pending_cleanup_db().await;
        let store = std::sync::Arc::new(FlakyCredentialStore::new());
        let profile_id = "profile-in-flight";
        let account_ref = super::vault_reference(profile_id).expect("account ref");
        store
            .put(
                &account_ref,
                SecretKind::StremioAuth,
                SecretValue::new(b"secret".to_vec()),
            )
            .await
            .expect("seed secret");
        conn.execute("INSERT INTO local_profiles (id) VALUES (?)", [profile_id])
            .await
            .expect("insert profile");

        let delete_guard = super::profile_delete_lock().lock().await;
        super::queue_profile_credential_delete_with(&conn, profile_id, &[])
            .await
            .expect("queue delete");

        let flush_conn = conn.clone();
        let flush_store = std::sync::Arc::clone(&store);
        let mut flush_task = tokio::spawn(async move {
            super::flush_pending_credential_deletes_with(&flush_conn, flush_store.as_ref()).await;
        });

        tokio::select! {
            _ = &mut flush_task => panic!("flush should block while profile_delete_lock is held"),
            () = tokio::time::sleep(std::time::Duration::from_millis(25)) => {}
        }

        // Simulate profile row deletion succeeding while vault cleanup fails.
        conn.execute("DELETE FROM local_profiles WHERE id = ?", [profile_id])
            .await
            .expect("delete profile row");
        store
            .fail_delete
            .lock()
            .expect("fail_delete lock")
            .insert(account_ref.clone());
        drop(delete_guard);

        flush_task.await.expect("flush task completes");

        assert!(
            store.get(&account_ref).await.is_ok(),
            "secret should remain when vault delete failed"
        );
        let pending = super::read_pending_credential_deletes(&conn)
            .await
            .expect("read pending");
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].profile_id, profile_id);
        assert_eq!(pending[0].references, vec![account_ref]);
    }

    #[tokio::test]
    async fn pending_cleanup_skips_delete_when_profile_query_fails() {
        use credential_store::{CredentialStore, SecretKind, SecretValue};

        let db = turso::Builder::new_local(":memory:")
            .build()
            .await
            .expect("build in-memory db");
        let conn = db.connect().expect("connect in-memory db");
        conn.execute_batch("CREATE TABLE app_state (key TEXT PRIMARY KEY, value TEXT NOT NULL);")
            .await
            .expect("create app_state without local_profiles");

        let store = FlakyCredentialStore::new();
        let profile_id = "profile-query-err";
        let account_ref = super::vault_reference(profile_id).expect("account ref");
        store
            .put(
                &account_ref,
                SecretKind::StremioAuth,
                SecretValue::new(b"secret".to_vec()),
            )
            .await
            .expect("seed secret");

        super::queue_profile_credential_delete_with(&conn, profile_id, &[])
            .await
            .expect("queue delete");

        super::flush_pending_credential_deletes_with(&conn, &store).await;

        assert!(
            store.get(&account_ref).await.is_ok(),
            "secret must not be deleted when profile existence query fails"
        );
        let pending = super::read_pending_credential_deletes(&conn)
            .await
            .expect("read pending");
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].profile_id, profile_id);
    }

    #[tokio::test]
    async fn pending_cleanup_preserves_entry_while_profile_exists_and_flushes_after_removal() {
        use credential_store::{CredentialError, CredentialStore, SecretKind, SecretValue};

        let conn = setup_pending_cleanup_db().await;
        let store = FlakyCredentialStore::new();
        let profile_id = "profile-restored";
        let account_ref = super::vault_reference(profile_id).expect("account ref");
        store
            .put(
                &account_ref,
                SecretKind::StremioAuth,
                SecretValue::new(b"secret".to_vec()),
            )
            .await
            .expect("seed secret");

        super::queue_profile_credential_delete_with(&conn, profile_id, &[])
            .await
            .expect("queue delete");

        // Simulate a restore that makes the profile ID live again.
        conn.execute("INSERT INTO local_profiles (id) VALUES (?)", [profile_id])
            .await
            .expect("restore profile row");

        let has_remaining = super::flush_pending_credential_deletes_with(&conn, &store).await;
        assert!(has_remaining);
        assert!(
            store.get(&account_ref).await.is_ok(),
            "secret must remain while profile exists"
        );
        let pending = super::read_pending_credential_deletes(&conn)
            .await
            .expect("read pending while profile exists");
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].profile_id, profile_id);

        // Simulate a later restore that omits the profile.
        conn.execute("DELETE FROM local_profiles WHERE id = ?", [profile_id])
            .await
            .expect("remove profile row");

        let has_remaining = super::flush_pending_credential_deletes_with(&conn, &store).await;
        assert!(!has_remaining);
        assert_eq!(store.get(&account_ref).await, Err(CredentialError::Missing));
        assert_eq!(
            super::read_pending_credential_deletes(&conn)
                .await
                .expect("read pending after removal"),
            Vec::new()
        );
    }

    #[tokio::test]
    async fn pending_cleanup_returns_true_when_queue_write_fails() {
        use credential_store::{CredentialError, CredentialStore, SecretKind, SecretValue};

        let conn = setup_pending_cleanup_db().await;
        let store = FlakyCredentialStore::new();
        let profile_id = "profile-write-fail";
        let account_ref = super::vault_reference(profile_id).expect("account ref");
        store
            .put(
                &account_ref,
                SecretKind::StremioAuth,
                SecretValue::new(b"secret".to_vec()),
            )
            .await
            .expect("seed secret");

        super::queue_profile_credential_delete_with(&conn, profile_id, &[])
            .await
            .expect("queue delete");

        conn.execute_batch(
            "CREATE TRIGGER block_pending_delete
             BEFORE DELETE ON app_state
             BEGIN
                 SELECT RAISE(ABORT, 'write failed');
             END;",
        )
        .await
        .expect("create trigger");

        let has_remaining = super::flush_pending_credential_deletes_with(&conn, &store).await;
        assert!(
            has_remaining,
            "flush must report pending work when queue persistence fails"
        );
        assert_eq!(store.get(&account_ref).await, Err(CredentialError::Missing));

        conn.execute_batch("DROP TRIGGER block_pending_delete;")
            .await
            .expect("drop trigger");

        let has_remaining = super::flush_pending_credential_deletes_with(&conn, &store).await;
        assert!(!has_remaining);
        assert_eq!(
            super::read_pending_credential_deletes(&conn)
                .await
                .expect("read pending after trigger removal"),
            Vec::new()
        );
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

        let profile_id = "database-shutdown-profile";
        let result = super::set_profile_storage_json(
            profile_id,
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
        let reference = super::vault_reference(profile_id).expect("credential reference");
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
                "CREATE TABLE IF NOT EXISTS profile_core_storage (
                     profile_id TEXT NOT NULL,
                     key TEXT NOT NULL,
                     value TEXT NOT NULL,
                     PRIMARY KEY (profile_id, key)
                 );
                 CREATE TABLE IF NOT EXISTS core_storage (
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

        let profile_id = "blocked-vault-read-profile";
        {
            let conn = super::get_db_conn().await.expect("db guard");
            conn.execute(
                "INSERT OR REPLACE INTO profile_core_storage (profile_id, key, value)
                 VALUES (?, ?, ?)",
                (
                    profile_id,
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
        let reference = super::vault_reference(profile_id).expect("credential reference");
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
                profile_id,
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
}
