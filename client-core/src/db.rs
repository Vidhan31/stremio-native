use std::sync::{
    Mutex, MutexGuard, OnceLock,
    atomic::{AtomicUsize, Ordering},
};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};
use tokio::sync::{
    MappedMutexGuard as AsyncMappedMutexGuard, Mutex as AsyncMutex, MutexGuard as AsyncMutexGuard,
};
use turso::{Builder, Connection, Database};

/// Serializes tests that install and shut down the process-wide database
/// slot (init/checkpoint/re-init lifecycles). Hold across awaits.
#[cfg(test)]
pub(crate) static DB_LIFECYCLE_TEST_LOCK: AsyncMutex<()> = AsyncMutex::const_new(());

static DB: OnceLock<Mutex<Option<Database>>> = OnceLock::new();
static DB_CONNECTION: OnceLock<AsyncMutex<Option<Connection>>> = OnceLock::new();
static LOG_INSERTS_SINCE_CLEANUP: AtomicUsize = AtomicUsize::new(0);

const DB_BUSY_TIMEOUT_MS: u64 = 1_000;
const SHUTDOWN_CHECKPOINT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
const MAX_LOG_ROWS: i64 = 10_000;
const LOG_CLEANUP_INTERVAL: usize = 64;
const LATEST_SCHEMA_VERSION: i64 = 5;

#[tracing::instrument(skip(database_path))]
#[cfg_attr(feature = "profiling", hotpath::measure)]
#[expect(
    clippy::too_many_lines,
    reason = "database initialization preserves the ordered schema and migration transaction"
)]
pub async fn init_db(database_path: &Path) -> anyhow::Result<()> {
    if lock_slot(DB.get_or_init(|| Mutex::new(None))).is_some() {
        return Err(anyhow::anyhow!("DB already initialized"));
    }
    if DB_CONNECTION
        .get_or_init(|| AsyncMutex::new(None))
        .lock()
        .await
        .is_some()
    {
        return Err(anyhow::anyhow!("DB connection already initialized"));
    }

    let start = std::time::Instant::now();
    create_pre_migration_backup(database_path)?;
    let db_path = database_path.to_string_lossy().into_owned();
    tracing::info!(path = %db_path, "Initializing Turso local database...");
    let db = Builder::new_local(&db_path).build().await?;

    let mut conn = db.connect()?;
    conn.execute_batch(&format!("PRAGMA busy_timeout = {DB_BUSY_TIMEOUT_MS};"))
        .await?;

    // `journal_mode` returns the selected mode, so it must use the query path;
    // Turso's no-row executor rejects it with "unexpected row during execution".
    // Keep the remaining no-row pragmas and schema in one batch, and keep all
    // of this work after the first window is already being serviced.
    let mut journal_mode_rows = conn.query("PRAGMA journal_mode = WAL", ()).await?;
    let journal_mode = journal_mode_rows
        .next()
        .await?
        .map(|row| row.get::<String>(0))
        .transpose()?;
    if !matches!(journal_mode.as_deref(), Some(mode) if mode.eq_ignore_ascii_case("wal")) {
        tracing::warn!(
            journal_mode = journal_mode.as_deref().unwrap_or("unknown"),
            "database did not enable WAL journal mode"
        );
    }
    drop(journal_mode_rows);

    conn.execute_batch(
        "
        PRAGMA synchronous = NORMAL;
        PRAGMA foreign_keys = ON;
        PRAGMA temp_store = MEMORY;
        PRAGMA cache_size = -10000;

        CREATE TABLE IF NOT EXISTS settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS logs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            timestamp INTEGER NOT NULL,
            level TEXT NOT NULL,
            message TEXT NOT NULL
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
            validated_at INTEGER NOT NULL,
            accessed_at INTEGER NOT NULL,
            size_bytes INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS http_cache_accessed_idx
            ON http_cache(accessed_at);
        CREATE INDEX IF NOT EXISTS http_cache_validated_idx
            ON http_cache(validated_at);
        ",
    )
    .await?;

    run_migrations(&mut conn).await?;
    mark_profile_migration_initialized(database_path)?;

    let core_database = db.clone();
    {
        let mut db_slot = lock_slot(DB.get_or_init(|| Mutex::new(None)));
        if db_slot.is_some() {
            return Err(anyhow::anyhow!("DB already initialized"));
        }
        *db_slot = Some(db);
    }
    {
        let mut conn_slot = DB_CONNECTION
            .get_or_init(|| AsyncMutex::new(None))
            .lock()
            .await;
        if conn_slot.is_some() {
            lock_slot(DB.get_or_init(|| Mutex::new(None))).take();
            return Err(anyhow::anyhow!("DB connection already initialized"));
        }
        *conn_slot = Some(conn);
    }
    if let Err(error) = core_env::install_database(core_database) {
        tracing::debug!(%error, "core storage database was initialized before app storage");
    }

    tracing::info!(
        elapsed_ms = start.elapsed().as_millis(),
        "Turso database schemas created/verified and optimizations applied"
    );

    tokio::spawn(async {
        // Keep cleanup I/O out of the cold-start and first-frame window.
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        if let Err(error) = run_startup_maintenance().await {
            tracing::warn!(%error, "deferred database maintenance failed");
        }
    });

    Ok(())
}

fn mark_profile_migration_initialized(database_path: &Path) -> anyhow::Result<()> {
    let Some(parent) = database_path.parent() else {
        return Ok(());
    };
    let marker = parent.join(".profile-migration-v1-backup-complete");
    if !marker.exists() {
        fs::write(marker, b"fresh-install")?;
    }
    Ok(())
}

fn create_pre_migration_backup(database_path: &Path) -> anyhow::Result<Option<PathBuf>> {
    if !database_path.is_file() {
        return Ok(None);
    }
    let parent = database_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("database path has no parent"))?;
    let marker = parent.join(".profile-migration-v1-backup-complete");
    if marker.exists() {
        return Ok(None);
    }

    let timestamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
    let backup_directory = parent.join("database-backups").join(timestamp.to_string());
    fs::create_dir_all(&backup_directory)?;
    let filename = database_path
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("database path has no filename"))?;
    let backup_path = backup_directory.join(filename);
    fs::copy(database_path, &backup_path)?;

    for suffix in ["-wal", "-shm"] {
        let sidecar = PathBuf::from(format!("{}{suffix}", database_path.display()));
        if sidecar.is_file()
            && let Some(sidecar_name) = sidecar.file_name()
        {
            fs::copy(&sidecar, backup_directory.join(sidecar_name))?;
        }
    }
    fs::write(&marker, backup_path.to_string_lossy().as_bytes())?;
    tracing::info!(path = %backup_path.display(), "created pre-migration database backup");
    Ok(Some(backup_path))
}

async fn run_migrations(conn: &mut Connection) -> anyhow::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            applied_at INTEGER NOT NULL
        );",
    )
    .await?;
    let mut rows = conn
        .query(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            (),
        )
        .await?;
    let current_version = rows
        .next()
        .await?
        .map(|row| row.get::<i64>(0))
        .transpose()?
        .unwrap_or_default();
    drop(rows);

    for version in (current_version + 1)..=LATEST_SCHEMA_VERSION {
        let transaction = conn.transaction().await?;
        match version {
            1 => migrate_profiles(&transaction).await?,
            2 => migrate_downloads_and_local_media(&transaction).await?,
            3 => migrate_to_single_account_scope(&transaction).await?,
            4 => migrate_profile_settings_scope(&transaction).await?,
            5 => migrate_legacy_integration_scope(&transaction).await?,
            unsupported => {
                return Err(anyhow::anyhow!(
                    "no database migration is registered for version {unsupported}"
                ));
            }
        }
        transaction
            .execute(
                "INSERT INTO schema_migrations(version, applied_at) VALUES (?, ?)",
                (version, chrono::Utc::now().timestamp()),
            )
            .await?;
        transaction.commit().await?;
        tracing::info!(version, "database migration applied");
    }
    Ok(())
}

async fn migrate_downloads_and_local_media(
    transaction: &turso::transaction::Transaction<'_>,
) -> anyhow::Result<()> {
    transaction
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS download_jobs (
                id TEXT PRIMARY KEY,
                profile_id TEXT NOT NULL REFERENCES local_profiles(id) ON DELETE CASCADE,
                title TEXT NOT NULL,
                filename TEXT NOT NULL,
                destination TEXT NOT NULL,
                state TEXT NOT NULL,
                source_kind TEXT NOT NULL,
                credential_ref TEXT NOT NULL,
                bytes_downloaded INTEGER NOT NULL DEFAULT 0,
                bytes_total INTEGER,
                error_code TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                completed_at INTEGER
            );
            CREATE INDEX IF NOT EXISTS download_jobs_profile_state
                ON download_jobs(profile_id, state, created_at);
            CREATE TABLE IF NOT EXISTS local_roots (
                id TEXT PRIMARY KEY,
                path TEXT NOT NULL UNIQUE,
                enabled INTEGER NOT NULL DEFAULT 1,
                recursive INTEGER NOT NULL DEFAULT 1,
                last_scan_at INTEGER,
                last_error TEXT
            );
            CREATE TABLE IF NOT EXISTS local_media_items (
                id TEXT PRIMARY KEY,
                root_id TEXT NOT NULL REFERENCES local_roots(id) ON DELETE CASCADE,
                path TEXT NOT NULL UNIQUE,
                size_bytes INTEGER NOT NULL,
                modified_at INTEGER NOT NULL,
                fingerprint TEXT NOT NULL,
                media_type TEXT NOT NULL,
                title TEXT NOT NULL,
                season INTEGER,
                episode INTEGER,
                metadata_json TEXT NOT NULL DEFAULT '{}'
            );
            CREATE INDEX IF NOT EXISTS local_media_fingerprint
                ON local_media_items(fingerprint);",
        )
        .await?;
    Ok(())
}

async fn migrate_profiles(transaction: &turso::transaction::Transaction<'_>) -> anyhow::Result<()> {
    transaction
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS local_profiles (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                avatar TEXT,
                role TEXT NOT NULL CHECK(role IN ('owner', 'standard', 'kids')),
                pin_hash TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS app_state (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS profile_settings (
                profile_id TEXT NOT NULL REFERENCES local_profiles(id) ON DELETE CASCADE,
                key TEXT NOT NULL,
                value TEXT NOT NULL,
                PRIMARY KEY(profile_id, key)
            );
            CREATE TABLE IF NOT EXISTS profile_core_storage (
                profile_id TEXT NOT NULL REFERENCES local_profiles(id) ON DELETE CASCADE,
                key TEXT NOT NULL,
                value TEXT NOT NULL,
                PRIMARY KEY(profile_id, key)
            );
            CREATE TABLE IF NOT EXISTS profile_integrations (
                profile_id TEXT NOT NULL REFERENCES local_profiles(id) ON DELETE CASCADE,
                provider TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 0,
                credential_ref TEXT,
                metadata_json TEXT NOT NULL DEFAULT '{}',
                PRIMARY KEY(profile_id, provider)
            );",
        )
        .await?;

    let mut rows = transaction
        .query(
            "SELECT id FROM local_profiles ORDER BY created_at LIMIT 1",
            (),
        )
        .await?;
    let existing_profile = rows
        .next()
        .await?
        .map(|row| row.get::<String>(0))
        .transpose()?;
    drop(rows);
    if existing_profile.is_some() {
        return Ok(());
    }

    let profile_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp();
    transaction
        .execute(
            "INSERT INTO local_profiles(id, name, role, created_at, updated_at)
             VALUES (?, 'Owner', 'owner', ?, ?)",
            (profile_id.clone(), now, now),
        )
        .await?;
    transaction
        .execute(
            "INSERT INTO app_state(key, value) VALUES ('active_profile_id', ?)",
            [profile_id.clone()],
        )
        .await?;
    transaction
        .execute(
            "INSERT INTO profile_settings(profile_id, key, value)
             SELECT ?, key, value FROM settings",
            [profile_id.clone()],
        )
        .await?;
    transaction
        .execute(
            "INSERT INTO profile_core_storage(profile_id, key, value)
             SELECT ?, key, value FROM core_storage",
            [profile_id],
        )
        .await?;
    Ok(())
}

/// Moves core storage to the single account scope used now that
/// upstream `stremio-core` cloud profiles own profile switching:
///
/// - every bucket row of the previously active local profile is copied
///   into the unscoped `core_storage` table, replacing any stale
///   unscoped value for the same key while preserving unscoped keys
///   the active profile has no scoped row for (the legacy
///   `profile_core_storage` table is left in place, ignored);
/// - desktop-only tables whose `profile_id` now holds a plain scope
///   key (upstream `UserId`, or `"default"`) are rebuilt without the
///   foreign key to `local_profiles`, which a `UserId` scope could
///   never satisfy;
/// - download jobs are device-wide, so their rows are re-keyed to
///   `"default"` to stay visible after the move;
/// - enabled Real-Debrid, `AllDebrid`, TMDB, and notification rows are
///   re-keyed to the upstream-user scope by the v5 migration (their
///   vault references are preserved).
async fn migrate_to_single_account_scope(
    transaction: &turso::transaction::Transaction<'_>,
) -> anyhow::Result<()> {
    transaction
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS core_storage (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );
             INSERT INTO core_storage (key, value)
             SELECT key, value FROM profile_core_storage
             WHERE profile_id = COALESCE(
                 (SELECT value FROM app_state WHERE key = 'active_profile_id'),
                 (SELECT id FROM local_profiles ORDER BY created_at, id LIMIT 1)
             )
             ON CONFLICT(key) DO UPDATE SET value = excluded.value;",
        )
        .await?;

    transaction
        .execute_batch(
            "CREATE TABLE profile_integrations_new (
                 profile_id TEXT NOT NULL,
                 provider TEXT NOT NULL,
                 enabled INTEGER NOT NULL DEFAULT 0,
                 credential_ref TEXT,
                 metadata_json TEXT NOT NULL DEFAULT '{}',
                 PRIMARY KEY(profile_id, provider)
             );
             INSERT OR IGNORE INTO profile_integrations_new (
                 profile_id, provider, enabled, credential_ref, metadata_json
             ) SELECT profile_id, provider, enabled, credential_ref, metadata_json
               FROM profile_integrations;
             DROP TABLE profile_integrations;
             ALTER TABLE profile_integrations_new RENAME TO profile_integrations;",
        )
        .await?;

    transaction
        .execute_batch(
            "CREATE TABLE download_jobs_new (
                 id TEXT PRIMARY KEY,
                 profile_id TEXT NOT NULL,
                 title TEXT NOT NULL,
                 filename TEXT NOT NULL,
                 destination TEXT NOT NULL,
                 state TEXT NOT NULL,
                 source_kind TEXT NOT NULL,
                 credential_ref TEXT NOT NULL,
                 bytes_downloaded INTEGER NOT NULL DEFAULT 0,
                 bytes_total INTEGER,
                 error_code TEXT,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL,
                 completed_at INTEGER
             );
             INSERT OR IGNORE INTO download_jobs_new (
                 id, profile_id, title, filename, destination, state, source_kind,
                 credential_ref, bytes_downloaded, bytes_total, error_code,
                 created_at, updated_at, completed_at
             ) SELECT id, 'default', title, filename, destination, state, source_kind,
                     credential_ref, bytes_downloaded, bytes_total, error_code,
                     created_at, updated_at, completed_at
                FROM download_jobs;
             DROP TABLE download_jobs;
             ALTER TABLE download_jobs_new RENAME TO download_jobs;
             CREATE INDEX IF NOT EXISTS download_jobs_profile_state
                 ON download_jobs(profile_id, state, created_at);",
        )
        .await?;
    Ok(())
}

/// Rebuilds `profile_settings` without the `local_profiles` foreign
/// key: desktop per-account settings are now keyed by the plain
/// upstream scope string (active `UserId`, or `"default"`), which has
/// no row in the legacy local-profiles table.
async fn migrate_profile_settings_scope(
    transaction: &turso::transaction::Transaction<'_>,
) -> anyhow::Result<()> {
    transaction
        .execute_batch(
            "CREATE TABLE profile_settings_new (
                 profile_id TEXT NOT NULL,
                 key TEXT NOT NULL,
                 value TEXT NOT NULL,
                 PRIMARY KEY(profile_id, key)
             );
             INSERT OR IGNORE INTO profile_settings_new (profile_id, key, value)
             SELECT profile_id, key, value FROM profile_settings;
             DROP TABLE profile_settings;
             ALTER TABLE profile_settings_new RENAME TO profile_settings;",
        )
        .await?;
    Ok(())
}

/// Re-keys the selected legacy profile's enabled integration rows
/// to that profile's upstream-user scope (the `auth.user._id` in
/// the copied `profile` bucket, or `"default"` for a guest profile
/// — including when no profile row was stored at all), preserving
/// each row's vault `credential_ref`. Every provider migrates: the
/// account-scoped lookups match on `profile_id` alone, so a
/// provider whitelist here would strand any provider it omitted.
/// The v3 rebuild above copied `profile_id`
/// verbatim, which the account-scoped integration lookups can never
/// match. Rows already keyed by an upstream scope are untouched, so
/// this also repairs databases that already applied v3.
async fn migrate_legacy_integration_scope(
    transaction: &turso::transaction::Transaction<'_>,
) -> anyhow::Result<()> {
    let mut rows = transaction
        .query(
            "SELECT value FROM app_state WHERE key = 'active_profile_id'",
            (),
        )
        .await?;
    let legacy_id = match rows.next().await? {
        Some(row) => Some(row.get::<String>(0)?),
        None => None,
    };
    drop(rows);
    let legacy_id = if let Some(id) = legacy_id {
        Some(id)
    } else {
        let mut rows = transaction
            .query(
                "SELECT id FROM local_profiles ORDER BY created_at, id LIMIT 1",
                (),
            )
            .await?;
        let oldest = match rows.next().await? {
            Some(row) => Some(row.get::<String>(0)?),
            None => None,
        };
        drop(rows);
        oldest
    };
    let Some(legacy_id) = legacy_id else {
        return Ok(());
    };

    let mut rows = transaction
        .query("SELECT value FROM core_storage WHERE key = 'profile'", ())
        .await?;
    let profile_json = match rows.next().await? {
        Some(row) => Some(row.get::<String>(0)?),
        None => None,
    };
    drop(rows);
    // An absent stored profile is the guest case (read errors above
    // still propagate): migrate to the guest scope instead of
    // leaving the legacy rows keyed by the local profile id.
    let destination = profile_json
        .as_deref()
        .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
        .and_then(|value| value["auth"]["user"]["_id"].as_str().map(ToOwned::to_owned))
        .unwrap_or_else(|| crate::profile_scope::DEFAULT_SCOPE.to_owned());
    if destination == legacy_id {
        return Ok(());
    }

    transaction
        .execute(
            "INSERT OR IGNORE INTO profile_integrations (
                 profile_id, provider, enabled, credential_ref, metadata_json
             ) SELECT ?, provider, enabled, credential_ref, metadata_json
                 FROM profile_integrations
                WHERE profile_id = ? AND enabled = 1",
            (destination, legacy_id.clone()),
        )
        .await?;
    transaction
        .execute(
            "DELETE FROM profile_integrations
              WHERE profile_id = ? AND enabled = 1",
            (legacy_id,),
        )
        .await?;
    Ok(())
}

async fn run_startup_maintenance() -> anyhow::Result<()> {
    let conn = get_conn().await?;
    // The active image pipeline uses the bounded memory and filesystem caches.
    conn.execute("DROP TABLE IF EXISTS image_cache", ()).await?;
    prune_logs(&conn).await?;
    drop(conn);
    core_env::maintain_http_cache()
        .await
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    insert_log("INFO", "Embedded Turso database initialized successfully.").await
}

pub type ConnectionGuard<'a> = AsyncMappedMutexGuard<'a, Connection>;

pub async fn get_conn() -> anyhow::Result<ConnectionGuard<'static>> {
    let slot = DB_CONNECTION
        .get()
        .ok_or_else(|| anyhow::anyhow!("DB not initialized"))?;
    active_connection(slot.lock().await)
}

fn active_connection(
    guard: AsyncMutexGuard<'_, Option<Connection>>,
) -> anyhow::Result<ConnectionGuard<'_>> {
    AsyncMutexGuard::try_map(guard, Option::as_mut)
        .map_err(|_| anyhow::anyhow!("DB is shutting down"))
}

fn lock_slot<T>(slot: &Mutex<Option<T>>) -> MutexGuard<'_, Option<T>> {
    slot.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

// === Settings Helpers ===

#[tracing::instrument(skip(key))]
#[cfg_attr(feature = "profiling", hotpath::measure)]
pub async fn get_setting(key: &str) -> anyhow::Result<Option<String>> {
    let start = std::time::Instant::now();
    let conn = get_conn().await?;
    let mut rows = conn
        .query("SELECT value FROM settings WHERE key = ?", [key])
        .await?;
    let res = if let Some(row) = rows.next().await? {
        let val: String = row.get(0)?;
        Ok(Some(val))
    } else {
        Ok(None)
    };
    tracing::info!(
        key = %key,
        elapsed_ms = start.elapsed().as_millis(),
        success = res.is_ok(),
        found = res.as_ref().is_ok_and(std::option::Option::is_some),
        "DB: get_setting"
    );
    res
}

#[tracing::instrument(skip(keys))]
#[cfg_attr(feature = "profiling", hotpath::measure)]
pub async fn get_settings(keys: &[&str]) -> anyhow::Result<HashMap<String, String>> {
    if keys.is_empty() {
        return Ok(HashMap::new());
    }
    let conn = get_conn().await?;
    let placeholders = std::iter::repeat_n("?", keys.len())
        .collect::<Vec<_>>()
        .join(", ");
    let query = format!("SELECT key, value FROM settings WHERE key IN ({placeholders})");
    let mut rows = conn.query(&query, keys.to_vec()).await?;
    let mut settings = HashMap::with_capacity(keys.len());
    while let Some(row) = rows.next().await? {
        settings.insert(row.get(0)?, row.get(1)?);
    }
    Ok(settings)
}

#[tracing::instrument(skip(key, value))]
#[cfg_attr(feature = "profiling", hotpath::measure)]
pub async fn set_setting(key: &str, value: &str) -> anyhow::Result<()> {
    let start = std::time::Instant::now();
    let conn = get_conn().await?;
    let res = conn
        .execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)",
            [key, value],
        )
        .await;
    tracing::info!(
        key = %key,
        elapsed_ms = start.elapsed().as_millis(),
        success = res.is_ok(),
        "DB: set_setting"
    );
    res.map(|_| ()).map_err(Into::into)
}

#[tracing::instrument(skip(values))]
#[cfg_attr(feature = "profiling", hotpath::measure)]
pub async fn set_settings(values: &[(&str, &str)]) -> anyhow::Result<()> {
    if values.is_empty() {
        return Ok(());
    }
    let mut conn = get_conn().await?;
    let transaction = conn.transaction().await?;
    for &(key, value) in values {
        transaction
            .execute(
                "INSERT INTO settings (key, value) VALUES (?, ?) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                (key, value),
            )
            .await?;
    }
    transaction.commit().await?;
    Ok(())
}

// === Per-account settings helpers ===
//
// Desktop-only settings that follow the signed-in account (theme
// manifest, home layout, ranking preferences). `scope_id` is the
// plain upstream scope string from `crate::profile_scope` (active
// `UserId`, or `"default"` when logged out), stored in the legacy
// `profile_settings.profile_id` column without a foreign key.

/// Reads one per-account setting, if present.
pub async fn get_profile_setting(scope_id: &str, key: &str) -> anyhow::Result<Option<String>> {
    let conn = get_conn().await?;
    let mut rows = conn
        .query(
            "SELECT value FROM profile_settings WHERE profile_id = ? AND key = ?",
            (scope_id, key),
        )
        .await?;
    let value = match rows.next().await? {
        Some(row) => Some(row.get::<String>(0)?),
        None => None,
    };
    Ok(value)
}

/// Writes one per-account setting.
pub async fn set_profile_setting(scope_id: &str, key: &str, value: &str) -> anyhow::Result<()> {
    let conn = get_conn().await?;
    conn.execute(
        "INSERT INTO profile_settings(profile_id, key, value) VALUES (?, ?, ?)
         ON CONFLICT(profile_id, key) DO UPDATE SET value = excluded.value",
        (scope_id, key, value),
    )
    .await?;
    Ok(())
}

/// Copies one setting from the active legacy local profile (recorded
/// in `app_state` before the single-account scope) into the resolved
/// destination scope, preserving any value already saved there.
/// No-ops when there is no legacy profile, it is the destination
/// itself, or neither side has the key.
///
/// Completion is recorded separately from the destination setting
/// (in `app_state`, keyed by legacy profile and setting, with the
/// scope selected for the migration as its value): an intentional
/// deletion of the destination setting (customization reset) is not
/// treated as an unmigrated preference on the next startup, and a
/// startup migration running for another profile cannot copy the
/// legacy preference into that other profile's scope.
pub async fn migrate_legacy_profile_setting(scope_id: &str, key: &str) -> anyhow::Result<()> {
    let conn = get_conn().await?;
    migrate_legacy_profile_setting_on(&conn, scope_id, key).await
}

async fn migrate_legacy_profile_setting_on(
    conn: &Connection,
    scope_id: &str,
    key: &str,
) -> anyhow::Result<()> {
    let mut rows = conn
        .query(
            "SELECT value FROM app_state WHERE key = 'active_profile_id'",
            (),
        )
        .await?;
    let legacy_id = match rows.next().await? {
        Some(row) => Some(row.get::<String>(0)?),
        None => None,
    };
    drop(rows);
    let Some(legacy_id) = legacy_id else {
        return Ok(());
    };
    if legacy_id == scope_id {
        return Ok(());
    }

    let marker_key = format!("legacy_profile_setting_migrated:{legacy_id}:{key}");
    let mut rows = conn
        .query(
            "SELECT value FROM app_state WHERE key = ?",
            [marker_key.as_str()],
        )
        .await?;
    let already_migrated = rows.next().await?.is_some();
    drop(rows);
    if already_migrated {
        return Ok(());
    }

    let mut rows = conn
        .query(
            "SELECT value FROM profile_settings WHERE profile_id = ? AND key = ?",
            (scope_id, key),
        )
        .await?;
    let destination_exists = rows.next().await?.is_some();
    drop(rows);
    if destination_exists {
        conn.execute(
            "INSERT INTO app_state (key, value) VALUES (?, ?)
             ON CONFLICT(key) DO NOTHING",
            (marker_key.as_str(), scope_id),
        )
        .await?;
        return Ok(());
    }

    let mut rows = conn
        .query(
            "SELECT value FROM profile_settings WHERE profile_id = ? AND key = ?",
            (legacy_id.as_str(), key),
        )
        .await?;
    let legacy_value = match rows.next().await? {
        Some(row) => Some(row.get::<String>(0)?),
        None => None,
    };
    drop(rows);
    let Some(legacy_value) = legacy_value else {
        return Ok(());
    };
    conn.execute(
        "INSERT INTO profile_settings(profile_id, key, value) VALUES (?, ?, ?)
         ON CONFLICT(profile_id, key) DO NOTHING",
        (scope_id, key, legacy_value),
    )
    .await?;
    conn.execute(
        "INSERT INTO app_state (key, value) VALUES (?, ?)
         ON CONFLICT(key) DO NOTHING",
        (marker_key.as_str(), scope_id),
    )
    .await?;
    Ok(())
}

/// Deletes one per-account setting, if present.
pub async fn delete_profile_setting(scope_id: &str, key: &str) -> anyhow::Result<()> {
    let conn = get_conn().await?;
    conn.execute(
        "DELETE FROM profile_settings WHERE profile_id = ? AND key = ?",
        (scope_id, key),
    )
    .await?;
    Ok(())
}

// === Logs Helpers ===

#[cfg_attr(feature = "profiling", hotpath::measure)]
pub async fn insert_log(level: &str, message: &str) -> anyhow::Result<()> {
    let conn = get_conn().await?;
    let now = chrono::Utc::now().timestamp();
    conn.execute(
        "INSERT INTO logs (timestamp, level, message) VALUES (?, ?, ?)",
        (now, level.to_owned(), message.to_owned()),
    )
    .await?;
    drop(conn);
    let previous_insert_count = LOG_INSERTS_SINCE_CLEANUP.fetch_add(1, Ordering::Relaxed);
    if previous_insert_count % LOG_CLEANUP_INTERVAL == LOG_CLEANUP_INTERVAL - 1 {
        // Retention maintenance is best-effort and must not add a large DELETE
        // to the latency of the log write that happened to cross the threshold.
        tokio::spawn(async move {
            let result = async {
                let conn = get_conn().await?;
                prune_logs(&conn).await
            }
            .await;
            if let Err(error) = result {
                tracing::warn!(%error, "background log retention maintenance failed");
            }
        });
    }
    Ok(())
}

async fn prune_logs(conn: &Connection) -> anyhow::Result<()> {
    conn.execute(
        "DELETE FROM logs
         WHERE id < COALESCE(
             (SELECT id FROM logs ORDER BY id DESC LIMIT 1 OFFSET ?),
             -1
         )",
        [MAX_LOG_ROWS - 1],
    )
    .await?;
    Ok(())
}

#[cfg_attr(feature = "profiling", hotpath::measure)]
pub async fn get_logs(limit: usize) -> anyhow::Result<Vec<String>> {
    let conn = get_conn().await?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut rows = conn
        .query(
            "SELECT timestamp, level, message FROM logs ORDER BY id DESC LIMIT ?",
            [limit],
        )
        .await?;

    let mut entries = Vec::new();
    while let Some(row) = rows.next().await? {
        let ts: i64 = row.get(0)?;
        let level: String = row.get(1)?;
        let msg: String = row.get(2)?;

        let time_str = chrono::DateTime::from_timestamp(ts, 0)
            .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
            .unwrap_or_default();

        entries.push(format!("[{time_str}] [{level}] {msg}"));
    }
    Ok(entries)
}

/// Stops new app database work, performs a bounded WAL checkpoint, and releases
/// the database handles retained by the app and core storage environment.
///
/// Returns an error if the WAL checkpoint was busy, failed, or timed out so
/// callers know recovery or follow-up may still be needed even after handles
/// are released.
#[cfg_attr(feature = "profiling", hotpath::measure)]
pub async fn close_and_checkpoint_db() -> anyhow::Result<()> {
    let connection = if let Some(slot) = DB_CONNECTION.get() {
        slot.lock().await.take()
    } else {
        None
    };

    let mut checkpoint_error: Option<anyhow::Error> = None;
    if let Some(conn) = connection {
        tracing::info!("checkpointing the database WAL before shutdown");
        match tokio::time::timeout(SHUTDOWN_CHECKPOINT_TIMEOUT, checkpoint_wal(&conn)).await {
            Ok(Ok((0, log_frames, checkpointed_frames))) => tracing::info!(
                log_frames,
                checkpointed_frames,
                "database WAL checkpoint completed"
            ),
            Ok(Ok((busy, log_frames, checkpointed_frames))) => {
                tracing::warn!(
                    busy,
                    log_frames,
                    checkpointed_frames,
                    "database WAL checkpoint remained busy during shutdown"
                );
                checkpoint_error = Some(anyhow::anyhow!(
                    "database WAL checkpoint remained busy during shutdown ({busy} busy, {checkpointed_frames}/{log_frames} frames)"
                ));
            }
            Ok(Err(error)) => {
                tracing::warn!(%error, "database WAL checkpoint failed during shutdown");
                checkpoint_error =
                    Some(error.context("database WAL checkpoint failed during shutdown"));
            }
            Err(_) => {
                tracing::warn!(
                    timeout_ms = SHUTDOWN_CHECKPOINT_TIMEOUT.as_millis(),
                    "database WAL checkpoint timed out during shutdown"
                );
                checkpoint_error = Some(anyhow::anyhow!(
                    "database WAL checkpoint timed out after {} ms",
                    SHUTDOWN_CHECKPOINT_TIMEOUT.as_millis()
                ));
            }
        }
        drop(conn);
    }

    core_env::shutdown_database().await;
    if let Some(database) = DB.get().and_then(|slot| lock_slot(slot).take()) {
        drop(database);
    }

    match checkpoint_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

async fn checkpoint_wal(conn: &Connection) -> anyhow::Result<(i64, i64, i64)> {
    let mut rows = conn.query("PRAGMA wal_checkpoint(TRUNCATE);", ()).await?;
    let row = rows
        .next()
        .await?
        .ok_or_else(|| anyhow::anyhow!("WAL checkpoint returned no status row"))?;
    Ok((
        row.get::<Option<i64>>(0)?.unwrap_or(0),
        row.get::<Option<i64>>(1)?.unwrap_or(0),
        row.get::<Option<i64>>(2)?.unwrap_or(0),
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    async fn memory_connection() -> Connection {
        Builder::new_local(":memory:")
            .build()
            .await
            .expect("build in-memory database")
            .connect()
            .expect("connect to in-memory database")
    }

    #[tokio::test]
    async fn connection_guard_waits_until_previous_operation_finishes() {
        let slot = Arc::new(AsyncMutex::new(Some(memory_connection().await)));
        let first = active_connection(slot.lock().await).expect("first connection guard");
        let second_slot = Arc::clone(&slot);
        let mut second =
            tokio::spawn(
                async move { active_connection(second_slot.lock().await).map(|_guard| ()) },
            );

        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(25), &mut second)
                .await
                .is_err(),
            "a second database operation acquired the connection concurrently"
        );

        drop(first);
        tokio::time::timeout(std::time::Duration::from_secs(1), second)
            .await
            .expect("second operation should resume after guard release")
            .expect("second operation task should finish")
            .expect("second operation should acquire the connection");
    }

    #[tokio::test]
    async fn checkpoint_wal_consumes_the_status_row() {
        let conn = memory_connection().await;

        let (busy, _, _) = checkpoint_wal(&conn).await.expect("checkpoint WAL");

        assert_eq!(busy, 0);
    }

    #[tokio::test]
    async fn db_slots_can_reinitialize_after_shutdown() {
        let _lifecycle_guard = crate::db::DB_LIFECYCLE_TEST_LOCK.lock().await;
        let temp_dir = std::env::temp_dir().join(format!(
            "stremio-db-reinit-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system time")
                .as_nanos()
        ));
        fs::create_dir_all(&temp_dir).expect("create temp dir");
        let db_path = temp_dir.join("reinit.db");

        init_db(&db_path).await.expect("first init_db");
        close_and_checkpoint_db()
            .await
            .expect("first close_and_checkpoint_db");

        init_db(&db_path)
            .await
            .expect("second init_db after shutdown");
        close_and_checkpoint_db()
            .await
            .expect("second close_and_checkpoint_db");

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "the migration test seeds a full legacy schema and asserts each moved row"
    )]
    async fn single_account_scope_migration_copies_active_profile_rows() {
        let mut conn = memory_connection().await;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE core_storage (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE local_profiles (
                 id TEXT PRIMARY KEY, name TEXT NOT NULL, avatar TEXT,
                 role TEXT NOT NULL, pin_hash TEXT,
                 created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
             );
             CREATE TABLE app_state (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE profile_settings (
                 profile_id TEXT NOT NULL REFERENCES local_profiles(id) ON DELETE CASCADE,
                 key TEXT NOT NULL, value TEXT NOT NULL,
                 PRIMARY KEY(profile_id, key)
             );
             CREATE TABLE profile_core_storage (
                 profile_id TEXT NOT NULL REFERENCES local_profiles(id) ON DELETE CASCADE,
                 key TEXT NOT NULL, value TEXT NOT NULL,
                 PRIMARY KEY(profile_id, key)
             );
             CREATE TABLE profile_integrations (
                 profile_id TEXT NOT NULL REFERENCES local_profiles(id) ON DELETE CASCADE,
                 provider TEXT NOT NULL, enabled INTEGER NOT NULL DEFAULT 0,
                 credential_ref TEXT, metadata_json TEXT NOT NULL DEFAULT '{}',
                 PRIMARY KEY(profile_id, provider)
             );
             CREATE TABLE download_jobs (
                 id TEXT PRIMARY KEY,
                 profile_id TEXT NOT NULL REFERENCES local_profiles(id) ON DELETE CASCADE,
                 title TEXT NOT NULL, filename TEXT NOT NULL, destination TEXT NOT NULL,
                 state TEXT NOT NULL, source_kind TEXT NOT NULL,
                 credential_ref TEXT NOT NULL, bytes_downloaded INTEGER NOT NULL DEFAULT 0,
                 bytes_total INTEGER, error_code TEXT,
                 created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, completed_at INTEGER
             );",
        )
        .await
        .expect("create legacy schema");
        // Seed schema version 2 so the test exercises the v3/v4 upgrade
        // path rather than creating the legacy schema from scratch.
        conn.execute_batch(
            "CREATE TABLE schema_migrations (
                 version INTEGER PRIMARY KEY,
                 applied_at INTEGER NOT NULL
             );
             INSERT INTO schema_migrations (version, applied_at) VALUES (2, 0);",
        )
        .await
        .expect("seed schema version 2");

        let active = "11111111-1111-4111-8111-111111111111";
        let other = "22222222-2222-4222-8222-222222222222";
        // `other` is the oldest profile: only selecting by the recorded
        // active profile (not by age) copies `active`'s rows below.
        for (id, created) in [(active, 2_i64), (other, 1_i64)] {
            conn.execute(
                "INSERT INTO local_profiles (id, name, role, created_at, updated_at)
                 VALUES (?, 'P', 'owner', ?, ?)",
                (id, created, created),
            )
            .await
            .expect("insert local profile");
        }
        conn.execute(
            "INSERT INTO app_state (key, value) VALUES ('active_profile_id', ?)",
            [active],
        )
        .await
        .expect("set active profile");
        // A stale unscoped value must be replaced by the active
        // profile's scoped row, while an unscoped-only key survives.
        conn.execute_batch(
            "INSERT INTO core_storage (key, value) VALUES ('profile', 'stale-unscoped');
             INSERT INTO core_storage (key, value) VALUES ('unscoped-only', 'kept');",
        )
        .await
        .expect("seed unscoped buckets");
        let active_profile_bucket =
            r#"{"auth":{"user":{"_id":"upstream-user-1"},"key":"__STREMIO_NATIVE_OS_VAULT__"}}"#;
        for (profile_id, value) in [(active, active_profile_bucket), (other, "other-bucket")] {
            conn.execute(
                "INSERT INTO profile_core_storage (profile_id, key, value) VALUES (?, 'profile', ?)",
                (profile_id, value),
            )
            .await
            .expect("insert scoped bucket");
        }
        conn.execute(
            "INSERT INTO download_jobs (id, profile_id, title, filename, destination, state,
                source_kind, credential_ref, created_at, updated_at)
             VALUES ('job-1', ?, 'T', 't.mkv', '/tmp/t.mkv', 'queued', 'direct-http', 'ref', 1, 1)",
            [active],
        )
        .await
        .expect("insert legacy download job");
        conn.execute(
            "INSERT INTO profile_integrations (profile_id, provider, enabled, credential_ref, metadata_json)
             VALUES (?, 'debrid:real-debrid', 1, ?, '{}')",
            (
                active,
                format!("debrid/{active}/real-debrid"),
            ),
        )
        .await
        .expect("insert legacy Real-Debrid row");
        for (provider, credential_ref) in [
            ("debrid:all-debrid", format!("debrid/{active}/all-debrid")),
            ("debrid:premiumize", format!("debrid/{active}/premiumize")),
            ("debrid:debrid-link", format!("debrid/{active}/debrid-link")),
            ("debrid:torbox", format!("debrid/{active}/torbox")),
            ("metadata:tmdb", format!("metadata/{active}/tmdb")),
            ("metadata:omdb", format!("metadata/{active}/omdb")),
            ("webhook", format!("notification/{active}/webhook")),
            ("telegram", format!("notification/{active}/telegram")),
            ("theintrodb", format!("provider/{active}/theintrodb")),
        ] {
            conn.execute(
                "INSERT INTO profile_integrations (profile_id, provider, enabled, credential_ref, metadata_json)
                 VALUES (?, ?, 1, ?, '{}')",
                (active, provider, credential_ref),
            )
            .await
            .expect("insert legacy integration row");
        }

        run_migrations(&mut conn)
            .await
            .expect("run migrations to latest schema");

        let mut rows = conn
            .query("SELECT value FROM core_storage WHERE key = 'profile'", ())
            .await
            .expect("query copied bucket");
        let copied = rows
            .next()
            .await
            .expect("next row")
            .map(|row| row.get::<String>(0).expect("bucket value"));
        assert_eq!(
            copied.as_deref(),
            Some(active_profile_bucket),
            "the active profile's scoped bucket replaces the stale unscoped value"
        );
        drop(rows);

        let mut rows = conn
            .query(
                "SELECT value FROM core_storage WHERE key = 'unscoped-only'",
                (),
            )
            .await
            .expect("query unscoped-only bucket");
        let kept = rows
            .next()
            .await
            .expect("next row")
            .map(|row| row.get::<String>(0).expect("bucket value"));
        assert_eq!(
            kept.as_deref(),
            Some("kept"),
            "unscoped keys without a scoped counterpart are preserved"
        );
        drop(rows);

        let mut rows = conn
            .query(
                "SELECT profile_id FROM download_jobs WHERE id = 'job-1'",
                (),
            )
            .await
            .expect("query download job");
        let scope = rows
            .next()
            .await
            .expect("next row")
            .map(|row| row.get::<String>(0).expect("job scope"));
        assert_eq!(
            scope.as_deref(),
            Some(crate::profile_scope::DEFAULT_SCOPE),
            "downloads are device-wide after the move"
        );
        drop(rows);

        let mut rows = conn
            .query(
                "SELECT provider, profile_id, credential_ref FROM profile_integrations \
                 ORDER BY provider",
                (),
            )
            .await
            .expect("query migrated integration rows");
        let mut migrated = Vec::new();
        while let Some(row) = rows.next().await.expect("next row") {
            migrated.push((
                row.get::<String>(0).expect("provider"),
                row.get::<String>(1).expect("migrated scope"),
                row.get::<String>(2).expect("preserved credential ref"),
            ));
        }
        assert_eq!(
            migrated,
            vec![
                (
                    "debrid:all-debrid".to_owned(),
                    "upstream-user-1".to_owned(),
                    format!("debrid/{active}/all-debrid"),
                ),
                (
                    "debrid:debrid-link".to_owned(),
                    "upstream-user-1".to_owned(),
                    format!("debrid/{active}/debrid-link"),
                ),
                (
                    "debrid:premiumize".to_owned(),
                    "upstream-user-1".to_owned(),
                    format!("debrid/{active}/premiumize"),
                ),
                (
                    "debrid:real-debrid".to_owned(),
                    "upstream-user-1".to_owned(),
                    format!("debrid/{active}/real-debrid"),
                ),
                (
                    "debrid:torbox".to_owned(),
                    "upstream-user-1".to_owned(),
                    format!("debrid/{active}/torbox"),
                ),
                (
                    "metadata:omdb".to_owned(),
                    "upstream-user-1".to_owned(),
                    format!("metadata/{active}/omdb"),
                ),
                (
                    "metadata:tmdb".to_owned(),
                    "upstream-user-1".to_owned(),
                    format!("metadata/{active}/tmdb"),
                ),
                (
                    "telegram".to_owned(),
                    "upstream-user-1".to_owned(),
                    format!("notification/{active}/telegram"),
                ),
                (
                    "theintrodb".to_owned(),
                    "upstream-user-1".to_owned(),
                    format!("provider/{active}/theintrodb"),
                ),
                (
                    "webhook".to_owned(),
                    "upstream-user-1".to_owned(),
                    format!("notification/{active}/webhook"),
                ),
            ],
            "enabled legacy integration rows move to the upstream-user scope keeping their vault references"
        );
        drop(rows);

        // Scope keys are upstream user ids now, which have no
        // `local_profiles` row: inserts must not fail the legacy FK.
        conn.execute(
            "INSERT INTO profile_integrations (profile_id, provider, enabled)
             VALUES ('upstream-user-1', 'metadata:fanart', 1)",
            (),
        )
        .await
        .expect("integration row accepts a non-local scope key");
        conn.execute(
            "INSERT INTO download_jobs (id, profile_id, title, filename, destination, state,
                source_kind, credential_ref, created_at, updated_at)
             VALUES ('job-2', 'default', 'T2', 't2.mkv', '/tmp/t2.mkv', 'queued',
                'direct-http', 'ref-2', 2, 2)",
            (),
        )
        .await
        .expect("download row accepts the device scope");
    }

    #[tokio::test]
    async fn legacy_integration_migration_without_profile_row_uses_guest_scope() {
        let mut conn = memory_connection().await;
        conn.execute_batch(
            "CREATE TABLE app_state (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE local_profiles (id TEXT PRIMARY KEY, created_at INTEGER NOT NULL);
             CREATE TABLE core_storage (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE profile_integrations (
                 profile_id TEXT NOT NULL, provider TEXT NOT NULL,
                 enabled INTEGER NOT NULL DEFAULT 0, credential_ref TEXT,
                 metadata_json TEXT NOT NULL DEFAULT '{}',
                 PRIMARY KEY(profile_id, provider)
             );
             INSERT INTO app_state VALUES ('active_profile_id', 'legacy-guest');
             INSERT INTO profile_integrations VALUES (
                 'legacy-guest', 'debrid:real-debrid', 1,
                 'debrid/legacy-guest/real-debrid', '{}'
             );",
        )
        .await
        .expect("seed guest legacy integration schema");

        let transaction = conn.transaction().await.expect("begin migration");
        migrate_legacy_integration_scope(&transaction)
            .await
            .expect("migrate legacy integrations");
        transaction.commit().await.expect("commit migration");

        let mut rows = conn
            .query(
                "SELECT profile_id, credential_ref FROM profile_integrations",
                (),
            )
            .await
            .expect("query migrated guest row");
        let migrated = rows
            .next()
            .await
            .expect("next row")
            .map(|row| {
                (
                    row.get::<String>(0).expect("migrated scope"),
                    row.get::<String>(1).expect("preserved credential ref"),
                )
            })
            .expect("guest Real-Debrid row survives the migration");
        assert_eq!(
            migrated,
            (
                crate::profile_scope::DEFAULT_SCOPE.to_owned(),
                "debrid/legacy-guest/real-debrid".to_owned()
            ),
            "with no stored upstream profile the guest scope receives the legacy row"
        );
    }

    #[tokio::test]
    async fn legacy_profile_setting_migration_preserves_destination_values() {
        let conn = memory_connection().await;
        conn.execute_batch(
            "CREATE TABLE app_state (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE profile_settings (
                 profile_id TEXT NOT NULL, key TEXT NOT NULL, value TEXT NOT NULL,
                 PRIMARY KEY(profile_id, key)
             );",
        )
        .await
        .expect("create legacy settings schema");
        conn.execute_batch(
            "INSERT INTO app_state (key, value) VALUES ('active_profile_id', 'legacy-1');
             INSERT INTO profile_settings VALUES ('legacy-1', 'home-layout-preset', 'Top Bar');
             INSERT INTO profile_settings VALUES ('legacy-1', 'stream-ranking-mode', 'Quality');
             INSERT INTO profile_settings VALUES ('upstream-1', 'home-layout-preset', 'Minimal');",
        )
        .await
        .expect("seed legacy and destination settings");

        migrate_legacy_profile_setting_on(&conn, "upstream-1", "home-layout-preset")
            .await
            .expect("migrate layout preset");
        migrate_legacy_profile_setting_on(&conn, "upstream-1", "stream-ranking-mode")
            .await
            .expect("migrate ranking mode");

        let mut rows = conn
            .query(
                "SELECT key, value FROM profile_settings \
                 WHERE profile_id = 'upstream-1' ORDER BY key",
                (),
            )
            .await
            .expect("query destination settings");
        let mut migrated = Vec::new();
        while let Some(row) = rows.next().await.expect("next row") {
            migrated.push((
                row.get::<String>(0).expect("setting key"),
                row.get::<String>(1).expect("setting value"),
            ));
        }
        assert_eq!(
            migrated,
            vec![
                ("home-layout-preset".to_owned(), "Minimal".to_owned()),
                ("stream-ranking-mode".to_owned(), "Quality".to_owned()),
            ],
            "legacy Top Bar/Quality preferences migrate only where the destination has no saved value"
        );
        drop(rows);

        // Completion is recorded separately from the destination
        // setting: deleting it (customization reset) must not make
        // the next startup copy the legacy value again, and the
        // completed migration must not copy into another profile.
        conn.execute(
            "DELETE FROM profile_settings \
             WHERE profile_id = 'upstream-1' AND key = 'home-layout-preset'",
            (),
        )
        .await
        .expect("reset destination layout preset");
        migrate_legacy_profile_setting_on(&conn, "upstream-1", "home-layout-preset")
            .await
            .expect("rerun layout migration after reset");
        migrate_legacy_profile_setting_on(&conn, "upstream-2", "stream-ranking-mode")
            .await
            .expect("run ranking migration for another profile");

        let mut rows = conn
            .query(
                "SELECT profile_id, key, value FROM profile_settings \
                 WHERE profile_id IN ('upstream-1', 'upstream-2') ORDER BY profile_id, key",
                (),
            )
            .await
            .expect("query settings after rerun");
        let mut after_rerun = Vec::new();
        while let Some(row) = rows.next().await.expect("next row") {
            after_rerun.push((
                row.get::<String>(0).expect("setting scope"),
                row.get::<String>(1).expect("setting key"),
                row.get::<String>(2).expect("setting value"),
            ));
        }
        assert_eq!(
            after_rerun,
            vec![(
                "upstream-1".to_owned(),
                "stream-ranking-mode".to_owned(),
                "Quality".to_owned()
            )],
            "a completed migration neither recopies after reset nor copies into another profile"
        );
    }
}
