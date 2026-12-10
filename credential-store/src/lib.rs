//! Cross-platform credential storage abstraction and implementations.

use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

const SERVICE_NAME: &str = "stremio-native";
type MemoryEntry = (SecretKind, Vec<u8>);
type MemoryEntries = HashMap<CredentialRef, MemoryEntry>;

/// Validated identifier for a stored credential entry.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct CredentialRef(String);

impl CredentialRef {
    /// Creates a validated credential reference.
    ///
    /// # Errors
    ///
    /// Returns [`CredentialError::InvalidReference`] if `value` is empty,
    /// longer than 240 bytes, or contains disallowed characters.
    pub fn new(value: impl Into<String>) -> Result<Self, CredentialError> {
        let value = value.into();
        if value.trim().is_empty() || value.len() > 240 {
            return Err(CredentialError::InvalidReference);
        }
        if !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'/' | b'.'))
        {
            return Err(CredentialError::InvalidReference);
        }
        Ok(Self(value))
    }

    /// Creates a credential reference for a Stremio profile's auth token.
    ///
    /// # Errors
    ///
    /// Returns [`CredentialError::InvalidReference`] if the resulting reference
    /// fails validation.
    pub fn stremio_auth(profile_id: &str) -> Result<Self, CredentialError> {
        Self::new(format!("stremio-auth/{profile_id}"))
    }

    /// Reference for the single desktop account's Stremio auth token.
    ///
    /// Upstream `stremio-core` keeps exactly one `Profile` per device
    /// (master account plus its cloud sub-profiles), so there is one
    /// account-level vault entry rather than one per local profile.
    #[must_use]
    pub fn stremio_auth_account() -> Self {
        Self("stremio-auth/default".to_owned())
    }

    /// Reference for the master account auth key kept on a `Profile`
    /// while a cloud sub-profile is active (`Profile.master_key`).
    #[must_use]
    pub fn stremio_master_key() -> Self {
        Self("stremio-master-key/default".to_owned())
    }

    /// Staging slot for a replacement auth token: written before the
    /// profile row commits, promoted to [`Self::stremio_auth_account`]
    /// only afterwards.
    #[must_use]
    pub fn stremio_auth_account_staged() -> Self {
        Self("stremio-auth/default-staged".to_owned())
    }

    /// Staging slot for a replacement master key; see
    /// [`Self::stremio_auth_account_staged`].
    #[must_use]
    pub fn stremio_master_key_staged() -> Self {
        Self("stremio-master-key/default-staged".to_owned())
    }

    /// Returns the raw reference identifier string.
    pub fn expose_id(&self) -> &str {
        &self.0
    }
}

/// Logical category of a stored secret.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SecretKind {
    /// Stremio account authentication token.
    StremioAuth,
    /// Third-party metadata or catalog provider API key.
    ProviderApiKey,
    /// Debrid service credential or token.
    DebridCredential,
    /// IPTV provider credential.
    IptvCredential,
    /// Download source credential.
    DownloadSource,
    /// Outgoing webhook secret or token.
    WebhookCredential,
    /// Watch-party relay credential.
    WatchPartyRelay,
}

/// Secret byte payload that zeroes its backing buffer on drop.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SecretValue(Vec<u8>);

impl SecretValue {
    /// Wraps raw secret bytes in a [`SecretValue`].
    pub fn new(value: impl Into<Vec<u8>>) -> Self {
        Self(value.into())
    }

    /// Returns a borrowed slice of the secret bytes.
    pub fn expose(&self) -> &[u8] {
        &self.0
    }

    /// Consumes the wrapper and returns the underlying secret bytes.
    pub fn into_bytes(mut self) -> Vec<u8> {
        std::mem::take(&mut self.0)
    }
}

impl Drop for SecretValue {
    fn drop(&mut self) {
        self.0.fill(0);
    }
}

/// Errors returned by [`CredentialStore`] operations.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum CredentialError {
    /// The supplied credential reference failed validation.
    #[error("credential reference is invalid")]
    InvalidReference,
    /// No credential exists for the requested reference.
    #[error("credential does not exist")]
    Missing,
    /// The operating-system credential vault is locked.
    #[error("the operating-system credential vault is locked")]
    Locked,
    /// The operating-system credential vault is unavailable.
    #[error("the operating-system credential vault is unavailable")]
    Unavailable,
    /// The underlying credential backend reported an error.
    #[error("credential operation failed")]
    OperationFailed,
    /// The blocking credential worker task panicked or stopped.
    #[error("credential worker stopped")]
    WorkerStopped,
}

/// Asynchronous backend for storing, retrieving, and deleting secrets.
#[async_trait]
pub trait CredentialStore: Send + Sync {
    /// Stores or replaces a secret for `reference`.
    async fn put(
        &self,
        reference: &CredentialRef,
        kind: SecretKind,
        value: SecretValue,
    ) -> Result<(), CredentialError>;

    /// Retrieves the secret stored for `reference`.
    async fn get(&self, reference: &CredentialRef) -> Result<SecretValue, CredentialError>;

    /// Deletes any secret stored for `reference`.
    async fn delete(&self, reference: &CredentialRef) -> Result<(), CredentialError>;
}

/// Credential store backed by the operating system's native keyring.
#[derive(Clone, Debug, Default)]
pub struct PlatformCredentialStore {
    // Native stores can have ordering limitations and Secret Service calls are
    // blocking IPC. Serialize them, then perform each call off the async worker.
    gate: Arc<Mutex<()>>,
}

#[async_trait]
impl CredentialStore for PlatformCredentialStore {
    async fn put(
        &self,
        reference: &CredentialRef,
        _kind: SecretKind,
        value: SecretValue,
    ) -> Result<(), CredentialError> {
        let _guard = self.gate.lock().await;
        let reference = reference.clone();
        tokio::task::spawn_blocking(move || {
            let entry = keyring::Entry::new(SERVICE_NAME, reference.expose_id())
                .map_err(|error| map_keyring_error(&error))?;
            entry
                .set_secret(value.expose())
                .map_err(|error| map_keyring_error(&error))
        })
        .await
        .map_err(|_| CredentialError::WorkerStopped)?
    }

    async fn get(&self, reference: &CredentialRef) -> Result<SecretValue, CredentialError> {
        let _guard = self.gate.lock().await;
        let reference = reference.clone();
        tokio::task::spawn_blocking(move || {
            let entry = keyring::Entry::new(SERVICE_NAME, reference.expose_id())
                .map_err(|error| map_keyring_error(&error))?;
            entry
                .get_secret()
                .map(SecretValue::new)
                .map_err(|error| map_keyring_error(&error))
        })
        .await
        .map_err(|_| CredentialError::WorkerStopped)?
    }

    async fn delete(&self, reference: &CredentialRef) -> Result<(), CredentialError> {
        let _guard = self.gate.lock().await;
        let reference = reference.clone();
        tokio::task::spawn_blocking(move || {
            let entry = keyring::Entry::new(SERVICE_NAME, reference.expose_id())
                .map_err(|error| map_keyring_error(&error))?;
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(error) => Err(map_keyring_error(&error)),
            }
        })
        .await
        .map_err(|_| CredentialError::WorkerStopped)?
    }
}

fn map_keyring_error(error: &keyring::Error) -> CredentialError {
    match error {
        keyring::Error::NoEntry => CredentialError::Missing,
        keyring::Error::NoStorageAccess(_) => CredentialError::Locked,
        keyring::Error::PlatformFailure(_) => CredentialError::Unavailable,
        _ => CredentialError::OperationFailed,
    }
}

/// In-memory [`CredentialStore`] implementation for testing and fallbacks.
#[derive(Clone, Debug, Default)]
pub struct MemoryCredentialStore {
    entries: Arc<Mutex<MemoryEntries>>,
    forced_error: Arc<Mutex<Option<CredentialError>>>,
}

impl MemoryCredentialStore {
    /// Forces subsequent store operations to fail with `error` when `Some`.
    pub async fn force_error(&self, error: Option<CredentialError>) {
        *self.forced_error.lock().await = error;
    }

    async fn check_error(&self) -> Result<(), CredentialError> {
        match self.forced_error.lock().await.clone() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

#[async_trait]
impl CredentialStore for MemoryCredentialStore {
    async fn put(
        &self,
        reference: &CredentialRef,
        kind: SecretKind,
        value: SecretValue,
    ) -> Result<(), CredentialError> {
        self.check_error().await?;
        self.entries
            .lock()
            .await
            .insert(reference.clone(), (kind, value.into_bytes()));
        Ok(())
    }

    async fn get(&self, reference: &CredentialRef) -> Result<SecretValue, CredentialError> {
        self.check_error().await?;
        self.entries
            .lock()
            .await
            .get(reference)
            .map(|(_, value)| SecretValue::new(value.clone()))
            .ok_or(CredentialError::Missing)
    }

    async fn delete(&self, reference: &CredentialRef) -> Result<(), CredentialError> {
        self.check_error().await?;
        self.entries.lock().await.remove(reference);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn memory_store_round_trip_and_delete() {
        let store = MemoryCredentialStore::default();
        let reference = CredentialRef::stremio_auth("owner").expect("valid reference");
        store
            .put(
                &reference,
                SecretKind::StremioAuth,
                SecretValue::new(b"canary".to_vec()),
            )
            .await
            .expect("store secret");

        assert_eq!(
            store.get(&reference).await.expect("read secret").expose(),
            b"canary"
        );
        store.delete(&reference).await.expect("delete secret");
        assert_eq!(store.get(&reference).await, Err(CredentialError::Missing));
    }

    #[test]
    fn references_reject_path_and_log_injection_characters() {
        assert_eq!(
            CredentialRef::new("provider\nsecret"),
            Err(CredentialError::InvalidReference)
        );
        assert_eq!(
            CredentialRef::new("../provider?token=x"),
            Err(CredentialError::InvalidReference)
        );
    }
}
