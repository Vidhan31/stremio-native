//! UI-agnostic mirror of presentation-relevant state tracked in `client-core`.
//!
//! Replacing `ui.get_*()` calls with this state allows `client-core` to diff,
//! filter, and project models completely off the UI thread with zero coupling
//! to Slint or Qt QML.

use std::{
    collections::{VecDeque, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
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
    /// All phases of the profile-switch refresh barrier under one
    /// lock (pending ticket, switch started but ticket not yet
    /// created, failed-switch restoration running), so
    /// `switch_barrier_active` reads one consistent snapshot and
    /// refresh admission can be coordinated with the same state: a
    /// handoff between phases (e.g. marker cleared as the ticket is
    /// installed) must never read as "no barrier".
    switch_barrier: Mutex<SwitchBarrierState>,
    /// Serializes storage-scope and prepared-secrets commits between
    /// profile selection and failed-switch rollback. The generation
    /// is rechecked while holding it, so a rollback that read its
    /// target before a newer selection armed cannot clobber the new
    /// selection's scope or secrets after the fact.
    profile_transition: Mutex<()>,
    /// Generation whose auth projection must not be cached yet because
    /// core still shows the outgoing profile after the generation
    /// advanced. Set immediately before advancing, cleared when the
    /// switch resolves (ticket consumed or guest logout confirmed).
    auth_projection_barrier: Mutex<Option<u64>>,
    /// Local profile whose account core last successfully installed.
    /// This is the rollback target for a failed switch: the persisted
    /// active profile can already point at a profile whose pull is
    /// still pending (or has failed), whose account was never installed.
    last_installed_profile_id: Mutex<Option<String>>,
    /// Tokenless (guest) profile selected but not yet confirmed by
    /// core's logout, with the generation that selected it. Consumed
    /// when the logout lands, which is when that profile's account
    /// (the guest default) becomes the installed one.
    pending_guest_install: Mutex<Option<(u64, String)>>,
    /// Guest logout owed for a tokenless selection, by generation.
    /// Dispatched only once no switch pull is in flight and no
    /// cancelled auth attempt is running: core would otherwise
    /// accept a superseded explicit-token pull's result after the
    /// logout and install the wrong account under the guest scope.
    pending_guest_logout: Mutex<Option<u64>>,
    /// Rollback deferred until core's own logout (scheduled on an
    /// expired-token switch failure) has landed, by generation.
    /// Restoring the previous scope earlier would let that logout's
    /// guest-profile write overwrite the restored profile.
    pending_deferred_restore: Mutex<Option<(String, u64)>>,
    /// Failed-switch rollback that could not finish reconciling the
    /// persisted selection/secrets with the restored scope, by
    /// generation. Kept (with the switch barrier's restore marker)
    /// until a recovery retry succeeds, so account work stays gated
    /// against the mismatched state meanwhile.
    failed_profile_restore: Mutex<Option<(String, u64)>>,
    /// Serializes whole profile selections against rollback
    /// persisted-selection writes. Shared with `ProfileController`.
    profile_switch_lock: std::sync::Arc<tokio::sync::Mutex<()>>,
    user_pull: Mutex<UserPullState>,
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
    /// Monotonic ID of the current pending sync, incremented on every
    /// `begin_profile_addons_sync`. Settlement carries the ID observed
    /// when the board plan was checked, so a projector working from an
    /// older sync cannot settle a newer one that began meanwhile.
    sync_id: u64,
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
    /// Account key recorded when the in-flight pull was dispatched.
    /// Core discards a pull's result when the installed account's key
    /// no longer matches, so this distinguishes a suppressed outgoing
    /// completion from one still to come.
    in_flight_key: PullAccountKey,
    /// A superseded pull whose completion core will still emit (same
    /// account key as the replacement pull). The replacement pull stays
    /// queued until this completion is consumed as retired.
    retired_in_flight: bool,
    /// Account key the retired pull was dispatched under. If a later
    /// account change installs a different key, core suppresses the
    /// retired pull's completion too, so the claim must be dropped
    /// instead of waiting for a completion that will never arrive.
    retired_key: PullAccountKey,
    /// A pull requested while another was in flight, dispatched by the
    /// event loop once the in-flight completion is consumed.
    queued_pull: Option<QueuedAddonPull>,
}

/// Account key a claimed add-on pull will read in core.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum PullAccountKey {
    /// Not recorded yet (queued pull claimed, dispatch not yet noted).
    #[default]
    Unknown,
    /// Guest pull (no account key).
    Guest,
    /// Pull under this account key.
    Key(AuthKey),
}

impl From<Option<AuthKey>> for PullAccountKey {
    fn from(key: Option<AuthKey>) -> Self {
        match key {
            Some(key) => Self::Key(key),
            None => Self::Guest,
        }
    }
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

/// Outcome of settling a profile add-on sync by the ID whose
/// completed pull the caller checked (see
/// [`AppUiState::settle_profile_addons_sync_for`]).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfileAddonsSyncSettlement {
    /// This caller settled the sync now.
    Settled,
    /// The same sync was already settled (e.g. by a concurrent
    /// projector); the caller's projection remains valid.
    AlreadySettled,
    /// A newer sync superseded the caller's sync; its projection is
    /// stale and must be discarded before it reaches the UI.
    Superseded,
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
    state.in_flight_key = PullAccountKey::Unknown;
    Some(effective)
}

#[derive(Debug)]
struct PendingAuth {
    id: u64,
    request: AuthRequest,
}

/// A retired attempt, kept only so its late completion can be told
/// apart from an identical live retry's. Holds a fingerprint of the
/// request instead of the request itself: the credential-bearing
/// value must not linger in memory after the attempt's barrier is
/// released, while core still identifies completions by request
/// value, so equality has to be checked against something derived
/// from that value.
#[derive(Debug)]
struct RetiredAuth {
    id: u64,
    fingerprint: u64,
}

impl RetiredAuth {
    fn from_pending(pending: &PendingAuth) -> Self {
        Self {
            id: pending.id,
            fingerprint: auth_request_fingerprint(&pending.request),
        }
    }
}

/// Fingerprints an auth request for equality matching without
/// retaining the request. Hashes the variant discriminant and every
/// field, so two requests fingerprint alike exactly when they are
/// equal (up to hash collision). The match is exhaustive: a new
/// upstream variant must be fingerprinted here before it compiles.
fn auth_request_fingerprint(request: &AuthRequest) -> u64 {
    let mut hasher = DefaultHasher::new();
    match request {
        AuthRequest::Login {
            email,
            password,
            facebook,
        } => {
            0u8.hash(&mut hasher);
            email.hash(&mut hasher);
            password.hash(&mut hasher);
            facebook.hash(&mut hasher);
        }
        AuthRequest::Register {
            email,
            password,
            gdpr_consent,
        } => {
            1u8.hash(&mut hasher);
            email.hash(&mut hasher);
            password.hash(&mut hasher);
            gdpr_consent.tos.hash(&mut hasher);
            gdpr_consent.privacy.hash(&mut hasher);
            gdpr_consent.marketing.hash(&mut hasher);
            gdpr_consent.from.hash(&mut hasher);
        }
        AuthRequest::Facebook { token } => {
            2u8.hash(&mut hasher);
            token.hash(&mut hasher);
        }
        AuthRequest::Apple {
            token,
            sub,
            email,
            name,
        } => {
            3u8.hash(&mut hasher);
            token.hash(&mut hasher);
            sub.hash(&mut hasher);
            email.hash(&mut hasher);
            name.hash(&mut hasher);
        }
        AuthRequest::LoginWithToken { token } => {
            4u8.hash(&mut hasher);
            token.hash(&mut hasher);
        }
    }
    hasher.finish()
}

#[derive(Debug, Default)]
struct AuthState {
    pending: Option<PendingAuth>,
    cancelled: Option<PendingAuth>,
    /// Attempts whose barrier was released (logout confirmation) while
    /// their core future may still complete. Keeping a fingerprint of
    /// the request lets the first matching completion be consumed as
    /// the retired attempt's instead of completing an identical live
    /// retry, without retaining the credential itself; entries are
    /// dropped as their completions are consumed or superseded by a
    /// live success.
    retired: VecDeque<RetiredAuth>,
    /// A logout requested while a cancelled attempt is still running in
    /// core: dispatch the logout only once that attempt settles, so core
    /// cannot consume its late result as an identical retry's.
    logout_on_settle: bool,
    /// Generation for which a logout was already dispatched by the
    /// cancelled attempt's settle handler. Keyed by generation (which
    /// advances on every profile selection) so a logout dispatched
    /// for an earlier selection/account can never satisfy a later
    /// selection's guest logout or a later account's explicit
    /// sign-out. Lets a caller racing that settlement tell "already
    /// logged out for my generation" apart from "settled without a
    /// logout for me".
    logout_dispatched_on_settle: Option<u64>,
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

/// Phases of the profile-switch refresh barrier, kept under one lock
/// so the barrier always reads as one state across handoffs between
/// phases (see the `switch_barrier` field).
#[derive(Debug, Default)]
struct SwitchBarrierState {
    /// Deferred library/notification sync ticket of the in-flight
    /// profile switch.
    ticket: Option<PostUserPullSync>,
    /// Generation of a switch that started (persisted selection and
    /// storage scope already changing) but whose ticket has not been
    /// created yet — or, for a tokenless selection, whose guest
    /// logout core has not confirmed yet. Covers the windows in
    /// which a manual refresh must not dispatch against the outgoing
    /// account under the target scope.
    pending: Option<u64>,
    /// Generation whose failed-switch scope restoration is still
    /// running; manual refreshes stay retained until it finishes.
    restore: Option<u64>,
    /// Predecessor state captured when the current `pending`
    /// generation was armed, so a successor whose persisted-selection
    /// write fails before committing can hand ownership back to the
    /// predecessor switch (whose ticket/pending marker it displaced)
    /// instead of orphaning it.
    arm_rollback: Option<SwitchArmRollback>,
}

#[derive(Debug)]
struct SwitchArmRollback {
    generation: u64,
    predecessor_generation: u64,
    predecessor_pending: Option<u64>,
    predecessor_auth_barrier: Option<u64>,
}

impl SwitchBarrierState {
    fn is_active(&self, current_generation: u64) -> bool {
        // A restore marker from a superseded generation no longer
        // owns the barrier (a newer selection armed since); the
        // newer pending marker/ticket keeps it active on its own.
        self.ticket.is_some() || self.pending.is_some() || self.restore == Some(current_generation)
    }
}

/// Which user pull currently owns the single in-flight slot. Core reports
/// completions with only an account UID (success) or the still-installed
/// profile's UID (failure), so overlapping pulls cannot be told apart by
/// their completions; serializing dispatch keeps each completion correlated
/// with the pull that owns it.
#[derive(Clone, Debug, Eq, PartialEq)]
enum UserPullKind {
    /// Tokenless refresh pull against the installed profile.
    Refresh,
    /// Profile-switch pull carrying the target profile's token. The
    /// profile id names the account this pull installs on success, so a
    /// superseded success can update the newer ticket's rollback target.
    Switch { generation: u64, profile_id: String },
}

/// A profile-switch pull deferred until the in-flight pull completes.
#[derive(Debug)]
struct QueuedSwitchUserPull {
    token: AuthKey,
    generation: u64,
    profile_id: String,
}

#[derive(Debug, Default)]
struct UserPullState {
    in_flight: Option<UserPullKind>,
    queued_switch: Option<QueuedSwitchUserPull>,
    /// A manual refresh retained while a pull was in flight. Kept under
    /// this lock (not a separate atomic) so the claim-or-queue decision
    /// in `try_claim_refresh_user_pull` is atomic with the slot release
    /// in the consume paths: a request either queues here before the
    /// release drain, or claims the freed slot afterwards.
    pending_sync: bool,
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
/// in-flight pull, but only when it still belongs to the current
/// profile selection. A token queued for a superseded selection (a
/// newer profile, tokenless guest included, was selected after it
/// queued) is discarded unclaimed, so no handoff can dispatch a stale
/// token and install an account the user has moved away from.
fn take_queued_switch_pull(state: &mut UserPullState, current_generation: u64) -> Option<AuthKey> {
    let queued = state.queued_switch.take()?;
    if queued.generation != current_generation {
        return None;
    }
    state.in_flight = Some(UserPullKind::Switch {
        generation: queued.generation,
        profile_id: queued.profile_id,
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
            switch_barrier: Mutex::new(SwitchBarrierState::default()),
            profile_transition: Mutex::new(()),
            auth_projection_barrier: Mutex::new(None),
            last_installed_profile_id: Mutex::new(None),
            pending_guest_install: Mutex::new(None),
            pending_guest_logout: Mutex::new(None),
            pending_deferred_restore: Mutex::new(None),
            failed_profile_restore: Mutex::new(None),
            profile_switch_lock: std::sync::Arc::new(tokio::sync::Mutex::new(())),
            user_pull: Mutex::new(UserPullState::default()),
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
        state.sync_id = state.sync_id.wrapping_add(1);
        state.pending = true;
        state.armed = false;
        state.pull_completed = false;
        // A pull queued under the outgoing profile is superseded by this
        // sync's own pull. An in-flight pull is preserved: its completion
        // (or its silent discard on account change) is consumed first.
        state.queued_pull = None;
    }

    /// Claims the pending sync's pull. Returns `true` when the caller may
    /// dispatch it now; when another pull is still in flight (or retired
    /// and awaiting its completion) the pull is queued instead and the
    /// caller must not dispatch yet, so completions stay correlated with
    /// the pull that owns them. `auth_key` is the account key the pull
    /// will read in core (`None` for a guest pull).
    pub fn arm_profile_addons_pull(&self, auth_key: Option<AuthKey>) -> bool {
        let mut state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.pending || state.pull_completed {
            return false;
        }
        if state.in_flight || state.retired_in_flight {
            state.queued_pull = Some(QueuedAddonPull::Profile);
            return false;
        }
        state.armed = true;
        state.in_flight = true;
        state.in_flight_key = PullAccountKey::from(auth_key);
        true
    }

    /// Records the account key of a queued pull claimed by a completion
    /// consumption, at the moment the caller actually dispatches it.
    pub fn note_addon_pull_dispatched(&self, auth_key: Option<AuthKey>) {
        let mut state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.in_flight {
            state.in_flight_key = PullAccountKey::from(auth_key);
        }
    }

    /// Supersedes any outgoing in-flight pull with the pending profile
    /// sync's pull, once the target account is installed. Core discards
    /// the outgoing pull's result without a completion when the account
    /// key changed, so a different (or unknown) key replaces the claim
    /// and the caller may dispatch now. With the same key core will
    /// still emit the outgoing completion: it is retired instead, the
    /// profile pull stays queued, and `false` is returned until the
    /// retired completion is consumed. An already-dispatched armed pull
    /// for this sync is left alone and returns `false`.
    pub fn replace_inflight_addon_pull_with_profile(&self, target_key: Option<AuthKey>) -> bool {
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
        if state.retired_in_flight {
            // A retired pull under a different account key will have
            // its completion suppressed by core once this key is
            // installed: drop the stale claim and claim below instead
            // of queueing behind a completion that never arrives.
            let target = PullAccountKey::from(target_key.clone());
            if state.retired_key != PullAccountKey::Unknown && state.retired_key != target {
                state.retired_in_flight = false;
                state.retired_key = PullAccountKey::Unknown;
            } else {
                state.queued_pull = Some(QueuedAddonPull::Profile);
                return false;
            }
        }
        if state.in_flight && state.in_flight_key == PullAccountKey::from(target_key.clone()) {
            state.retired_in_flight = true;
            state.retired_key = state.in_flight_key.clone();
            state.in_flight = false;
            state.in_flight_key = PullAccountKey::Unknown;
            state.armed = false;
            state.pull_completed = false;
            state.queued_pull = Some(QueuedAddonPull::Profile);
            return false;
        }
        state.armed = true;
        state.in_flight = true;
        state.in_flight_key = PullAccountKey::from(target_key);
        state.pull_completed = false;
        state.queued_pull = None;
        true
    }

    /// Claims a standalone add-on pull, serialized behind any in-flight
    /// pull like [`Self::arm_profile_addons_pull`]. Returns `true` when the
    /// caller may dispatch now.
    pub fn try_claim_standalone_addon_pull(&self, auth_key: Option<AuthKey>) -> bool {
        let mut state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.in_flight || state.retired_in_flight {
            if state.queued_pull.is_none() {
                state.queued_pull = Some(QueuedAddonPull::Standalone);
            }
            return false;
        }
        state.in_flight = true;
        state.in_flight_key = PullAccountKey::from(auth_key);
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
        // The only outstanding pull is the retired outgoing one (the
        // replacement pull has not been dispatched yet), so this
        // completion belongs to it and settles nothing; it hands the
        // queued replacement pull to the caller.
        if state.retired_in_flight && !state.in_flight {
            state.retired_in_flight = false;
            state.retired_key = PullAccountKey::Unknown;
            let queued_pull = take_queued_pull(&mut state);
            return AddonPullCompletion {
                board_sync_needed: false,
                queued_pull,
            };
        }
        state.in_flight = false;
        state.in_flight_key = PullAccountKey::Unknown;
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
    /// core discards silently instead of emitting a completion when the
    /// account key changed (`current_key` is the key now installed).
    /// Dispatches a queued pull immediately (claiming it) so it is not
    /// stranded. With the same key core will still emit the outgoing
    /// completion, so the claim is retired and the queued pull waits for
    /// it. An armed pull is left alone: it was dispatched for the current
    /// sync after the account change was initiated (e.g. the guest pull
    /// queued behind a switch's logout), and its completion is still
    /// coming.
    #[must_use]
    pub fn invalidate_inflight_addon_pull(
        &self,
        current_key: Option<AuthKey>,
    ) -> Option<QueuedAddonPull> {
        let mut state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.armed {
            return None;
        }
        if state.retired_in_flight {
            // Same key: core still emits the retired completion, so
            // the queued pull waits for it. Different (known) key:
            // core suppresses that completion, so drop the stale
            // retired claim and hand the queued pull over now.
            let current = PullAccountKey::from(current_key);
            if state.retired_key == PullAccountKey::Unknown || state.retired_key == current {
                return None;
            }
            state.retired_in_flight = false;
            state.retired_key = PullAccountKey::Unknown;
            return take_queued_pull(&mut state);
        }
        if state.in_flight && state.in_flight_key == PullAccountKey::from(current_key) {
            state.retired_in_flight = true;
            state.retired_key = state.in_flight_key.clone();
            state.in_flight = false;
            state.in_flight_key = PullAccountKey::Unknown;
            return None;
        }
        state.in_flight = false;
        state.in_flight_key = PullAccountKey::Unknown;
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

    /// The ID of the pending sync whose pull already completed, if any.
    /// Callers that check the board plan against this completion carry
    /// the ID into [`Self::settle_profile_addons_sync_for`], so an older
    /// projector finishing late cannot settle a newer sync that began
    /// (and armed its own pull) in the meantime.
    #[must_use]
    pub fn profile_addons_pull_completed_sync_id(&self) -> Option<u64> {
        let state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (state.pending && state.pull_completed).then_some(state.sync_id)
    }

    /// Settles the pending sync only when it is still the sync whose
    /// completed pull the caller checked (`sync_id`) and that pull is
    /// complete. Distinguishes that settlement from an already-settled
    /// sync with the same ID (a concurrent projector settled it first;
    /// the caller's projection is still valid) and from a superseded
    /// sync (a newer sync owns the state now; the caller's projection
    /// is stale and must be discarded). All under the one state lock.
    #[must_use]
    pub fn settle_profile_addons_sync_for(&self, sync_id: u64) -> ProfileAddonsSyncSettlement {
        let mut state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.sync_id != sync_id {
            ProfileAddonsSyncSettlement::Superseded
        } else if !state.pending {
            ProfileAddonsSyncSettlement::AlreadySettled
        } else if state.pull_completed {
            state.pending = false;
            state.armed = false;
            state.pull_completed = false;
            ProfileAddonsSyncSettlement::Settled
        } else {
            ProfileAddonsSyncSettlement::Superseded
        }
    }

    /// Whether `sync_id` has been superseded by a newer sync (peek
    /// only; settling is [`Self::settle_profile_addons_sync_for`]'s).
    #[must_use]
    pub fn profile_addons_sync_superseded(&self, sync_id: u64) -> bool {
        let state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.sync_id != sync_id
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

    /// Whether this sync's add-on pull was claimed for dispatch (armed
    /// and in flight), e.g. to dispatch it once a deferred logout lands.
    #[must_use]
    pub fn armed_addon_pull_in_flight(&self) -> bool {
        let state = self
            .profile_addons_sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.armed && state.in_flight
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

    /// Starts a profile switch's barrier before the persisted
    /// selection or storage scope changes: arms the auth-projection
    /// barrier, advances the generation, and marks the switch pending
    /// so manual refreshes stay retained from this moment until the
    /// switch resolves (ticket created/consumed, tokenless selection,
    /// failure release, or rollback finishing). Returns the new
    /// generation, which the switch ticket must reuse.
    pub fn arm_switch_barrier(&self) -> u64 {
        let predecessor_generation = self.profile_generation();
        let predecessor_auth_barrier = *self
            .auth_projection_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.begin_auth_projection_barrier();
        let generation = self.advance_profile_generation();
        {
            let mut barrier = self
                .switch_barrier
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            barrier.arm_rollback = Some(SwitchArmRollback {
                generation,
                predecessor_generation,
                predecessor_pending: barrier.pending,
                predecessor_auth_barrier,
            });
            barrier.pending = Some(generation);
        }
        // A failed-switch restore owed by an older generation is
        // superseded by this selection: its retry target must not be
        // replayed against the new profile.
        self.clear_failed_profile_restore_for_other_generation(generation);
        generation
    }

    /// Commits an armed switch barrier once its persisted selection
    /// succeeded: the predecessor state captured at arm time is no
    /// longer restorable (the successor now owns the barrier).
    pub fn commit_switch_arm(&self, generation: u64) {
        let mut barrier = self
            .switch_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if barrier
            .arm_rollback
            .as_ref()
            .is_some_and(|rollback| rollback.generation == generation)
        {
            barrier.arm_rollback = None;
        }
    }

    /// Rolls back an armed-but-uncommitted switch barrier after its
    /// persisted-selection write failed, handing ownership back to
    /// the predecessor switch: generation, pending marker, and auth
    /// projection barrier return to their pre-arm values so the
    /// predecessor's ticket can still complete (or fail and roll
    /// back) normally. Returns `false` when the arm already
    /// committed (or a newer selection superseded it), in which case
    /// nothing was restored. Selections are serialized by the switch
    /// lock, so no newer arm can interleave with this rollback.
    pub fn rollback_failed_switch_arm(&self, generation: u64) -> bool {
        let snapshot = {
            let mut barrier = self
                .switch_barrier
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(rollback) = barrier.arm_rollback.as_ref() else {
                return false;
            };
            if rollback.generation != generation || barrier.pending != Some(generation) {
                return false;
            }
            if self.profile_generation() != generation {
                return false;
            }
            let snapshot = barrier.arm_rollback.take().expect("checked above");
            barrier.pending = snapshot.predecessor_pending;
            snapshot
        };
        self.profile_generation
            .store(snapshot.predecessor_generation, Ordering::SeqCst);
        {
            let mut barrier = self
                .auth_projection_barrier
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if *barrier == Some(generation) {
                *barrier = snapshot.predecessor_auth_barrier;
            }
        }
        true
    }

    /// Releases the switch-pending marker without a ticket (failed
    /// switch startup before the ticket existed), but only when the
    /// marker still belongs to `generation`: a selection that failed
    /// before arming must not clear a newer switch's barrier.
    pub fn release_switch_pending_for(&self, generation: u64) {
        self.clear_switch_pending_for(generation);
    }

    fn clear_switch_pending_for(&self, generation: u64) {
        let mut barrier = self
            .switch_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if barrier.pending == Some(generation) {
            barrier.pending = None;
        }
    }

    /// Arms the auth-projection barrier for the next generation. Must be
    /// called immediately before [`Self::advance_profile_generation`] on
    /// a profile switch, even when no auth attempt is pending: a queued
    /// pre-switch model update processed after the advance would
    /// otherwise cache the outgoing profile's email/avatar under the new
    /// generation and suppress the target profile's identical projection.
    pub fn begin_auth_projection_barrier(&self) {
        let next = self.profile_generation() + 1;
        *self
            .auth_projection_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(next);
    }

    /// Whether auth projections for the current generation must not be
    /// cached yet (see [`Self::begin_auth_projection_barrier`]).
    #[must_use]
    pub fn auth_projection_barrier_active(&self) -> bool {
        let barrier = self
            .auth_projection_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *barrier == Some(self.profile_generation())
    }

    /// Clears the barrier when the current generation's switch resolves
    /// without a ticket (guest logout confirmed).
    pub fn end_auth_projection_barrier_current(&self) {
        let mut barrier = self
            .auth_projection_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *barrier == Some(self.profile_generation()) {
            *barrier = None;
        }
    }

    /// Clears the auth-projection barrier only when it belongs to
    /// `generation` (failed switch startup released its own barrier
    /// without touching a newer switch's).
    pub fn end_auth_projection_barrier_for(&self, generation: u64) {
        let mut barrier = self
            .auth_projection_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *barrier == Some(generation) {
            *barrier = None;
        }
    }

    #[must_use]
    pub fn profile_generation(&self) -> u64 {
        self.profile_generation.load(Ordering::Acquire)
    }

    /// Records `profile_id` as the local profile whose account core has
    /// installed. Used at startup (the persisted profile's account is
    /// what core loaded) and whenever an install is observed.
    pub fn note_profile_installed(&self, profile_id: &str) {
        *self
            .last_installed_profile_id
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(profile_id.to_owned());
    }

    fn last_installed_profile_id(&self) -> Option<String> {
        self.last_installed_profile_id
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Defers library/notification sync until the pulled account is installed.
    ///
    /// The rollback target is the last successfully installed profile,
    /// not the most recently persisted selection: while B's pull is
    /// pending A is still installed, so a switch to C keeps A as the
    /// target even though B is already persisted; if B's superseded
    /// pull then installs, [`Self::consume_user_pull_success`] advances
    /// both the tracker and this ticket's target to B. The pending
    /// ticket's own target is inherited next (it encodes the same
    /// installed account), and `previous_profile_id` (the persisted
    /// selection before this switch) is only the fallback for when no
    /// install has been observed yet, in which case it also seeds the
    /// tracker.
    pub fn begin_post_user_pull_sync(
        &self,
        generation: u64,
        uid: UID,
        previous_profile_id: Option<String>,
    ) {
        // Read the tracker and write the ticket under the same lock
        // acquisition, so a superseded pull installing concurrently
        // either lands before (tracker already advanced) or after
        // (its completion path updates this ticket's target).
        let (installed, resolved) = {
            let mut barrier = self
                .switch_barrier
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let installed = self.last_installed_profile_id();
            let inherited = barrier
                .ticket
                .as_ref()
                .and_then(|ticket| ticket.previous_profile_id.clone());
            let resolved = installed.clone().or(inherited).or(previous_profile_id);
            barrier.ticket = Some(PostUserPullSync {
                generation,
                uid,
                previous_profile_id: resolved.clone(),
            });
            // The ticket now owns the switch barrier for this
            // generation. Clearing the pending marker in the same
            // locked transition keeps the barrier continuously
            // active across the handoff.
            if barrier.pending == Some(generation) {
                barrier.pending = None;
            }
            (installed, resolved)
        };
        if installed.is_none()
            && let Some(seeded) = resolved
        {
            // Seed only if still absent: a real install observed in
            // the meantime wins over this fallback.
            let mut tracker = self
                .last_installed_profile_id
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if tracker.is_none() {
                *tracker = Some(seeded);
            }
        }
    }

    /// Retires the pending switch ticket when a newer selection has
    /// superseded it. Only a ticket from an older generation is
    /// dropped: a ticket belonging to the current generation (a newer
    /// switch that already took over) is left untouched, so a delayed
    /// retirement cannot clear it.
    pub fn retire_superseded_post_user_pull_sync(&self) {
        let current = self.profile_generation();
        let mut barrier = self
            .switch_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if barrier
            .ticket
            .as_ref()
            .is_some_and(|ticket| ticket.generation != current)
        {
            barrier.ticket = None;
        }
    }

    /// Starts a tokenless (guest) profile selection: retires the
    /// superseded switch ticket immediately (no pull will ever resolve
    /// it, and leaving it would hold the switch barrier forever) and
    /// remembers the selected profile so its install can be recorded
    /// when core confirms the logout (see
    /// [`Self::note_guest_profile_installed`]).
    ///
    /// The switch-pending barrier marker is deliberately NOT cleared
    /// here: no ticket will own this generation's barrier, so it
    /// stays active until the guest install is confirmed on logout.
    /// Clearing it early would let a manual refresh dispatch against
    /// the outgoing account while the guest storage scope is already
    /// active (worst when the logout is deferred behind a cancelled
    /// login that has not settled yet).
    pub fn begin_tokenless_profile_selection(&self, profile_id: &str) {
        self.retire_superseded_post_user_pull_sync();
        *self
            .pending_guest_install
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some((self.profile_generation(), profile_id.to_owned()));
    }

    /// Records the tokenless profile's install on core's logout
    /// confirmation: it becomes the last installed profile, and a
    /// newer switch ticket pending since (selected before the logout
    /// landed) gets it as its rollback target, since core processes
    /// the logout before that switch's pull.
    pub fn note_guest_profile_installed(&self) {
        let pending_guest = self
            .pending_guest_install
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let Some((guest_generation, profile_id)) = pending_guest else {
            return;
        };
        self.note_profile_installed(&profile_id);
        let mut barrier = self
            .switch_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(ticket) = barrier.ticket.as_mut()
            && ticket.generation != guest_generation
        {
            ticket.previous_profile_id = Some(profile_id);
        }
        // The guest install also releases this selection's pending
        // barrier marker (a newer switch's marker/ticket, if any,
        // keeps the barrier active on its own).
        if barrier.pending == Some(guest_generation) {
            barrier.pending = None;
        }
    }

    /// The lock serializing whole profile selections (shared with
    /// `ProfileController`).
    #[must_use]
    pub fn profile_switch_lock(&self) -> std::sync::Arc<tokio::sync::Mutex<()>> {
        std::sync::Arc::clone(&self.profile_switch_lock)
    }

    /// The transition lock guarding storage-scope/secrets commits;
    /// refresh admission (`dispatch_sync_now_actions`) holds it
    /// across claim + dispatch so admission and scope changes are
    /// serialized against each other.
    pub fn profile_transition_lock(&self) -> std::sync::MutexGuard<'_, ()> {
        self.profile_transition
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Records the guest logout owed for a tokenless selection.
    pub fn store_pending_guest_logout(&self, generation: u64) {
        *self
            .pending_guest_logout
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(generation);
    }

    /// Drops a pending guest logout (its logout was dispatched by
    /// another path).
    pub fn clear_pending_guest_logout(&self) {
        *self
            .pending_guest_logout
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// Drops the pending guest logout only when it still belongs to
    /// `generation`: a delayed clear for an older selection must not
    /// erase a newer selection's pending logout.
    pub fn clear_pending_guest_logout_for(&self, generation: u64) {
        let mut pending = self
            .pending_guest_logout
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *pending == Some(generation) {
            *pending = None;
        }
    }

    #[must_use]
    pub fn guest_logout_pending(&self) -> bool {
        self.pending_guest_logout
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    /// The generation owning the pending guest logout, if any.
    #[must_use]
    pub fn pending_guest_logout_generation(&self) -> Option<u64> {
        *self
            .pending_guest_logout
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Dispatches the pending guest logout when it may dispatch now,
    /// as one operation ordered against profile selection and
    /// switch-pull admission: the pending generation, the current
    /// generation, the switch-pull slot, and the cancelled-auth
    /// state are all validated while holding the pending-logout and
    /// user-pull locks, and `dispatch` runs under those same locks,
    /// so a newer selection cannot store its own pending logout or
    /// claim the pull slot between validation and dispatch. (Lock
    /// order: pending guest logout, then user pull, then auth.)
    /// A superseded pending logout is dropped under the same guard
    /// that observed it.
    pub fn dispatch_pending_guest_logout_if_ready(&self, dispatch: impl FnOnce()) -> bool {
        let mut pending = self
            .pending_guest_logout
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let current = self.profile_generation();
        match *pending {
            Some(generation) if generation == current => {}
            Some(_) => {
                *pending = None;
                return false;
            }
            None => return false,
        }
        let state = self
            .user_pull
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if matches!(state.in_flight, Some(UserPullKind::Switch { .. })) {
            return false;
        }
        if self.has_cancelled_auth() {
            return false;
        }
        dispatch();
        *pending = None;
        true
    }

    /// Takes the pending guest logout when it may dispatch now (see
    /// [`Self::dispatch_pending_guest_logout_if_ready`]).
    pub fn take_pending_guest_logout_if_ready(&self) -> bool {
        self.dispatch_pending_guest_logout_if_ready(|| {})
    }

    /// Defers a failed switch's rollback until core's logout lands.
    pub fn store_pending_deferred_restore(&self, profile_id: String, generation: u64) {
        *self
            .pending_deferred_restore
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((profile_id, generation));
    }

    /// Takes a deferred rollback, if any.
    pub fn take_pending_deferred_restore(&self) -> Option<(String, u64)> {
        self.pending_deferred_restore
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }

    /// Records a failed-switch rollback that did not finish
    /// reconciling: its retry target stays owed until a recovery
    /// retry succeeds (see [`Self::take_failed_profile_restore`]).
    pub fn store_failed_profile_restore(&self, profile_id: String, generation: u64) {
        *self
            .failed_profile_restore
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((profile_id, generation));
    }

    /// Takes the failed-restore retry target, if any, for a recovery
    /// retry (manual Refresh). A target from a superseded generation
    /// is discarded: a newer selection owns reconciliation now.
    pub fn take_failed_profile_restore(&self) -> Option<(String, u64)> {
        let taken = self
            .failed_profile_restore
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        taken.filter(|(_, generation)| *generation == self.profile_generation())
    }

    /// Whether a failed restore for `profile_id` is still owed under
    /// `generation` (re-selecting the already-persisted profile must
    /// retry reconciliation instead of taking the no-op branch).
    #[must_use]
    pub fn failed_profile_restore_matches(&self, profile_id: &str, generation: u64) -> bool {
        self.failed_profile_restore
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|(id, stored_gen)| id == profile_id && *stored_gen == generation)
    }

    fn clear_failed_profile_restore_for_other_generation(&self, generation: u64) {
        let mut failed = self
            .failed_profile_restore
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if failed
            .as_ref()
            .is_some_and(|(_, stored_gen)| *stored_gen != generation)
        {
            *failed = None;
        }
    }

    /// Commits a freshly selected profile's prepared secrets and
    /// storage scope under the profile-transition lock, serializing
    /// against rollback writes (see `profile_transition`).
    pub fn commit_prepared_profile_scope(
        &self,
        prepared: crate::secure_settings::PreparedProfile,
        profile_id: &str,
    ) {
        let _guard = self
            .profile_transition
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::secure_settings::commit_prepared_profile(prepared);
        core_env::set_active_profile_scope(profile_id);
    }

    /// Restores the rollback target's storage scope only if
    /// `generation` is still current, checked under the transition
    /// lock. Returns `false` when a newer selection superseded the
    /// failed switch: its scope must not be clobbered.
    pub fn restore_profile_scope_if_current(&self, generation: u64, profile_id: &str) -> bool {
        let _guard = self
            .profile_transition
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.profile_generation() != generation {
            return false;
        }
        core_env::set_active_profile_scope(profile_id);
        true
    }

    /// Commits a rollback's prepared secrets and storage scope only
    /// if `generation` is still current, checked under the transition
    /// lock together with the writes. Returns `false` when
    /// superseded meanwhile.
    pub fn commit_restored_profile_if_current(
        &self,
        generation: u64,
        prepared: crate::secure_settings::PreparedProfile,
        profile_id: &str,
    ) -> bool {
        let _guard = self
            .profile_transition
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.profile_generation() != generation {
            return false;
        }
        crate::secure_settings::commit_prepared_profile(prepared);
        core_env::set_active_profile_scope(profile_id);
        true
    }

    #[must_use]
    pub fn post_user_pull_sync_pending(&self) -> bool {
        self.switch_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .ticket
            .is_some()
    }

    /// Marks a failed switch's scope restoration as running for
    /// `generation`, keeping manual refreshes retained (see
    /// [`Self::switch_barrier_active`]) until it finishes.
    pub fn begin_profile_restore(&self, generation: u64) {
        self.switch_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .restore = Some(generation);
    }

    /// Clears the restoration marker for `generation` when it finishes.
    pub fn end_profile_restore(&self, generation: u64) {
        let mut barrier = self
            .switch_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if barrier.restore == Some(generation) {
            barrier.restore = None;
        }
    }

    /// Whether a profile switch (or its failed-switch restoration) is
    /// still resolving, so a manual refresh must be retained rather than
    /// dispatched against a mismatched account/storage scope. Reads
    /// all barrier phases under their one lock, so a handoff between
    /// phases never reads as inactive.
    #[must_use]
    pub fn switch_barrier_active(&self) -> bool {
        self.switch_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_active(self.profile_generation())
    }

    /// Returns true exactly once for the pending profile switch's pull.
    ///
    /// A success for a different account does not consume the ticket. Refresh
    /// pulls are additionally serialized away while a ticket is pending (see
    /// `WindowController::sync_now`), which covers local profiles that share
    /// an account and therefore cannot be told apart by UID alone.
    pub fn take_post_user_pull_sync(&self, uid: &UID) -> bool {
        let mut barrier = self
            .switch_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(ticket) = barrier.ticket.as_ref() else {
            return false;
        };
        if ticket.generation != self.profile_generation() {
            barrier.ticket = None;
            return false;
        }
        if ticket.uid.is_some() && ticket.uid != *uid {
            return false;
        }
        let generation = ticket.generation;
        barrier.ticket = None;
        let mut barrier = self
            .auth_projection_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *barrier == Some(generation) {
            *barrier = None;
        }
        true
    }

    /// Failure counterpart of [`Self::take_post_user_pull_sync`].
    ///
    /// A failed pull reports the account still installed in core rather than
    /// the pull's target, so it cannot be correlated by UID; serialization of
    /// refresh pulls while a ticket is pending is what keeps unrelated
    /// failures from consuming it.
    pub fn take_post_user_pull_sync_on_failure(&self) -> Option<UID> {
        let ticket = self
            .switch_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .ticket
            .take();
        ticket
            .filter(|ticket| ticket.generation == self.profile_generation())
            .map(|ticket| ticket.uid)
    }

    /// Claims the single in-flight slot for a tokenless refresh pull.
    /// When a pull is already in flight the refresh is retained as
    /// pending in the same locked decision, so the queueing cannot be
    /// overtaken by the in-flight pull's completion releasing the slot
    /// and draining the (not yet queued) request. A request arriving
    /// after that release instead claims the now-free slot directly.
    /// Returns `true` when the caller may dispatch now, so at most one
    /// user pull is ever outstanding.
    ///
    /// Admission is also coordinated with the switch barrier: while
    /// a switch (or its restoration) owns the barrier, the refresh
    /// is retained instead of claimed. The barrier is read under
    /// the user-pull lock (lock order: user-pull, then switch
    /// barrier — the same order the completion paths use), so a
    /// switch arming between a caller's barrier check and this
    /// claim cannot slip a refresh dispatch past it.
    pub fn try_claim_refresh_user_pull(&self) -> bool {
        let mut state = self
            .user_pull
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.switch_barrier_active() {
            state.pending_sync = true;
            return false;
        }
        if state.in_flight.is_some() {
            state.pending_sync = true;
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
    pub fn try_claim_switch_user_pull(
        &self,
        token: AuthKey,
        generation: u64,
        profile_id: &str,
    ) -> bool {
        self.claim_switch_user_pull_and_dispatch(token, generation, profile_id, || {})
    }

    /// Claims the switch pull and runs `dispatch` under the user-pull
    /// lock, binding claim and dispatch to the same profile
    /// transition: ownership (`generation` still current) is
    /// revalidated at claim time — including when the slot is free,
    /// so a delayed task racing a newer selection cannot send a
    /// stale profile's token under the newer scope — and dispatch
    /// happens before any newer selection can claim the slot.
    /// Returns `true` when the pull was claimed and dispatched; a
    /// stale generation is rejected without claiming or queuing.
    pub fn claim_switch_user_pull_and_dispatch(
        &self,
        token: AuthKey,
        generation: u64,
        profile_id: &str,
        dispatch: impl FnOnce(),
    ) -> bool {
        let mut state = self
            .user_pull
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if generation != self.profile_generation() {
            return false;
        }
        if state.in_flight.is_some() {
            state.queued_switch = Some(QueuedSwitchUserPull {
                token,
                generation,
                profile_id: profile_id.to_owned(),
            });
            return false;
        }
        state.in_flight = Some(UserPullKind::Switch {
            generation,
            profile_id: profile_id.to_owned(),
        });
        dispatch();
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
        let queued_switch_token = take_queued_switch_pull(&mut state, self.profile_generation());
        let (resolved_switch_uid, completed_refresh, previous_profile_id, resolved_gen) = match kind
        {
            Some(UserPullKind::Refresh) => (None, true, None, None),
            Some(UserPullKind::Switch {
                generation,
                profile_id,
            }) => {
                // This pull installed its profile's account in core.
                // Record it even when superseded: it is from now on
                // the last installed profile (and the rollback target
                // of any newer pending ticket).
                self.note_profile_installed(&profile_id);
                let (uid, previous) = self.take_switch_ticket(generation);
                if uid.is_none() {
                    // A superseded switch pull still installed its
                    // account in core: the newer ticket's rollback
                    // target becomes this profile, whose account is
                    // now the installed one.
                    let mut barrier = self
                        .switch_barrier
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some(ticket) = barrier.ticket.as_mut()
                        && ticket.generation != generation
                    {
                        ticket.previous_profile_id = Some(profile_id);
                    }
                }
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
        let queued_switch_token = take_queued_switch_pull(&mut state, self.profile_generation());
        let (resolved_switch_uid, completed_refresh, previous_profile_id, resolved_gen) = match kind
        {
            Some(UserPullKind::Refresh) => (None, true, None, None),
            Some(UserPullKind::Switch { generation, .. }) => {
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
        take_queued_switch_pull(&mut state, self.profile_generation())
    }

    /// Takes the switch ticket only when it belongs to `generation` and
    /// that generation is still current. Returns the ticket's account UID
    /// together with the profile active before the switch.
    fn take_switch_ticket(&self, generation: u64) -> (Option<UID>, Option<String>) {
        if generation != self.profile_generation() {
            return (None, None);
        }
        let mut barrier = self
            .switch_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let result = match barrier.ticket.as_ref() {
            Some(ticket) if ticket.generation == generation => barrier
                .ticket
                .take()
                .map_or((None, None), |t| (Some(t.uid), t.previous_profile_id)),
            _ => (None, None),
        };
        // A resolved ticket ends the switch: its auth projection may be
        // cached again (a failed switch returns its previous profile
        // through the same path).
        if result.0.is_some() {
            let mut barrier = self
                .auth_projection_barrier
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if *barrier == Some(generation) {
                *barrier = None;
            }
        }
        result
    }

    /// Peeks the rollback target for the in-flight switch pull's own
    /// failure, without consuming the ticket. Lets the failure handler
    /// restore the previous profile's storage scope *before* consuming
    /// the ticket, so no concurrent refresh can dispatch against the
    /// target scope while the outgoing account is still installed.
    /// Returns `(previous_profile_id, generation)` only when the
    /// in-flight pull is the current generation's switch pull and its
    /// ticket carries a previous profile.
    #[must_use]
    pub fn pending_switch_failure_restore_target(&self) -> Option<(String, u64)> {
        let generation = self.profile_generation();
        let state = self
            .user_pull
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let UserPullKind::Switch {
            generation: pull_generation,
            ..
        } = state.in_flight.as_ref()?
        else {
            return None;
        };
        if *pull_generation != generation {
            return None;
        }
        drop(state);
        let barrier = self
            .switch_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let ticket = barrier.ticket.as_ref()?;
        if ticket.generation != generation {
            return None;
        }
        ticket
            .previous_profile_id
            .clone()
            .map(|previous| (previous, generation))
    }

    /// Retains a manual refresh requested while a profile-switch pull is
    /// pending, as a single request to run once the switch resolves.
    /// Recorded under the user-pull lock so it cannot slip between a
    /// failed claim and the slot release that drains it (see
    /// `try_claim_refresh_user_pull`).
    pub fn request_pending_sync(&self) {
        let mut state = self
            .user_pull
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.pending_sync = true;
    }

    /// Consumes a retained manual refresh, if any.
    pub fn take_pending_sync(&self) -> bool {
        let mut state = self
            .user_pull
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut state.pending_sync)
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
        state.logout_dispatched_on_settle = None;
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

    /// Records that a logout must be dispatched only once the cancelled
    /// attempt settles (see `logout_on_settle` in `AuthState`).
    pub fn request_logout_on_auth_settle(&self) {
        self.auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .logout_on_settle = true;
    }

    /// Cancels the active attempt and registers the deferred logout
    /// in one locked transition. Returns `true` when a cancelled
    /// attempt is still running and the logout stays deferred until
    /// it settles. Splitting the two steps would race the attempt's
    /// completion: it could settle between the cancel and the
    /// registration, leaving a flag no completion ever consumes and
    /// skipping the immediate logout.
    pub fn cancel_auth_attempt_and_defer_logout(&self) -> bool {
        let mut state = self
            .auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.pending.is_some() {
            state.cancelled = state.pending.take();
        }
        if state.cancelled.is_some() {
            state.logout_on_settle = true;
            true
        } else {
            false
        }
    }

    /// Registers the deferred logout for an already-cancelled attempt
    /// if it has not settled yet. Returns `false` when no cancelled
    /// attempt remains (never cancelled, or already settled), in
    /// which case the caller must dispatch its logout immediately
    /// (unless the settle handler already did; see
    /// [`Self::take_logout_dispatched_on_auth_settle`]). The check
    /// and the registration are one locked transition against the
    /// completion path's classification.
    pub fn defer_logout_until_auth_settles(&self) -> bool {
        let mut state = self
            .auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.cancelled.is_some() {
            state.logout_on_settle = true;
            true
        } else {
            false
        }
    }

    /// Records that the cancelled attempt's settle handler already
    /// dispatched a logout for `generation` (the profile generation
    /// owning the logout when it was dispatched).
    pub fn note_logout_dispatched_on_auth_settle(&self, generation: u64) {
        self.auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .logout_dispatched_on_settle = Some(generation);
    }

    /// Consumes the record that a settle handler already dispatched
    /// its logout, but only when that dispatch belongs to
    /// `generation`: a dispatch made for an earlier selection (or
    /// account) never satisfies a later generation's guest logout
    /// or sign-out, and is left untouched for its own generation's
    /// caller. Generations only advance, so a stale record simply
    /// never matches again.
    pub fn take_logout_dispatched_on_auth_settle(&self, generation: u64) -> bool {
        let mut state = self
            .auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.logout_dispatched_on_settle == Some(generation) {
            state.logout_dispatched_on_settle = None;
            true
        } else {
            false
        }
    }

    /// Consumes a deferred-logout request, if any.
    pub fn take_logout_on_auth_settle(&self) -> bool {
        let mut state = self
            .auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut state.logout_on_settle)
    }

    /// Classifies a completion, retaining cancelled attempts until cleanup finishes.
    ///
    /// Core identifies completions only by request value and does not
    /// abort a cancelled attempt's future on logout, so a retired
    /// attempt may still complete after an identical retry begins.
    /// Core tracks a single loading request by value: whichever of
    /// the identical futures finishes first is applied to that live
    /// loading state and emitted, and the other is suppressed with no
    /// event at all. So when a retired record and an identical live
    /// pending attempt both match, this one event is the live
    /// attempt's completion in core: settle the pending attempt as
    /// `Active` and drop the retired record (and older ones) instead
    /// of consuming the event as the retired attempt's and leaving
    /// the pending attempt blocked forever. With no live pending
    /// attempt, a retired match is the retired attempt's own late
    /// completion and is consumed as `Cancelled`. Logout dispatch
    /// paths defer the core logout until the cancelled attempt
    /// settles so this overlap cannot happen in core itself; the
    /// retired queue covers logout confirmations arriving from
    /// elsewhere.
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
        let fingerprint = auth_request_fingerprint(request);
        if let Some(position) = state
            .retired
            .iter()
            .position(|retired| retired.fingerprint == fingerprint)
        {
            state.retired.remove(position);
            if state
                .pending
                .as_ref()
                .is_some_and(|pending| &pending.request == request)
            {
                // Core applied this single emitted completion to the
                // live loading attempt (the other identical future is
                // suppressed there), so it settles the retry too.
                let attempt_id = state.pending.as_ref().expect("pending checked above").id;
                state.pending = None;
                state.retired.retain(|retired| retired.id >= attempt_id);
                return AuthCompletion::Active;
            }
            return AuthCompletion::Cancelled;
        }
        if state
            .pending
            .as_ref()
            .is_some_and(|pending| &pending.request == request)
        {
            let attempt_id = state.pending.as_ref().expect("pending checked above").id;
            state.pending = None;
            // Older retired attempts can no longer complete observably
            // once a live attempt has (core discards their results);
            // drop them so they cannot consume a later retry's outcome.
            state.retired.retain(|retired| retired.id >= attempt_id);
            return AuthCompletion::Active;
        }
        AuthCompletion::Stale
    }

    /// Releases the cancelled barrier without consuming a completion.
    ///
    /// Moves the attempt into the retired queue before releasing the
    /// cancelled slot, in the same locked state, so `begin_auth` can
    /// never observe an intermediate state with neither rejection
    /// recorded, and the attempt's late completion can still be
    /// classified `Cancelled` ahead of an identical retry.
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
            let cancelled = state.cancelled.take().expect("cancelled checked above");
            state
                .retired
                .push_back(RetiredAuth::from_pending(&cancelled));
        }
    }

    /// Retires the cancelled attempt on core's logout confirmation.
    ///
    /// The attempt moves to the retired queue rather than being
    /// forgotten: logout does not abort its core future, so its late
    /// completion must still be consumed as `Cancelled` instead of
    /// completing an identical retry that begins afterwards.
    pub fn retire_cancelled_auth(&self) {
        let mut state = self
            .auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(cancelled) = state.cancelled.take() {
            state
                .retired
                .push_back(RetiredAuth::from_pending(&cancelled));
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
    fn retired_and_identical_pending_settle_together_on_single_completion() {
        let ui_state = AppUiState::new();
        let request = login_request();

        assert!(ui_state.begin_auth(request.clone()));
        let cancelled = ui_state.cancel_auth_attempt();
        assert_eq!(cancelled.as_ref(), Some(&request));
        // The barrier is released (logout confirmation) while the earlier
        // attempt's core future is still running, and an identical retry
        // begins. Core tracks one loading request by value, so only one
        // completion is ever emitted for the two identical futures (the
        // other is suppressed in core): that event settles the live
        // pending attempt as Active and drops the retired record,
        // instead of leaving the retry pending (blocked) forever.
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
        // A fresh attempt may begin immediately.
        assert!(ui_state.begin_auth(request));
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
    fn auth_request_fingerprint_matches_equality_without_retaining_request() {
        let request = login_request();
        assert_eq!(
            auth_request_fingerprint(&request),
            auth_request_fingerprint(&request.clone())
        );

        let mut other_password = login_request();
        if let AuthRequest::Login { password, .. } = &mut other_password {
            *password = "a-different-password".to_owned();
        }
        assert_ne!(
            auth_request_fingerprint(&request),
            auth_request_fingerprint(&other_password),
            "a retired attempt must not match a completion for different credentials"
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
        assert!(!ui_state.try_claim_switch_user_pull(
            switch_token.clone(),
            generation,
            "target-profile"
        ));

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

        assert!(ui_state.try_claim_switch_user_pull(first_token, first_generation, "b-profile"));
        ui_state.begin_post_user_pull_sync(first_generation, None, Some("a-profile".to_owned()));

        // C is selected before B's pull finishes. B never installed, so
        // the rollback target inherited by C's ticket is A (whose account
        // is still installed), not B.
        let second_generation = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(
            second_generation,
            second_uid.clone(),
            Some("b-profile".to_owned()),
        );
        assert!(!ui_state.try_claim_switch_user_pull(
            second_token.clone(),
            second_generation,
            "c-profile"
        ));

        // The first pull's failure resolves nothing and dispatches the
        // second switch, whose pull then resolves its own ticket.
        let failed = ui_state.consume_user_pull_failure();
        assert_eq!(failed.resolved_switch_uid, None);
        assert_eq!(failed.previous_profile_id, None);
        assert_eq!(failed.queued_switch_token, Some(second_token));
        assert!(ui_state.post_user_pull_sync_pending());
        assert_eq!(
            ui_state.pending_switch_failure_restore_target(),
            Some(("a-profile".to_owned(), second_generation))
        );

        // C's pull fails too: double failure restores A, matching the
        // account still installed in core.
        let failed_second = ui_state.consume_user_pull_failure();
        assert_eq!(failed_second.resolved_switch_uid, Some(second_uid));
        assert_eq!(
            failed_second.previous_profile_id,
            Some("a-profile".to_owned())
        );
        assert_eq!(
            failed_second.resolved_switch_generation,
            Some(second_generation)
        );
        assert!(!ui_state.post_user_pull_sync_pending());
    }

    #[test]
    fn superseded_switch_success_updates_newer_ticket_rollback_target() {
        use stremio_core::types::profile::UserId;

        let ui_state = AppUiState::new();
        let first_generation = ui_state.advance_profile_generation();
        let first_token = AuthKey("first-token".to_owned());
        let second_token = AuthKey("second-token".to_owned());
        let first_uid = Some(UserId("first-user".to_owned()));
        let second_uid = Some(UserId("second-user".to_owned()));

        assert!(ui_state.try_claim_switch_user_pull(first_token, first_generation, "b-profile"));
        ui_state.begin_post_user_pull_sync(
            first_generation,
            first_uid.clone(),
            Some("a-profile".to_owned()),
        );
        let second_generation = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(
            second_generation,
            second_uid,
            Some("b-profile".to_owned()),
        );
        assert!(!ui_state.try_claim_switch_user_pull(
            second_token.clone(),
            second_generation,
            "c-profile"
        ));

        // B's pull succeeds after being superseded: B's account is now
        // installed, so C's rollback target becomes B.
        let superseded = ui_state.consume_user_pull_success(&first_uid);
        assert_eq!(superseded.resolved_switch_uid, None);
        assert_eq!(superseded.queued_switch_token, Some(second_token));
        assert_eq!(
            ui_state.pending_switch_failure_restore_target(),
            Some(("b-profile".to_owned(), second_generation))
        );

        let failed_second = ui_state.consume_user_pull_failure();
        assert_eq!(
            failed_second.previous_profile_id,
            Some("b-profile".to_owned())
        );
        assert_eq!(
            failed_second.resolved_switch_generation,
            Some(second_generation)
        );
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

        assert!(ui_state.arm_profile_addons_pull(None));
        assert!(ui_state.finish_profile_addons_sync());
        assert!(!ui_state.profile_addons_sync_pending());
        assert!(!ui_state.finish_profile_addons_sync());
    }

    #[test]
    fn addon_pulls_are_serialized_and_completions_stay_correlated() {
        let ui_state = AppUiState::new();

        // First sync claims the in-flight pull.
        ui_state.begin_profile_addons_sync();
        assert!(ui_state.arm_profile_addons_pull(None));
        // A new sync beginning behind it cannot dispatch its own pull yet.
        ui_state.begin_profile_addons_sync();
        assert!(!ui_state.arm_profile_addons_pull(None));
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
        assert!(ui_state.try_claim_standalone_addon_pull(None));
        ui_state.begin_profile_addons_sync();
        assert!(!ui_state.arm_profile_addons_pull(None));
        let standalone = ui_state.consume_addon_pull_completion(true);
        assert_eq!(standalone.queued_pull, Some(QueuedAddonPull::Profile));
        let failed = ui_state.consume_addon_pull_completion(false);
        assert!(failed.board_sync_needed);
        assert!(!ui_state.profile_addons_sync_pending());
    }

    #[test]
    fn replace_inflight_addon_pull_supersedes_suppressed_outgoing_pull() {
        let ui_state = AppUiState::new();
        let outgoing_key = Some(AuthKey("outgoing-key".to_owned()));
        let target_key = Some(AuthKey("target-key".to_owned()));

        // No pending sync: nothing to claim.
        assert!(!ui_state.replace_inflight_addon_pull_with_profile(target_key.clone()));

        // An outgoing standalone pull is in flight under another
        // account's key; a new profile sync begins behind it.
        assert!(ui_state.try_claim_standalone_addon_pull(outgoing_key));
        ui_state.begin_profile_addons_sync();
        assert!(!ui_state.arm_profile_addons_pull(target_key.clone()));
        assert!(ui_state.profile_addons_sync_pending());

        // The key changed, so core discards the outgoing pull's result
        // without a completion (suppressed): replacing claims the profile
        // pull for immediate dispatch instead of stranding it.
        assert!(ui_state.replace_inflight_addon_pull_with_profile(target_key.clone()));
        // A second replace must not dispatch a duplicate of the armed pull.
        assert!(!ui_state.replace_inflight_addon_pull_with_profile(target_key));

        // The profile pull's own completion settles the sync.
        let outcome = ui_state.consume_addon_pull_completion(true);
        assert!(outcome.board_sync_needed);
        assert_eq!(outcome.queued_pull, None);
        assert!(ui_state.profile_addons_pull_completed());
    }

    #[test]
    fn late_outgoing_addon_completion_after_replacement_does_not_settle_new_pull() {
        let ui_state = AppUiState::new();
        // Both profiles share one account (same key), so core still
        // emits the outgoing pull's completion after the switch.
        let shared_key = Some(AuthKey("shared-key".to_owned()));

        assert!(ui_state.try_claim_standalone_addon_pull(shared_key.clone()));
        ui_state.begin_profile_addons_sync();
        assert!(!ui_state.arm_profile_addons_pull(shared_key.clone()));

        // Replacement must not dispatch the new pull yet: the outgoing
        // completion is still coming and would be indistinguishable.
        assert!(!ui_state.replace_inflight_addon_pull_with_profile(shared_key));
        assert!(ui_state.profile_addons_sync_pending());

        // The outgoing pull fails late: consumed as retired, it neither
        // settles the sync nor clears loading early, and hands the
        // queued profile pull to the caller.
        let retired = ui_state.consume_addon_pull_completion(false);
        assert!(!retired.board_sync_needed);
        assert_eq!(retired.queued_pull, Some(QueuedAddonPull::Profile));
        assert!(ui_state.profile_addons_sync_pending());
        assert!(ui_state.armed_addon_pull_in_flight());

        // The replacement pull's own failure settles the sync.
        let owned = ui_state.consume_addon_pull_completion(false);
        assert!(owned.board_sync_needed);
        assert!(!ui_state.profile_addons_sync_pending());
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
    fn auth_projection_barrier_covers_switch_without_pending_auth() {
        use stremio_core::types::profile::UserId;

        let ui_state = AppUiState::new();
        let target_uid = Some(UserId("target-user".to_owned()));

        // No auth attempt is pending (hence no cancelled barrier), yet a
        // queued pre-switch update must not cache its projection under
        // the new generation.
        assert!(!ui_state.auth_projection_barrier_active());
        ui_state.begin_auth_projection_barrier();
        let generation = ui_state.advance_profile_generation();
        assert!(ui_state.auth_projection_barrier_active());

        // The switch resolves through its ticket: barrier lifts.
        ui_state.begin_post_user_pull_sync(generation, target_uid.clone(), None);
        assert!(ui_state.try_claim_switch_user_pull(
            AuthKey("switch-token".to_owned()),
            generation,
            "target-profile"
        ));
        let succeeded = ui_state.consume_user_pull_success(&target_uid);
        assert_eq!(succeeded.resolved_switch_uid, Some(target_uid));
        assert!(!ui_state.auth_projection_barrier_active());

        // A superseded generation's barrier is not lifted by the older
        // ticket resolving.
        ui_state.begin_auth_projection_barrier();
        let first = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(first, None, Some("a-profile".to_owned()));
        assert!(ui_state.try_claim_switch_user_pull(
            AuthKey("first-token".to_owned()),
            first,
            "b-profile"
        ));
        ui_state.begin_auth_projection_barrier();
        let second = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(second, None, Some("b-profile".to_owned()));
        let _ = ui_state.consume_user_pull_failure();
        assert!(ui_state.auth_projection_barrier_active());
        assert_eq!(ui_state.profile_generation(), second);
    }

    #[test]
    fn switch_barrier_holds_until_profile_restore_finishes() {
        use stremio_core::types::profile::UserId;

        let ui_state = AppUiState::new();
        let generation = ui_state.advance_profile_generation();
        let target_uid = Some(UserId("target-user".to_owned()));

        assert!(ui_state.try_claim_switch_user_pull(
            AuthKey("switch-token".to_owned()),
            generation,
            "b-profile"
        ));
        ui_state.begin_post_user_pull_sync(generation, target_uid, Some("a-profile".to_owned()));
        assert_eq!(
            ui_state.pending_switch_failure_restore_target(),
            Some(("a-profile".to_owned(), generation))
        );

        // Handler order: restore begins (scope restored synchronously,
        // async restoration running) before the ticket is consumed, so
        // the barrier never lifts in between.
        ui_state.begin_profile_restore(generation);
        let failed = ui_state.consume_user_pull_failure();
        assert!(failed.resolved_switch_uid.is_some());
        assert!(!ui_state.post_user_pull_sync_pending());
        assert!(ui_state.switch_barrier_active());

        ui_state.end_profile_restore(generation);
        assert!(!ui_state.switch_barrier_active());
    }

    #[test]
    fn refresh_failure_has_no_restore_target() {
        let ui_state = AppUiState::new();
        let generation = ui_state.advance_profile_generation();

        assert!(ui_state.try_claim_refresh_user_pull());
        ui_state.begin_post_user_pull_sync(generation, None, Some("a-profile".to_owned()));
        // A refresh failure must not trigger scope restoration for the
        // still-pending switch.
        assert_eq!(ui_state.pending_switch_failure_restore_target(), None);
    }

    #[test]
    fn deferred_logout_on_auth_settle_is_exactly_once() {
        let ui_state = AppUiState::new();

        assert!(!ui_state.take_logout_on_auth_settle());
        ui_state.request_logout_on_auth_settle();
        ui_state.request_logout_on_auth_settle();
        assert!(ui_state.take_logout_on_auth_settle());
        assert!(!ui_state.take_logout_on_auth_settle());
    }

    #[test]
    fn cancel_and_defer_logout_is_atomic_with_settlement() {
        let ui_state = AppUiState::new();
        let request = login_request();

        // No attempt: nothing to defer.
        assert!(!ui_state.cancel_auth_attempt_and_defer_logout());
        assert!(!ui_state.defer_logout_until_auth_settles());

        assert!(ui_state.begin_auth(request.clone()));
        assert!(ui_state.cancel_auth_attempt_and_defer_logout());
        assert!(ui_state.take_logout_on_auth_settle());

        // Once the cancelled attempt settles, neither registration
        // may report a deferral (the caller must log out now).
        assert_eq!(
            ui_state.take_auth_completion(&request),
            AuthCompletion::Cancelled
        );
        ui_state.settle_cancelled_auth(&request);
        assert!(!ui_state.cancel_auth_attempt_and_defer_logout());
        assert!(!ui_state.defer_logout_until_auth_settles());

        // The settle handler's dispatched logout is recorded exactly
        // once for a racing caller of the same generation, and never
        // satisfies a different generation.
        let generation = ui_state.profile_generation();
        ui_state.note_logout_dispatched_on_auth_settle(generation);
        assert!(!ui_state.take_logout_dispatched_on_auth_settle(generation + 1));
        assert!(ui_state.take_logout_dispatched_on_auth_settle(generation));
        assert!(!ui_state.take_logout_dispatched_on_auth_settle(generation));
    }

    #[test]
    fn failed_switch_keeps_last_installed_profile_as_rollback_target() {
        let ui_state = AppUiState::new();
        // A is installed; switching to B persists B before its pull lands.
        let first = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(first, None, Some("a-profile".to_owned()));
        assert!(ui_state.try_claim_switch_user_pull(
            AuthKey("b-token".to_owned()),
            first,
            "b-profile"
        ));

        // B's pull fails: B was never installed, so A remains the
        // last installed profile even though the persisted selection
        // still points at B while the restore runs.
        let failed = ui_state.consume_user_pull_failure();
        assert_eq!(failed.previous_profile_id, Some("a-profile".to_owned()));

        // Switching on to C with B as the persisted previous profile
        // must still roll back to A, not to the never-installed B.
        let second = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(second, None, Some("b-profile".to_owned()));
        assert!(ui_state.try_claim_switch_user_pull(
            AuthKey("c-token".to_owned()),
            second,
            "c-profile"
        ));
        assert_eq!(
            ui_state.pending_switch_failure_restore_target(),
            Some(("a-profile".to_owned(), second))
        );
    }

    #[test]
    fn superseded_install_advances_last_installed_profile() {
        let ui_state = AppUiState::new();
        let first = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(first, None, Some("a-profile".to_owned()));
        assert!(ui_state.try_claim_switch_user_pull(
            AuthKey("b-token".to_owned()),
            first,
            "b-profile"
        ));
        let second = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(second, None, Some("b-profile".to_owned()));
        assert!(!ui_state.try_claim_switch_user_pull(
            AuthKey("c-token".to_owned()),
            second,
            "c-profile"
        ));

        // B installs after being superseded by C: B is now the last
        // installed profile.
        let _ = ui_state.consume_user_pull_success(&None);
        // C then fails and its ticket is consumed.
        let failed = ui_state.consume_user_pull_failure();
        assert_eq!(failed.previous_profile_id, Some("b-profile".to_owned()));

        // A further switch to D, persisted from C, still rolls back to
        // B -- the last profile actually installed.
        let third = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(third, None, Some("c-profile".to_owned()));
        assert!(ui_state.try_claim_switch_user_pull(
            AuthKey("d-token".to_owned()),
            third,
            "d-profile"
        ));
        assert_eq!(
            ui_state.pending_switch_failure_restore_target(),
            Some(("b-profile".to_owned(), third))
        );
    }

    #[test]
    fn tokenless_selection_retires_superseded_ticket_and_records_install() {
        let ui_state = AppUiState::new();
        let first = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(first, None, Some("a-profile".to_owned()));

        // Selecting a tokenless profile supersedes B's ticket: it is
        // retired when the selection starts, not left to hold the
        // switch barrier forever.
        ui_state.advance_profile_generation();
        ui_state.begin_tokenless_profile_selection("guest-profile");
        assert!(!ui_state.post_user_pull_sync_pending());

        // The guest install lands at logout confirmation and becomes
        // the last installed profile.
        ui_state.note_guest_profile_installed();
        let third = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(third, None, Some("b-profile".to_owned()));
        assert!(ui_state.try_claim_switch_user_pull(
            AuthKey("d-token".to_owned()),
            third,
            "d-profile"
        ));
        assert_eq!(
            ui_state.pending_switch_failure_restore_target(),
            Some(("guest-profile".to_owned(), third))
        );
    }

    #[test]
    fn retire_superseded_ticket_never_clears_current_switch_ticket() {
        let ui_state = AppUiState::new();
        let generation = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(generation, None, Some("a-profile".to_owned()));

        // The ticket belongs to the current generation: a delayed
        // retirement from an older selection must not clear it.
        ui_state.retire_superseded_post_user_pull_sync();
        assert!(ui_state.post_user_pull_sync_pending());

        // Once a newer selection supersedes it, retirement drops it.
        ui_state.advance_profile_generation();
        ui_state.retire_superseded_post_user_pull_sync();
        assert!(!ui_state.post_user_pull_sync_pending());
    }

    #[test]
    fn superseded_queued_switch_token_is_discarded_at_handoff() {
        use stremio_core::types::profile::UserId;

        let ui_state = AppUiState::new();
        // A refresh is in flight; the switch to B queues behind it.
        assert!(ui_state.try_claim_refresh_user_pull());
        let first = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(first, None, Some("a-profile".to_owned()));
        assert!(!ui_state.try_claim_switch_user_pull(
            AuthKey("b-token".to_owned()),
            first,
            "b-profile"
        ));

        // A tokenless profile is selected instead: B's queued token no
        // longer belongs to the current selection and must be
        // discarded, not dispatched, at the refresh handoff.
        ui_state.arm_switch_barrier();
        ui_state.begin_tokenless_profile_selection("guest-profile");
        assert_eq!(ui_state.invalidate_inflight_refresh_user_pull(), None);
        // The slot is free, but the tokenless selection's barrier
        // holds refresh admission until the guest logout confirms.
        assert!(!ui_state.try_claim_refresh_user_pull());
        ui_state.note_guest_profile_installed();
        assert!(ui_state.try_claim_refresh_user_pull());

        // The same rejection applies on the pull-completion handoff.
        let third = ui_state.advance_profile_generation();
        assert!(!ui_state.try_claim_switch_user_pull(
            AuthKey("d-token".to_owned()),
            third,
            "d-profile"
        ));
        ui_state.advance_profile_generation();
        let completed = ui_state.consume_user_pull_success(&Some(UserId("a-user".to_owned())));
        assert!(completed.completed_refresh);
        assert_eq!(completed.queued_switch_token, None);
    }

    #[test]
    fn current_queued_switch_token_is_still_handed_off() {
        let ui_state = AppUiState::new();
        assert!(ui_state.try_claim_refresh_user_pull());
        let generation = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(generation, None, Some("a-profile".to_owned()));
        let token = AuthKey("switch-token".to_owned());
        assert!(!ui_state.try_claim_switch_user_pull(token.clone(), generation, "b-profile"));
        assert_eq!(
            ui_state.invalidate_inflight_refresh_user_pull(),
            Some(token)
        );
    }

    #[test]
    fn refresh_claim_or_queue_is_atomic_with_slot_release() {
        use stremio_core::types::profile::UserId;

        let ui_state = AppUiState::new();
        assert!(ui_state.try_claim_refresh_user_pull());

        // Busy: the claim itself queues the refresh, so a completion
        // releasing the slot right after cannot drain past it.
        assert!(!ui_state.try_claim_refresh_user_pull());
        let _ = ui_state.consume_user_pull_success(&Some(UserId("a-user".to_owned())));
        assert!(ui_state.take_pending_sync());

        // After the release, a new request claims the free slot
        // directly and queues nothing.
        assert!(ui_state.try_claim_refresh_user_pull());
        assert!(!ui_state.take_pending_sync());
    }

    #[test]
    fn settle_for_sync_id_settles_only_the_checked_sync() {
        let ui_state = AppUiState::new();

        ui_state.begin_profile_addons_sync();
        assert!(ui_state.arm_profile_addons_pull(None));
        let _ = ui_state.consume_addon_pull_completion(true);
        let checked_id = ui_state
            .profile_addons_pull_completed_sync_id()
            .expect("completed sync id");

        // A newer sync begins before the older projector settles: it
        // arms its own pull and must not be settled by the old ID.
        ui_state.begin_profile_addons_sync();
        assert!(ui_state.arm_profile_addons_pull(None));
        assert_eq!(
            ui_state.settle_profile_addons_sync_for(checked_id),
            ProfileAddonsSyncSettlement::Superseded
        );
        assert!(ui_state.profile_addons_sync_pending());

        let _ = ui_state.consume_addon_pull_completion(true);
        let current_id = ui_state
            .profile_addons_pull_completed_sync_id()
            .expect("current sync id");
        assert_ne!(current_id, checked_id);
        assert_eq!(
            ui_state.settle_profile_addons_sync_for(current_id),
            ProfileAddonsSyncSettlement::Settled
        );
        assert!(!ui_state.profile_addons_sync_pending());
        // A second projector settling the same (now settled) sync
        // sees AlreadySettled, not Superseded.
        assert_eq!(
            ui_state.settle_profile_addons_sync_for(current_id),
            ProfileAddonsSyncSettlement::AlreadySettled
        );
    }

    #[test]
    fn retired_pull_is_cleared_when_a_third_account_key_is_installed() {
        let shared_key = Some(AuthKey("shared-key".to_owned()));
        let third_key = Some(AuthKey("third-key".to_owned()));

        // Via the account-change invalidation handoff.
        let ui_state = AppUiState::new();
        assert!(ui_state.try_claim_standalone_addon_pull(shared_key.clone()));
        ui_state.begin_profile_addons_sync();
        assert!(!ui_state.arm_profile_addons_pull(shared_key.clone()));
        assert!(!ui_state.replace_inflight_addon_pull_with_profile(shared_key.clone()));

        // Installing a third account key suppresses the retired
        // pull's completion in core, so the queued profile pull is
        // handed over now instead of waiting forever.
        assert_eq!(
            ui_state.invalidate_inflight_addon_pull(third_key.clone()),
            Some(QueuedAddonPull::Profile)
        );
        assert!(ui_state.armed_addon_pull_in_flight());

        // Via replacement with the profile pull directly.
        let ui_state = AppUiState::new();
        assert!(ui_state.try_claim_standalone_addon_pull(shared_key.clone()));
        ui_state.begin_profile_addons_sync();
        assert!(!ui_state.arm_profile_addons_pull(shared_key.clone()));
        assert!(!ui_state.replace_inflight_addon_pull_with_profile(shared_key));
        assert!(ui_state.replace_inflight_addon_pull_with_profile(third_key));
        assert!(ui_state.armed_addon_pull_in_flight());
    }

    #[test]
    fn switch_barrier_covers_window_before_ticket_creation() {
        let ui_state = AppUiState::new();

        // Armed at switch start (before scope change): refreshes are
        // retained even though no ticket exists yet.
        let generation = ui_state.arm_switch_barrier();
        assert!(ui_state.switch_barrier_active());
        assert!(ui_state.auth_projection_barrier_active());

        // Creating the ticket hands the barrier over to it.
        ui_state.begin_post_user_pull_sync(generation, None, Some("a-profile".to_owned()));
        assert!(ui_state.switch_barrier_active());
        assert!(ui_state.try_claim_switch_user_pull(
            AuthKey("b-token".to_owned()),
            generation,
            "b-profile"
        ));
        let _ = ui_state.consume_user_pull_failure();
        assert!(!ui_state.switch_barrier_active());

        // Failure before any ticket: explicit release lifts it, and
        // only for the generation that armed it (releasing a wrong
        // generation leaves the barrier in place).
        let generation = ui_state.arm_switch_barrier();
        ui_state.release_switch_pending_for(generation + 1);
        assert!(ui_state.switch_barrier_active());
        ui_state.release_switch_pending_for(generation);
        ui_state.end_auth_projection_barrier_for(generation);
        assert!(!ui_state.switch_barrier_active());
        assert!(!ui_state.auth_projection_barrier_active());

        // Tokenless selection keeps the barrier active until core
        // confirms the guest logout (note_guest_profile_installed).
        let _generation = ui_state.arm_switch_barrier();
        ui_state.begin_tokenless_profile_selection("guest-profile");
        assert!(ui_state.switch_barrier_active());
        ui_state.note_guest_profile_installed();
        assert!(!ui_state.switch_barrier_active());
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

    #[test]
    fn failed_successor_arm_rollback_preserves_predecessor_ticket() {
        use stremio_core::types::profile::UserId;

        let ui_state = AppUiState::new();
        // Predecessor switch A owns a ticket.
        let first = ui_state.arm_switch_barrier();
        ui_state.begin_post_user_pull_sync(first, None, Some("a-profile".to_owned()));
        assert!(ui_state.try_claim_switch_user_pull(
            AuthKey("a-token".to_owned()),
            first,
            "b-profile"
        ));

        // Successor B arms, then its persisted-selection write fails
        // before commit: rolling back the arm restores A's ownership.
        let second = ui_state.arm_switch_barrier();
        assert!(ui_state.rollback_failed_switch_arm(second));
        assert_eq!(ui_state.profile_generation(), first);
        assert!(ui_state.auth_projection_barrier_active());
        assert!(ui_state.post_user_pull_sync_pending());

        // A's pull can now complete normally and consume its ticket.
        let outcome = ui_state.consume_user_pull_success(&Some(UserId("b-user".to_owned())));
        assert!(outcome.resolved_switch_uid.is_some());
        assert!(!ui_state.switch_barrier_active());
    }

    #[test]
    fn stale_switch_pull_claim_is_rejected_without_queueing() {
        let ui_state = AppUiState::new();
        let first = ui_state.advance_profile_generation();
        let _second = ui_state.advance_profile_generation();

        // Slot is free, but the claim belongs to a superseded
        // generation: it must not claim (or queue) the slot.
        assert!(!ui_state.try_claim_switch_user_pull(
            AuthKey("stale-token".to_owned()),
            first,
            "b-profile"
        ));
        assert!(ui_state.try_claim_refresh_user_pull());
    }

    #[test]
    fn pending_guest_logout_dispatch_is_atomic_and_generation_scoped() {
        let ui_state = AppUiState::new();
        let generation = ui_state.arm_switch_barrier();
        ui_state.store_pending_guest_logout(generation);

        // A switch pull in flight blocks dispatch (and keeps the
        // pending logout for its completion).
        ui_state.begin_post_user_pull_sync(generation, None, Some("a-profile".to_owned()));
        assert!(ui_state.try_claim_switch_user_pull(
            AuthKey("b-token".to_owned()),
            generation,
            "b-profile"
        ));
        let mut dispatched = false;
        assert!(!ui_state.dispatch_pending_guest_logout_if_ready(|| dispatched = true));
        assert!(!dispatched);
        assert!(ui_state.guest_logout_pending());

        // Once no switch pull is in flight, dispatch runs it once.
        let _ = ui_state.consume_user_pull_failure();
        assert!(ui_state.dispatch_pending_guest_logout_if_ready(|| dispatched = true));
        assert!(dispatched);
        assert!(!ui_state.guest_logout_pending());

        // A stale pending logout is dropped under the same guard,
        // and clearing for an old generation cannot erase a newer's.
        let newer = ui_state.arm_switch_barrier();
        ui_state.store_pending_guest_logout(newer);
        ui_state.clear_pending_guest_logout_for(generation);
        assert_eq!(ui_state.pending_guest_logout_generation(), Some(newer));
    }
}
