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
    time::{Duration, Instant},
};

use stremio_core::types::{
    api::AuthRequest,
    profile::{AuthKey, UID},
};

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
    user_pull: Mutex<UserPullState>,
    pending_sync: AtomicBool,
    last_sync_started: Mutex<Option<Instant>>,
    local_search: Mutex<LocalSearchQueryState>,
    addons_search_query: Mutex<String>,
    event_modal_addon_manifest_url: Mutex<String>,
}

#[derive(Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a distinct phase of the serialized add-on pull lifecycle"
)]
struct ProfileAddonsSyncState {
    pending: bool,
    /// True only once the pull belonging to this sync has been dispatched.
    /// Completions arriving while unarmed belong to an earlier pull and
    /// must not settle this sync.
    armed: bool,
    /// The armed pull's completion was consumed, but the board plan may not
    /// reflect the refreshed add-ons yet. Settlement waits for the plan.
    pull_completed: bool,
    /// An add-on pull (profile or standalone) is dispatched and its
    /// completion has not been consumed yet. Pulls are serialized behind
    /// this flag so a completion can only belong to the dispatched pull.
    in_flight: bool,
    /// A pull requested while another was in flight, dispatched by the
    /// event loop once the in-flight completion is consumed.
    queued_pull: Option<QueuedAddonPull>,
}

/// An add-on pull deferred until the in-flight pull's completion is consumed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueuedAddonPull {
    /// Pull owned by the pending profile sync; dispatching it arms the sync.
    Profile,
    /// Standalone refresh pull (manual sync or add-on reorder).
    Standalone,
}

/// Outcome of consuming one add-on pull completion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AddonPullCompletion {
    /// The completion settled profile add-on loading enough to reproject
    /// the board (immediately on failure, or awaiting the refreshed plan
    /// on success).
    pub board_sync_needed: bool,
    /// A pull deferred behind this one, now claimed; the caller dispatches it.
    pub queued_pull: Option<QueuedAddonPull>,
}

/// Takes the queued pull (if any) and claims it as the next in-flight pull.
fn take_queued_pull(state: &mut ProfileAddonsSyncState) -> Option<QueuedAddonPull> {
    let queued = state.queued_pull.take()?;
    let effective = match queued {
        QueuedAddonPull::Profile if state.pending => {
            state.armed = true;
            state.pull_completed = false;
            queued
        }
        // No pending sync owns a profile pull any more; dispatching it as a
        // standalone refresh still fetches the current add-ons.
        QueuedAddonPull::Profile => QueuedAddonPull::Standalone,
        queued @ QueuedAddonPull::Standalone => queued,
    };
    state.in_flight = true;
    Some(effective)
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
    /// Local profile that was active before the switch, so a failed switch
    /// can restore its storage scope before any refresh is dispatched
    /// against the still-installed outgoing account.
    previous_profile_id: Option<String>,
}

/// Which user pull currently owns the single in-flight slot. Core reports
/// completions with only an account UID (success) or the still-installed
/// profile's UID (failure), so overlapping pulls cannot be told apart by
/// their completions; serializing dispatch keeps each completion correlated
/// with the pull that owns it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum UserPullKind {
    /// Tokenless refresh pull against the installed profile.
    Refresh,
    /// Profile-switch pull carrying the target profile's token.
    Switch { generation: u64 },
}

/// A profile-switch pull deferred until the in-flight pull completes.
#[derive(Debug)]
struct QueuedSwitchUserPull {
    token: AuthKey,
    generation: u64,
}

#[derive(Debug, Default)]
struct UserPullState {
    in_flight: Option<UserPullKind>,
    queued_switch: Option<QueuedSwitchUserPull>,
}

/// Outcome of consuming one user-pull completion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserPullCompletion {
    /// `Some` only when the completion belonged to the current profile
    /// switch's pull and consumed its ticket; the inner value is the
    /// ticket's account UID.
    pub resolved_switch_uid: Option<UID>,
    /// A switch pull deferred behind this one, now claimed; the caller
    /// dispatches it.
    pub queued_switch_token: Option<AuthKey>,
    /// The completed pull was a tokenless refresh.
    pub completed_refresh: bool,
    /// Local profile active before the resolved switch. Set only when the
    /// completion consumed the pending switch ticket, so a failure handler
    /// can restore that profile's scope before dispatching a refresh.
    pub previous_profile_id: Option<String>,
    /// Generation of the resolved switch ticket, paired with
    /// `previous_profile_id` so a delayed restore cannot clobber a newer
    /// switch that has already advanced the generation.
    pub resolved_switch_generation: Option<u64>,
}

/// Takes the queued switch pull (if any) and claims it as the next
/// in-flight pull.
fn take_queued_switch_pull(state: &mut UserPullState) -> Option<AuthKey> {
    let queued = state.queued_switch.take()?;
    state.in_flight = Some(UserPullKind::Switch {
        generation: queued.generation,
    });
    Some(queued.token)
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
            user_pull: Mutex::new(UserPullState::default()),
            pending_sync: AtomicBool::new(false),
            last_sync_started: Mutex::new(None),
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
        state.pull_completed = false;
        // A pull queued under the outgoing profile is superseded by this
        // sync's own pull. An in-flight pull is preserved: its completion
        // (or its silent discard on account change) is consumed first.
        state.queued_pull = None;
    }

    /// Claims the pending sync's pull. Returns `true` when the caller may
    /// dispatch it now; when another pull is still in flight the pull is
    /// queued instead and the caller must not dispatch yet, so completions
    /// stay correlated with the pull that owns them.
    pub fn arm_profile_addons_pull(&self) -> bool {
        let mut state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.pending || state.pull_completed {
            return false;
        }
        if state.in_flight {
            state.queued_pull = Some(QueuedAddonPull::Profile);
            return false;
        }
        state.armed = true;
        state.in_flight = true;
        true
    }

    /// Replaces any outgoing in-flight claim and queued pull with a single
    /// claimed pull for the pending profile sync. Used once the target
    /// account is installed, when core discards the outgoing pull's result
    /// without a completion: leaving its claim (or a queued standalone pull
    /// claimed by invalidation) in place would strand the profile pull
    /// behind a completion that never arrives. Returns `true` when the
    /// caller may dispatch now; an already-dispatched armed pull for this
    /// sync is left alone and returns `false`.
    pub fn replace_inflight_addon_pull_with_profile(&self) -> bool {
        let mut state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.pending || state.pull_completed {
            return false;
        }
        if state.armed && state.in_flight {
            return false;
        }
        state.armed = true;
        state.in_flight = true;
        state.pull_completed = false;
        state.queued_pull = None;
        true
    }

    /// Claims a standalone add-on pull, serialized behind any in-flight
    /// pull like [`Self::arm_profile_addons_pull`]. Returns `true` when the
    /// caller may dispatch now.
    pub fn try_claim_standalone_addon_pull(&self) -> bool {
        let mut state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.in_flight {
            if state.queued_pull.is_none() {
                state.queued_pull = Some(QueuedAddonPull::Standalone);
            }
            return false;
        }
        state.in_flight = true;
        true
    }

    /// Consumes the completion of the one in-flight pull. A successful
    /// armed pull only marks the sync pull-completed (the board plan must
    /// still be applied before settlement); a failed armed pull settles
    /// immediately because no refreshed plan will arrive. A completion
    /// while unarmed belongs to an earlier or standalone pull and settles
    /// nothing.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "success distinguishes a settled pull from a failed one in the same consumption path"
    )]
    #[must_use]
    pub fn consume_addon_pull_completion(&self, success: bool) -> AddonPullCompletion {
        let mut state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.in_flight = false;
        let mut board_sync_needed = false;
        if state.armed {
            state.armed = false;
            if success {
                if state.pending && !state.pull_completed {
                    state.pull_completed = true;
                    board_sync_needed = true;
                }
            } else if state.pending {
                state.pending = false;
                state.pull_completed = false;
                board_sync_needed = true;
            }
        }
        let queued_pull = take_queued_pull(&mut state);
        AddonPullCompletion {
            board_sync_needed,
            queued_pull,
        }
    }

    /// Drops the in-flight claim after an account change, whose result
    /// core discards silently instead of emitting a completion. Dispatches
    /// a queued pull immediately (claiming it) so it is not stranded. An
    /// armed pull is left alone: it was dispatched for the current sync
    /// after the account change was initiated (e.g. the guest pull queued
    /// behind a switch's logout), and its completion is still coming.
    #[must_use]
    pub fn invalidate_inflight_addon_pull(&self) -> Option<QueuedAddonPull> {
        let mut state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.armed {
            return None;
        }
        state.in_flight = false;
        take_queued_pull(&mut state)
    }

    /// Settles the pending sync once its pull completed and the board plan
    /// reflects the refreshed add-ons, or directly for a failed pull.
    #[must_use]
    pub fn finish_profile_addons_sync(&self) -> bool {
        let mut state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.pending && (state.armed || state.pull_completed) {
            state.pending = false;
            state.armed = false;
            state.pull_completed = false;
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
        state.pull_completed = false;
        state.queued_pull = None;
        was_pending
    }

    #[must_use]
    pub fn profile_addons_sync_pending(&self) -> bool {
        self.profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pending
    }

    #[must_use]
    pub fn profile_addons_pull_completed(&self) -> bool {
        self.profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pull_completed
    }

    pub fn advance_profile_generation(&self) -> u64 {
        self.profile_generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    #[must_use]
    pub fn profile_generation(&self) -> u64 {
        self.profile_generation.load(Ordering::Acquire)
    }

    /// Defers library/notification sync until the pulled account is installed.
    pub fn begin_post_user_pull_sync(
        &self,
        generation: u64,
        uid: UID,
        previous_profile_id: Option<String>,
    ) {
        *self
            .post_user_pull_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(PostUserPullSync {
            generation,
            uid,
            previous_profile_id,
        });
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
    pub fn take_post_user_pull_sync_on_failure(&self) -> Option<UID> {
        let pending = self
            .post_user_pull_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        pending
            .filter(|ticket| ticket.generation == self.profile_generation())
            .map(|ticket| ticket.uid)
    }

    /// Claims the single in-flight slot for a tokenless refresh pull.
    /// Returns `false` when a pull is already in flight; the caller then
    /// retains the refresh instead of dispatching, so at most one user pull
    /// is ever outstanding.
    pub fn try_claim_refresh_user_pull(&self) -> bool {
        let mut state = self
            .user_pull
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.in_flight.is_some() {
            return false;
        }
        state.in_flight = Some(UserPullKind::Refresh);
        true
    }

    /// Claims the single in-flight slot for a profile-switch pull. When a
    /// pull is already in flight (e.g. a refresh started before the switch)
    /// the switch is queued instead and the caller must not dispatch yet;
    /// the event loop dispatches it once the in-flight completion is
    /// consumed, keeping completions correlated with their pull.
    pub fn try_claim_switch_user_pull(&self, token: AuthKey, generation: u64) -> bool {
        let mut state = self
            .user_pull
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.in_flight.is_some() {
            state.queued_switch = Some(QueuedSwitchUserPull { token, generation });
            return false;
        }
        state.in_flight = Some(UserPullKind::Switch { generation });
        true
    }

    /// Consumes the completion of the one in-flight pull.
    ///
    /// Only a completion of the current generation's switch pull resolves
    /// (and consumes) the switch ticket; a refresh completion never touches
    /// it, even when the refresh started before the switch was requested.
    /// A completion with no claimed pull falls back to the UID/generation
    /// ticket check, which is the best correlation available for it.
    #[must_use]
    pub fn consume_user_pull_success(&self, uid: &UID) -> UserPullCompletion {
        let mut state = self
            .user_pull
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let kind = state.in_flight.take();
        let queued_switch_token = take_queued_switch_pull(&mut state);
        let (resolved_switch_uid, completed_refresh, previous_profile_id, resolved_gen) = match kind
        {
            Some(UserPullKind::Refresh) => (None, true, None, None),
            Some(UserPullKind::Switch { generation }) => {
                let (uid, previous) = self.take_switch_ticket(generation);
                let resolved_gen = uid.is_some().then_some(generation);
                (uid, false, previous, resolved_gen)
            }
            None => {
                let resolved = self.take_post_user_pull_sync(uid);
                (resolved.then(|| uid.clone()), false, None, None)
            }
        };
        UserPullCompletion {
            resolved_switch_uid,
            queued_switch_token,
            completed_refresh,
            previous_profile_id,
            resolved_switch_generation: resolved_gen,
        }
    }

    /// Failure counterpart of [`Self::consume_user_pull_success`]. A failed
    /// refresh cannot consume the switch ticket, and a failed superseded
    /// switch pull leaves the newer switch's ticket untouched.
    #[must_use]
    pub fn consume_user_pull_failure(&self) -> UserPullCompletion {
        let mut state = self
            .user_pull
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let kind = state.in_flight.take();
        let queued_switch_token = take_queued_switch_pull(&mut state);
        let (resolved_switch_uid, completed_refresh, previous_profile_id, resolved_gen) = match kind
        {
            Some(UserPullKind::Refresh) => (None, true, None, None),
            Some(UserPullKind::Switch { generation }) => {
                let (uid, previous) = self.take_switch_ticket(generation);
                let resolved_gen = uid.is_some().then_some(generation);
                (uid, false, previous, resolved_gen)
            }
            // An unclaimed failure cannot be correlated with the ticket at
            // all, so it must not consume it.
            None => (None, false, None, None),
        };
        UserPullCompletion {
            resolved_switch_uid,
            queued_switch_token,
            completed_refresh,
            previous_profile_id,
            resolved_switch_generation: resolved_gen,
        }
    }

    /// Drops a tokenless refresh pull's claim after an account change whose
    /// result core discards silently instead of emitting a completion
    /// (logout, or a successful authentication installing another account).
    /// A queued switch pull is claimed and returned for dispatch. A switch
    /// pull's claim is left alone: core always emits its completion.
    #[must_use]
    pub fn invalidate_inflight_refresh_user_pull(&self) -> Option<AuthKey> {
        let mut state = self
            .user_pull
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !matches!(state.in_flight, Some(UserPullKind::Refresh)) {
            return None;
        }
        state.in_flight = None;
        take_queued_switch_pull(&mut state)
    }

    /// Takes the switch ticket only when it belongs to `generation` and
    /// that generation is still current. Returns the ticket's account UID
    /// together with the profile active before the switch.
    fn take_switch_ticket(&self, generation: u64) -> (Option<UID>, Option<String>) {
        if generation != self.profile_generation() {
            return (None, None);
        }
        let mut pending = self
            .post_user_pull_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match pending.as_ref() {
            Some(ticket) if ticket.generation == generation => pending
                .take()
                .map_or((None, None), |t| (Some(t.uid), t.previous_profile_id)),
            _ => (None, None),
        }
    }

    /// Retains a manual refresh requested while a profile-switch pull is
    /// pending, as a single request to run once the switch resolves.
    pub fn request_pending_sync(&self) {
        self.pending_sync.store(true, Ordering::Release);
    }

    /// Consumes a retained manual refresh, if any.
    pub fn take_pending_sync(&self) -> bool {
        self.pending_sync.swap(false, Ordering::AcqRel)
    }

    /// Whether the focus-sync debounce has elapsed since the last refresh
    /// actually started.
    #[must_use]
    pub fn focus_sync_elapsed(&self, debounce: Duration) -> bool {
        let last = self
            .last_sync_started
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        last.is_none_or(|prev| prev.elapsed() >= debounce)
    }

    /// Records that a refresh actually started now.
    pub fn mark_sync_started(&self) {
        *self
            .last_sync_started
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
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

    /// Retires the cancelled attempt on core's logout confirmation.
    ///
    /// The barrier is held until `UserLoggedOut` arrives, so a retry can
    /// never be dispatched into core before the logout that invalidated
    /// the cancelled attempt has been processed (and the retry's own
    /// result discarded as a side effect).
    pub fn retire_cancelled_auth(&self) {
        let mut state = self
            .auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(cancelled) = state.cancelled.take() {
            state.retired.push_back(cancelled.id);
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
        ui_state.begin_post_user_pull_sync(generation, target_uid.clone(), None);
        // An unrelated pull for another account cannot consume the ticket.
        assert!(!ui_state.take_post_user_pull_sync(&other_uid));
        assert!(ui_state.post_user_pull_sync_pending());
        assert!(ui_state.take_post_user_pull_sync(&target_uid));
        assert!(!ui_state.take_post_user_pull_sync(&target_uid));

        ui_state.begin_post_user_pull_sync(generation, target_uid.clone(), None);
        ui_state.advance_profile_generation();
        assert!(!ui_state.take_post_user_pull_sync(&target_uid));

        // Failure consumption is exactly-once for the current generation and
        // reports the ticket's account for ownership checks.
        let generation = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(generation, target_uid.clone(), None);
        assert_eq!(
            ui_state.take_post_user_pull_sync_on_failure(),
            Some(target_uid)
        );
        assert_eq!(ui_state.take_post_user_pull_sync_on_failure(), None);
    }

    #[test]
    fn refresh_user_pull_cannot_consume_pending_switch_ticket() {
        use stremio_core::types::profile::UserId;

        let ui_state = AppUiState::new();
        let generation = ui_state.advance_profile_generation();
        let target_uid = Some(UserId("target-user".to_owned()));
        let switch_token = AuthKey("switch-token".to_owned());

        // A tokenless refresh is already in flight when the switch to the
        // target profile is requested.
        assert!(ui_state.try_claim_refresh_user_pull());
        ui_state.begin_post_user_pull_sync(
            generation,
            target_uid.clone(),
            Some("previous-profile".to_owned()),
        );
        assert!(!ui_state.try_claim_switch_user_pull(switch_token.clone(), generation));

        // The refresh fails against the still-installed outgoing account:
        // it must not consume the switch ticket, and the queued switch pull
        // takes over the in-flight slot.
        let failed = ui_state.consume_user_pull_failure();
        assert_eq!(failed.resolved_switch_uid, None);
        assert!(failed.completed_refresh);
        assert_eq!(failed.queued_switch_token, Some(switch_token));
        assert!(ui_state.post_user_pull_sync_pending());

        // The switch pull itself then resolves the ticket exactly once.
        let succeeded = ui_state.consume_user_pull_success(&target_uid);
        assert_eq!(succeeded.resolved_switch_uid, Some(target_uid));
        assert!(!succeeded.completed_refresh);
        assert_eq!(succeeded.queued_switch_token, None);
        assert_eq!(
            succeeded.previous_profile_id,
            Some("previous-profile".to_owned())
        );
        assert_eq!(succeeded.resolved_switch_generation, Some(generation));
        assert!(!ui_state.post_user_pull_sync_pending());
    }

    #[test]
    fn superseded_switch_user_pull_leaves_newer_ticket_untouched() {
        use stremio_core::types::profile::UserId;

        let ui_state = AppUiState::new();
        let first_generation = ui_state.advance_profile_generation();
        let first_token = AuthKey("first-token".to_owned());
        let second_token = AuthKey("second-token".to_owned());
        let second_uid = Some(UserId("second-user".to_owned()));

        assert!(ui_state.try_claim_switch_user_pull(first_token, first_generation));
        ui_state.begin_post_user_pull_sync(first_generation, None, None);

        // A second switch supersedes the first while its pull is in flight.
        let second_generation = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(
            second_generation,
            second_uid.clone(),
            Some("previous-profile".to_owned()),
        );
        assert!(!ui_state.try_claim_switch_user_pull(second_token.clone(), second_generation));

        // The first pull's failure resolves nothing and dispatches the
        // second switch, whose pull then resolves its own ticket.
        let failed = ui_state.consume_user_pull_failure();
        assert_eq!(failed.resolved_switch_uid, None);
        assert_eq!(failed.previous_profile_id, None);
        assert_eq!(failed.queued_switch_token, Some(second_token));
        assert!(ui_state.post_user_pull_sync_pending());

        let succeeded = ui_state.consume_user_pull_success(&second_uid);
        assert_eq!(succeeded.resolved_switch_uid, Some(second_uid));
        assert_eq!(
            succeeded.previous_profile_id,
            Some("previous-profile".to_owned())
        );
        assert_eq!(
            succeeded.resolved_switch_generation,
            Some(second_generation)
        );
        assert!(!ui_state.post_user_pull_sync_pending());
    }

    #[test]
    fn finish_cancelled_auth_retirement_is_visible_to_concurrent_retry() {
        use std::sync::{Arc, Barrier};

        // Regression test for the cancelled-login race: retiring the
        // cancelled attempt records its retirement before releasing the
        // barrier, under the same lock `begin_auth` checks. A retry that
        // wins admission therefore always observes the retirement, and the
        // cancelled attempt's late completion is consumed as Cancelled
        // rather than matching the retry.
        for _ in 0..100 {
            let ui_state = Arc::new(AppUiState::new());
            let cancelled_request = login_request();
            let retry_request = AuthRequest::Login {
                email: "retry@example.com".to_owned(),
                password: "retry-password".to_owned(),
                facebook: false,
            };
            assert!(ui_state.begin_auth(cancelled_request.clone()));
            let _ = ui_state.cancel_auth_attempt();

            let barrier = Arc::new(Barrier::new(2));
            let finisher = {
                let ui_state = Arc::clone(&ui_state);
                let barrier = Arc::clone(&barrier);
                let request = cancelled_request.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    ui_state.finish_cancelled_auth(&request);
                })
            };
            let beginner = {
                let ui_state = Arc::clone(&ui_state);
                let barrier = Arc::clone(&barrier);
                let request = retry_request.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    while !ui_state.begin_auth(request.clone()) {
                        std::thread::yield_now();
                    }
                })
            };
            finisher.join().expect("finisher thread");
            beginner.join().expect("beginner thread");

            assert_eq!(
                ui_state.take_auth_completion(&cancelled_request),
                AuthCompletion::Cancelled
            );
            assert_eq!(
                ui_state.take_auth_completion(&retry_request),
                AuthCompletion::Active
            );
        }
    }

    #[test]
    fn unarmed_addons_pull_cannot_settle_profile_addons_sync() {
        let ui_state = AppUiState::new();

        ui_state.begin_profile_addons_sync();
        assert!(ui_state.profile_addons_sync_pending());
        assert!(!ui_state.finish_profile_addons_sync());
        assert!(ui_state.profile_addons_sync_pending());

        assert!(ui_state.arm_profile_addons_pull());
        assert!(ui_state.finish_profile_addons_sync());
        assert!(!ui_state.profile_addons_sync_pending());
        assert!(!ui_state.finish_profile_addons_sync());
    }

    #[test]
    fn addon_pulls_are_serialized_and_completions_stay_correlated() {
        let ui_state = AppUiState::new();

        // First sync claims the in-flight pull.
        ui_state.begin_profile_addons_sync();
        assert!(ui_state.arm_profile_addons_pull());
        // A new sync beginning behind it cannot dispatch its own pull yet.
        ui_state.begin_profile_addons_sync();
        assert!(!ui_state.arm_profile_addons_pull());
        // The stale completion is consumed without settling the new sync,
        // and hands the queued profile pull to the caller.
        let stale = ui_state.consume_addon_pull_completion(true);
        assert!(!stale.board_sync_needed);
        assert_eq!(stale.queued_pull, Some(QueuedAddonPull::Profile));
        assert!(ui_state.profile_addons_sync_pending());
        assert!(!ui_state.profile_addons_pull_completed());
        // The queued pull's success only marks pull-completed; settlement
        // still waits for the board plan (finish after the plan matches).
        let owned = ui_state.consume_addon_pull_completion(true);
        assert!(owned.board_sync_needed);
        assert_eq!(owned.queued_pull, None);
        assert!(ui_state.profile_addons_pull_completed());
        assert!(ui_state.finish_profile_addons_sync());
        assert!(!ui_state.profile_addons_sync_pending());

        // A standalone pull cannot overlap either; it queues behind.
        assert!(ui_state.try_claim_standalone_addon_pull());
        ui_state.begin_profile_addons_sync();
        assert!(!ui_state.arm_profile_addons_pull());
        let standalone = ui_state.consume_addon_pull_completion(true);
        assert_eq!(standalone.queued_pull, Some(QueuedAddonPull::Profile));
        let failed = ui_state.consume_addon_pull_completion(false);
        assert!(failed.board_sync_needed);
        assert!(!ui_state.profile_addons_sync_pending());
    }

    #[test]
    fn replace_inflight_addon_pull_supersedes_outgoing_and_queued_standalone() {
        let ui_state = AppUiState::new();

        // No pending sync: nothing to claim.
        assert!(!ui_state.replace_inflight_addon_pull_with_profile());

        // An outgoing standalone pull is in flight; a new profile sync
        // begins behind it, so its pull queues.
        assert!(ui_state.try_claim_standalone_addon_pull());
        ui_state.begin_profile_addons_sync();
        assert!(!ui_state.arm_profile_addons_pull());
        assert!(ui_state.profile_addons_sync_pending());

        // Replacing discards the outgoing claim and the queued pull, and
        // claims one profile pull the caller may dispatch immediately.
        assert!(ui_state.replace_inflight_addon_pull_with_profile());
        // A second replace must not dispatch a duplicate of the armed pull.
        assert!(!ui_state.replace_inflight_addon_pull_with_profile());

        // The replaced pull's completion settles the sync as pull-completed
        // with nothing else queued behind it.
        let outcome = ui_state.consume_addon_pull_completion(true);
        assert!(outcome.board_sync_needed);
        assert_eq!(outcome.queued_pull, None);
        assert!(ui_state.profile_addons_pull_completed());
    }

    #[test]
    fn cancelled_auth_barrier_holds_until_logout_retirement() {
        let ui_state = AppUiState::new();
        let request = login_request();

        assert!(ui_state.begin_auth(request.clone()));
        let _ = ui_state.cancel_auth_attempt();
        // No retry may begin until the logout confirmation retires it.
        assert!(!ui_state.begin_auth(request.clone()));
        ui_state.retire_cancelled_auth();
        assert!(ui_state.begin_auth(request));
    }

    #[test]
    fn pending_sync_is_single_and_exactly_once() {
        let ui_state = AppUiState::new();

        ui_state.request_pending_sync();
        ui_state.request_pending_sync();
        assert!(ui_state.take_pending_sync());
        assert!(!ui_state.take_pending_sync());

        assert!(ui_state.focus_sync_elapsed(Duration::from_secs(5)));
        ui_state.mark_sync_started();
        assert!(!ui_state.focus_sync_elapsed(Duration::from_secs(5)));
        assert!(ui_state.focus_sync_elapsed(Duration::from_secs(0)));
    }
}
