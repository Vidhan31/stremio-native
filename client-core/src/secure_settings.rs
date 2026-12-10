use std::sync::{
    Arc, OnceLock, RwLock,
    atomic::{AtomicU64, Ordering},
};

use credential_store::{CredentialError, CredentialRef, CredentialStore, SecretKind, SecretValue};

static STORE: OnceLock<Arc<dyn CredentialStore>> = OnceLock::new();

/// The scope and cached key currently bound for credential updates,
/// plus the activation generation that committed them.
struct ActiveSettings {
    scope_id: String,
    key: Vec<u8>,
    committed_generation: u64,
}

static ACTIVE_SETTINGS: RwLock<ActiveSettings> = RwLock::new(ActiveSettings {
    scope_id: String::new(),
    key: Vec::new(),
    committed_generation: 0,
});

/// Generation of the newest scope activation claimed so far.
/// Cloud switching changes the live identity synchronously while
/// rebinds run asynchronously, so activations are fenced by the
/// generation claimed at dispatch time: a slower older task must
/// never publish its scope or cached key over a newer activation.
static CLAIMED_GENERATION: AtomicU64 = AtomicU64::new(0);

fn claimed_generation() -> u64 {
    CLAIMED_GENERATION.load(Ordering::SeqCst)
}

/// Claims the next activation generation. Callers dispatching an
/// asynchronous rebind must claim synchronously, in event order,
/// before spawning the task that will commit under it.
pub fn begin_scope_activation() -> u64 {
    CLAIMED_GENERATION.fetch_add(1, Ordering::SeqCst) + 1
}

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

/// Publishes a prepared scope only if its generation is still the
/// newest claimed one. Returns whether the scope was published.
fn commit_prepared_scope(prepared: PreparedScope, generation: u64) -> bool {
    let mut active = ACTIVE_SETTINGS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if generation != claimed_generation() {
        return false;
    }
    let mut replaced_key = std::mem::replace(&mut active.key, prepared.key);
    replaced_key.fill(0);
    active.scope_id = prepared.scope_id;
    active.committed_generation = generation;
    true
}

pub async fn activate_scope(
    scope_id: &str,
    legacy_tidb_key: Option<String>,
) -> Result<(), CredentialError> {
    let generation = begin_scope_activation();
    activate_scope_fenced(generation, scope_id, legacy_tidb_key).await
}

/// Activates `scope_id` under a previously claimed `generation`,
/// unless a newer activation has been claimed meanwhile (in which
/// case this stale activation publishes nothing).
pub async fn activate_scope_fenced(
    generation: u64,
    scope_id: &str,
    legacy_tidb_key: Option<String>,
) -> Result<(), CredentialError> {
    if generation != claimed_generation() {
        return Ok(());
    }
    let prepared = prepare_scope(scope_id, legacy_tidb_key).await?;
    commit_prepared_scope(prepared, generation);
    Ok(())
}

/// Binds later credential updates and clears to `scope_id` without a
/// loaded key, for when activating that scope failed (e.g. its vault
/// entry could not be read). The cached key is cleared so the
/// outgoing profile's secret is never used — or overwritten — under
/// the new identity.
pub fn bind_scope_without_key(scope_id: &str) {
    let generation = begin_scope_activation();
    let _ = bind_scope_without_key_fenced(generation, scope_id);
}

/// Failure-handler form of [`bind_scope_without_key`] under the
/// activation's own generation: a stale failure must not publish
/// its scope over a newer activation either.
#[must_use]
pub fn bind_scope_without_key_fenced(generation: u64, scope_id: &str) -> bool {
    let mut active = ACTIVE_SETTINGS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if generation != claimed_generation() {
        return false;
    }
    let mut replaced_key = std::mem::take(&mut active.key);
    replaced_key.fill(0);
    scope_id.clone_into(&mut active.scope_id);
    active.committed_generation = generation;
    true
}

/// The scope credential updates may write to right now: the bound
/// scope only while no newer activation is still in flight. While a
/// rebind is pending the bound scope is the outgoing profile's, so
/// updates fail instead of landing on the previous profile.
fn current_scope_for_update() -> Result<String, CredentialError> {
    let active = ACTIVE_SETTINGS
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if active.committed_generation != claimed_generation() {
        return Err(CredentialError::OperationFailed);
    }
    Ok(active.scope_id.clone())
}

/// Refreshes the cached key after a credential update, unless the
/// bound scope changed while the update was in flight.
fn update_cached_key(scope_id: &str, value: Vec<u8>) {
    let mut active = ACTIVE_SETTINGS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if active.scope_id != scope_id || active.committed_generation != claimed_generation() {
        return;
    }
    let mut replaced_key = std::mem::replace(&mut active.key, value);
    replaced_key.fill(0);
}

pub async fn set_tidb_api_key(value: &str) -> Result<(), CredentialError> {
    let scope_id = current_scope_for_update()?;
    let reference = tidb_reference(&scope_id)?;
    let store = STORE.get().ok_or(CredentialError::Unavailable)?;
    if value.trim().is_empty() {
        store.delete(&reference).await?;
        persist_integration(&scope_id, &reference, false).await?;
        update_cached_key(&scope_id, Vec::new());
    } else {
        store
            .put(
                &reference,
                SecretKind::ProviderApiKey,
                SecretValue::new(value.as_bytes().to_vec()),
            )
            .await?;
        persist_integration(&scope_id, &reference, true).await?;
        update_cached_key(&scope_id, value.as_bytes().to_vec());
    }
    Ok(())
}

pub fn tidb_api_key() -> String {
    String::from_utf8_lossy(
        &ACTIVE_SETTINGS
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .key,
    )
    .into_owned()
}

pub fn has_tidb_api_key() -> bool {
    !ACTIVE_SETTINGS
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .key
        .is_empty()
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

    #[test]
    fn stale_activation_cannot_publish_over_a_newer_scope() {
        let stale_generation = begin_scope_activation();
        let current_generation = begin_scope_activation();
        assert!(current_generation > stale_generation);

        assert!(commit_prepared_scope(
            PreparedScope {
                scope_id: "scope-new".to_owned(),
                key: b"new-key".to_vec(),
            },
            current_generation,
        ));
        assert!(
            !commit_prepared_scope(
                PreparedScope {
                    scope_id: "scope-old".to_owned(),
                    key: b"old-key".to_vec(),
                },
                stale_generation,
            ),
            "an older activation finishing later must not publish its scope or key"
        );
        assert_eq!(tidb_api_key(), "new-key");
        {
            let active = ACTIVE_SETTINGS
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert_eq!(active.scope_id, "scope-new");
        }

        assert!(
            !bind_scope_without_key_fenced(stale_generation, "scope-old"),
            "a stale failure handler must not publish its scope either"
        );
        assert!(bind_scope_without_key_fenced(
            current_generation,
            "scope-failed"
        ));
        assert_eq!(tidb_api_key(), "");
        let active = ACTIVE_SETTINGS
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(active.scope_id, "scope-failed");

        // A claimed-but-uncommitted newer activation blocks updates
        // aimed at the outgoing scope.
        let _pending_generation = begin_scope_activation();
        assert_eq!(
            current_scope_for_update(),
            Err(CredentialError::OperationFailed)
        );
    }
}
