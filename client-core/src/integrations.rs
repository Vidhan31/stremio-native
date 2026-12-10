use std::sync::{Arc, OnceLock};

use credential_store::{CredentialError, CredentialRef, CredentialStore, SecretKind, SecretValue};
use debrid::{AccountStatus, DebridProvider, HttpDebridProvider, ProviderKind};
use media_integrations::{HttpMetadataProvider, MetadataProvider};
use stremio_core::{models::player::Selected, types::resource::StreamSource};

static STORE: OnceLock<Arc<dyn CredentialStore>> = OnceLock::new();

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum IntegrationError {
    #[error("credential operation failed: {0}")]
    Credential(#[from] CredentialError),
    #[error("integration database operation failed")]
    Database,
    #[error("provider connection test failed: {0}")]
    Provider(#[from] debrid::DebridError),
    #[error("metadata provider failed: {0}")]
    Metadata(#[from] media_integrations::ProviderError),
    #[error("notification configuration is invalid")]
    InvalidNotification,
    #[error("notification delivery failed")]
    NotificationDelivery,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotificationKind {
    Webhook,
    Telegram,
}

#[derive(serde::Deserialize, serde::Serialize)]
struct NotificationCredential {
    endpoint: String,
    token: Option<String>,
    chat_id: Option<String>,
}

fn build_notification_credential(
    kind: NotificationKind,
    endpoint: &str,
    token: Option<&str>,
    chat_id: Option<&str>,
) -> Result<NotificationCredential, IntegrationError> {
    let endpoint_url =
        url::Url::parse(endpoint).map_err(|_| IntegrationError::InvalidNotification)?;
    if endpoint_url.scheme() != "https" {
        return Err(IntegrationError::InvalidNotification);
    }
    if kind == NotificationKind::Telegram
        && (token.is_none_or(str::is_empty) || chat_id.is_none_or(str::is_empty))
    {
        return Err(IntegrationError::InvalidNotification);
    }
    Ok(NotificationCredential {
        endpoint: endpoint.to_owned(),
        token: token.map(ToOwned::to_owned),
        chat_id: chat_id.map(ToOwned::to_owned),
    })
}

async fn deliver_notification(
    kind: NotificationKind,
    credential: &NotificationCredential,
    message: &str,
) -> Result<(), IntegrationError> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .map_err(|_| IntegrationError::NotificationDelivery)?;
    let request = match kind {
        NotificationKind::Webhook => client
            .post(&credential.endpoint)
            .json(&serde_json::json!({ "message": message })),
        NotificationKind::Telegram => {
            let token = credential
                .token
                .as_deref()
                .ok_or(IntegrationError::InvalidNotification)?;
            let chat_id = credential
                .chat_id
                .as_deref()
                .ok_or(IntegrationError::InvalidNotification)?;
            let mut endpoint = url::Url::parse(&credential.endpoint)
                .map_err(|_| IntegrationError::InvalidNotification)?;
            endpoint.set_path(&format!(
                "{}/bot{token}/sendMessage",
                endpoint.path().trim_end_matches('/')
            ));
            client
                .post(endpoint)
                .json(&serde_json::json!({ "chat_id": chat_id, "text": message }))
        }
    };
    let response = request
        .send()
        .await
        .map_err(|_| IntegrationError::NotificationDelivery)?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(IntegrationError::NotificationDelivery)
    }
}

pub async fn test_notification(
    kind: NotificationKind,
    endpoint: &str,
    token: Option<&str>,
    chat_id: Option<&str>,
    message: &str,
) -> Result<(), IntegrationError> {
    let credential = build_notification_credential(kind, endpoint, token, chat_id)?;
    deliver_notification(kind, &credential, message).await
}

pub async fn configure_notification(
    scope_id: &str,
    kind: NotificationKind,
    endpoint: &str,
    token: Option<&str>,
    chat_id: Option<&str>,
) -> Result<(), IntegrationError> {
    let credential = build_notification_credential(kind, endpoint, token, chat_id)?;
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    let reference = notification_reference(scope_id, kind)?;
    let value =
        serde_json::to_vec(&credential).map_err(|_| IntegrationError::InvalidNotification)?;
    store
        .put(
            &reference,
            SecretKind::WebhookCredential,
            SecretValue::new(value),
        )
        .await?;
    let conn = crate::db::get_conn()
        .await
        .map_err(|_| IntegrationError::Database)?;
    conn.execute(
        "INSERT INTO profile_integrations(
            profile_id, provider, enabled, credential_ref, metadata_json
         ) VALUES (?, ?, 1, ?, '{}')
         ON CONFLICT(profile_id, provider) DO UPDATE SET
            enabled = 1, credential_ref = excluded.credential_ref",
        (scope_id, notification_db_name(kind), reference.expose_id()),
    )
    .await
    .map_err(|_| IntegrationError::Database)?;
    Ok(())
}

pub async fn send_notification(
    scope_id: &str,
    kind: NotificationKind,
    message: &str,
) -> Result<(), IntegrationError> {
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    let reference = notification_reference(scope_id, kind)?;
    let secret = store.get(&reference).await?;
    let credential: NotificationCredential = serde_json::from_slice(secret.expose())
        .map_err(|_| IntegrationError::InvalidNotification)?;
    deliver_notification(kind, &credential, message).await
}

pub async fn disconnect_notification(
    scope_id: &str,
    kind: NotificationKind,
) -> Result<(), IntegrationError> {
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    let reference = notification_reference(scope_id, kind)?;
    match store.delete(&reference).await {
        Ok(()) | Err(CredentialError::Missing) => {}
        Err(error) => return Err(error.into()),
    }
    let conn = crate::db::get_conn()
        .await
        .map_err(|_| IntegrationError::Database)?;
    conn.execute(
        "UPDATE profile_integrations SET enabled = 0 WHERE profile_id = ? AND provider = ?",
        (scope_id, notification_db_name(kind)),
    )
    .await
    .map_err(|_| IntegrationError::Database)?;
    Ok(())
}

fn notification_reference(
    scope_id: &str,
    kind: NotificationKind,
) -> Result<CredentialRef, CredentialError> {
    CredentialRef::new(format!(
        "notification/{scope_id}/{}",
        notification_db_name(kind)
    ))
}

const fn notification_db_name(kind: NotificationKind) -> &'static str {
    match kind {
        NotificationKind::Webhook => "webhook",
        NotificationKind::Telegram => "telegram",
    }
}

pub fn install(store: Arc<dyn CredentialStore>) {
    let _ = STORE.set(store);
}

pub async fn exportable_secrets() -> Result<Vec<(String, SecretKind, Vec<u8>)>, IntegrationError> {
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    let conn = crate::db::get_conn()
        .await
        .map_err(|_| IntegrationError::Database)?;
    let mut references = Vec::<(String, SecretKind)>::new();
    references.push((
        CredentialRef::stremio_auth_account().expose_id().to_owned(),
        SecretKind::StremioAuth,
    ));
    references.push((
        CredentialRef::stremio_master_key().expose_id().to_owned(),
        SecretKind::StremioAuth,
    ));
    let mut integration_rows = conn
        .query(
            "SELECT credential_ref, provider FROM profile_integrations
             WHERE enabled = 1 AND credential_ref IS NOT NULL",
            (),
        )
        .await
        .map_err(|_| IntegrationError::Database)?;
    while let Some(row) = integration_rows
        .next()
        .await
        .map_err(|_| IntegrationError::Database)?
    {
        let reference = row
            .get::<String>(0)
            .map_err(|_| IntegrationError::Database)?;
        let provider = row
            .get::<String>(1)
            .map_err(|_| IntegrationError::Database)?;
        let kind = if provider.starts_with("debrid:") {
            SecretKind::DebridCredential
        } else if matches!(provider.as_str(), "webhook" | "telegram") {
            SecretKind::WebhookCredential
        } else {
            SecretKind::ProviderApiKey
        };
        references.push((reference, kind));
    }
    drop(integration_rows);
    let mut downloads = conn
        .query("SELECT credential_ref FROM download_jobs", ())
        .await
        .map_err(|_| IntegrationError::Database)?;
    while let Some(row) = downloads
        .next()
        .await
        .map_err(|_| IntegrationError::Database)?
    {
        references.push((
            row.get::<String>(0)
                .map_err(|_| IntegrationError::Database)?,
            SecretKind::DownloadSource,
        ));
    }
    drop(downloads);
    drop(conn);
    references.sort_by(|left, right| left.0.cmp(&right.0));
    references.dedup_by(|left, right| left.0 == right.0);
    let mut secrets = Vec::new();
    for (reference, kind) in references {
        let reference_value = CredentialRef::new(reference.clone())?;
        match store.get(&reference_value).await {
            Ok(value) => secrets.push((reference, kind, value.into_bytes())),
            Err(CredentialError::Missing) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(secrets)
}

/// Whether the entries carry the vault credentials for the slots
/// the archived signed-in profile row actually uses. A master-
/// account row vaults only its auth key (no master key exists to
/// require); a sub-profile row vaults both. Legacy archives exported
/// the auth credential under `stremio-auth/<legacy-profile-id>`
/// instead of the fixed account reference, which counts here for
/// the selected legacy profile. A row using no vault slot (guest)
/// never replaces the current session.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "auth_vaulted and master_vaulted are independent slots of the archived profile row"
)]
pub fn secret_entries_satisfy_archived_profile(
    entries: &[crate::backup::SecretExportEntry],
    auth_vaulted: bool,
    master_vaulted: bool,
    legacy_profile_id: Option<&str>,
) -> bool {
    if !auth_vaulted && !master_vaulted {
        return false;
    }
    let auth_credential = CredentialRef::stremio_auth_account();
    let auth_ref = auth_credential.expose_id();
    let legacy_auth_ref = legacy_profile_id.map(|id| format!("stremio-auth/{id}"));
    let has_auth = entries.iter().any(|entry| {
        entry.credential_ref == auth_ref
            || legacy_auth_ref.as_deref() == Some(entry.credential_ref.as_str())
    });
    let master_credential = CredentialRef::stremio_master_key();
    let master_ref = master_credential.expose_id();
    let has_master = entries
        .iter()
        .any(|entry| entry.credential_ref == master_ref);
    (!auth_vaulted || has_auth) && (!master_vaulted || has_master)
}

/// Whether a vault entry belongs to the signed-in session itself
/// (account auth or master key, live or staged, current or legacy
/// per-profile form) rather than to a provider integration.
fn is_session_credential_ref(reference: &str) -> bool {
    reference.starts_with("stremio-auth/") || reference.starts_with("stremio-master-key/")
}

/// Aligns session credentials with the archived profile row's
/// restore decision before they are written to the vault:
///
/// - when the profile row is excluded, its session credentials are
///   excluded too, so the preserved current row stays bound to the
///   destination's own credentials;
/// - when it is restored from a legacy archive, the matching
///   legacy auth credential (`stremio-auth/<legacy-profile-id>`) is
///   translated into the fixed account binding the current profile
///   row reads (an account entry already present wins).
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "restore_session_profile selects whether session credentials follow the archived row"
)]
pub fn prepare_restored_session_credentials(
    entries: &mut Vec<crate::backup::SecretExportEntry>,
    restore_session_profile: bool,
    legacy_profile_id: Option<&str>,
) {
    if !restore_session_profile {
        entries.retain(|entry| !is_session_credential_ref(&entry.credential_ref));
        return;
    }
    let Some(legacy_profile_id) = legacy_profile_id else {
        return;
    };
    let legacy_ref = format!("stremio-auth/{legacy_profile_id}");
    let account_ref = CredentialRef::stremio_auth_account().expose_id().to_owned();
    if entries
        .iter()
        .any(|entry| entry.credential_ref == account_ref)
    {
        entries.retain(|entry| entry.credential_ref != legacy_ref);
        return;
    }
    for entry in entries.iter_mut() {
        if entry.credential_ref == legacy_ref {
            entry.credential_ref.clone_from(&account_ref);
        }
    }
}

pub async fn restore_secrets(
    entries: Vec<crate::backup::SecretExportEntry>,
) -> Result<(), IntegrationError> {
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    for mut entry in entries {
        // A debrid credential entry may only land on a debrid
        // provider reference (computed scope reference or the legacy
        // single-segment scope form the scope migration preserved);
        // anything else could overwrite another provider's — or the
        // account's — vault entry.
        if entry.kind == SecretKind::DebridCredential
            && !is_debrid_provider_reference(&entry.credential_ref)
        {
            return Err(CredentialError::InvalidReference.into());
        }
        let reference = CredentialRef::new(entry.credential_ref)?;
        let value = std::mem::take(&mut entry.value);
        store
            .put(&reference, entry.kind, SecretValue::new(value))
            .await?;
    }
    Ok(())
}

/// Whether `reference` is the computed scope reference for
/// `provider`, or a legacy reference proven to belong to that
/// provider. The legacy form is `debrid/<scope>/<provider-short>`
/// with exactly one scope segment: migration 5 re-keyed legacy
/// integration rows to the upstream scope while preserving their
/// vault references, which the pre-migration code had built as
/// `debrid/<legacy-local-profile-id>/<provider-short>`.
fn debrid_reference_belongs_to_provider(
    reference: &str,
    computed: &CredentialRef,
    provider: ProviderKind,
) -> bool {
    if reference == computed.expose_id() {
        return true;
    }
    let short = provider_db_name(provider).trim_start_matches("debrid:");
    let mut parts = reference.split('/');
    matches!(
        (parts.next(), parts.next(), parts.next(), parts.next()),
        (Some("debrid"), Some(scope), Some(name), None)
            if !scope.is_empty() && name == short
    )
}

/// Whether `reference` has the debrid provider-reference shape for
/// any known provider (computed or legacy scope form; see
/// [`debrid_reference_belongs_to_provider`]).
fn is_debrid_provider_reference(reference: &str) -> bool {
    ProviderKind::ALL.iter().any(|provider| {
        let short = provider_db_name(*provider).trim_start_matches("debrid:");
        let mut parts = reference.split('/');
        matches!(
            (parts.next(), parts.next(), parts.next(), parts.next()),
            (Some("debrid"), Some(scope), Some(name), None)
                if !scope.is_empty() && name == short
        )
    })
}

/// The vault reference currently stored on a provider's integration
/// row, if any and if it belongs to that provider. Migrated rows can
/// point at a legacy-scoped reference that differs from the computed
/// scope reference; a stored reference belonging to another provider
/// is never treated as this provider's to replace or delete.
async fn stored_credential_ref(
    scope_id: &str,
    provider: ProviderKind,
) -> Result<Option<CredentialRef>, IntegrationError> {
    let computed = debrid_reference(scope_id, provider)?;
    let conn = crate::db::get_conn()
        .await
        .map_err(|_| IntegrationError::Database)?;
    let mut rows = conn
        .query(
            "SELECT credential_ref FROM profile_integrations
              WHERE profile_id = ? AND provider = ?",
            (scope_id, provider_db_name(provider)),
        )
        .await
        .map_err(|_| IntegrationError::Database)?;
    let stored = match rows.next().await.map_err(|_| IntegrationError::Database)? {
        Some(row) => row
            .get::<Option<String>>(0)
            .map_err(|_| IntegrationError::Database)?
            .and_then(|value| CredentialRef::new(value).ok())
            .filter(|reference| {
                debrid_reference_belongs_to_provider(reference.expose_id(), &computed, provider)
            }),
        None => None,
    };
    drop(rows);
    Ok(stored)
}

pub async fn configure_debrid(
    scope_id: &str,
    provider: ProviderKind,
    api_key: &str,
) -> Result<AccountStatus, IntegrationError> {
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    let reference = debrid_reference(scope_id, provider)?;
    let replaced_reference = stored_credential_ref(scope_id, provider).await?;
    store
        .put(
            &reference,
            SecretKind::DebridCredential,
            SecretValue::new(api_key.as_bytes().to_vec()),
        )
        .await?;
    debrid::invalidate_availability_cache();
    let client = HttpDebridProvider::new(provider, reference.clone(), Arc::clone(store))?;
    let status = match client.account_status().await {
        Ok(status) => status,
        Err(error) => {
            let _ = store.delete(&reference).await;
            return Err(error.into());
        }
    };
    let metadata = serde_json::to_string(&status).map_err(|_| IntegrationError::Database)?;
    persist_integration(scope_id, provider, true, Some(&reference), &metadata).await?;
    // The row now points at the scope reference; drop a distinct
    // migrated reference it replaced so no stale secret survives.
    if let Some(replaced) = replaced_reference
        && replaced != reference
        && let Err(error) = store.delete(&replaced).await
        && !matches!(error, CredentialError::Missing)
    {
        tracing::warn!(%error, "could not delete the replaced debrid credential");
    }
    Ok(status)
}

pub async fn configure_metadata_provider(
    scope_id: &str,
    provider: media_integrations::ProviderKind,
    api_key: &str,
) -> Result<(), IntegrationError> {
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    let reference = metadata_reference(scope_id, provider)?;
    if api_key.trim().is_empty() {
        return Err(IntegrationError::InvalidNotification);
    }
    let previous = store.get(&reference).await.ok();
    store
        .put(
            &reference,
            SecretKind::ProviderApiKey,
            SecretValue::new(api_key.as_bytes().to_vec()),
        )
        .await?;
    media_integrations::invalidate_response_cache();
    let provider_client =
        HttpMetadataProvider::new(provider, Some(reference.clone()), Arc::clone(store))?;
    let validation_id = match provider {
        media_integrations::ProviderKind::Fanart => "278",
        _ => "tt0111161",
    };
    if let Err(error) = provider_client.enrich(validation_id).await {
        if let Some(previous) = previous {
            let _ = store
                .put(&reference, SecretKind::ProviderApiKey, previous)
                .await;
        } else {
            let _ = store.delete(&reference).await;
        }
        return Err(error.into());
    }
    let conn = crate::db::get_conn()
        .await
        .map_err(|_| IntegrationError::Database)?;
    conn.execute(
        "INSERT INTO profile_integrations(profile_id, provider, enabled, credential_ref, metadata_json)
         VALUES (?, ?, 1, ?, '{}')
         ON CONFLICT(profile_id, provider) DO UPDATE SET
            enabled = 1, credential_ref = excluded.credential_ref",
        (
            scope_id,
            metadata_db_name(provider),
            reference.expose_id(),
        ),
    )
    .await
    .map_err(|_| IntegrationError::Database)?;
    Ok(())
}

pub async fn configured_integration_names(scope_id: &str) -> Result<Vec<String>, IntegrationError> {
    let conn = crate::db::get_conn()
        .await
        .map_err(|_| IntegrationError::Database)?;
    let mut rows = conn
        .query(
            "SELECT provider FROM profile_integrations
             WHERE profile_id = ? AND enabled = 1
             ORDER BY provider",
            [scope_id],
        )
        .await
        .map_err(|_| IntegrationError::Database)?;
    let mut names = Vec::new();
    while let Some(row) = rows.next().await.map_err(|_| IntegrationError::Database)? {
        let provider = row
            .get::<String>(0)
            .map_err(|_| IntegrationError::Database)?;
        let display = match provider.as_str() {
            "debrid:real-debrid" => "Real-Debrid",
            "debrid:all-debrid" => "AllDebrid",
            "debrid:premiumize" => "Premiumize",
            "debrid:debrid-link" => "Debrid-Link",
            "debrid:torbox" => "TorBox",
            "metadata:tmdb" => "TMDB",
            "metadata:omdb" => "OMDb",
            "metadata:mdblist" => "MDBList",
            "metadata:fanart" => "Fanart.tv",
            "metadata:rpdb" => "RPDB",
            "webhook" => "Webhook",
            "telegram" => "Telegram",
            _ => continue,
        };
        names.push(display.to_owned());
    }
    Ok(names)
}

pub async fn disconnect_metadata_provider(
    scope_id: &str,
    provider: media_integrations::ProviderKind,
) -> Result<(), IntegrationError> {
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    let reference = metadata_reference(scope_id, provider)?;
    match store.delete(&reference).await {
        Ok(()) | Err(CredentialError::Missing) => {}
        Err(error) => return Err(error.into()),
    }
    media_integrations::invalidate_response_cache();
    let conn = crate::db::get_conn()
        .await
        .map_err(|_| IntegrationError::Database)?;
    conn.execute(
        "UPDATE profile_integrations SET enabled = 0 WHERE profile_id = ? AND provider = ?",
        (scope_id, metadata_db_name(provider)),
    )
    .await
    .map_err(|_| IntegrationError::Database)?;
    Ok(())
}

pub async fn enabled_metadata_providers(
    scope_id: &str,
) -> Result<Vec<Arc<dyn MetadataProvider>>, IntegrationError> {
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    let conn = crate::db::get_conn()
        .await
        .map_err(|_| IntegrationError::Database)?;
    let mut rows = conn
        .query(
            "SELECT provider, credential_ref FROM profile_integrations
             WHERE profile_id = ? AND enabled = 1 AND provider LIKE 'metadata:%'",
            [scope_id],
        )
        .await
        .map_err(|_| IntegrationError::Database)?;
    let mut providers = Vec::<Arc<dyn MetadataProvider>>::new();
    while let Some(row) = rows.next().await.map_err(|_| IntegrationError::Database)? {
        let name = row
            .get::<String>(0)
            .map_err(|_| IntegrationError::Database)?;
        let reference = row
            .get::<Option<String>>(1)
            .map_err(|_| IntegrationError::Database)?
            .map(CredentialRef::new)
            .transpose()?;
        let Some(provider) = metadata_provider_from_db(&name) else {
            continue;
        };
        providers.push(Arc::new(HttpMetadataProvider::new(
            provider,
            reference,
            Arc::clone(store),
        )?));
    }
    for provider in [
        media_integrations::ProviderKind::Kitsu,
        media_integrations::ProviderKind::AniZip,
    ] {
        providers.push(Arc::new(HttpMetadataProvider::new(
            provider,
            None,
            Arc::clone(store),
        )?));
    }
    Ok(providers)
}

pub async fn disconnect_debrid(
    scope_id: &str,
    provider: ProviderKind,
) -> Result<(), IntegrationError> {
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    let reference = debrid_reference(scope_id, provider)?;
    // Delete the vault entry the row actually references (a migrated
    // row can point at a legacy-scoped entry) as well as the computed
    // scope entry, so disconnect cannot orphan the migrated secret.
    let stored = stored_credential_ref(scope_id, provider).await?;
    // Disable the integration before vault cleanup, retaining the
    // stored reference on the row: a failed deletion must not leave
    // the provider enabled without its credential, and the retained
    // reference (the computed one is deterministic) lets a retry
    // find every entry still to delete.
    let retained_reference = stored.clone().unwrap_or_else(|| reference.clone());
    persist_integration(scope_id, provider, false, Some(&retained_reference), "{}").await?;
    debrid::invalidate_availability_cache();
    let mut references = Vec::new();
    if let Some(stored) = &stored
        && stored != &reference
    {
        references.push(stored.clone());
    }
    references.push(reference.clone());
    let mut first_error: Option<IntegrationError> = None;
    for reference_to_delete in &references {
        match store.delete(reference_to_delete).await {
            Ok(()) | Err(CredentialError::Missing) => {}
            Err(error) => {
                first_error.get_or_insert_with(|| error.into());
            }
        }
    }
    if let Some(error) = first_error {
        return Err(error);
    }
    // Vault entries are gone; settle the row on the computed
    // reference as before. A failure here is retryable the same way.
    persist_integration(scope_id, provider, false, Some(&reference), "{}").await?;
    Ok(())
}

pub async fn enabled_debrid_providers(
    scope_id: &str,
) -> Result<Vec<Arc<dyn DebridProvider>>, IntegrationError> {
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    let conn = crate::db::get_conn()
        .await
        .map_err(|_| IntegrationError::Database)?;
    let mut rows = conn
        .query(
            "SELECT provider, credential_ref FROM profile_integrations
             WHERE profile_id = ? AND enabled = 1 AND provider LIKE 'debrid:%'",
            [scope_id],
        )
        .await
        .map_err(|_| IntegrationError::Database)?;
    let mut providers = Vec::<Arc<dyn DebridProvider>>::new();
    while let Some(row) = rows.next().await.map_err(|_| IntegrationError::Database)? {
        let provider_name: String = row.get(0).map_err(|_| IntegrationError::Database)?;
        let reference: String = row.get(1).map_err(|_| IntegrationError::Database)?;
        let Some(provider) = provider_from_db(&provider_name) else {
            continue;
        };
        let reference = CredentialRef::new(reference)?;
        providers.push(Arc::new(HttpDebridProvider::new(
            provider,
            reference,
            Arc::clone(store),
        )?));
    }
    Ok(providers)
}

pub async fn resolve_explicit_selection(mut selected: Selected) -> Selected {
    let StreamSource::Torrent { info_hash, .. } = &selected.stream.source else {
        return selected;
    };
    let hash = hex::encode(info_hash);
    let magnet = format!("magnet:?xt=urn:btih:{hash}");
    let scope_id = match crate::profile_scope::active_scope().await {
        Ok(scope_id) => scope_id,
        Err(error) => {
            tracing::warn!(%error, "could not read the active profile identity for debrid resolution");
            return selected;
        }
    };
    let Ok(providers) = enabled_debrid_providers(&scope_id).await else {
        return selected;
    };
    for provider in providers {
        if !matches!(
            provider.availability(&hash).await,
            Ok(debrid::DebridAvailability::Cached)
        ) {
            continue;
        }
        let Ok(resolved) = provider.resolve(&magnet).await else {
            continue;
        };
        let Ok(url) = resolved.url.parse() else {
            continue;
        };
        selected.stream.source = StreamSource::Url { url };
        selected.stream.behavior_hints.not_web_ready = false;
        return selected;
    }
    selected
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "enabled is persisted directly to the integration's SQLite state column"
)]
async fn persist_integration(
    scope_id: &str,
    provider: ProviderKind,
    enabled: bool,
    reference: Option<&CredentialRef>,
    metadata: &str,
) -> Result<(), IntegrationError> {
    let conn = crate::db::get_conn()
        .await
        .map_err(|_| IntegrationError::Database)?;
    conn.execute(
        "INSERT INTO profile_integrations(
            profile_id, provider, enabled, credential_ref, metadata_json
         ) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(profile_id, provider) DO UPDATE SET
            enabled = excluded.enabled,
            credential_ref = excluded.credential_ref,
            metadata_json = excluded.metadata_json",
        (
            scope_id,
            provider_db_name(provider),
            i64::from(enabled),
            reference.map(CredentialRef::expose_id),
            metadata,
        ),
    )
    .await
    .map_err(|_| IntegrationError::Database)?;
    Ok(())
}

fn debrid_reference(
    scope_id: &str,
    provider: ProviderKind,
) -> Result<CredentialRef, CredentialError> {
    CredentialRef::new(format!(
        "debrid/{scope_id}/{}",
        provider_db_name(provider).trim_start_matches("debrid:")
    ))
}

fn metadata_reference(
    scope_id: &str,
    provider: media_integrations::ProviderKind,
) -> Result<CredentialRef, CredentialError> {
    CredentialRef::new(format!(
        "metadata/{scope_id}/{}",
        metadata_db_name(provider).trim_start_matches("metadata:")
    ))
}

const fn metadata_db_name(provider: media_integrations::ProviderKind) -> &'static str {
    match provider {
        media_integrations::ProviderKind::Tmdb => "metadata:tmdb",
        media_integrations::ProviderKind::Omdb => "metadata:omdb",
        media_integrations::ProviderKind::Mdblist => "metadata:mdblist",
        media_integrations::ProviderKind::Fanart => "metadata:fanart",
        media_integrations::ProviderKind::Rpdb => "metadata:rpdb",
        media_integrations::ProviderKind::Kitsu => "metadata:kitsu",
        media_integrations::ProviderKind::AniZip => "metadata:anizip",
        media_integrations::ProviderKind::Trakt => "metadata:trakt",
    }
}

fn metadata_provider_from_db(value: &str) -> Option<media_integrations::ProviderKind> {
    match value {
        "metadata:tmdb" => Some(media_integrations::ProviderKind::Tmdb),
        "metadata:omdb" => Some(media_integrations::ProviderKind::Omdb),
        "metadata:mdblist" => Some(media_integrations::ProviderKind::Mdblist),
        "metadata:fanart" => Some(media_integrations::ProviderKind::Fanart),
        "metadata:rpdb" => Some(media_integrations::ProviderKind::Rpdb),
        "metadata:kitsu" => Some(media_integrations::ProviderKind::Kitsu),
        "metadata:anizip" => Some(media_integrations::ProviderKind::AniZip),
        "metadata:trakt" => Some(media_integrations::ProviderKind::Trakt),
        _ => None,
    }
}

const fn provider_db_name(provider: ProviderKind) -> &'static str {
    match provider {
        ProviderKind::RealDebrid => "debrid:real-debrid",
        ProviderKind::AllDebrid => "debrid:all-debrid",
        ProviderKind::Premiumize => "debrid:premiumize",
        ProviderKind::DebridLink => "debrid:debrid-link",
        ProviderKind::TorBox => "debrid:torbox",
    }
}

fn provider_from_db(value: &str) -> Option<ProviderKind> {
    match value {
        "debrid:real-debrid" => Some(ProviderKind::RealDebrid),
        "debrid:all-debrid" => Some(ProviderKind::AllDebrid),
        "debrid:premiumize" => Some(ProviderKind::Premiumize),
        "debrid:debrid-link" => Some(ProviderKind::DebridLink),
        "debrid:torbox" => Some(ProviderKind::TorBox),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_provider_has_a_stable_scope_scoped_reference() {
        for provider in ProviderKind::ALL {
            let reference = debrid_reference("owner", provider).expect("reference");
            assert!(reference.expose_id().starts_with("debrid/owner/"));
        }
    }

    #[test]
    fn only_computed_or_legacy_references_belong_to_a_debrid_provider() {
        let computed = debrid_reference("upstream-1", ProviderKind::RealDebrid).expect("reference");
        let legacy = "debrid/11111111-1111-4111-8111-111111111111/real-debrid";

        assert!(debrid_reference_belongs_to_provider(
            computed.expose_id(),
            &computed,
            ProviderKind::RealDebrid
        ));
        assert!(debrid_reference_belongs_to_provider(
            legacy,
            &computed,
            ProviderKind::RealDebrid
        ));
        assert!(!debrid_reference_belongs_to_provider(
            "debrid/11111111-1111-4111-8111-111111111111/all-debrid",
            &computed,
            ProviderKind::RealDebrid
        ));
        assert!(!debrid_reference_belongs_to_provider(
            "metadata/upstream-1/tmdb",
            &computed,
            ProviderKind::RealDebrid
        ));
        assert!(!debrid_reference_belongs_to_provider(
            "debrid/upstream-1/extra/real-debrid",
            &computed,
            ProviderKind::RealDebrid
        ));
        assert!(is_debrid_provider_reference(legacy));
        assert!(!is_debrid_provider_reference("stremio-auth/default"));
    }

    #[tokio::test]
    async fn restore_secrets_rejects_debrid_entries_on_non_debrid_references() {
        use credential_store::MemoryCredentialStore;

        let store: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        install(Arc::clone(&store));

        let rejected = restore_secrets(vec![crate::backup::SecretExportEntry {
            credential_ref: "stremio-auth/default".to_owned(),
            kind: SecretKind::DebridCredential,
            value: b"not-a-debrid-secret".to_vec(),
        }])
        .await;
        assert_eq!(
            rejected,
            Err(IntegrationError::Credential(
                CredentialError::InvalidReference
            )),
            "a debrid entry must not overwrite the account auth vault slot"
        );

        let accepted_ref =
            CredentialRef::new("debrid/11111111-1111-4111-8111-111111111111/all-debrid")
                .expect("valid legacy reference");
        restore_secrets(vec![crate::backup::SecretExportEntry {
            credential_ref: accepted_ref.expose_id().to_owned(),
            kind: SecretKind::DebridCredential,
            value: b"all-debrid-secret".to_vec(),
        }])
        .await
        .expect("legacy debrid reference restores");
        assert_eq!(
            store
                .get(&accepted_ref)
                .await
                .expect("restored secret")
                .expose(),
            b"all-debrid-secret"
        );
    }

    fn secret_entry(credential_ref: &str) -> crate::backup::SecretExportEntry {
        crate::backup::SecretExportEntry {
            credential_ref: credential_ref.to_owned(),
            kind: SecretKind::StremioAuth,
            value: b"secret".to_vec(),
        }
    }

    #[test]
    fn archived_profile_needs_only_the_credential_slots_it_uses() {
        let auth_only = vec![secret_entry("stremio-auth/default")];
        assert!(secret_entries_satisfy_archived_profile(
            &auth_only, true, false, None
        ));
        assert!(
            !secret_entries_satisfy_archived_profile(&auth_only, true, true, None),
            "a vaulted master key slot still requires its credential"
        );
        assert!(
            !secret_entries_satisfy_archived_profile(&auth_only, false, false, None),
            "a row using no vault slot never replaces the current session"
        );

        let legacy_only = vec![secret_entry("stremio-auth/legacy-1")];
        assert!(secret_entries_satisfy_archived_profile(
            &legacy_only,
            true,
            false,
            Some("legacy-1")
        ));
        assert!(
            !secret_entries_satisfy_archived_profile(&legacy_only, true, false, Some("legacy-2")),
            "another legacy profile's auth credential does not count"
        );
    }

    #[test]
    fn session_credentials_follow_the_profile_row_restore_decision() {
        let mut excluded = vec![
            secret_entry("stremio-auth/default"),
            secret_entry("stremio-master-key/default"),
            secret_entry("stremio-auth/legacy-1"),
            secret_entry("debrid/upstream-1/real-debrid"),
        ];
        prepare_restored_session_credentials(&mut excluded, false, Some("legacy-1"));
        assert_eq!(
            excluded
                .iter()
                .map(|entry| entry.credential_ref.as_str())
                .collect::<Vec<_>>(),
            vec!["debrid/upstream-1/real-debrid"],
            "an excluded profile row excludes its session credentials"
        );

        let mut translated = vec![secret_entry("stremio-auth/legacy-1")];
        prepare_restored_session_credentials(&mut translated, true, Some("legacy-1"));
        assert_eq!(translated[0].credential_ref, "stremio-auth/default");

        let mut both = vec![
            secret_entry("stremio-auth/default"),
            secret_entry("stremio-auth/legacy-1"),
        ];
        prepare_restored_session_credentials(&mut both, true, Some("legacy-1"));
        assert_eq!(
            both.iter()
                .map(|entry| entry.credential_ref.as_str())
                .collect::<Vec<_>>(),
            vec!["stremio-auth/default"],
            "an existing account credential wins over the legacy translation"
        );
    }
}
