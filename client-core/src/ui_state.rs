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

use stremio_core::types::{api::AuthRequest, profile::UID};

#[derive(Debug)]
pub struct AppUiState {
    logical_width_bits: AtomicU32,
    continue_watching_mode: AtomicBool,
    pending_continue_watching_entry: AtomicBool,
    addon_details_open: AtomicBool,
    guest_mode: AtomicBool,
    profile_addons_sync: Mutex<ProfileAddonsSyncState>,
    profile_generation: AtomicU64,
    auth: Mutex<AuthState>,
    post_user_pull_sync: Mutex<Option<PostUserPullSync>>,
    local_search: Mutex<LocalSearchQueryState>,
    addons_search_query: Mutex<String>,
    event_modal_addon_manifest_url: Mutex<String>,
}

#[derive(Debug, Default)]
struct ProfileAddonsSyncState {
    pending: bool,
    /// True only once the pull belonging to this sync has been dispatched.
    /// Completions arriving while unarmed belong to an earlier pull and
    /// must not settle this sync.
    armed: bool,
}

#[derive(Debug)]
struct PendingAuth {
    id: u64,
    request: AuthRequest,
}

#[derive(Debug, Default)]
struct AuthState {
    pending: Option<PendingAuth>,
    cancelled: Option<PendingAuth>,
    /// Opaque attempt identifiers only; the credential-bearing request of a
    /// retired attempt is released as soon as it is retired.
    retired: VecDeque<u64>,
    next_attempt_id: u64,
}

#[derive(Debug)]
struct PostUserPullSync {
    generation: u64,
    uid: UID,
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
            profile_addons_sync: Mutex::new(ProfileAddonsSyncState::default()),
            profile_generation: AtomicU64::new(0),
            auth: Mutex::new(AuthState::default()),
            post_user_pull_sync: Mutex::new(None),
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
        let mut state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.pending = true;
        state.armed = false;
    }

    /// Marks the pull dispatched for the pending sync as the one whose
    /// completion (or failure) may settle it.
    pub fn arm_profile_addons_pull(&self) {
        let mut state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.pending {
            state.armed = true;
        }
    }

    #[must_use]
    pub fn finish_profile_addons_sync(&self) -> bool {
        let mut state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.pending && state.armed {
            state.pending = false;
            state.armed = false;
            true
        } else {
            false
        }
    }

    /// Settles the pending sync without a pull, for a switch whose account
    /// pull failed before any add-on pull was dispatched.
    #[must_use]
    pub fn settle_profile_addons_sync(&self) -> bool {
        let mut state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let was_pending = state.pending;
        state.pending = false;
        state.armed = false;
        was_pending
    }

    #[must_use]
    pub fn profile_addons_sync_pending(&self) -> bool {
        self.profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pending
    }

    pub fn advance_profile_generation(&self) -> u64 {
        self.profile_generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    #[must_use]
    pub fn profile_generation(&self) -> u64 {
        self.profile_generation.load(Ordering::Acquire)
    }

    /// Defers library/notification sync until the pulled account is installed.
    pub fn begin_post_user_pull_sync(&self, generation: u64, uid: UID) {
        *self
            .post_user_pull_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some(PostUserPullSync { generation, uid });
    }

    #[must_use]
    pub fn post_user_pull_sync_pending(&self) -> bool {
        self.post_user_pull_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    /// Returns true exactly once for the pending profile switch's pull.
    ///
    /// A success for a different account does not consume the ticket. Refresh
    /// pulls are additionally serialized away while a ticket is pending (see
    /// `WindowController::sync_now`), which covers local profiles that share
    /// an account and therefore cannot be told apart by UID alone.
    pub fn take_post_user_pull_sync(&self, uid: &UID) -> bool {
        let mut pending = self
            .post_user_pull_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(ticket) = pending.as_ref() else {
            return false;
        };
        if ticket.generation != self.profile_generation() {
            *pending = None;
            return false;
        }
        if ticket.uid.is_some() && ticket.uid != *uid {
            return false;
        }
        pending.take();
        true
    }

    /// Failure counterpart of [`Self::take_post_user_pull_sync`].
    ///
    /// A failed pull reports the account still installed in core rather than
    /// the pull's target, so it cannot be correlated by UID; serialization of
    /// refresh pulls while a ticket is pending is what keeps unrelated
    /// failures from consuming it.
    pub fn take_post_user_pull_sync_on_failure(&self) -> bool {
        let pending = self
            .post_user_pull_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        pending.is_some_and(|ticket| ticket.generation == self.profile_generation())
    }

    /// Records the authentication request whose completion the UI is waiting for.
    /// A cancelled request must settle before another attempt can start because
    /// core completion events identify requests by value, not by attempt.
    pub fn begin_auth(&self, request: AuthRequest) -> bool {
        let mut state = self
            .auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.cancelled.is_some() || state.pending.is_some() {
            return false;
        }
        state.next_attempt_id += 1;
        let id = state.next_attempt_id;
        state.pending = Some(PendingAuth { id, request });
        true
    }

    /// Marks the active attempt cancelled and blocks retries until its result settles.
    ///
    /// Returns the cancelled request so callers can release its barrier if core invalidates it.
    pub fn cancel_auth_attempt(&self) -> Option<AuthRequest> {
        let mut state = self
            .auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.pending.is_some() {
            state.cancelled = state.pending.take();
        }
        state
            .cancelled
            .as_ref()
            .map(|cancelled| cancelled.request.clone())
    }

    /// Classifies a completion, retaining cancelled attempts until cleanup finishes.
    ///
    /// Core identifies completions only by request value. A live pending
    /// attempt therefore receives the first matching completion and any
    /// retired attempts queued before it are dropped; a retired attempt is
    /// only consumed as `Cancelled` when no live attempt matches.
    #[must_use]
    pub fn take_auth_completion(&self, request: &AuthRequest) -> AuthCompletion {
        let mut state = self
            .auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state
            .cancelled
            .as_ref()
            .is_some_and(|cancelled| &cancelled.request == request)
        {
            return AuthCompletion::Cancelled;
        }
        if state
            .pending
            .as_ref()
            .is_some_and(|pending| &pending.request == request)
        {
            let attempt_id = state.pending.as_ref().expect("pending checked above").id;
            state.pending = None;
            while state
                .retired
                .front()
                .is_some_and(|retired| *retired < attempt_id)
            {
                state.retired.pop_front();
            }
            return AuthCompletion::Active;
        }
        if state.retired.pop_front().is_some() {
            return AuthCompletion::Cancelled;
        }
        AuthCompletion::Stale
    }

    /// Releases the cancelled barrier without consuming a completion.
    ///
    /// Records the attempt's opaque identifier in the retired queue before
    /// releasing the cancelled slot, in the same locked state, so
    /// `begin_auth` can never observe an intermediate state with neither
    /// rejection recorded. The credential-bearing request itself is dropped
    /// with the cancelled slot.
    pub fn finish_cancelled_auth(&self, request: &AuthRequest) {
        let mut state = self
            .auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state
            .cancelled
            .as_ref()
            .is_some_and(|cancelled| &cancelled.request == request)
        {
            let attempt_id = state
                .cancelled
                .as_ref()
                .expect("cancelled checked above")
                .id;
            state.retired.push_back(attempt_id);
            state.cancelled = None;
        }
    }

    /// Drops the oldest retired attempt when core confirms the logout that
    /// invalidated it, so its (suppressed) completion can never be awaited.
    pub fn invalidate_retired_auth(&self) {
        self.auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retired
            .pop_front();
    }

    /// Releases the cancelled barrier after its completion was already consumed.
    pub fn settle_cancelled_auth(&self, request: &AuthRequest) {
        let mut state = self
            .auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state
            .cancelled
            .as_ref()
            .is_some_and(|cancelled| &cancelled.request == request)
        {
            state.cancelled = None;
        }
    }

    #[must_use]
    pub fn pending_auth_request(&self) -> Option<AuthRequest> {
        self.auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pending
            .as_ref()
            .map(|pending| pending.request.clone())
    }

    #[must_use]
    pub fn has_cancelled_auth(&self) -> bool {
        self.auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .cancelled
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
    fn live_attempt_receives_first_completion_after_retirement() {
        let ui_state = AppUiState::new();
        let request = login_request();

        assert!(ui_state.begin_auth(request.clone()));
        let cancelled = ui_state.cancel_auth_attempt();
        assert_eq!(cancelled.as_ref(), Some(&request));
        // Logout releases the barrier before the cancelled attempt settles;
        // the live identical retry receives the first completion core emits
        // for that request value instead of waiting for a second one.
        ui_state.finish_cancelled_auth(&request);
        assert!(ui_state.begin_auth(request.clone()));
        assert_eq!(
            ui_state.take_auth_completion(&request),
            AuthCompletion::Active
        );
        assert_eq!(ui_state.pending_auth_request(), None);
        assert_eq!(
            ui_state.take_auth_completion(&request),
            AuthCompletion::Stale
        );
    }

    #[test]
    fn retired_attempt_without_live_attempt_is_consumed_once() {
        let ui_state = AppUiState::new();
        let request = login_request();

        assert!(ui_state.begin_auth(request.clone()));
        let _ = ui_state.cancel_auth_attempt();
        ui_state.finish_cancelled_auth(&request);

        assert_eq!(
            ui_state.take_auth_completion(&request),
            AuthCompletion::Cancelled
        );
        assert_eq!(
            ui_state.take_auth_completion(&request),
            AuthCompletion::Stale
        );
    }

    #[test]
    fn logout_invalidation_releases_retired_attempt() {
        let ui_state = AppUiState::new();
        let request = login_request();

        assert!(ui_state.begin_auth(request.clone()));
        let _ = ui_state.cancel_auth_attempt();
        ui_state.finish_cancelled_auth(&request);
        ui_state.invalidate_retired_auth();

        // Core confirmed the logout, so the suppressed completion must not
        // be classified (or awaited) as a retired completion any more.
        assert_eq!(
            ui_state.take_auth_completion(&request),
            AuthCompletion::Stale
        );
    }

    #[test]
    fn post_user_pull_sync_only_fires_for_current_generation_and_account() {
        use stremio_core::types::profile::UserId;

        let ui_state = AppUiState::new();
        let generation = ui_state.advance_profile_generation();
        let target_uid = Some(UserId("target-user".to_owned()));
        let other_uid = Some(UserId("other-user".to_owned()));
        ui_state.begin_post_user_pull_sync(generation, target_uid.clone());
        // An unrelated pull for another account cannot consume the ticket.
        assert!(!ui_state.take_post_user_pull_sync(&other_uid));
        assert!(ui_state.post_user_pull_sync_pending());
        assert!(ui_state.take_post_user_pull_sync(&target_uid));
        assert!(!ui_state.take_post_user_pull_sync(&target_uid));

        ui_state.begin_post_user_pull_sync(generation, target_uid.clone());
        ui_state.advance_profile_generation();
        assert!(!ui_state.take_post_user_pull_sync(&target_uid));

        // Failure consumption is exactly-once for the current generation.
        let generation = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(generation, target_uid);
        assert!(ui_state.take_post_user_pull_sync_on_failure());
        assert!(!ui_state.take_post_user_pull_sync_on_failure());
    }

    #[test]
    fn unarmed_addons_pull_cannot_settle_profile_addons_sync() {
        let ui_state = AppUiState::new();

        ui_state.begin_profile_addons_sync();
        assert!(ui_state.profile_addons_sync_pending());
        assert!(!ui_state.finish_profile_addons_sync());
        assert!(ui_state.profile_addons_sync_pending());

        ui_state.arm_profile_addons_pull();
        assert!(ui_state.finish_profile_addons_sync());
        assert!(!ui_state.profile_addons_sync_pending());
        assert!(!ui_state.finish_profile_addons_sync());
    }
}
