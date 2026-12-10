use std::sync::{Arc, OnceLock, RwLock};

use credential_store::{CredentialError, CredentialRef, CredentialStore, SecretKind, SecretValue};

static STORE: OnceLock<Arc<dyn CredentialStore>> = OnceLock::new();
static ACTIVE_SCOPE: RwLock<String> = RwLock::new(String::new());
static TIDB_API_KEY: RwLock<Vec<u8>> = RwLock::new(Vec::new());

pub fn install(store: Arc<dyn CredentialStore>) {
    let _ = STORE.set(store);
}

struct PreparedScope {
    scope_id: String,
    key: Vec<u8>,
}

impl std::fmt::Debug for PreparedScope {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PreparedScope")
            .field("scope_id", &self.scope_id)
            .field("key", &"[REDACTED]")
            .finish()
    }
}

async fn prepare_scope(
    scope_id: &str,
    legacy_tidb_key: Option<String>,
) -> Result<PreparedScope, CredentialError> {
    let reference = tidb_reference(scope_id)?;
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    if let Some(mut legacy) = legacy_tidb_key {
        store
            .put(
                &reference,
                SecretKind::ProviderApiKey,
                SecretValue::new(legacy.as_bytes().to_vec()),
            )
            .await?;
        persist_integration(scope_id, &reference, true).await?;
        // Strings cannot be guaranteed to zero their capacity, but removing it
        // from SQLite and replacing the active cache happens in this operation.
        legacy.clear();
    }
    let configured = integration_configured(scope_id).await?;
    let key = if configured {
        match store.get(&reference).await {
            Ok(value) => value.into_bytes(),
            Err(error) => return Err(error),
        }
    } else {
        Vec::new()
    };
    Ok(PreparedScope {
        scope_id: scope_id.to_owned(),
        key,
    })
}

fn commit_prepared_scope(prepared: PreparedScope) {
    replace_cached_secret(prepared.key);
    *ACTIVE_SCOPE
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = prepared.scope_id;
}

pub async fn activate_scope(
    scope_id: &str,
    legacy_tidb_key: Option<String>,
) -> Result<(), CredentialError> {
    let prepared = prepare_scope(scope_id, legacy_tidb_key).await?;
    commit_prepared_scope(prepared);
    Ok(())
}

/// Binds later credential updates and clears to `scope_id` without a
/// loaded key, for when activating that scope failed (e.g. its vault
/// entry could not be read). The cached key is cleared so the
/// outgoing profile's secret is never used — or overwritten — under
/// the new identity.
pub fn bind_scope_without_key(scope_id: &str) {
    replace_cached_secret(Vec::new());
    scope_id.clone_into(
        &mut ACTIVE_SCOPE
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
}

pub async fn set_tidb_api_key(value: &str) -> Result<(), CredentialError> {
    let scope_id = ACTIVE_SCOPE
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let reference = tidb_reference(&scope_id)?;
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    if value.trim().is_empty() {
        store.delete(&reference).await?;
        persist_integration(&scope_id, &reference, false).await?;
        replace_cached_secret(Vec::new());
    } else {
        store
            .put(
                &reference,
                SecretKind::ProviderApiKey,
                SecretValue::new(value.as_bytes().to_vec()),
            )
            .await?;
        persist_integration(&scope_id, &reference, true).await?;
        replace_cached_secret(value.as_bytes().to_vec());
    }
    Ok(())
}

pub fn tidb_api_key() -> String {
    String::from_utf8_lossy(
        &TIDB_API_KEY
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )
    .into_owned()
}

pub fn has_tidb_api_key() -> bool {
    !TIDB_API_KEY
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_empty()
}

fn replace_cached_secret(value: Vec<u8>) {
    let mut cached = TIDB_API_KEY
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cached.fill(0);
    *cached = value;
}

fn tidb_reference(scope_id: &str) -> Result<CredentialRef, CredentialError> {
    CredentialRef::new(format!("provider/{scope_id}/theintrodb"))
}

async fn integration_configured(scope_id: &str) -> Result<bool, CredentialError> {
    let conn = crate::db::get_conn()
        .await
        .map_err(|_| CredentialError::OperationFailed)?;
    let mut rows = conn
        .query(
            "SELECT enabled FROM profile_integrations
             WHERE profile_id = ? AND provider = 'theintrodb'",
            [scope_id],
        )
        .await
        .map_err(|_| CredentialError::OperationFailed)?;
    Ok(rows
        .next()
        .await
        .map_err(|_| CredentialError::OperationFailed)?
        .and_then(|row| row.get::<i64>(0).ok())
        .is_some_and(|enabled| enabled != 0))
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "enabled is stored directly in the integration's binary database column"
)]
async fn persist_integration(
    scope_id: &str,
    reference: &CredentialRef,
    enabled: bool,
) -> Result<(), CredentialError> {
    let conn = crate::db::get_conn()
        .await
        .map_err(|_| CredentialError::OperationFailed)?;
    conn.execute(
        "INSERT INTO profile_integrations(
            profile_id, provider, enabled, credential_ref, metadata_json
         ) VALUES (?, 'theintrodb', ?, ?, '{}')
         ON CONFLICT(profile_id, provider) DO UPDATE SET
            enabled = excluded.enabled,
            credential_ref = excluded.credential_ref",
        (scope_id, i64::from(enabled), reference.expose_id()),
    )
    .await
    .map_err(|_| CredentialError::OperationFailed)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_references_are_scope_scoped() {
        assert_ne!(
            tidb_reference("owner").expect("reference"),
            tidb_reference("kids").expect("reference")
        );
    }
}
