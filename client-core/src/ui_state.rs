//! UI-agnostic mirror of presentation-relevant state tracked in `client-core`.
//!
//! Replacing `ui.get_*()` calls with this state allows `client-core` to diff,
//! filter, and project models completely off the UI thread with zero coupling
//! to Slint or Qt QML.

use std::{
    collections::VecDeque,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
};

use stremio_core::types::api::AuthRequest;

#[derive(Debug)]
pub struct AppUiState {
    logical_width_bits: AtomicU32,
    continue_watching_mode: AtomicBool,
    pending_continue_watching_entry: AtomicBool,
    addon_details_open: AtomicBool,
    guest_mode: AtomicBool,
    profile_addons_sync_pending: AtomicBool,
    profile_generation: AtomicU64,
    pending_auth: Mutex<Option<AuthRequest>>,
    cancelled_auth: Mutex<Option<AuthRequest>>,
    retired_auth: Mutex<VecDeque<AuthRequest>>,
    post_user_pull_sync_generation: Mutex<Option<u64>>,
    local_search: Mutex<LocalSearchQueryState>,
    addons_search_query: Mutex<String>,
    event_modal_addon_manifest_url: Mutex<String>,
}

impl Default for AppUiState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppUiState {
    #[must_use]
    pub fn new() -> Self {
        Self {
            logical_width_bits: AtomicU32::new(1280.0_f32.to_bits()),
            continue_watching_mode: AtomicBool::new(false),
            pending_continue_watching_entry: AtomicBool::new(false),
            addon_details_open: AtomicBool::new(false),
            guest_mode: AtomicBool::new(false),
            profile_addons_sync_pending: AtomicBool::new(false),
            profile_generation: AtomicU64::new(0),
            pending_auth: Mutex::new(None),
            cancelled_auth: Mutex::new(None),
            retired_auth: Mutex::new(VecDeque::new()),
            post_user_pull_sync_generation: Mutex::new(None),
            local_search: Mutex::new(LocalSearchQueryState::default()),
            addons_search_query: Mutex::new(String::new()),
            event_modal_addon_manifest_url: Mutex::new(String::new()),
        }
    }

    pub fn set_logical_width(&self, logical_width: f32) {
        if logical_width.is_finite() && logical_width > 0.0 {
            self.logical_width_bits
                .store(logical_width.to_bits(), Ordering::Release);
        }
    }

    #[must_use]
    pub fn logical_width(&self) -> f32 {
        f32::from_bits(self.logical_width_bits.load(Ordering::Acquire))
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "this stores the binary continue-watching mode exposed by the UI"
    )]
    pub fn set_continue_watching_mode(&self, enabled: bool) {
        self.continue_watching_mode
            .store(enabled, Ordering::Release);
    }

    #[must_use]
    pub fn continue_watching_mode(&self) -> bool {
        self.continue_watching_mode.load(Ordering::Acquire)
    }

    pub fn mark_continue_watching_tab_entry(&self) {
        self.pending_continue_watching_entry
            .store(true, Ordering::Release);
    }

    #[must_use]
    pub fn take_continue_watching_tab_entry(&self) -> bool {
        self.pending_continue_watching_entry
            .swap(false, Ordering::AcqRel)
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "this stores the binary open state of the addon details drawer"
    )]
    pub fn set_addon_details_open(&self, open: bool) {
        self.addon_details_open.store(open, Ordering::Release);
    }

    #[must_use]
    pub fn addon_details_open(&self) -> bool {
        self.addon_details_open.load(Ordering::Acquire)
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "this stores the binary guest-mode state from authentication transitions"
    )]
    pub fn set_guest_mode(&self, guest: bool) {
        self.guest_mode.store(guest, Ordering::Release);
    }

    #[must_use]
    pub fn guest_mode(&self) -> bool {
        self.guest_mode.load(Ordering::Acquire)
    }

    pub fn begin_profile_addons_sync(&self) {
        self.profile_addons_sync_pending
            .store(true, Ordering::Release);
    }

    #[must_use]
    pub fn finish_profile_addons_sync(&self) -> bool {
        self.profile_addons_sync_pending
            .swap(false, Ordering::AcqRel)
    }

    #[must_use]
    pub fn profile_addons_sync_pending(&self) -> bool {
        self.profile_addons_sync_pending.load(Ordering::Acquire)
    }

    pub fn advance_profile_generation(&self) -> u64 {
        self.profile_generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    #[must_use]
    pub fn profile_generation(&self) -> u64 {
        self.profile_generation.load(Ordering::Acquire)
    }

    /// Defers library/notification sync until the pulled account is installed.
    pub fn begin_post_user_pull_sync(&self, generation: u64) {
        *self
            .post_user_pull_sync_generation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(generation);
    }

    /// Returns true exactly once for a pending sync belonging to the current generation.
    pub fn take_post_user_pull_sync(&self) -> bool {
        let pending = self
            .post_user_pull_sync_generation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        pending == Some(self.profile_generation())
    }

    /// Records the authentication request whose completion the UI is waiting for.
    /// A cancelled request must settle before another attempt can start because
    /// core completion events identify requests by value, not by attempt.
    pub fn begin_auth(&self, request: AuthRequest) -> bool {
        let cancelled = self
            .cancelled_auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cancelled.is_some() {
            return false;
        }
        let mut pending = self
            .pending_auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if pending.is_some() {
            return false;
        }
        *pending = Some(request);
        true
    }

    /// Marks the active attempt cancelled and blocks retries until its result settles.
    ///
    /// Returns the cancelled request so callers can release its barrier if core invalidates it.
    pub fn cancel_auth_attempt(&self) -> Option<AuthRequest> {
        let mut cancelled = self
            .cancelled_auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut pending = self
            .pending_auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(request) = pending.take() {
            *cancelled = Some(request);
        }
        cancelled.clone()
    }

    /// Classifies a completion, retaining cancelled attempts until cleanup finishes.
    ///
    /// Core identifies completions only by request value, so a retired attempt
    /// (barrier already released, e.g. by logout) whose request equals a newer
    /// pending attempt must be consumed first; the newer attempt stays pending
    /// for the next matching completion.
    #[must_use]
    pub fn take_auth_completion(&self, request: &AuthRequest) -> AuthCompletion {
        {
            let cancelled = self
                .cancelled_auth
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if cancelled.as_ref() == Some(request) {
                return AuthCompletion::Cancelled;
            }
        }
        {
            let mut retired = self
                .retired_auth
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(position) = retired.iter().position(|retired| retired == request) {
                retired.remove(position);
                return AuthCompletion::Cancelled;
            }
        }
        let mut pending = self
            .pending_auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if pending.as_ref() == Some(request) {
            *pending = None;
            AuthCompletion::Active
        } else {
            AuthCompletion::Stale
        }
    }

    /// Releases the cancelled barrier without consuming a completion.
    ///
    /// The request is retired so a late completion arriving after an identical
    /// retry has begun is rejected instead of being accepted as the retry's.
    pub fn finish_cancelled_auth(&self, request: &AuthRequest) {
        let released = {
            let mut cancelled = self
                .cancelled_auth
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if cancelled.as_ref() == Some(request) {
                *cancelled = None;
                true
            } else {
                false
            }
        };
        if released {
            self.retired_auth
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push_back(request.clone());
        }
    }

    /// Releases the cancelled barrier after its completion was already consumed.
    pub fn settle_cancelled_auth(&self, request: &AuthRequest) {
        let mut cancelled = self
            .cancelled_auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cancelled.as_ref() == Some(request) {
            *cancelled = None;
        }
    }

    #[must_use]
    pub fn pending_auth_request(&self) -> Option<AuthRequest> {
        self.pending_auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    #[must_use]
    pub fn has_cancelled_auth(&self) -> bool {
        self.cancelled_auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    pub fn set_addons_search_query(&self, query: String) {
        *self
            .addons_search_query
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = query;
    }

    #[must_use]
    pub fn addons_search_query(&self) -> String {
        self.addons_search_query
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn set_event_modal_addon_manifest_url(&self, url: String) {
        *self
            .event_modal_addon_manifest_url
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = url;
    }

    #[must_use]
    pub fn event_modal_addon_manifest_url(&self) -> String {
        self.event_modal_addon_manifest_url
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn set_local_search_query(&self, query: String, generation: u64) {
        let mut state = self
            .local_search
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.query = query;
        state.generation = generation;
    }

    #[must_use]
    pub fn is_local_search_current(&self, query: &str, generation: u64) -> bool {
        let state = self
            .local_search
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.query == query && state.generation == generation
    }
}

#[derive(Debug, Default)]
struct LocalSearchQueryState {
    query: String,
    generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthCompletion {
    Active,
    Cancelled,
    Stale,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login_request() -> AuthRequest {
        AuthRequest::Login {
            email: "person@example.com".to_owned(),
            password: "example-password".to_owned(),
            facebook: false,
        }
    }

    #[test]
    fn cancelled_login_must_settle_before_an_identical_retry() {
        let ui_state = AppUiState::new();
        let request = login_request();

        assert!(ui_state.begin_auth(request.clone()));
        assert!(!ui_state.begin_auth(request.clone()));
        let _ = ui_state.cancel_auth_attempt();
        assert!(!ui_state.begin_auth(request.clone()));
        assert_eq!(
            ui_state.take_auth_completion(&request),
            AuthCompletion::Cancelled
        );
        assert!(!ui_state.begin_auth(request.clone()));
        ui_state.settle_cancelled_auth(&request);
        assert!(ui_state.begin_auth(request.clone()));
        assert_eq!(
            ui_state.take_auth_completion(&request),
            AuthCompletion::Active
        );
    }

    #[test]
    fn released_cancelled_attempt_is_rejected_before_identical_retry() {
        let ui_state = AppUiState::new();
        let request = login_request();

        assert!(ui_state.begin_auth(request.clone()));
        let cancelled = ui_state.cancel_auth_attempt();
        assert_eq!(cancelled.as_ref(), Some(&request));
        // Logout releases the barrier before the cancelled attempt settles;
        // its late completion must not be mistaken for the retry's.
        ui_state.finish_cancelled_auth(&request);
        assert!(ui_state.begin_auth(request.clone()));
        assert_eq!(
            ui_state.take_auth_completion(&request),
            AuthCompletion::Cancelled
        );
        assert_eq!(ui_state.pending_auth_request(), Some(request.clone()));
        assert_eq!(
            ui_state.take_auth_completion(&request),
            AuthCompletion::Active
        );
        assert_eq!(ui_state.pending_auth_request(), None);
    }

    #[test]
    fn post_user_pull_sync_only_fires_for_current_generation() {
        let ui_state = AppUiState::new();
        let generation = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(generation);
        assert!(ui_state.take_post_user_pull_sync());
        assert!(!ui_state.take_post_user_pull_sync());

        ui_state.begin_post_user_pull_sync(generation);
        ui_state.advance_profile_generation();
        assert!(!ui_state.take_post_user_pull_sync());
    }
}
