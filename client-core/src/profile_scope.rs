//! Plain-string scope keys for desktop-only per-account features.
//!
//! These replace the removed local multi-profile `ProfileId` (strict
//! UUID). Upstream `stremio-core` owns cloud profiles inside a signed-in
//! account, so desktop-only features that need per-account isolation
//! key their rows by the active upstream `UserId`; logged-out/guest
//! use falls back to [`DEFAULT_SCOPE`]. Device-wide features (for
//! example downloads) use [`DEFAULT_SCOPE`] directly.

use anyhow::Context;
use stremio_core::types::profile::UserId;

/// Scope used when logged out and for device-wide features.
pub const DEFAULT_SCOPE: &str = "default";

/// Returns the scope key for an optional upstream user id.
#[must_use]
pub fn scope_for_uid(uid: Option<&UserId>) -> String {
    uid.map_or_else(|| DEFAULT_SCOPE.to_owned(), |uid| uid.0.clone())
}

/// Returns the scope key for the currently stored upstream profile:
/// its `UserId` when authenticated, otherwise [`DEFAULT_SCOPE`] for a
/// confirmed guest session (no stored profile).
///
/// A vault/storage read error is returned instead of falling back to
/// [`DEFAULT_SCOPE`]: selecting the guest scope on error could read or
/// write another account's per-account rows. Callers that hold the
/// live session identity should prefer [`scope_for_uid`] with it;
/// device-wide operations use [`DEFAULT_SCOPE`] directly.
pub async fn active_scope() -> anyhow::Result<String> {
    match core_env::load_profile().await {
        Ok(Some(profile)) => Ok(scope_for_uid(profile.uid().as_ref())),
        Ok(None) => Ok(DEFAULT_SCOPE.to_owned()),
        Err(error) => Err(anyhow::anyhow!(error.to_string()))
            .context("could not read the active profile identity"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_falls_back_to_default_without_a_user() {
        assert_eq!(scope_for_uid(None), DEFAULT_SCOPE);
    }

    #[test]
    fn scope_uses_the_upstream_user_id_when_authenticated() {
        let uid = UserId("5f3d2c1b-user".to_owned());
        assert_eq!(scope_for_uid(Some(&uid)), "5f3d2c1b-user");
    }
}
