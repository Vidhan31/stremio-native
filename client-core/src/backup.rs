use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Write},
    path::Path,
};

use argon2::Argon2;
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit},
};
use rand::Rng;
use serde::{Deserialize, Serialize};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const BACKUP_VERSION: u32 = 1;
/// Tables written into new backups. The legacy `local_profiles` and
/// `profile_core_storage` tables are not exported any more (cloud
/// profiles are owned by the signed-in account); see [`RESTORE_TABLES`].
const EXPORT_TABLES: [&str; 7] = [
    "app_state",
    "profile_settings",
    "core_storage",
    "profile_integrations",
    "download_jobs",
    "local_roots",
    "local_media_items",
];
/// Every table a restore may read, including the legacy tables present
/// in pre-migration backup archives. Order matters: deletes run in
/// reverse so dependent rows (`profile_core_storage`) are cleared
/// before the rows they reference (`local_profiles`).
const RESTORE_TABLES: [&str; 9] = [
    "local_profiles",
    "app_state",
    "profile_settings",
    "profile_core_storage",
    "core_storage",
    "profile_integrations",
    "download_jobs",
    "local_roots",
    "local_media_items",
];

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BackupManifestV1 {
    pub version: u32,
    pub application_version: String,
    pub created_at: i64,
    pub includes_secrets: bool,
    pub payload_checksum: String,
    pub table_rows: BTreeMap<String, usize>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct DatabasePayload {
    tables: BTreeMap<String, Vec<Vec<serde_json::Value>>>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RestorePreview {
    pub manifest: BackupManifestV1,
    pub download_count: usize,
    pub local_media_count: usize,
    /// Whether the archived signed-in profile row vaults its auth
    /// key (sentinel placeholder instead of the secret itself).
    pub session_auth_vaulted: bool,
    /// Whether the archived signed-in profile row vaults a master
    /// key. Master-account rows carry no master key, so this is
    /// false for them and no master-key credential is required.
    pub session_master_vaulted: bool,
    /// The selected legacy profile id for legacy archives (whose
    /// auth credential was exported under `stremio-auth/<id>`).
    pub legacy_profile_id: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub struct SecretExportEntry {
    pub credential_ref: String,
    pub kind: credential_store::SecretKind,
    pub value: Vec<u8>,
}

impl std::fmt::Debug for SecretExportEntry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SecretExportEntry")
            .field("kind", &self.kind)
            .field("value_len", &self.value.len())
            .finish_non_exhaustive()
    }
}

pub struct SecretExport {
    pub passphrase: String,
    pub entries: Vec<SecretExportEntry>,
}

impl std::fmt::Debug for SecretExport {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SecretExport")
            .field("passphrase", &"[REDACTED]")
            .field("entry_count", &self.entries.len())
            .finish()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum BackupError {
    #[error("backup database operation failed")]
    Database,
    #[error("backup file operation failed")]
    Filesystem,
    #[error("backup archive is invalid")]
    InvalidArchive,
    #[error("backup schema version is unsupported")]
    UnsupportedVersion,
    #[error("backup integrity validation failed")]
    Integrity,
    #[error("secret export passphrase is too short")]
    WeakPassphrase,
    #[error("secret encryption operation failed")]
    Encryption,
    #[error("backup worker stopped unexpectedly")]
    WorkerStopped,
}

pub async fn create_backup(
    destination: &Path,
    secrets: Option<SecretExport>,
) -> Result<BackupManifestV1, BackupError> {
    let payload = export_database().await?;
    let payload_json = serde_json::to_vec(&payload).map_err(|_| BackupError::InvalidArchive)?;
    let includes_secrets = secrets.is_some();
    let manifest = BackupManifestV1 {
        version: BACKUP_VERSION,
        application_version: env!("CARGO_PKG_VERSION").to_owned(),
        created_at: chrono::Utc::now().timestamp(),
        includes_secrets,
        payload_checksum: blake3::hash(&payload_json).to_hex().to_string(),
        table_rows: payload
            .tables
            .iter()
            .map(|(table, rows)| (table.clone(), rows.len()))
            .collect(),
    };
    let encrypted_secrets = secrets.map(encrypt_secrets).transpose()?;
    let manifest_json =
        serde_json::to_vec_pretty(&manifest).map_err(|_| BackupError::InvalidArchive)?;
    let destination = destination.to_path_buf();
    tokio::task::spawn_blocking(move || {
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).map_err(|_| BackupError::Filesystem)?;
        }
        let temporary = destination.with_extension("stremio-backup.tmp");
        let file = File::create(&temporary).map_err(|_| BackupError::Filesystem)?;
        let mut archive = ZipWriter::new(file);
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(0o600);
        write_archive_file(&mut archive, "manifest.json", &manifest_json, options)?;
        write_archive_file(&mut archive, "database.json", &payload_json, options)?;
        if let Some(encrypted_secrets) = encrypted_secrets {
            write_archive_file(&mut archive, "secrets.enc", &encrypted_secrets, options)?;
        }
        archive.finish().map_err(|_| BackupError::Filesystem)?;
        std::fs::rename(&temporary, &destination).map_err(|_| BackupError::Filesystem)
    })
    .await
    .map_err(|_| BackupError::Filesystem)??;
    Ok(manifest)
}

pub async fn preview_restore(path: &Path) -> Result<RestorePreview, BackupError> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let (manifest, payload) = read_and_validate(&path)?;
        Ok(preview(manifest, &payload))
    })
    .await
    .map_err(|_| BackupError::WorkerStopped)?
}

/// Restores a backup archive into the application database.
///
/// `restore_session_profile` must only be true when the vault
/// credentials for the slots the archived profile actually uses
/// (see [`RestorePreview::session_auth_vaulted`] /
/// [`RestorePreview::session_master_vaulted`]) are being restored
/// from the same archive; otherwise the archived signed-in profile
/// row is excluded so the destination's current session stays bound
/// to its own credentials. Non-session rows restore either way.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "restore_session_profile selects whether the archived signed-in row may replace the current one"
)]
pub async fn restore(
    path: &Path,
    expected_checksum: &str,
    restore_session_profile: bool,
) -> Result<RestorePreview, BackupError> {
    let path = path.to_path_buf();
    let expected_checksum = expected_checksum.to_owned();
    let (manifest, mut payload) = tokio::task::spawn_blocking(move || {
        let (manifest, payload) = read_and_validate(&path)?;
        verify_expected_checksum(&manifest, &expected_checksum)?;
        Ok((manifest, payload))
    })
    .await
    .map_err(|_| BackupError::WorkerStopped)??;
    let result_preview = preview(manifest, &payload);
    let mut conn = crate::db::get_conn()
        .await
        .map_err(|_| BackupError::Database)?;
    restore_payload_into_conn(&mut conn, &mut payload, restore_session_profile).await?;
    Ok(result_preview)
}

/// The legacy archive's recorded active profile id: the
/// `active_profile_id` app-state row, falling back to the first
/// legacy profile row.
fn legacy_active_profile_id(payload: &DatabasePayload) -> Option<String> {
    payload
        .tables
        .get("app_state")
        .and_then(|rows| {
            rows.iter()
                .find(|row| {
                    row.first().and_then(serde_json::Value::as_str) == Some("active_profile_id")
                })
                .and_then(|row| row.get(1))
                .and_then(serde_json::Value::as_str)
        })
        .map(ToOwned::to_owned)
        .or_else(|| {
            payload
                .tables
                .get("local_profiles")
                .and_then(|rows| rows.first())
                .and_then(|row| row.first())
                .and_then(serde_json::Value::as_str)
                .map(ToOwned::to_owned)
        })
}

/// The archived `profile` bucket JSON for one legacy profile.
fn legacy_profile_bucket_json(
    payload: &DatabasePayload,
    legacy_profile_id: &str,
) -> Option<String> {
    payload
        .tables
        .get("profile_core_storage")?
        .iter()
        .find(|row| {
            row.first().and_then(serde_json::Value::as_str) == Some(legacy_profile_id)
                && row.get(1).and_then(serde_json::Value::as_str) == Some("profile")
        })
        .and_then(|row| row.get(2))
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned)
}

/// The upstream scope a legacy profile's integrations belong to:
/// its `auth.user._id` in the archived profile bucket, or the guest
/// scope when the bucket carries no signed-in user.
fn legacy_upstream_scope(payload: &DatabasePayload, legacy_profile_id: &str) -> String {
    legacy_profile_bucket_json(payload, legacy_profile_id)
        .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
        .and_then(|value| value["auth"]["user"]["_id"].as_str().map(ToOwned::to_owned))
        .unwrap_or_else(|| crate::profile_scope::DEFAULT_SCOPE.to_owned())
}

/// Re-keys a legacy archive's `profile_integrations` rows for its
/// selected legacy profile to that profile's upstream user id,
/// preserving each row's vault credential reference (column 3), so
/// the account-scoped integration lookups can find them. Current-
/// format archives (no legacy tables) are left unchanged.
fn normalize_legacy_integration_rows(payload: &mut DatabasePayload) {
    let is_legacy_archive = payload.tables.contains_key("profile_core_storage")
        || payload.tables.contains_key("local_profiles");
    if !is_legacy_archive {
        return;
    }
    let Some(legacy_profile_id) = legacy_active_profile_id(payload) else {
        return;
    };
    let destination = legacy_upstream_scope(payload, &legacy_profile_id);
    if destination == legacy_profile_id {
        return;
    }
    if let Some(rows) = payload.tables.get_mut("profile_integrations") {
        for row in rows {
            if row.first().and_then(serde_json::Value::as_str) == Some(legacy_profile_id.as_str())
                && let Some(profile_id) = row.first_mut()
            {
                *profile_id = serde_json::Value::String(destination.clone());
            }
        }
    }
}

/// Builds unscoped `core_storage` rows from a legacy archive's
/// `profile_core_storage` buckets for its recorded active profile
/// (falling back to the first legacy profile row). The `profile`
/// bucket is the session row: its auth reference points at a vault
/// entry, so it is only translated when the archive's matching vault
/// credentials are being restored with it. Returns `None` when the
/// archive has no usable legacy buckets, preserving current rows.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "restore_session_profile selects whether the profile bucket is translated with the others"
)]
fn legacy_core_storage_rows(
    payload: &DatabasePayload,
    restore_session_profile: bool,
) -> Option<Vec<Vec<serde_json::Value>>> {
    let active_profile_id = legacy_active_profile_id(payload)?;
    let buckets = payload.tables.get("profile_core_storage")?;
    let rows: Vec<Vec<serde_json::Value>> = buckets
        .iter()
        .filter(|row| row.first().and_then(serde_json::Value::as_str) == Some(&active_profile_id))
        .filter(|row| {
            restore_session_profile
                || row.get(1).and_then(serde_json::Value::as_str) != Some("profile")
        })
        .filter_map(|row| {
            Some(vec![
                serde_json::Value::String(row.get(1)?.as_str()?.to_owned()),
                row.get(2)?.clone(),
            ])
        })
        .collect();
    (!rows.is_empty()).then_some(rows)
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "restore_session_profile selects whether the archived signed-in row may replace the current one"
)]
async fn restore_payload_into_conn(
    conn: &mut turso::Connection,
    payload: &mut DatabasePayload,
    restore_session_profile: bool,
) -> Result<(), BackupError> {
    let transaction = conn
        .transaction()
        .await
        .map_err(|_| BackupError::Database)?;
    // Legacy archives carry per-profile buckets instead of the
    // unscoped core_storage the app reads now; translate the backed-up
    // active profile's buckets so they are usable after the restore
    // (the legacy rows themselves are still restored below).
    if !payload.tables.contains_key("core_storage")
        && let Some(rows) = legacy_core_storage_rows(payload, restore_session_profile)
    {
        payload.tables.insert("core_storage".to_owned(), rows);
    }
    // Legacy archives key integration rows by the local profile;
    // re-key the selected profile's rows to its upstream scope
    // (vault references preserved) so they stay findable. Current-
    // format rows are unchanged.
    normalize_legacy_integration_rows(payload);
    // Without the archive's matching vault credentials, the current
    // signed-in profile row must survive the restore untouched.
    let preserved_profile_row = if restore_session_profile {
        None
    } else {
        let mut rows = transaction
            .query("SELECT value FROM core_storage WHERE key = 'profile'", ())
            .await
            .map_err(|_| BackupError::Database)?;
        let preserved = match rows.next().await.map_err(|_| BackupError::Database)? {
            Some(row) => Some(row.get::<String>(0).map_err(|_| BackupError::Database)?),
            None => None,
        };
        drop(rows);
        preserved
    };
    for table in RESTORE_TABLES.iter().rev() {
        // Archives that predate a table (no `core_storage` rows before
        // the single account scope, no legacy tables in current backups)
        // must not wipe the currently stored rows for it.
        let absent_legacy_table = matches!(
            *table,
            "core_storage" | "local_profiles" | "profile_core_storage"
        ) && !payload.tables.contains_key(*table);
        if absent_legacy_table {
            continue;
        }
        transaction
            .execute(&format!("DELETE FROM {table}"), ())
            .await
            .map_err(|_| BackupError::Database)?;
    }
    for table in RESTORE_TABLES {
        let mut rows = payload.tables.remove(table).unwrap_or_default();
        if table == "download_jobs" {
            // Legacy archives key jobs by the local profile that owned
            // them; the current client reads device-wide jobs only.
            // Keep each job id and credential reference, re-scope the
            // row to the device scope so it stays visible.
            for row in &mut rows {
                if row.len() > 1 {
                    row[1] =
                        serde_json::Value::String(crate::profile_scope::DEFAULT_SCOPE.to_owned());
                }
            }
        }
        if table == "core_storage" && !restore_session_profile {
            rows.retain(|row| row.first().and_then(serde_json::Value::as_str) != Some("profile"));
        }
        restore_table(&transaction, table, rows).await?;
    }
    if let Some(preserved) = preserved_profile_row {
        transaction
            .execute(
                "INSERT INTO core_storage (key, value) VALUES ('profile', ?)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [preserved],
            )
            .await
            .map_err(|_| BackupError::Database)?;
    }
    transaction
        .commit()
        .await
        .map_err(|_| BackupError::Database)?;
    Ok(())
}

fn verify_expected_checksum(
    manifest: &BackupManifestV1,
    expected_checksum: &str,
) -> Result<(), BackupError> {
    if manifest.payload_checksum == expected_checksum {
        Ok(())
    } else {
        Err(BackupError::Integrity)
    }
}

pub fn decrypt_secret_payload(
    encrypted: &[u8],
    passphrase: &str,
) -> Result<Vec<SecretExportEntry>, BackupError> {
    if encrypted.len() < 44 || &encrypted[..4] != b"SNV1" {
        return Err(BackupError::InvalidArchive);
    }
    let salt = &encrypted[4..20];
    let nonce = <&XNonce>::try_from(&encrypted[20..44]).map_err(|_| BackupError::InvalidArchive)?;
    let ciphertext = &encrypted[44..];
    let mut key = derive_key(passphrase, salt)?;
    let cipher = XChaCha20Poly1305::new((&key).into());
    let plaintext = cipher
        .decrypt(nonce, ciphertext)
        .map_err(|_| BackupError::Encryption)?;
    key.fill(0);
    serde_json::from_slice(&plaintext).map_err(|_| BackupError::InvalidArchive)
}

pub async fn read_secret_export(
    path: &Path,
    passphrase: &str,
) -> Result<Vec<SecretExportEntry>, BackupError> {
    let path = path.to_path_buf();
    let passphrase = passphrase.to_owned();
    tokio::task::spawn_blocking(move || read_secret_export_blocking(&path, &passphrase))
        .await
        .map_err(|_| BackupError::WorkerStopped)?
}

fn read_secret_export_blocking(
    path: &Path,
    passphrase: &str,
) -> Result<Vec<SecretExportEntry>, BackupError> {
    let file = File::open(path).map_err(|_| BackupError::Filesystem)?;
    let mut archive = ZipArchive::new(file).map_err(|_| BackupError::InvalidArchive)?;
    let mut encrypted = Vec::new();
    archive
        .by_name("secrets.enc")
        .map_err(|_| BackupError::InvalidArchive)?
        .read_to_end(&mut encrypted)
        .map_err(|_| BackupError::Filesystem)?;
    decrypt_secret_payload(&encrypted, passphrase)
}

async fn export_database() -> Result<DatabasePayload, BackupError> {
    let conn = crate::db::get_conn()
        .await
        .map_err(|_| BackupError::Database)?;
    let mut tables = BTreeMap::new();
    for table in EXPORT_TABLES {
        let columns = table_columns(table);
        let sql = format!("SELECT {} FROM {table}", columns.join(", "));
        let mut cursor = conn
            .query(&sql, ())
            .await
            .map_err(|_| BackupError::Database)?;
        let mut rows = Vec::new();
        while let Some(row) = cursor.next().await.map_err(|_| BackupError::Database)? {
            rows.push(
                (0..columns.len())
                    .map(|index| sql_value(&row, index))
                    .collect(),
            );
        }
        tables.insert(table.to_owned(), rows);
    }
    Ok(DatabasePayload { tables })
}

fn sql_value(row: &turso::Row, index: usize) -> serde_json::Value {
    if let Ok(value) = row.get::<String>(index) {
        serde_json::Value::String(value)
    } else if let Ok(value) = row.get::<i64>(index) {
        serde_json::Value::Number(value.into())
    } else if let Ok(value) = row.get::<f64>(index) {
        serde_json::Number::from_f64(value)
            .map_or(serde_json::Value::Null, serde_json::Value::Number)
    } else {
        serde_json::Value::Null
    }
}

async fn restore_table(
    transaction: &turso::transaction::Transaction<'_>,
    table: &str,
    rows: Vec<Vec<serde_json::Value>>,
) -> Result<(), BackupError> {
    let columns = table_columns(table);
    let placeholders = std::iter::repeat_n("?", columns.len())
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "INSERT INTO {table} ({}) VALUES ({placeholders})",
        columns.join(", ")
    );
    for row in rows {
        let values = row.into_iter().map(json_to_sql).collect::<Vec<_>>();
        transaction
            .execute(&sql, values)
            .await
            .map_err(|_| BackupError::Database)?;
    }
    Ok(())
}

fn json_to_sql(value: serde_json::Value) -> turso::Value {
    match value {
        serde_json::Value::Null => turso::Value::Null,
        serde_json::Value::Bool(value) => turso::Value::Integer(i64::from(value)),
        serde_json::Value::Number(value) => value
            .as_i64()
            .map(turso::Value::Integer)
            .or_else(|| value.as_f64().map(turso::Value::Real))
            .unwrap_or(turso::Value::Null),
        serde_json::Value::String(value) => turso::Value::Text(value),
        value => turso::Value::Text(value.to_string()),
    }
}

fn read_and_validate(path: &Path) -> Result<(BackupManifestV1, DatabasePayload), BackupError> {
    let file = File::open(path).map_err(|_| BackupError::Filesystem)?;
    let mut archive = ZipArchive::new(file).map_err(|_| BackupError::InvalidArchive)?;
    let manifest: BackupManifestV1 = {
        let mut file = archive
            .by_name("manifest.json")
            .map_err(|_| BackupError::InvalidArchive)?;
        serde_json::from_reader(&mut file).map_err(|_| BackupError::InvalidArchive)?
    };
    if manifest.version != BACKUP_VERSION {
        return Err(BackupError::UnsupportedVersion);
    }
    let (payload, checksum) = {
        let file = archive
            .by_name("database.json")
            .map_err(|_| BackupError::InvalidArchive)?;
        let mut reader = HashingReader::new(file);
        let payload =
            serde_json::from_reader(&mut reader).map_err(|_| BackupError::InvalidArchive)?;
        std::io::copy(&mut reader, &mut std::io::sink()).map_err(|_| BackupError::Filesystem)?;
        (payload, reader.finalize().to_hex().to_string())
    };
    if checksum != manifest.payload_checksum {
        return Err(BackupError::Integrity);
    }
    validate_payload(&payload)?;
    Ok((manifest, payload))
}

struct HashingReader<R> {
    inner: R,
    hasher: blake3::Hasher,
}

impl<R> HashingReader<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            hasher: blake3::Hasher::new(),
        }
    }

    fn finalize(self) -> blake3::Hash {
        self.hasher.finalize()
    }
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buffer)?;
        self.hasher.update(&buffer[..read]);
        Ok(read)
    }
}

fn validate_payload(payload: &DatabasePayload) -> Result<(), BackupError> {
    if payload
        .tables
        .keys()
        .any(|table| !RESTORE_TABLES.contains(&table.as_str()))
    {
        return Err(BackupError::InvalidArchive);
    }
    for (table, rows) in &payload.tables {
        let expected = table_columns(table).len();
        if expected == 0 || rows.iter().any(|row| row.len() != expected) {
            return Err(BackupError::InvalidArchive);
        }
    }
    Ok(())
}

/// The selected legacy profile id, but only for legacy archives
/// (those carrying the legacy tables); current-format archives
/// export no legacy-scoped auth credential to translate.
fn archived_legacy_profile_id(payload: &DatabasePayload) -> Option<String> {
    let is_legacy_archive = payload.tables.contains_key("profile_core_storage")
        || payload.tables.contains_key("local_profiles");
    if is_legacy_archive {
        legacy_active_profile_id(payload)
    } else {
        None
    }
}

/// The archived signed-in profile row JSON: the unscoped
/// `core_storage` row when present, otherwise the selected legacy
/// profile's bucket.
fn archived_profile_json(payload: &DatabasePayload) -> Option<String> {
    if let Some(rows) = payload.tables.get("core_storage") {
        let current = rows
            .iter()
            .find(|row| row.first().and_then(serde_json::Value::as_str) == Some("profile"))
            .and_then(|row| row.get(1))
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned);
        if current.is_some() {
            return current;
        }
    }
    let legacy_profile_id = archived_legacy_profile_id(payload)?;
    legacy_profile_bucket_json(payload, &legacy_profile_id)
}

/// Which credential slots the archived profile row actually uses:
/// a slot is vaulted when it holds the vault sentinel placeholder
/// rather than the secret itself (master-account rows have no
/// master key slot at all).
fn archived_profile_slots(payload: &DatabasePayload) -> (bool, bool) {
    let Some(json) = archived_profile_json(payload) else {
        return (false, false);
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&json) else {
        return (false, false);
    };
    (
        value["auth"]["key"].as_str() == Some(core_env::AUTH_VAULT_SENTINEL),
        value["masterKey"].as_str() == Some(core_env::MASTER_KEY_VAULT_SENTINEL),
    )
}

fn preview(manifest: BackupManifestV1, payload: &DatabasePayload) -> RestorePreview {
    let (session_auth_vaulted, session_master_vaulted) = archived_profile_slots(payload);
    RestorePreview {
        download_count: payload.tables.get("download_jobs").map_or(0, Vec::len),
        local_media_count: payload.tables.get("local_media_items").map_or(0, Vec::len),
        session_auth_vaulted,
        session_master_vaulted,
        legacy_profile_id: archived_legacy_profile_id(payload),
        manifest,
    }
}

fn encrypt_secrets(mut export: SecretExport) -> Result<Vec<u8>, BackupError> {
    if export.passphrase.chars().count() < 12 {
        return Err(BackupError::WeakPassphrase);
    }
    let plaintext = serde_json::to_vec(&export.entries).map_err(|_| BackupError::Encryption)?;
    for entry in &mut export.entries {
        entry.value.fill(0);
    }
    let mut salt = [0_u8; 16];
    let mut nonce = [0_u8; 24];
    let mut rng = rand::rng();
    rng.fill_bytes(&mut salt);
    rng.fill_bytes(&mut nonce);
    let mut key = derive_key(&export.passphrase, &salt)?;
    let cipher = XChaCha20Poly1305::new((&key).into());
    let cipher_nonce = XNonce::from(nonce);
    let ciphertext = cipher
        .encrypt(&cipher_nonce, plaintext.as_ref())
        .map_err(|_| BackupError::Encryption)?;
    key.fill(0);
    let mut output = Vec::with_capacity(44 + ciphertext.len());
    output.extend_from_slice(b"SNV1");
    output.extend_from_slice(&salt);
    output.extend_from_slice(&nonce);
    output.extend_from_slice(&ciphertext);
    Ok(output)
}

fn derive_key(passphrase: &str, salt: &[u8]) -> Result<[u8; 32], BackupError> {
    let mut key = [0_u8; 32];
    Argon2::default()
        .hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .map_err(|_| BackupError::Encryption)?;
    Ok(key)
}

fn write_archive_file(
    archive: &mut ZipWriter<File>,
    name: &str,
    bytes: &[u8],
    options: SimpleFileOptions,
) -> Result<(), BackupError> {
    archive
        .start_file(name, options)
        .map_err(|_| BackupError::Filesystem)?;
    archive
        .write_all(bytes)
        .map_err(|_| BackupError::Filesystem)
}

fn table_columns(table: &str) -> &'static [&'static str] {
    match table {
        "local_profiles" => &[
            "id",
            "name",
            "avatar",
            "role",
            "pin_hash",
            "created_at",
            "updated_at",
        ],
        "app_state" | "core_storage" => &["key", "value"],
        "profile_settings" | "profile_core_storage" => &["profile_id", "key", "value"],
        "profile_integrations" => &[
            "profile_id",
            "provider",
            "enabled",
            "credential_ref",
            "metadata_json",
        ],
        "download_jobs" => &[
            "id",
            "profile_id",
            "title",
            "filename",
            "destination",
            "state",
            "source_kind",
            "credential_ref",
            "bytes_downloaded",
            "bytes_total",
            "error_code",
            "created_at",
            "updated_at",
            "completed_at",
        ],
        "local_roots" => &[
            "id",
            "path",
            "enabled",
            "recursive",
            "last_scan_at",
            "last_error",
        ],
        "local_media_items" => &[
            "id",
            "root_id",
            "path",
            "size_bytes",
            "modified_at",
            "fingerprint",
            "media_type",
            "title",
            "season",
            "episode",
            "metadata_json",
        ],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_export_debug_output_redacts_secret_material() {
        let export = SecretExport {
            passphrase: "sensitive passphrase".to_owned(),
            entries: vec![SecretExportEntry {
                credential_ref: "provider/private".to_owned(),
                kind: credential_store::SecretKind::ProviderApiKey,
                value: b"canary-secret".to_vec(),
            }],
        };

        let debug = format!("{export:?} {:?}", export.entries[0]);

        assert!(!debug.contains("sensitive passphrase"));
        assert!(!debug.contains("canary-secret"));
        assert!(!debug.contains("provider/private"));
    }

    #[test]
    fn weak_secret_export_passphrases_are_rejected() {
        assert_eq!(
            encrypt_secrets(SecretExport {
                passphrase: "short".to_owned(),
                entries: Vec::new(),
            }),
            Err(BackupError::WeakPassphrase)
        );
    }

    #[test]
    fn encrypted_secret_payload_round_trips_without_plaintext_leakage() {
        let encrypted = encrypt_secrets(SecretExport {
            passphrase: "correct horse battery staple".to_owned(),
            entries: vec![SecretExportEntry {
                credential_ref: "provider/test".to_owned(),
                kind: credential_store::SecretKind::ProviderApiKey,
                value: b"canary-secret".to_vec(),
            }],
        })
        .expect("encrypt");
        assert!(
            !encrypted
                .windows(13)
                .any(|window| window == b"canary-secret")
        );
        let decrypted =
            decrypt_secret_payload(&encrypted, "correct horse battery staple").expect("decrypt");
        assert_eq!(decrypted[0].value, b"canary-secret");
    }

    #[test]
    fn streaming_checksum_matches_the_original_json() {
        let source = br#"{"tables":{"app_state":[["key","value"]]}}"#;
        let mut reader = HashingReader::new(source.as_slice());
        let _: DatabasePayload = serde_json::from_reader(&mut reader).expect("payload");

        assert_eq!(reader.finalize(), blake3::hash(source));
    }

    #[test]
    fn restore_rejects_a_checksum_other_than_the_previewed_archive() {
        let manifest = BackupManifestV1 {
            version: BACKUP_VERSION,
            application_version: "test".to_owned(),
            created_at: 0,
            includes_secrets: false,
            payload_checksum: "confirmed".to_owned(),
            table_rows: BTreeMap::new(),
        };

        assert_eq!(
            verify_expected_checksum(&manifest, "replacement"),
            Err(BackupError::Integrity)
        );
    }

    async fn open_test_restore_db() -> turso::Connection {
        let db = turso::Builder::new_local(":memory:")
            .build()
            .await
            .expect("open memory db");
        let conn = db.connect().expect("connect");
        conn.execute_batch(
            "CREATE TABLE local_profiles (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                avatar TEXT,
                role TEXT NOT NULL,
                pin_hash TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );
            CREATE TABLE app_state (key TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE core_storage (key TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE profile_settings (profile_id TEXT NOT NULL, key TEXT NOT NULL, value TEXT NOT NULL);
            CREATE TABLE profile_core_storage (profile_id TEXT NOT NULL, key TEXT NOT NULL, value TEXT NOT NULL);
            CREATE TABLE profile_integrations (profile_id TEXT NOT NULL, provider TEXT NOT NULL, enabled INTEGER NOT NULL, credential_ref TEXT, metadata_json TEXT NOT NULL);
            CREATE TABLE download_jobs (id TEXT PRIMARY KEY, profile_id TEXT NOT NULL, title TEXT NOT NULL, filename TEXT NOT NULL, destination TEXT NOT NULL, state TEXT NOT NULL, source_kind TEXT NOT NULL, credential_ref TEXT NOT NULL, bytes_downloaded INTEGER NOT NULL, bytes_total INTEGER, error_code TEXT, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, completed_at INTEGER);
            CREATE TABLE local_roots (id TEXT PRIMARY KEY, path TEXT NOT NULL, enabled INTEGER NOT NULL, recursive INTEGER NOT NULL, last_scan_at INTEGER, last_error TEXT);
            CREATE TABLE local_media_items (id TEXT PRIMARY KEY, root_id TEXT NOT NULL, path TEXT NOT NULL, size_bytes INTEGER NOT NULL, modified_at INTEGER NOT NULL, fingerprint TEXT NOT NULL, media_type TEXT NOT NULL, title TEXT NOT NULL, season INTEGER, episode INTEGER, metadata_json TEXT NOT NULL);",
        )
        .await
        .expect("create schema");
        conn
    }

    #[tokio::test]
    async fn restore_without_core_storage_preserves_current_buckets() {
        let mut conn = open_test_restore_db().await;
        conn.execute(
            "INSERT INTO core_storage (key, value) VALUES ('profile', 'current')",
            (),
        )
        .await
        .expect("seed current bucket");

        // A pre-single-scope backup has no core_storage table payload.
        let mut payload = DatabasePayload {
            tables: BTreeMap::from([(
                "app_state".to_owned(),
                vec![vec![
                    serde_json::json!("active_profile_id"),
                    serde_json::json!("owner"),
                ]],
            )]),
        };

        restore_payload_into_conn(&mut conn, &mut payload, false)
            .await
            .expect("restore payload");

        let mut rows = conn
            .query("SELECT value FROM core_storage WHERE key = 'profile'", ())
            .await
            .expect("query core_storage");
        let value = rows
            .next()
            .await
            .expect("next row")
            .map(|row| row.get::<String>(0).expect("bucket value"));
        assert_eq!(
            value.as_deref(),
            Some("current"),
            "legacy backups must not wipe the stored profile buckets"
        );
    }

    #[tokio::test]
    async fn restore_with_core_storage_replaces_current_buckets() {
        let mut conn = open_test_restore_db().await;
        conn.execute(
            "INSERT INTO core_storage (key, value) VALUES ('profile', 'current')",
            (),
        )
        .await
        .expect("seed current bucket");

        let mut payload = DatabasePayload {
            tables: BTreeMap::from([(
                "core_storage".to_owned(),
                vec![vec![
                    serde_json::json!("profile"),
                    serde_json::json!("restored"),
                ]],
            )]),
        };

        restore_payload_into_conn(&mut conn, &mut payload, true)
            .await
            .expect("restore payload");

        let mut rows = conn
            .query("SELECT value FROM core_storage WHERE key = 'profile'", ())
            .await
            .expect("query core_storage");
        let value = rows
            .next()
            .await
            .expect("next row")
            .map(|row| row.get::<String>(0).expect("bucket value"));
        assert_eq!(value.as_deref(), Some("restored"));
    }

    #[tokio::test]
    async fn restore_legacy_archive_restores_legacy_tables() {
        let mut conn = open_test_restore_db().await;
        conn.execute(
            "INSERT INTO local_profiles (id, name, avatar, role, created_at, updated_at) \
             VALUES ('current', 'Current', 'default', 'owner', 1, 1)",
            (),
        )
        .await
        .expect("seed current legacy profile");
        conn.execute(
            "INSERT INTO profile_core_storage (profile_id, key, value) VALUES ('current', 'profile', 'current')",
            (),
        )
        .await
        .expect("seed current legacy bucket");

        // A pre-migration archive still carries the legacy tables (row
        // values follow `table_columns` order for each table).
        let mut payload = DatabasePayload {
            tables: BTreeMap::from([
                (
                    "local_profiles".to_owned(),
                    vec![vec![
                        serde_json::json!("legacy-1"),
                        serde_json::json!("Legacy"),
                        serde_json::json!("default"),
                        serde_json::json!("owner"),
                        serde_json::json!(null),
                        serde_json::json!(2),
                        serde_json::json!(2),
                    ]],
                ),
                (
                    "profile_core_storage".to_owned(),
                    vec![vec![
                        serde_json::json!("legacy-1"),
                        serde_json::json!("profile"),
                        serde_json::json!("legacy-bucket"),
                    ]],
                ),
            ]),
        };
        restore_payload_into_conn(&mut conn, &mut payload, false)
            .await
            .expect("restore legacy payload");

        let mut rows = conn
            .query("SELECT name FROM local_profiles WHERE id = 'legacy-1'", ())
            .await
            .expect("query legacy profiles");
        let name = rows
            .next()
            .await
            .expect("next row")
            .map(|row| row.get::<String>(0).expect("profile name"));
        assert_eq!(
            name.as_deref(),
            Some("Legacy"),
            "legacy archives restore their local profile rows"
        );
        drop(rows);
        let mut rows = conn
            .query(
                "SELECT value FROM profile_core_storage WHERE key = 'profile'",
                (),
            )
            .await
            .expect("query legacy buckets");
        let value = rows
            .next()
            .await
            .expect("next row")
            .map(|row| row.get::<String>(0).expect("bucket value"));
        assert_eq!(
            value.as_deref(),
            Some("legacy-bucket"),
            "legacy archives restore their profile core storage rows"
        );
    }

    #[tokio::test]
    async fn restore_legacy_download_jobs_are_rescoped_to_device_scope() {
        let mut conn = open_test_restore_db().await;

        let mut payload = DatabasePayload {
            tables: BTreeMap::from([(
                "download_jobs".to_owned(),
                vec![vec![
                    serde_json::json!("job-1"),
                    serde_json::json!("legacy-profile-1"),
                    serde_json::json!("Title"),
                    serde_json::json!("title.mkv"),
                    serde_json::json!("/tmp/title.mkv"),
                    serde_json::json!("queued"),
                    serde_json::json!("direct-http"),
                    serde_json::json!("download/legacy-profile-1/job-1"),
                    serde_json::json!(0),
                    serde_json::json!(null),
                    serde_json::json!(null),
                    serde_json::json!(1),
                    serde_json::json!(1),
                    serde_json::json!(null),
                ]],
            )]),
        };
        restore_payload_into_conn(&mut conn, &mut payload, false)
            .await
            .expect("restore legacy download payload");

        let mut rows = conn
            .query(
                "SELECT profile_id, credential_ref FROM download_jobs WHERE id = 'job-1'",
                (),
            )
            .await
            .expect("query restored job");
        let restored = rows
            .next()
            .await
            .expect("next row")
            .map(|row| {
                (
                    row.get::<String>(0).expect("job scope"),
                    row.get::<String>(1).expect("credential ref"),
                )
            })
            .expect("job row present");
        assert_eq!(
            restored,
            (
                crate::profile_scope::DEFAULT_SCOPE.to_owned(),
                "download/legacy-profile-1/job-1".to_owned()
            ),
            "legacy jobs land in the device scope keeping id and credential reference"
        );
    }

    #[tokio::test]
    async fn restore_without_session_credentials_preserves_current_profile_row() {
        let mut conn = open_test_restore_db().await;
        conn.execute_batch(
            "INSERT INTO core_storage (key, value) VALUES ('profile', 'current-profile');
             INSERT INTO core_storage (key, value) VALUES ('other', 'current-other');",
        )
        .await
        .expect("seed current buckets");

        let mut payload = DatabasePayload {
            tables: BTreeMap::from([(
                "core_storage".to_owned(),
                vec![
                    vec![
                        serde_json::json!("profile"),
                        serde_json::json!("archived-profile"),
                    ],
                    vec![
                        serde_json::json!("other"),
                        serde_json::json!("archived-other"),
                    ],
                ],
            )]),
        };
        restore_payload_into_conn(&mut conn, &mut payload, false)
            .await
            .expect("restore credential-free payload");

        let mut rows = conn
            .query("SELECT key, value FROM core_storage ORDER BY key", ())
            .await
            .expect("query restored buckets");
        let mut restored = Vec::new();
        while let Some(row) = rows.next().await.expect("next row") {
            restored.push((
                row.get::<String>(0).expect("bucket key"),
                row.get::<String>(1).expect("bucket value"),
            ));
        }
        assert_eq!(
            restored,
            vec![
                ("other".to_owned(), "archived-other".to_owned()),
                ("profile".to_owned(), "current-profile".to_owned()),
            ],
            "non-session buckets restore while the signed-in profile row is preserved"
        );
    }

    #[tokio::test]
    async fn restore_without_session_credentials_drops_archived_profile_without_current() {
        let mut conn = open_test_restore_db().await;

        let mut payload = DatabasePayload {
            tables: BTreeMap::from([(
                "core_storage".to_owned(),
                vec![vec![
                    serde_json::json!("profile"),
                    serde_json::json!("archived-profile"),
                ]],
            )]),
        };
        restore_payload_into_conn(&mut conn, &mut payload, false)
            .await
            .expect("restore credential-free payload");

        let mut rows = conn
            .query("SELECT value FROM core_storage WHERE key = 'profile'", ())
            .await
            .expect("query profile bucket");
        assert!(
            rows.next().await.expect("next row").is_none(),
            "an archived signed-in row without matching credentials is not installed"
        );
    }

    fn legacy_archive_payload() -> DatabasePayload {
        DatabasePayload {
            tables: BTreeMap::from([
                (
                    "app_state".to_owned(),
                    vec![vec![
                        serde_json::json!("active_profile_id"),
                        serde_json::json!("legacy-1"),
                    ]],
                ),
                (
                    "local_profiles".to_owned(),
                    vec![vec![
                        serde_json::json!("legacy-1"),
                        serde_json::json!("Legacy"),
                        serde_json::json!("default"),
                        serde_json::json!("owner"),
                        serde_json::json!(null),
                        serde_json::json!(2),
                        serde_json::json!(2),
                    ]],
                ),
                (
                    "profile_core_storage".to_owned(),
                    vec![
                        vec![
                            serde_json::json!("legacy-1"),
                            serde_json::json!("profile"),
                            serde_json::json!("legacy-profile-json"),
                        ],
                        vec![
                            serde_json::json!("legacy-1"),
                            serde_json::json!("library"),
                            serde_json::json!("legacy-library"),
                        ],
                        vec![
                            serde_json::json!("legacy-2"),
                            serde_json::json!("library"),
                            serde_json::json!("other-library"),
                        ],
                    ],
                ),
            ]),
        }
    }

    async fn query_core_storage_rows(conn: &turso::Connection) -> Vec<(String, String)> {
        let mut rows = conn
            .query("SELECT key, value FROM core_storage ORDER BY key", ())
            .await
            .expect("query core_storage");
        let mut restored = Vec::new();
        while let Some(row) = rows.next().await.expect("next row") {
            restored.push((
                row.get::<String>(0).expect("bucket key"),
                row.get::<String>(1).expect("bucket value"),
            ));
        }
        restored
    }

    #[tokio::test]
    async fn restore_legacy_archive_translates_active_buckets_without_session() {
        let mut conn = open_test_restore_db().await;
        let mut payload = legacy_archive_payload();
        restore_payload_into_conn(&mut conn, &mut payload, false)
            .await
            .expect("restore legacy payload without session credentials");

        assert_eq!(
            query_core_storage_rows(&conn).await,
            vec![("library".to_owned(), "legacy-library".to_owned())],
            "the active legacy profile's non-session buckets land in the storage the app reads"
        );
        let mut rows = conn
            .query(
                "SELECT value FROM profile_core_storage \
                 WHERE profile_id = 'legacy-1' AND key = 'profile'",
                (),
            )
            .await
            .expect("query retained legacy bucket");
        let retained = rows
            .next()
            .await
            .expect("next row")
            .map(|row| row.get::<String>(0).expect("bucket value"));
        assert_eq!(
            retained.as_deref(),
            Some("legacy-profile-json"),
            "the legacy rows themselves are retained"
        );
    }

    #[tokio::test]
    async fn restore_legacy_archive_translates_profile_bucket_with_session() {
        let mut conn = open_test_restore_db().await;
        let mut payload = legacy_archive_payload();
        restore_payload_into_conn(&mut conn, &mut payload, true)
            .await
            .expect("restore legacy payload with session credentials");

        assert_eq!(
            query_core_storage_rows(&conn).await,
            vec![
                ("library".to_owned(), "legacy-library".to_owned()),
                ("profile".to_owned(), "legacy-profile-json".to_owned()),
            ],
            "with matching credentials the profile bucket translates too"
        );
    }

    #[tokio::test]
    async fn restore_current_archive_preserves_legacy_tables() {
        let mut conn = open_test_restore_db().await;
        conn.execute(
            "INSERT INTO local_profiles (id, name, avatar, role, created_at, updated_at) \
             VALUES ('current', 'Current', 'default', 'owner', 1, 1)",
            (),
        )
        .await
        .expect("seed current legacy profile");

        // Current backups no longer export the legacy tables; restoring
        // one must leave the stored legacy rows untouched.
        let mut payload = DatabasePayload {
            tables: BTreeMap::from([(
                "app_state".to_owned(),
                vec![vec![serde_json::json!("key"), serde_json::json!("value")]],
            )]),
        };
        restore_payload_into_conn(&mut conn, &mut payload, false)
            .await
            .expect("restore current payload");

        let mut rows = conn
            .query("SELECT name FROM local_profiles WHERE id = 'current'", ())
            .await
            .expect("query legacy profiles");
        let name = rows
            .next()
            .await
            .expect("next row")
            .map(|row| row.get::<String>(0).expect("profile name"));
        assert_eq!(
            name.as_deref(),
            Some("Current"),
            "current archives must not wipe the legacy tables they no longer export"
        );
    }

    async fn query_integration_rows(conn: &turso::Connection) -> Vec<(String, String, String)> {
        let mut rows = conn
            .query(
                "SELECT profile_id, provider, credential_ref FROM profile_integrations \
                 ORDER BY profile_id, provider",
                (),
            )
            .await
            .expect("query restored integrations");
        let mut restored = Vec::new();
        while let Some(row) = rows.next().await.expect("next row") {
            restored.push((
                row.get::<String>(0).expect("scope"),
                row.get::<String>(1).expect("provider"),
                row.get::<String>(2).expect("credential ref"),
            ));
        }
        restored
    }

    #[tokio::test]
    async fn restore_legacy_archive_normalizes_selected_profile_integrations() {
        let mut conn = open_test_restore_db().await;
        let mut payload = legacy_archive_payload();
        // Give the selected legacy profile a signed-in upstream id.
        if let Some(rows) = payload.tables.get_mut("profile_core_storage") {
            for row in rows {
                if row.first().and_then(serde_json::Value::as_str) == Some("legacy-1")
                    && row.get(1).and_then(serde_json::Value::as_str) == Some("profile")
                {
                    row[2] = serde_json::json!(
                        r#"{"auth":{"user":{"_id":"upstream-1"},"key":"__STREMIO_NATIVE_OS_VAULT__"}}"#
                    );
                }
            }
        }
        payload.tables.insert(
            "profile_integrations".to_owned(),
            vec![
                vec![
                    serde_json::json!("legacy-1"),
                    serde_json::json!("debrid:real-debrid"),
                    serde_json::json!(1),
                    serde_json::json!("debrid/legacy-1/real-debrid"),
                    serde_json::json!("{}"),
                ],
                vec![
                    serde_json::json!("legacy-2"),
                    serde_json::json!("metadata:tmdb"),
                    serde_json::json!(1),
                    serde_json::json!("metadata/legacy-2/tmdb"),
                    serde_json::json!("{}"),
                ],
            ],
        );

        restore_payload_into_conn(&mut conn, &mut payload, false)
            .await
            .expect("restore legacy payload with integrations");

        assert_eq!(
            query_integration_rows(&conn).await,
            vec![
                (
                    "legacy-2".to_owned(),
                    "metadata:tmdb".to_owned(),
                    "metadata/legacy-2/tmdb".to_owned()
                ),
                (
                    "upstream-1".to_owned(),
                    "debrid:real-debrid".to_owned(),
                    "debrid/legacy-1/real-debrid".to_owned()
                ),
            ],
            "only the selected legacy profile's rows move to the upstream scope, references preserved"
        );
    }

    #[tokio::test]
    async fn restore_current_archive_leaves_integration_scopes_unchanged() {
        let mut conn = open_test_restore_db().await;
        let mut payload = DatabasePayload {
            tables: BTreeMap::from([(
                "profile_integrations".to_owned(),
                vec![vec![
                    serde_json::json!("upstream-1"),
                    serde_json::json!("debrid:real-debrid"),
                    serde_json::json!(1),
                    serde_json::json!("debrid/upstream-1/real-debrid"),
                    serde_json::json!("{}"),
                ]],
            )]),
        };

        restore_payload_into_conn(&mut conn, &mut payload, false)
            .await
            .expect("restore current payload with integrations");

        assert_eq!(
            query_integration_rows(&conn).await,
            vec![(
                "upstream-1".to_owned(),
                "debrid:real-debrid".to_owned(),
                "debrid/upstream-1/real-debrid".to_owned()
            )],
            "current-format integration rows restore unchanged"
        );
    }

    #[test]
    fn archived_profile_slots_reflect_vaulted_credentials() {
        let current = DatabasePayload {
            tables: BTreeMap::from([(
                "core_storage".to_owned(),
                vec![vec![
                    serde_json::json!("profile"),
                    serde_json::json!(r#"{"auth":{"key":"__STREMIO_NATIVE_OS_VAULT__"}}"#),
                ]],
            )]),
        };
        assert_eq!(
            archived_profile_slots(&current),
            (true, false),
            "a master-account row vaults only its auth key"
        );
        assert_eq!(archived_legacy_profile_id(&current), None);

        let sub_profile = DatabasePayload {
            tables: BTreeMap::from([(
                "core_storage".to_owned(),
                vec![vec![
                    serde_json::json!("profile"),
                    serde_json::json!(
                        r#"{"auth":{"key":"__STREMIO_NATIVE_OS_VAULT__"},"masterKey":"__STREMIO_NATIVE_OS_VAULT_MASTER__"}"#
                    ),
                ]],
            )]),
        };
        assert_eq!(
            archived_profile_slots(&sub_profile),
            (true, true),
            "a sub-profile row vaults auth and master keys"
        );

        let mut legacy = legacy_archive_payload();
        if let Some(rows) = legacy.tables.get_mut("profile_core_storage") {
            for row in rows {
                if row.first().and_then(serde_json::Value::as_str) == Some("legacy-1")
                    && row.get(1).and_then(serde_json::Value::as_str) == Some("profile")
                {
                    row[2] = serde_json::json!(
                        r#"{"auth":{"key":"__STREMIO_NATIVE_OS_VAULT__"},"masterKey":"plaintext"}"#
                    );
                }
            }
        }
        assert_eq!(archived_profile_slots(&legacy), (true, false));
        assert_eq!(
            archived_legacy_profile_id(&legacy).as_deref(),
            Some("legacy-1")
        );
    }
}
