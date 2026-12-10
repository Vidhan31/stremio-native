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

pub async fn scope_credential_refs(scope_id: &str) -> Result<Vec<CredentialRef>, IntegrationError> {
    let conn = crate::db::get_conn()
        .await
        .map_err(|_| IntegrationError::Database)?;
    let mut references = Vec::new();
    let mut integration_rows = conn
        .query(
            "SELECT credential_ref FROM profile_integrations
             WHERE profile_id = ? AND credential_ref IS NOT NULL",
            [scope_id],
        )
        .await
        .map_err(|_| IntegrationError::Database)?;
    while let Some(row) = integration_rows
        .next()
        .await
        .map_err(|_| IntegrationError::Database)?
    {
        references.push(
            row.get::<String>(0)
                .map_err(|_| IntegrationError::Database)?,
        );
    }
    drop(integration_rows);
    let mut download_rows = conn
        .query(
            "SELECT credential_ref FROM download_jobs WHERE profile_id = ?",
            [scope_id],
        )
        .await
        .map_err(|_| IntegrationError::Database)?;
    while let Some(row) = download_rows
        .next()
        .await
        .map_err(|_| IntegrationError::Database)?
    {
        references.push(
            row.get::<String>(0)
                .map_err(|_| IntegrationError::Database)?,
        );
    }
    drop(download_rows);
    drop(conn);
    references.sort();
    references.dedup();
    references
        .into_iter()
        .map(CredentialRef::new)
        .collect::<Result<Vec<_>, _>>()
        .map_err(Into::into)
}

pub async fn delete_credential_refs(references: &[CredentialRef]) -> Result<(), IntegrationError> {
    debrid::invalidate_availability_cache();
    media_integrations::invalidate_response_cache();
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    let mut first_error = None;
    for reference in references {
        match store.delete(reference).await {
            Ok(()) | Err(CredentialError::Missing) => {}
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(IntegrationError::from(error));
                }
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

pub async fn delete_scope_credentials(scope_id: &str) -> Result<(), IntegrationError> {
    let references = scope_credential_refs(scope_id).await?;
    delete_credential_refs(&references).await
}

pub async fn exportable_secrets() -> Result<Vec<(String, SecretKind, Vec<u8>)>, IntegrationError> {
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    let conn = crate::db::get_conn()
        .await
        .map_err(|_| IntegrationError::Database)?;
    let mut references = Vec::<(String, SecretKind)>::new();
    let mut profiles = conn
        .query("SELECT id FROM local_profiles", ())
        .await
        .map_err(|_| IntegrationError::Database)?;
    while let Some(row) = profiles
        .next()
        .await
        .map_err(|_| IntegrationError::Database)?
    {
        let profile_id = row
            .get::<String>(0)
            .map_err(|_| IntegrationError::Database)?;
        references.push((
            CredentialRef::stremio_auth(&profile_id)?
                .expose_id()
                .to_owned(),
            SecretKind::StremioAuth,
        ));
    }
    drop(profiles);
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

pub async fn restore_secrets(
    entries: Vec<crate::backup::SecretExportEntry>,
) -> Result<(), IntegrationError> {
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    for mut entry in entries {
        let reference = CredentialRef::new(entry.credential_ref)?;
        let value = std::mem::take(&mut entry.value);
        store
            .put(&reference, entry.kind, SecretValue::new(value))
            .await?;
    }
    Ok(())
}

pub async fn configure_debrid(
    scope_id: &str,
    provider: ProviderKind,
    api_key: &str,
) -> Result<AccountStatus, IntegrationError> {
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    let reference = debrid_reference(scope_id, provider)?;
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
    store.delete(&reference).await?;
    debrid::invalidate_availability_cache();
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
    let scope_id = crate::profile_scope::active_scope().await;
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
}
