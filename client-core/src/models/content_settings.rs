//! Active-profile content-settings controller and projection.
//!
//! Wraps the upstream [`ContentSettingsBucket`] (Board, Search, and Streams
//! groups) behind validated mutations and a UI-agnostic snapshot. Mutations
//! are gated on the upstream `catalog_weights` entitlement exactly as
//! upstream gates them; when the profile is not entitled the bucket is empty
//! and edits are rejected here instead of silently snapping back upstream.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

use core_env::DesktopEnv;
use stremio_core::{
    runtime::{
        Runtime, RuntimeAction,
        msg::{Action, ActionCtx, ActionProfilesManager},
    },
    types::{
        addon::Descriptor,
        content_settings::{
            ContentSettings, ContentSettingsBucket, ContentSettingsGroup, ContentSettingsKey,
        },
        profile::{Profile, UserId},
    },
};

use crate::{
    app_model::{AppModel, AppModelField},
    models::{Fingerprint, SyncFingerprint, sync_fingerprint_changed},
    ui::{ContentSettingsItemView, ContentSettingsSyncView, UiEvent, UiHandle},
    ui_state::AppUiState,
};

static LAST_SYNC_STATE: OnceLock<Mutex<Option<SyncFingerprint>>> = OnceLock::new();

/// Bumped on every [`clear_sync_state`] and folded into
/// [`state_fingerprint`], so an identity cleanup invalidates the event
/// loop's loop-local fingerprint even when the new profile's inputs
/// happen to fingerprint identically (including a same-profile reset).
static SYNC_STATE_EPOCH: AtomicU64 = AtomicU64::new(0);

/// Content-settings projections and sync errors dedupe through the
/// process-wide state above, so every test that builds a projection or
/// touches the error slot must hold this lock for its whole sequence;
/// concurrent tests would clear or overwrite each other's state.
#[cfg(test)]
pub(crate) static SYNC_STATE_TEST_LOCK: Mutex<()> = Mutex::new(());

/// The profile a sync error belongs to: `None` is the active profile (the
/// active identity only changes through a reset that clears all errors),
/// `Some(id)` is a sub-profile the master account was editing.
pub type SyncErrorTarget = Option<String>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SyncErrorKind {
    Cloud,
    Device,
}

#[derive(Clone, Debug)]
struct TrackedSyncError {
    message: String,
    target: SyncErrorTarget,
    seq: u64,
}

/// Recorded sync errors, kept per kind and per target profile so a
/// failure for one profile neither hides nor overwrites another's, and
/// a device-save failure is never cleared by a cloud success.
#[derive(Default)]
struct SyncErrorState {
    cloud: HashMap<SyncErrorTarget, TrackedSyncError>,
    device: HashMap<SyncErrorTarget, TrackedSyncError>,
    next_seq: u64,
}

static LAST_SYNC_ERROR: OnceLock<Mutex<SyncErrorState>> = OnceLock::new();

impl SyncErrorState {
    fn errors(&self) -> impl Iterator<Item = (SyncErrorKind, &TrackedSyncError)> {
        self.cloud
            .values()
            .map(|error| (SyncErrorKind::Cloud, error))
            .chain(
                self.device
                    .values()
                    .map(|error| (SyncErrorKind::Device, error)),
            )
    }

    /// The error to show for `target`: the most recently recorded error
    /// belonging to it, or empty. Errors for other targets stay hidden
    /// until their profile is targeted again.
    fn visible_for(&self, target: &SyncErrorTarget) -> String {
        self.errors()
            .filter(|(_, error)| &error.target == target)
            .max_by_key(|(_, error)| error.seq)
            .map_or_else(String::new, |(_, error)| error.message.clone())
    }

    /// The failure Retry should act on: the latest error for the profile
    /// currently being viewed, falling back to the latest recorded error
    /// overall (a banner can be clicked just before a target switch
    /// hides it). Never a profile other than the one that failed.
    fn retry_candidate(
        &self,
        current: &SyncErrorTarget,
    ) -> Option<(SyncErrorKind, SyncErrorTarget)> {
        let mut matching: Option<(u64, SyncErrorKind, SyncErrorTarget)> = None;
        let mut overall: Option<(u64, SyncErrorKind, SyncErrorTarget)> = None;
        for (kind, error) in self.errors() {
            let candidate = (error.seq, kind, error.target.clone());
            if overall.as_ref().is_none_or(|best| candidate.0 > best.0) {
                overall = Some(candidate.clone());
            }
            if &error.target == current && matching.as_ref().is_none_or(|best| candidate.0 > best.0)
            {
                matching = Some(candidate);
            }
        }
        matching.or(overall).map(|(_, kind, target)| (kind, target))
    }

    fn record(
        &mut self,
        kind: SyncErrorKind,
        message: String,
        target: SyncErrorTarget,
    ) -> TrackedSyncError {
        self.next_seq += 1;
        let error = TrackedSyncError {
            message,
            target,
            seq: self.next_seq,
        };
        match kind {
            SyncErrorKind::Cloud => {
                self.cloud.insert(error.target.clone(), error.clone());
            }
            SyncErrorKind::Device => {
                self.device.insert(error.target.clone(), error.clone());
            }
        }
        error
    }
}

fn lock_sync_error_state() -> std::sync::MutexGuard<'static, SyncErrorState> {
    LAST_SYNC_ERROR
        .get_or_init(|| Mutex::new(SyncErrorState::default()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Clears the projection fingerprint (and any recorded sync errors) so the
/// next projection emits afresh. Call on profile switches and logout, where
/// identical-looking settings belong to a different profile. Returns
/// whether a sync error was recorded.
pub fn clear_sync_state() -> bool {
    SYNC_STATE_EPOCH.fetch_add(1, Ordering::AcqRel);
    if let Some(state) = LAST_SYNC_STATE.get() {
        *state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
    let mut guard = lock_sync_error_state();
    let had_error = !guard.cloud.is_empty() || !guard.device.is_empty();
    *guard = SyncErrorState::default();
    had_error
}

/// Normalizes an edit target against the model: the active profile (or
/// its own id) resolves to the `None` sentinel, any other profile keeps
/// its id.
#[must_use]
pub fn effective_error_target(model: &AppModel, target: Option<&str>) -> SyncErrorTarget {
    target
        .filter(|id| is_other_target(model, id))
        .map(str::to_owned)
}

/// Records a failed cloud push for `error_target` and returns the error
/// now visible for `current_target`. Every call is a new failed attempt,
/// so the visible message is returned even when it repeats the previous
/// one: the frontend suppresses it while the banner is up, and a failure
/// after the user dismissed the banner re-emits instead of being
/// swallowed by a message-text comparison.
pub fn record_cloud_sync_error(
    message: String,
    error_target: SyncErrorTarget,
    current_target: &SyncErrorTarget,
) -> String {
    let mut guard = lock_sync_error_state();
    guard.record(SyncErrorKind::Cloud, message, error_target);
    guard.visible_for(current_target)
}

/// Records a failed on-device bucket save (always the active profile's
/// bucket) and returns the error now visible for `current_target`; see
/// [`record_cloud_sync_error`] for the per-attempt emission rule.
pub fn record_device_sync_error(message: String, current_target: &SyncErrorTarget) -> String {
    let mut guard = lock_sync_error_state();
    guard.record(SyncErrorKind::Device, message, None);
    guard.visible_for(current_target)
}

/// Clears the cloud error for `current_target` after a successful cloud
/// push, returning the error now visible (a device error for the same
/// profile can remain). Returns `None` when no cloud error belonged to
/// that target, so a push for one profile never clears another's error.
pub fn clear_cloud_sync_error(current_target: &SyncErrorTarget) -> Option<String> {
    clear_cloud_sync_error_for(current_target, current_target)
}

/// Clears the cloud error belonging to `error_target` — the profile the
/// completed save was submitted for — after its successful cloud push,
/// returning the error now visible for `current_target` (the profile
/// being edited when the completion surfaces). A device error for the
/// current profile can remain. Returns `None` when no cloud error
/// belonged to `error_target`, so a push for one profile never clears
/// another's error.
pub fn clear_cloud_sync_error_for(
    error_target: &SyncErrorTarget,
    current_target: &SyncErrorTarget,
) -> Option<String> {
    let mut guard = lock_sync_error_state();
    guard.cloud.remove(error_target)?;
    Some(guard.visible_for(current_target))
}

/// Clears the device-save error after a successful storage push,
/// returning the error now visible (a cloud error for the same profile
/// can remain). Returns `None` when no device error was recorded.
pub fn clear_device_sync_error(current_target: &SyncErrorTarget) -> Option<String> {
    let mut guard = lock_sync_error_state();
    // Device saves only ever belong to the active profile.
    guard.device.remove(&None)?;
    Some(guard.visible_for(current_target))
}

/// The error currently visible for `target` (empty when none), used to
/// hide one profile's error while another is targeted and restore it on
/// return.
#[must_use]
pub fn visible_sync_error(target: &SyncErrorTarget) -> String {
    lock_sync_error_state().visible_for(target)
}

/// Whether `profile` may edit content settings, mirroring upstream's gate:
/// an entitled (premium or feature-flagged) account.
#[must_use]
pub fn can_customize(profile: &Profile) -> bool {
    profile.has_feature::<DesktopEnv>(|features| features.catalog_weights)
}

/// Display name of a content-settings group, matching upstream's `Display`.
#[must_use]
pub fn group_name(group: &ContentSettingsGroup) -> &'static str {
    match group {
        ContentSettingsGroup::Board => "Board",
        ContentSettingsGroup::Search => "Search",
        ContentSettingsGroup::Streams => "Streams",
    }
}

fn group_order(group: &ContentSettingsGroup) -> usize {
    match group {
        ContentSettingsGroup::Board => 0,
        ContentSettingsGroup::Search => 1,
        ContentSettingsGroup::Streams => 2,
    }
}

/// Clamps a move target into `0..group_len` (valid insert positions after
/// upstream removes the moved key). Returns `None` for an empty group or a
/// no-op move, so callers dispatch nothing.
#[must_use]
pub fn clamp_move_position(current: usize, target: usize, group_len: usize) -> Option<usize> {
    let last = group_len.checked_sub(1)?;
    let clamped = target.min(last);
    (clamped != current).then_some(clamped)
}

/// Normalizes user-entered title text: trimmed text, or `None` (the upstream
/// reset state) when nothing but whitespace remains.
#[must_use]
pub fn normalize_title(title: &str) -> Option<String> {
    let trimmed = title.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Stable fingerprint of the bucket plus the account facts that change how
/// it resolves, used to re-project Board/Search/Streams after edits that
/// leave those models structurally unchanged (e.g. a title rename).
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "customize_allowed and authenticated are the two account facts folded into the fingerprint"
)]
pub fn state_fingerprint(
    content_settings: &ContentSettingsBucket,
    addons: &[Descriptor],
    customize_allowed: bool,
    authenticated: bool,
    profile_id: &str,
) -> SyncFingerprint {
    let mut fingerprint = Fingerprint::new();
    fingerprint.bool(customize_allowed);
    fingerprint.bool(authenticated);
    fingerprint.u64(SYNC_STATE_EPOCH.load(Ordering::Acquire));
    // A profile switch must re-project even when the new profile's
    // addons and bucket happen to fingerprint identically to the old
    // one's: the snapshot belongs to a different identity.
    fingerprint.str(profile_id);
    for addon in addons {
        fingerprint.str(addon.transport_url.as_str());
        // Manifest renames change the titles projected into the editor
        // (and onto Board/Search) without touching any key identity.
        fingerprint.str(&addon.manifest.name);
        for catalog in &addon.manifest.catalogs {
            fingerprint.str(&catalog.id);
            fingerprint.str(&catalog.r#type);
            fingerprint.optional_str(catalog.name.as_deref());
        }
    }
    let mut items: Vec<(&ContentSettingsKey, &ContentSettings)> =
        content_settings.items.iter().collect();
    items.sort_by(|(a_key, a), (b_key, b)| {
        group_order(&a.group)
            .cmp(&group_order(&b.group))
            .then_with(|| a.position.cmp(&b.position))
            .then_with(|| a_key.to_string().cmp(&b_key.to_string()))
    });
    for (key, settings) in items {
        fingerprint.str(&key.to_string());
        fingerprint.usize(settings.position);
        fingerprint.bool(settings.hidden);
        fingerprint.optional_str(settings.title.as_deref());
    }
    fingerprint.finish()
}

/// Builds a [`ContentSettingsSyncView`] snapshot, deduplicated by fingerprint.
///
/// Entries resolve against `addons` exactly like upstream web's
/// `serialize_ctx`: orphaned entries (addon or catalog gone) are dropped,
/// and each group is ordered by stored position with normalized indices.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "can_customize and authenticated are independent account facts carried into the snapshot"
)]
#[expect(
    clippy::too_many_lines,
    reason = "one projection resolves, orders, counts, and fingerprints every group entry"
)]
pub fn build_sync(
    addons: &[Descriptor],
    content_settings: &ContentSettingsBucket,
    customize_allowed: bool,
    authenticated: bool,
    target_profile_id: &str,
    target_profile_name: &str,
) -> Option<ContentSettingsSyncView> {
    let addon_by_url: HashMap<&str, &Descriptor> = addons
        .iter()
        .map(|addon| (addon.transport_url.as_str(), addon))
        .collect();

    let mut resolved: Vec<(usize, usize, String, ContentSettingsItemView)> = Vec::new();
    for (key, settings) in &content_settings.items {
        let Some(addon) = addon_by_url.get(key.transport_url.as_str()).copied() else {
            continue;
        };
        let (catalog_type, catalog_id, default_title) = match (&key.id, &key.r#type) {
            (Some(id), Some(r#type)) => {
                let Some(catalog) = addon.manifest.find_catalog(id, r#type) else {
                    continue;
                };
                // Mirror the Board/Search projection fallback in
                // `catalog_effective_titles`: an unnamed catalog defaults
                // to its id, not the addon name (the addon name remains
                // the Streams default below).
                let default = catalog.name.clone().unwrap_or_else(|| id.clone());
                (r#type.clone(), id.clone(), default)
            }
            _ => (String::new(), String::new(), addon.manifest.name.clone()),
        };
        let custom_title = settings.title.clone().unwrap_or_default();
        let effective_title = if custom_title.is_empty() {
            default_title.clone()
        } else {
            custom_title.clone()
        };
        resolved.push((
            group_order(&key.group),
            settings.position,
            key.to_string(),
            ContentSettingsItemView {
                key: key.to_string(),
                group: group_name(&key.group).to_owned(),
                position: 0,
                visible: !settings.hidden,
                custom_title,
                default_title,
                effective_title,
                addon_name: addon.manifest.name.clone(),
                catalog_type,
                catalog_id,
                transport_url: key.transport_url.to_string(),
            },
        ));
    }
    resolved.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });

    let mut items = Vec::with_capacity(resolved.len());
    let (mut board_total, mut board_visible) = (0_i32, 0_i32);
    let (mut search_total, mut search_visible) = (0_i32, 0_i32);
    let (mut streams_total, mut streams_visible) = (0_i32, 0_i32);
    let mut next_position = [0_i32; 3];
    for (order, _, _, mut item) in resolved {
        item.position = next_position[order];
        next_position[order] += 1;
        let count_i32 = |value: i32| value.saturating_add(1);
        match order {
            0 => {
                board_total = count_i32(board_total);
                board_visible = count_i32(board_visible).saturating_sub(i32::from(!item.visible));
            }
            1 => {
                search_total = count_i32(search_total);
                search_visible = count_i32(search_visible).saturating_sub(i32::from(!item.visible));
            }
            _ => {
                streams_total = count_i32(streams_total);
                streams_visible =
                    count_i32(streams_visible).saturating_sub(i32::from(!item.visible));
            }
        }
        items.push(item);
    }

    let mut fingerprint = Fingerprint::new();
    fingerprint.bool(customize_allowed);
    fingerprint.bool(authenticated);
    fingerprint.str(target_profile_id);
    fingerprint.str(target_profile_name);
    for item in &items {
        fingerprint.str(&item.key);
        fingerprint.str(&item.group);
        fingerprint.i64(i64::from(item.position));
        fingerprint.bool(item.visible);
        fingerprint.str(&item.custom_title);
        fingerprint.str(&item.default_title);
        fingerprint.str(&item.effective_title);
        fingerprint.str(&item.addon_name);
        fingerprint.str(&item.catalog_type);
        fingerprint.str(&item.catalog_id);
        fingerprint.str(&item.transport_url);
    }
    if !sync_fingerprint_changed(&LAST_SYNC_STATE, fingerprint.finish()) {
        return None;
    }

    Some(ContentSettingsSyncView {
        can_customize: customize_allowed,
        authenticated,
        target_profile_id: target_profile_id.to_owned(),
        target_profile_name: target_profile_name.to_owned(),
        items,
        board_total,
        board_visible,
        search_total,
        search_visible,
        streams_total,
        streams_visible,
    })
}

/// Resolved snapshot inputs for one projection: either the active
/// profile's own bucket, or another profile's bucket held by the upstream
/// `ProfilesManager` when the master account edits a sub-profile.
#[derive(Debug)]
pub struct ContentSettingsSnapshot {
    pub addons: Vec<Descriptor>,
    pub bucket: ContentSettingsBucket,
    pub customize_allowed: bool,
    pub authenticated: bool,
    pub target_profile_id: String,
    pub target_profile_name: String,
}

fn is_master_account(model: &AppModel) -> bool {
    model
        .ctx
        .profile
        .auth
        .as_ref()
        .is_some_and(|auth| auth.user.is_master_account())
}

/// Whether the requested edit target names a profile other than the active
/// one (an unknown or active id resolves to active-profile editing).
fn is_other_target(model: &AppModel, target_id: &str) -> bool {
    model
        .ctx
        .profile
        .uid()
        .as_ref()
        .is_none_or(|uid| uid.0 != target_id)
}

/// Resolves the snapshot for the given edit target (`None` or the active
/// profile's own id means the active bucket).
#[must_use]
pub fn snapshot_for_sync(
    model: &AppModel,
    target_profile_id: Option<&str>,
) -> ContentSettingsSnapshot {
    let authenticated = model.ctx.profile.auth.is_some();
    let entitled = can_customize(&model.ctx.profile);
    if let Some(target_id) = target_profile_id.filter(|id| is_other_target(model, id)) {
        let target_id = target_id.to_owned();
        let found = model
            .profiles_manager
            .profiles
            .iter()
            .find(|profile| profile.id.0 == target_id);
        return match found {
            Some(profile) => ContentSettingsSnapshot {
                addons: profile.addons.clone().unwrap_or_default(),
                bucket: profile.content_settings.clone().unwrap_or_default(),
                customize_allowed: entitled
                    && is_master_account(model)
                    && profile.addons.is_some()
                    && profile.content_settings.is_some(),
                authenticated,
                target_profile_id: target_id,
                target_profile_name: profile.name.clone(),
            },
            // Unknown target: project an empty, disabled list for it
            // rather than accidentally showing the active profile's items.
            None => ContentSettingsSnapshot {
                addons: Vec::new(),
                bucket: ContentSettingsBucket::default(),
                customize_allowed: false,
                authenticated,
                target_profile_id: target_id,
                target_profile_name: String::new(),
            },
        };
    }
    ContentSettingsSnapshot {
        addons: model.ctx.profile.addons.clone(),
        bucket: model.ctx.content_settings.clone(),
        customize_allowed: entitled,
        authenticated,
        target_profile_id: String::new(),
        target_profile_name: String::new(),
    }
}

/// Fingerprint of the targeted sub-profile's snapshot inputs, used by the
/// event loop to re-project after `ProfilesManager` changes while a
/// sub-profile is being edited.
#[must_use]
pub fn target_state_fingerprint(model: &AppModel, target_id: &str) -> SyncFingerprint {
    let snapshot = snapshot_for_sync(model, Some(target_id));
    let active_profile_id = model
        .ctx
        .profile
        .uid()
        .map_or_else(String::new, |uid| uid.0);
    let inner = state_fingerprint(
        &snapshot.bucket,
        &snapshot.addons,
        snapshot.customize_allowed,
        snapshot.authenticated,
        &active_profile_id,
    );
    let mut fingerprint = Fingerprint::new();
    fingerprint.str(target_id);
    fingerprint.str(&snapshot.target_profile_name);
    fingerprint.bytes(&inner);
    fingerprint.finish()
}

/// Projects the live runtime's content settings into [`UiEvent::ContentSettingsSynced`].
pub fn sync_from_runtime(
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    ui: &UiHandle,
    ui_state: &AppUiState,
) {
    let target = ui_state.content_settings_edit_target();
    let snapshot = runtime
        .model()
        .ok()
        .map(|model| snapshot_for_sync(&model, target.as_deref()));
    if let Some(snapshot) = snapshot {
        // Show only the targeted profile's sync error: switching target
        // hides another profile's failure and returning restores it.
        let target_key = if snapshot.target_profile_id.is_empty() {
            None
        } else {
            Some(snapshot.target_profile_id.clone())
        };
        ui.emit(UiEvent::ContentSettingsSyncError(visible_sync_error(
            &target_key,
        )));
        if let Some(view) = build_sync(
            &snapshot.addons,
            &snapshot.bucket,
            snapshot.customize_allowed,
            snapshot.authenticated,
            &snapshot.target_profile_id,
            &snapshot.target_profile_name,
        ) {
            ui.emit(UiEvent::ContentSettingsSynced(view));
        }
    }
}

/// Resolves an opaque key string back to the typed key a bucket issued it
/// from, by exact reproduction of its `Display` form.
///
/// The upstream `FromStr` splits on `|` and silently drops trailing
/// segments, so a catalog id (or type) containing `|` would resolve to a
/// truncated — possibly different — key. Matching the full issued string
/// preserves such ids, while a string reproduced by two distinct keys
/// (possible when `|` appears in a type or id) is ambiguous and rejected
/// rather than applied to an arbitrary row.
fn resolve_issued_key<'a>(
    items: &'a HashMap<ContentSettingsKey, ContentSettings>,
    key: &str,
) -> Option<&'a ContentSettingsKey> {
    let mut matches = items
        .keys()
        .filter(|candidate| candidate.to_string() == key);
    let resolved = matches.next()?;
    if matches.next().is_some() {
        tracing::warn!("ignoring ambiguous content settings key");
        return None;
    }
    Some(resolved)
}

/// Picks the entry whose re-dispatch retries the on-device bucket write:
/// upstream writes the bucket to storage only as an effect of a content
/// mutation (`ContentSettingsChanged`), and exposes no standalone
/// push-to-storage action. Re-dispatching the first entry at its current
/// normalized position leaves the ordering unchanged while re-running
/// that write (and the cloud push). Returns `None` for an empty bucket.
fn device_retry_touch(bucket: &ContentSettingsBucket) -> Option<(ContentSettingsKey, usize)> {
    let mut entries: Vec<(&ContentSettingsKey, &ContentSettings)> = bucket.items.iter().collect();
    entries.sort_by(|(a_key, a), (b_key, b)| {
        group_order(&a.group)
            .cmp(&group_order(&b.group))
            .then_with(|| a.position.cmp(&b.position))
            .then_with(|| a_key.to_string().cmp(&b_key.to_string()))
    });
    let &(key, settings) = entries.first()?;
    let position = entries
        .iter()
        .filter(|(_, item)| item.group == settings.group)
        .position(|(candidate, _)| *candidate == key)?;
    Some((key.clone(), position))
}

/// Controller for catalog and stream-addon customization of the active
/// profile, or of another profile when a master account targets one via
/// [`Self::set_target_profile`].
#[derive(Clone)]
pub struct ContentSettingsController {
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    ui: UiHandle,
    ui_state: Arc<AppUiState>,
}

impl_opaque_debug!(ContentSettingsController);

impl ContentSettingsController {
    #[must_use]
    pub fn new(
        runtime: Arc<Runtime<DesktopEnv, AppModel>>,
        ui: UiHandle,
        ui_state: Arc<AppUiState>,
    ) -> Self {
        Self {
            runtime,
            ui,
            ui_state,
        }
    }

    /// Re-projects the current snapshot (e.g. when a customization page is shown).
    pub fn refresh(&self) {
        sync_from_runtime(&self.runtime, &self.ui, &self.ui_state);
    }

    /// Targets another profile's content settings for editing (master
    /// account only). An empty id, or the active profile's own id, returns
    /// to editing the active profile. Unknown ids are ignored.
    pub fn set_target_profile(&self, profile_id: &str) {
        let trimmed = profile_id.trim();
        if trimmed.is_empty() {
            self.ui_state.set_content_settings_edit_target(None);
            self.refresh();
            return;
        }
        let known = self.runtime.model().is_ok_and(|model| {
            model
                .profiles_manager
                .profiles
                .iter()
                .any(|profile| profile.id.0 == trimmed)
        });
        if !known {
            tracing::warn!(
                profile_id = trimmed,
                "ignoring unknown content settings target"
            );
            return;
        }
        self.ui_state
            .set_content_settings_edit_target(Some(trimmed.to_owned()));
        self.refresh();
    }

    /// Stops editing another profile and returns to the active profile.
    pub fn clear_target_profile(&self) {
        self.set_target_profile("");
    }

    /// Moves an item within its group, clamping the target into bounds and
    /// ignoring no-op moves. Unknown keys and non-entitled profiles are
    /// rejected without dispatching.
    pub fn move_item(&self, key: &str, target_position: usize) {
        let Some((key, item, group_len, target)) = self.validated_item(key) else {
            return;
        };
        let Some(position) = clamp_move_position(item.position, target_position, group_len) else {
            return;
        };
        match target {
            Some(profile_id) => {
                self.dispatch_for_profile(ActionProfilesManager::UpdateContentPositionForProfile {
                    profile_id,
                    key,
                    position,
                });
            }
            None => self.dispatch(ActionCtx::UpdateContentPosition { key, position }),
        }
    }

    /// Shows or hides an item. Upstream semantics: `state: true` means
    /// visible (not hidden).
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "visible is the direct upstream visibility state for this item"
    )]
    pub fn set_visibility(&self, key: &str, visible: bool) {
        let Some((key, item, _, target)) = self.validated_item(key) else {
            return;
        };
        if item.hidden != visible {
            return;
        }
        match target {
            Some(profile_id) => self.dispatch_for_profile(
                ActionProfilesManager::UpdateContentVisibilityForProfile {
                    profile_id,
                    key,
                    state: visible,
                },
            ),
            None => self.dispatch(ActionCtx::UpdateContentVisibility {
                key,
                state: visible,
            }),
        }
    }

    /// Sets a custom title, treating blank input as a reset to the default.
    pub fn set_title(&self, key: &str, title: &str) {
        let Some((key, item, _, target)) = self.validated_item(key) else {
            return;
        };
        let title = normalize_title(title);
        if item.title == title {
            return;
        }
        match target {
            Some(profile_id) => {
                self.dispatch_for_profile(ActionProfilesManager::UpdateContentTitleForProfile {
                    profile_id,
                    key,
                    title,
                });
            }
            None => self.dispatch(ActionCtx::UpdateContentTitle { key, title }),
        }
    }

    /// Retries whichever sync failed: a cloud push is re-sent for the
    /// profile whose save originally failed (never whichever profile is
    /// targeted now), and a failed on-device save re-runs the local
    /// write. When the failed profile is no longer available nothing is
    /// dispatched — in particular not a push of the active bucket.
    pub fn retry_sync(&self) {
        let Ok(model) = self.runtime.model() else {
            return;
        };
        let current = effective_error_target(
            &model,
            self.ui_state.content_settings_edit_target().as_deref(),
        );
        let candidate = lock_sync_error_state().retry_candidate(&current);
        match candidate {
            Some((SyncErrorKind::Cloud, Some(target_id))) => {
                let weights = model
                    .profiles_manager
                    .profiles
                    .iter()
                    .find(|profile| profile.id.0 == target_id)
                    .and_then(|profile| profile.content_settings.as_ref())
                    .map(ContentSettingsBucket::to_catalog_weights);
                drop(model);
                match weights {
                    Some(catalog_weights) => {
                        self.dispatch_for_profile(
                            ActionProfilesManager::UpdateContentSettingsForProfile {
                                profile_id: UserId(target_id),
                                catalog_weights,
                            },
                        );
                    }
                    None => {
                        tracing::warn!(
                            profile_id = target_id,
                            "not retrying content settings sync: failed profile is unavailable"
                        );
                    }
                }
            }
            Some((SyncErrorKind::Cloud, None)) => {
                drop(model);
                self.dispatch(ActionCtx::PushContentSettingsToAPI);
            }
            Some((SyncErrorKind::Device, _)) => {
                let touch = device_retry_touch(&model.ctx.content_settings);
                drop(model);
                if let Some((key, position)) = touch {
                    self.dispatch(ActionCtx::UpdateContentPosition { key, position });
                }
            }
            None => {}
        }
    }

    fn dispatch(&self, action: ActionCtx) {
        // Upstream cloud completions carry no profile id: retain the
        // active-profile identity submitted with this save so its
        // completion is recorded against it even if the editor target
        // has moved on by the time the completion surfaces. A push
        // always completes (success effect or an error event); content
        // edits only complete a cloud push when signed in and entitled,
        // mirroring upstream's `catalog_weights_sync_effects` gate.
        let submitted = match &action {
            ActionCtx::PushContentSettingsToAPI => Some(None),
            ActionCtx::UpdateContentPosition { .. }
            | ActionCtx::UpdateContentVisibility { .. }
            | ActionCtx::UpdateContentTitle { .. }
                if self.runtime.model().is_ok_and(|model| {
                    model.ctx.profile.auth_key().is_some() && can_customize(&model.ctx.profile)
                }) =>
            {
                Some(None)
            }
            _ => None,
        };
        if let Some(target) = submitted {
            self.ui_state.note_content_settings_cloud_save(target);
        }
        self.runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::Ctx),
            action: Action::Ctx(action),
        });
    }

    fn dispatch_for_profile(&self, action: ActionProfilesManager) {
        // As in `dispatch`, retain the submitted sub-profile id for its
        // (id-less) upstream `save_profile_catalog_weights` completion.
        // That completion only happens with a signed-in master account,
        // mirroring upstream's `sync_catalog_weights_to_api` gate.
        let submitted = match &action {
            ActionProfilesManager::UpdateContentSettingsForProfile { profile_id, .. }
            | ActionProfilesManager::UpdateContentPositionForProfile { profile_id, .. }
            | ActionProfilesManager::UpdateContentVisibilityForProfile { profile_id, .. }
            | ActionProfilesManager::UpdateContentTitleForProfile { profile_id, .. }
                if self
                    .runtime
                    .model()
                    .is_ok_and(|model| model.ctx.profile.auth_key().is_some()) =>
            {
                Some(Some(profile_id.0.clone()))
            }
            _ => None,
        };
        if let Some(target) = submitted {
            self.ui_state.note_content_settings_cloud_save(target);
        }
        self.runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::ProfilesManager),
            action: Action::ProfilesManager(action),
        });
    }

    /// Resolves the opaque key string against the edit target's bucket
    /// (active profile, or the targeted sub-profile), confirming the
    /// target is entitled and still carries that entry. Returns the
    /// issued key, the stored settings, the entry's group size for
    /// bounds checks, and the target profile id (`None` for the active
    /// profile).
    fn validated_item(
        &self,
        key: &str,
    ) -> Option<(ContentSettingsKey, ContentSettings, usize, Option<UserId>)> {
        let model = self.runtime.model().ok()?;
        if !can_customize(&model.ctx.profile) {
            tracing::debug!("ignoring content settings edit for a non-entitled profile");
            return None;
        }
        let target_id = self.ui_state.content_settings_edit_target();
        if let Some(target_id) = target_id.filter(|id| is_other_target(&model, id)) {
            if !is_master_account(&model) {
                tracing::debug!("ignoring sub-profile edit from a non-master account");
                return None;
            }
            let profile = model
                .profiles_manager
                .profiles
                .iter()
                .find(|profile| profile.id.0 == target_id)?;
            let bucket = profile.content_settings.as_ref()?;
            if profile.addons.is_none() {
                tracing::debug!("ignoring edit for a sub-profile whose addons are not fetched");
                return None;
            }
            let resolved = resolve_issued_key(&bucket.items, key)?.clone();
            let item = bucket.items.get(&resolved)?.clone();
            let group_len = bucket
                .items
                .values()
                .filter(|settings| settings.group == item.group)
                .count();
            return Some((resolved, item, group_len, Some(UserId(target_id))));
        }
        let resolved = resolve_issued_key(&model.ctx.content_settings.items, key)?.clone();
        let item = model.ctx.content_settings.items.get(&resolved)?.clone();
        let group_len = model
            .ctx
            .content_settings
            .items
            .values()
            .filter(|settings| settings.group == item.group)
            .count();
        Some((resolved, item, group_len, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stremio_core::types::profile::{Auth, AuthKey, User, UserFeatures};

    fn addon_descriptor(
        transport_url: &str,
        name: &str,
        catalogs: serde_json::Value,
    ) -> Descriptor {
        crate::models::fixture_addon(transport_url, name, catalogs)
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "test fixture takes the stored hidden flag verbatim"
    )]
    fn catalog_item(
        group: ContentSettingsGroup,
        position: usize,
        hidden: bool,
        title: Option<&str>,
    ) -> (ContentSettingsKey, ContentSettings) {
        let addon = addon_descriptor(
            "https://addon-a.example/manifest.json",
            "Addon A",
            serde_json::json!([{"id": "top", "type": "movie", "name": "Top Movies"}]),
        );
        let catalog = &addon.manifest.catalogs[0];
        (
            ContentSettingsKey::from((&group, &addon, catalog)),
            ContentSettings {
                group,
                position,
                hidden,
                title: title.map(str::to_owned),
            },
        )
    }

    fn bucket_with(items: Vec<(ContentSettingsKey, ContentSettings)>) -> ContentSettingsBucket {
        let mut bucket = ContentSettingsBucket::new(None);
        bucket.items = items.into_iter().collect();
        bucket
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "test fixture toggles the single catalog_weights feature flag"
    )]
    fn entitled_profile(catalog_weights: bool) -> Profile {
        let mut user: User = serde_json::from_value(serde_json::json!({
            "_id": "user-1",
            "email": "user@example.com",
            "lastModified": "2024-01-01T00:00:00Z",
            "dateRegistered": "2024-01-01T00:00:00Z",
            "gdpr_consent": {"tos": true, "privacy": true, "marketing": false}
        }))
        .expect("user fixture");
        user.features = Some(UserFeatures {
            profiles: 1,
            catalog_weights,
            stream_presets: false,
            downloads: false,
        });
        Profile {
            auth: Some(Auth {
                key: AuthKey("key".to_owned()),
                user,
            }),
            ..Profile::default()
        }
    }

    #[test]
    fn clamp_move_position_handles_bounds_and_noop() {
        assert_eq!(clamp_move_position(1, 0, 3), Some(0), "move up");
        assert_eq!(clamp_move_position(0, 2, 3), Some(2), "move down");
        assert_eq!(
            clamp_move_position(0, 99, 3),
            Some(2),
            "target clamps to last slot"
        );
        assert_eq!(
            clamp_move_position(2, 99, 3),
            None,
            "clamped onto current slot is a no-op"
        );
        assert_eq!(
            clamp_move_position(1, 1, 3),
            None,
            "same position is a no-op"
        );
        assert_eq!(
            clamp_move_position(0, 0, 1),
            None,
            "single item cannot move"
        );
        assert_eq!(
            clamp_move_position(0, 5, 0),
            None,
            "empty group cannot move"
        );
    }

    #[test]
    fn normalize_title_trims_and_resets_on_blank() {
        assert_eq!(normalize_title("  My Shelf  "), Some("My Shelf".to_owned()));
        assert_eq!(normalize_title(""), None);
        assert_eq!(normalize_title("   "), None);
    }

    #[test]
    fn can_customize_requires_entitlement() {
        assert!(
            !can_customize(&Profile::default()),
            "guest profile is not entitled"
        );
        assert!(
            !can_customize(&entitled_profile(false)),
            "signed-in profile without the feature is not entitled"
        );
        assert!(
            can_customize(&entitled_profile(true)),
            "catalog_weights feature entitles customization"
        );
    }

    #[test]
    fn state_fingerprint_distinguishes_profile_and_manifest_names() {
        // Holding the lock keeps concurrent tests' clear_sync_state()
        // epoch bumps from changing fingerprints mid-sequence.
        let _sync_guard = SYNC_STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let addon = addon_descriptor(
            "https://addon-a.example/manifest.json",
            "Addon A",
            serde_json::json!([{"id": "top", "type": "movie", "name": "Top Movies"}]),
        );
        let bucket = bucket_with(vec![catalog_item(
            ContentSettingsGroup::Board,
            0,
            false,
            None,
        )]);
        let fingerprint = |profile_id: &str, addons: &[Descriptor]| {
            state_fingerprint(&bucket, addons, true, true, profile_id)
        };

        assert_eq!(
            fingerprint("user-1", std::slice::from_ref(&addon)),
            fingerprint("user-1", std::slice::from_ref(&addon)),
            "identical inputs deduplicate within a profile"
        );
        assert_ne!(
            fingerprint("user-1", std::slice::from_ref(&addon)),
            fingerprint("user-2", std::slice::from_ref(&addon)),
            "a profile switch re-projects even for identical addons and bucket"
        );
        let renamed_addon = addon_descriptor(
            "https://addon-a.example/manifest.json",
            "Addon Renamed",
            serde_json::json!([{"id": "top", "type": "movie", "name": "Top Movies"}]),
        );
        assert_ne!(
            fingerprint("user-1", std::slice::from_ref(&addon)),
            fingerprint("user-1", std::slice::from_ref(&renamed_addon)),
            "an addon rename re-projects"
        );
        let renamed_catalog = addon_descriptor(
            "https://addon-a.example/manifest.json",
            "Addon A",
            serde_json::json!([{"id": "top", "type": "movie", "name": "Other Movies"}]),
        );
        assert_ne!(
            fingerprint("user-1", std::slice::from_ref(&addon)),
            fingerprint("user-1", std::slice::from_ref(&renamed_catalog)),
            "a catalog rename re-projects even though its id is unchanged"
        );

        let before_reset = fingerprint("user-1", std::slice::from_ref(&addon));
        clear_sync_state();
        assert_ne!(
            before_reset,
            fingerprint("user-1", std::slice::from_ref(&addon)),
            "identity cleanup invalidates the loop fingerprint for a fresh projection"
        );
    }

    #[test]
    fn build_sync_unnamed_catalog_defaults_to_catalog_id() {
        let _sync_guard = SYNC_STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_sync_state();
        let addon = addon_descriptor(
            "https://addon-a.example/manifest.json",
            "Addon A",
            serde_json::json!([{"id": "top", "type": "movie"}]),
        );
        let key = ContentSettingsKey::from((
            &ContentSettingsGroup::Board,
            &addon,
            &addon.manifest.catalogs[0],
        ));
        let bucket = bucket_with(vec![(
            key,
            ContentSettings {
                group: ContentSettingsGroup::Board,
                position: 0,
                hidden: false,
                title: None,
            },
        )]);
        let view = build_sync(std::slice::from_ref(&addon), &bucket, true, true, "", "")
            .expect("projection emits");
        assert_eq!(
            view.items[0].default_title, "top",
            "unnamed catalog defaults to its id, matching Board/Search titles"
        );
        assert_eq!(view.items[0].effective_title, "top");
    }

    #[test]
    fn pipe_in_catalog_id_resolves_exactly_and_ambiguity_is_rejected() {
        let addon = crate::models::fixture_addon(
            "https://addon-a.example/manifest.json",
            "Addon A",
            serde_json::json!([{"id": "a|b", "type": "movie", "name": "Pipe"}]),
        );
        let pipe_key = ContentSettingsKey::from((
            &ContentSettingsGroup::Board,
            &addon,
            &addon.manifest.catalogs[0],
        ));
        let settings = |title: Option<&str>| ContentSettings {
            group: ContentSettingsGroup::Board,
            position: 0,
            hidden: false,
            title: title.map(str::to_owned),
        };
        let mut profile = entitled_profile(true);
        profile.addons = vec![addon.clone()];
        let (runtime, controller) = runtime_controller(
            profile,
            bucket_with(vec![(pipe_key.clone(), settings(None))]),
        );

        // The issued string for this key has five `|`-separated segments;
        // lossy upstream parsing would look up id `a` and miss the entry.
        controller.set_title(&pipe_key.to_string(), "Renamed");
        let bucket = wait_for_bucket(&runtime, |bucket| {
            bucket
                .items
                .get(&pipe_key)
                .is_some_and(|item| item.title.as_deref() == Some("Renamed"))
        });
        assert_eq!(
            bucket
                .items
                .get(&pipe_key)
                .and_then(|item| item.title.as_deref()),
            Some("Renamed"),
            "pipe-bearing catalog id resolves to its own row"
        );

        // A second key whose issued string collides with the first
        // (`movie|a` + `b` vs `movie` + `a|b`) makes the string ambiguous:
        // the edit must be rejected instead of landing on either row.
        let colliding_key = ContentSettingsKey {
            group: ContentSettingsGroup::Board,
            transport_url: addon.transport_url.clone(),
            r#type: Some("movie|a".to_owned()),
            id: Some("b".to_owned()),
        };
        assert_eq!(colliding_key.to_string(), pipe_key.to_string());
        let mut profile = entitled_profile(true);
        profile.addons = vec![addon];
        let (runtime, controller) = runtime_controller(
            profile,
            bucket_with(vec![
                (pipe_key.clone(), settings(None)),
                (colliding_key.clone(), settings(None)),
            ]),
        );
        controller.set_title(&pipe_key.to_string(), "Nope");
        std::thread::sleep(std::time::Duration::from_millis(150));
        let bucket = runtime
            .model()
            .expect("runtime model readable")
            .ctx
            .content_settings
            .clone();
        assert_eq!(
            bucket
                .items
                .get(&pipe_key)
                .and_then(|item| item.title.clone()),
            None,
            "ambiguous key does not edit the pipe-id row"
        );
        assert_eq!(
            bucket
                .items
                .get(&colliding_key)
                .and_then(|item| item.title.clone()),
            None,
            "ambiguous key does not edit the colliding row"
        );
    }

    #[test]
    fn build_sync_projects_groups_titles_counts_and_drops_orphans() {
        let _sync_guard = SYNC_STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_sync_state();
        let addon = addon_descriptor(
            "https://addon-a.example/manifest.json",
            "Addon A",
            serde_json::json!([{"id": "top", "type": "movie", "name": "Top Movies"}]),
        );
        let (board_key, board_settings) =
            catalog_item(ContentSettingsGroup::Board, 5, true, Some("Mine"));
        let stream_key = ContentSettingsKey::from((&ContentSettingsGroup::Streams, &addon));
        let stream_settings = ContentSettings {
            group: ContentSettingsGroup::Streams,
            position: 0,
            hidden: false,
            title: None,
        };
        // Orphaned entry: catalog no longer exists on the addon.
        let orphan_key = ContentSettingsKey {
            group: ContentSettingsGroup::Board,
            transport_url: addon.transport_url.clone(),
            r#type: Some("movie".to_owned()),
            id: Some("gone".to_owned()),
        };
        let orphan_settings = ContentSettings {
            group: ContentSettingsGroup::Board,
            position: 0,
            hidden: false,
            title: None,
        };
        let bucket = bucket_with(vec![
            (orphan_key, orphan_settings),
            (stream_key.clone(), stream_settings),
            (board_key.clone(), board_settings),
        ]);

        let view =
            build_sync(&[addon], &bucket, true, true, "", "").expect("first projection emits");
        assert!(view.can_customize);
        assert!(view.authenticated);
        assert_eq!(view.items.len(), 2, "orphaned catalog entry is dropped");
        assert_eq!(view.board_total, 1);
        assert_eq!(
            view.board_visible, 0,
            "hidden board catalog counts as invisible"
        );
        assert_eq!(view.streams_total, 1);
        assert_eq!(view.streams_visible, 1);

        let board_item = &view.items[0];
        assert_eq!(board_item.key, board_key.to_string());
        assert_eq!(board_item.group, "Board");
        assert_eq!(
            board_item.position, 0,
            "positions normalize within the group"
        );
        assert!(!board_item.visible);
        assert_eq!(board_item.custom_title, "Mine");
        assert_eq!(board_item.default_title, "Top Movies");
        assert_eq!(board_item.effective_title, "Mine");
        assert_eq!(board_item.catalog_id, "top");
        assert_eq!(board_item.catalog_type, "movie");

        let stream_item = &view.items[1];
        assert_eq!(stream_item.key, stream_key.to_string());
        assert_eq!(stream_item.group, "Streams");
        assert_eq!(stream_item.default_title, "Addon A");
        assert_eq!(stream_item.effective_title, "Addon A");
        assert!(stream_item.catalog_id.is_empty() && stream_item.catalog_type.is_empty());

        // Identical projection is deduplicated, a rename re-emits.
        assert!(
            build_sync(
                &[addon_descriptor(
                    "https://addon-a.example/manifest.json",
                    "Addon A",
                    serde_json::json!([{"id": "top", "type": "movie", "name": "Top Movies"}]),
                )],
                &bucket,
                true,
                true,
                "",
                ""
            )
            .is_none()
        );
    }

    #[test]
    fn build_sync_guest_projection_is_not_customizable() {
        let _sync_guard = SYNC_STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_sync_state();
        let view = build_sync(&[], &ContentSettingsBucket::default(), false, false, "", "")
            .expect("guest projection emits");
        assert!(!view.can_customize);
        assert!(!view.authenticated);
        assert_eq!(view.items.len(), 0);
    }

    #[test]
    fn clear_sync_state_resets_projection_and_error() {
        let _sync_guard = SYNC_STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Profile-switch reset: a recorded error is dropped and the next
        // projection emits again instead of deduplicating against the
        // previous profile's fingerprint.
        clear_sync_state();
        record_cloud_sync_error("stale".to_owned(), None, &None);
        assert!(clear_sync_state(), "reset reports the recorded error");
        assert_eq!(visible_sync_error(&None), "", "reset drops recorded errors");
        assert!(!clear_sync_state(), "second reset finds nothing");
        let view = build_sync(&[], &ContentSettingsBucket::default(), false, false, "", "");
        assert!(view.is_some(), "projection re-emits after reset");
    }

    fn runtime_controller_with_model(
        model: crate::app_model::AppModel,
    ) -> (
        Arc<stremio_core::runtime::Runtime<DesktopEnv, crate::app_model::AppModel>>,
        ContentSettingsController,
        Arc<crate::ui_state::AppUiState>,
    ) {
        let (runtime, rx) =
            stremio_core::runtime::Runtime::<DesktopEnv, crate::app_model::AppModel>::new(
                model,
                vec![],
                100,
            );
        // Keep the receiver open for the test's lifetime (see event_loop tests).
        std::mem::forget(rx);
        let runtime = Arc::new(runtime);
        let ui_state = Arc::new(crate::ui_state::AppUiState::new());
        let controller = ContentSettingsController::new(
            Arc::clone(&runtime),
            crate::ui::UiHandle::noop(),
            Arc::clone(&ui_state),
        );
        (runtime, controller, ui_state)
    }

    fn runtime_controller(
        profile: Profile,
        bucket: ContentSettingsBucket,
    ) -> (
        Arc<stremio_core::runtime::Runtime<DesktopEnv, crate::app_model::AppModel>>,
        ContentSettingsController,
    ) {
        let model = crate::app_model::test_model(profile, bucket);
        let (runtime, controller, _ui_state) = runtime_controller_with_model(model);
        (runtime, controller)
    }

    fn wait_for_bucket(
        runtime: &Arc<stremio_core::runtime::Runtime<DesktopEnv, crate::app_model::AppModel>>,
        predicate: impl Fn(&ContentSettingsBucket) -> bool,
    ) -> ContentSettingsBucket {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let bucket = runtime
                .model()
                .expect("runtime model readable")
                .ctx
                .content_settings
                .clone();
            if predicate(&bucket) {
                return bucket;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for bucket state; last state: {bucket:?}"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    fn group_positions(
        bucket: &ContentSettingsBucket,
        group: &ContentSettingsGroup,
    ) -> Vec<(String, usize, bool, Option<String>)> {
        let mut entries: Vec<(String, usize, bool, Option<String>)> = bucket
            .items
            .iter()
            .filter(|(_, settings)| settings.group == *group)
            .map(|(key, settings)| {
                (
                    key.to_string(),
                    settings.position,
                    settings.hidden,
                    settings.title.clone(),
                )
            })
            .collect();
        entries.sort_by_key(|(_, position, _, _)| *position);
        entries
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one runtime sequence covers all three groups plus the logout path"
    )]
    fn runtime_mutations_apply_across_groups_and_logout_disables() {
        let _sync_guard = SYNC_STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let addon = crate::models::fixture_addon(
            "https://addon-a.example/manifest.json",
            "Addon A",
            serde_json::json!([
                {"id": "top", "type": "movie", "name": "Top Movies"},
                {"id": "shows", "type": "series", "name": "Shows"},
            ]),
        );
        let board_top = ContentSettingsKey::from((
            &ContentSettingsGroup::Board,
            &addon,
            &addon.manifest.catalogs[0],
        ));
        let board_shows = ContentSettingsKey::from((
            &ContentSettingsGroup::Board,
            &addon,
            &addon.manifest.catalogs[1],
        ));
        let search_top = ContentSettingsKey::from((
            &ContentSettingsGroup::Search,
            &addon,
            &addon.manifest.catalogs[0],
        ));
        let streams_key = ContentSettingsKey::from((&ContentSettingsGroup::Streams, &addon));
        let bucket = bucket_with(vec![
            (
                board_top.clone(),
                ContentSettings {
                    group: ContentSettingsGroup::Board,
                    position: 0,
                    hidden: false,
                    title: None,
                },
            ),
            (
                board_shows.clone(),
                ContentSettings {
                    group: ContentSettingsGroup::Board,
                    position: 1,
                    hidden: false,
                    title: None,
                },
            ),
            (
                search_top.clone(),
                ContentSettings {
                    group: ContentSettingsGroup::Search,
                    position: 0,
                    hidden: false,
                    title: None,
                },
            ),
            (
                streams_key.clone(),
                ContentSettings {
                    group: ContentSettingsGroup::Streams,
                    position: 0,
                    hidden: false,
                    title: None,
                },
            ),
        ]);
        let mut profile = entitled_profile(true);
        profile.addons = vec![addon.clone()];
        let (runtime, controller) = runtime_controller(profile, bucket);

        controller.move_item(&board_top.to_string(), 99);
        controller.set_visibility(&search_top.to_string(), false);
        controller.set_title(&streams_key.to_string(), "  Alpha  ");

        let bucket = wait_for_bucket(&runtime, |bucket| {
            group_positions(bucket, &ContentSettingsGroup::Board)
                .iter()
                .map(|(_, position, _, _)| *position)
                .collect::<Vec<_>>()
                == [0, 1]
                && bucket
                    .items
                    .get(&search_top)
                    .is_some_and(|item| item.hidden)
                && bucket
                    .items
                    .get(&streams_key)
                    .is_some_and(|item| item.title.as_deref() == Some("Alpha"))
        });
        let board = group_positions(&bucket, &ContentSettingsGroup::Board);
        assert_eq!(
            board[0].0,
            board_shows.to_string(),
            "shows promoted to the top"
        );
        assert_eq!(
            board[1].0,
            board_top.to_string(),
            "top clamped to the last slot"
        );

        clear_sync_state();
        let view = build_sync(std::slice::from_ref(&addon), &bucket, true, true, "", "")
            .expect("projection emits after mutations");
        assert_eq!(view.board_visible, 2);
        assert_eq!(
            view.search_visible, 0,
            "hidden search catalog projects as invisible"
        );
        let stream_item = view
            .items
            .iter()
            .find(|item| item.group == "Streams")
            .expect("streams item projected");
        assert_eq!(stream_item.effective_title, "Alpha");

        // Logout clears the bucket upstream and disables further edits.
        runtime.dispatch(stremio_core::runtime::RuntimeAction {
            field: Some(crate::app_model::AppModelField::Ctx),
            action: stremio_core::runtime::msg::Action::Ctx(
                stremio_core::runtime::msg::ActionCtx::Logout,
            ),
        });
        let bucket = wait_for_bucket(&runtime, |bucket| bucket.items.is_empty());
        assert!(bucket.items.is_empty(), "logout empties the bucket");
        controller.move_item(&board_top.to_string(), 0);
        controller.set_visibility(&board_top.to_string(), true);
        controller.set_title(&board_top.to_string(), "Nope");
        std::thread::sleep(std::time::Duration::from_millis(150));
        let after = runtime
            .model()
            .expect("runtime model readable")
            .ctx
            .content_settings
            .clone();
        assert!(
            after.items.is_empty(),
            "guest edits are rejected, bucket stays empty"
        );
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one runtime sequence covers install population and uninstall reconciliation"
    )]
    fn runtime_install_populates_bucket_and_uninstall_reconciles() {
        use stremio_core::runtime::msg::{Action, ActionCtx};

        let addon_a = crate::models::fixture_addon(
            "https://addon-a.example/manifest.json",
            "Addon A",
            serde_json::json!([{"id": "top", "type": "movie", "name": "Top Movies"}]),
        );
        let addon_b = crate::models::fixture_addon(
            "https://addon-b.example/manifest.json",
            "Addon B",
            serde_json::json!([
                {"id": "b-one", "type": "movie", "name": "B One"},
                {"id": "b-two", "type": "series", "name": "B Two"},
            ]),
        );
        let mut bucket = bucket_with(vec![
            (
                ContentSettingsKey::from((
                    &ContentSettingsGroup::Board,
                    &addon_a,
                    &addon_a.manifest.catalogs[0],
                )),
                ContentSettings {
                    group: ContentSettingsGroup::Board,
                    position: 0,
                    hidden: false,
                    title: Some("Mine".to_owned()),
                },
            ),
            (
                ContentSettingsKey::from((&ContentSettingsGroup::Streams, &addon_a)),
                ContentSettings {
                    group: ContentSettingsGroup::Streams,
                    position: 0,
                    hidden: false,
                    title: None,
                },
            ),
        ]);
        let mut profile = entitled_profile(true);
        profile.addons = vec![addon_a];
        // Real buckets always carry the owning profile uid; upstream
        // rebuilds the bucket from scratch on a uid mismatch.
        bucket.uid = profile.uid();
        let (runtime, _controller) = runtime_controller(profile, bucket);

        runtime.dispatch(stremio_core::runtime::RuntimeAction {
            field: Some(crate::app_model::AppModelField::Ctx),
            action: Action::Ctx(ActionCtx::InstallAddon(addon_b.clone())),
        });
        let bucket = wait_for_bucket(&runtime, |bucket| {
            bucket.items.keys().any(|key| {
                key.transport_url == addon_b.transport_url
                    && matches!(key.group, ContentSettingsGroup::Board)
            })
        });
        let board = group_positions(&bucket, &ContentSettingsGroup::Board);
        assert_eq!(board.len(), 3, "new addon catalogs appended: {board:?}");
        assert_eq!(
            board
                .iter()
                .map(|(_, position, _, _)| *position)
                .collect::<Vec<_>>(),
            [0, 1, 2],
            "board positions stay contiguous after install"
        );
        assert_eq!(
            board[0].3.as_deref(),
            Some("Mine"),
            "existing customization untouched"
        );
        let streams = group_positions(&bucket, &ContentSettingsGroup::Streams);
        assert_eq!(
            streams.len(),
            2,
            "new addon gets a Streams entry: {streams:?}"
        );
        assert_eq!(
            streams
                .iter()
                .map(|(_, position, _, _)| *position)
                .collect::<Vec<_>>(),
            [0, 1]
        );

        runtime.dispatch(stremio_core::runtime::RuntimeAction {
            field: Some(crate::app_model::AppModelField::Ctx),
            action: Action::Ctx(ActionCtx::UninstallAddon(addon_b.clone())),
        });
        let bucket = wait_for_bucket(&runtime, |bucket| {
            !bucket
                .items
                .keys()
                .any(|key| key.transport_url == addon_b.transport_url)
        });
        assert_eq!(
            group_positions(&bucket, &ContentSettingsGroup::Board).len(),
            1
        );
        assert_eq!(
            group_positions(&bucket, &ContentSettingsGroup::Board)[0].1,
            0,
            "remaining position renormalized to 0"
        );
        assert_eq!(
            group_positions(&bucket, &ContentSettingsGroup::Streams).len(),
            1
        );
    }

    #[test]
    fn pull_weights_reconcile_order_and_hidden_without_clobbering_local_title() {
        use stremio_core::types::content_settings::{CatalogWeight, CatalogWeights};

        let addon = crate::models::fixture_addon(
            "https://addon-a.example/manifest.json",
            "Addon A",
            serde_json::json!([
                {"id": "top", "type": "movie", "name": "Top Movies"},
                {"id": "shows", "type": "series", "name": "Shows"},
            ]),
        );
        let top_key = ContentSettingsKey::from((
            &ContentSettingsGroup::Board,
            &addon,
            &addon.manifest.catalogs[0],
        ));
        let shows_key = ContentSettingsKey::from((
            &ContentSettingsGroup::Board,
            &addon,
            &addon.manifest.catalogs[1],
        ));
        let mut bucket = bucket_with(vec![
            (
                top_key.clone(),
                ContentSettings {
                    group: ContentSettingsGroup::Board,
                    position: 1,
                    hidden: false,
                    title: Some("Mine".to_owned()),
                },
            ),
            (
                shows_key.clone(),
                ContentSettings {
                    group: ContentSettingsGroup::Board,
                    position: 0,
                    hidden: false,
                    title: None,
                },
            ),
        ]);

        // Remote weights (ids derive from local positions): top first and
        // hidden, carrying no title so the local rename must survive.
        bucket.update_from_catalog_weights(CatalogWeights {
            board: vec![CatalogWeight::Simple(-2), CatalogWeight::Simple(1)],
            search: vec![],
            streams: vec![],
        });

        let top = bucket.items.get(&top_key).expect("top entry");
        assert_eq!(top.position, 0);
        assert!(top.hidden);
        assert_eq!(
            top.title.as_deref(),
            Some("Mine"),
            "title-only local state is not clobbered"
        );
        let shows = bucket.items.get(&shows_key).expect("shows entry");
        assert_eq!(shows.position, 1);
        assert!(!shows.hidden);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn content_settings_survive_checkpoint_and_reinit() {
        let _lifecycle_guard = crate::db::DB_LIFECYCLE_TEST_LOCK.lock().await;
        let temp_dir = std::env::temp_dir().join(format!(
            "stremio-content-settings-restart-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system time")
                .as_nanos()
        ));
        std::fs::create_dir_all(&temp_dir).expect("temp dir");
        let db_path = temp_dir.join("restart.db");

        let bucket = bucket_with(vec![catalog_item(
            ContentSettingsGroup::Board,
            3,
            true,
            Some("Mine"),
        )]);

        crate::db::init_db(&db_path).await.expect("first init_db");
        core_env::set_profile_storage(
            stremio_core::constants::CONTENT_SETTINGS_STORAGE_KEY,
            Some(&bucket),
        )
        .await
        .expect("store bucket");
        // Clean shutdown checkpoints the WAL; a re-init must read the same
        // bucket back (the cold-restart path used at app startup).
        crate::db::close_and_checkpoint_db()
            .await
            .expect("checkpoint on shutdown");

        crate::db::init_db(&db_path).await.expect("second init_db");
        let restored: ContentSettingsBucket =
            core_env::get_profile_storage(stremio_core::constants::CONTENT_SETTINGS_STORAGE_KEY)
                .await
                .expect("read bucket")
                .expect("bucket stored");
        assert_eq!(
            restored, bucket,
            "customizations survive checkpoint + restart"
        );

        crate::db::close_and_checkpoint_db()
            .await
            .expect("final checkpoint");
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one runtime sequence covers targeting, edits, gates, and returning to the active profile"
    )]
    fn runtime_subprofile_edits_apply_without_touching_active() {
        use stremio_core::types::profile::UserProfile;

        let _sync_guard = SYNC_STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let master_addon = crate::models::fixture_addon(
            "https://addon-master.example/manifest.json",
            "Master Addon",
            serde_json::json!([{"id": "top", "type": "movie", "name": "Top Movies"}]),
        );
        let sub_addon = crate::models::fixture_addon(
            "https://addon-sub.example/manifest.json",
            "Sub Addon",
            serde_json::json!([
                {"id": "b-one", "type": "movie", "name": "B One"},
                {"id": "b-two", "type": "series", "name": "B Two"},
            ]),
        );
        let sub_b1 = ContentSettingsKey::from((
            &ContentSettingsGroup::Board,
            &sub_addon,
            &sub_addon.manifest.catalogs[0],
        ));
        let sub_b2 = ContentSettingsKey::from((
            &ContentSettingsGroup::Board,
            &sub_addon,
            &sub_addon.manifest.catalogs[1],
        ));
        let sub_streams = ContentSettingsKey::from((&ContentSettingsGroup::Streams, &sub_addon));
        let active_bucket = bucket_with(vec![(
            ContentSettingsKey::from((
                &ContentSettingsGroup::Board,
                &master_addon,
                &master_addon.manifest.catalogs[0],
            )),
            ContentSettings {
                group: ContentSettingsGroup::Board,
                position: 0,
                hidden: false,
                title: None,
            },
        )]);
        let sub_bucket = bucket_with(vec![
            (
                sub_b1.clone(),
                ContentSettings {
                    group: ContentSettingsGroup::Board,
                    position: 0,
                    hidden: false,
                    title: None,
                },
            ),
            (
                sub_b2.clone(),
                ContentSettings {
                    group: ContentSettingsGroup::Board,
                    position: 1,
                    hidden: false,
                    title: None,
                },
            ),
            (
                sub_streams.clone(),
                ContentSettings {
                    group: ContentSettingsGroup::Streams,
                    position: 0,
                    hidden: false,
                    title: None,
                },
            ),
        ]);
        let mut profile = entitled_profile(true);
        profile.addons = vec![master_addon.clone()];
        let active_uid = profile.uid().expect("signed-in fixture");
        let mut model = crate::app_model::test_model(profile, active_bucket.clone());
        model.profiles_manager.profiles = vec![
            UserProfile {
                id: active_uid.clone(),
                name: "Master".to_owned(),
                has_pin: false,
                can_manage_addons: true,
                locked: false,
                avatar: None,
                gravatar: None,
                is_master: Some(true),
                selected: Some(true),
                addons: Some(vec![master_addon]),
                content_settings: Some(active_bucket.clone()),
            },
            UserProfile {
                id: UserId("sub-1".to_owned()),
                name: "Kids".to_owned(),
                has_pin: false,
                can_manage_addons: true,
                locked: false,
                avatar: None,
                gravatar: None,
                is_master: Some(false),
                selected: Some(false),
                addons: Some(vec![sub_addon]),
                content_settings: Some(sub_bucket),
            },
            UserProfile {
                id: UserId("unfetched-1".to_owned()),
                name: "Later".to_owned(),
                has_pin: false,
                can_manage_addons: true,
                locked: false,
                avatar: None,
                gravatar: None,
                is_master: Some(false),
                selected: Some(false),
                addons: None,
                content_settings: None,
            },
        ];
        let (runtime, controller, ui_state) = runtime_controller_with_model(model);

        controller.set_target_profile("sub-1");
        let snapshot = snapshot_for_sync(
            &runtime.model().expect("runtime model readable"),
            Some("sub-1"),
        );
        assert!(
            snapshot.customize_allowed,
            "master + entitled + fetched sub-profile"
        );
        assert_eq!(snapshot.target_profile_name, "Kids");
        assert_eq!(snapshot.bucket.items.len(), 3);

        controller.move_item(&sub_b1.to_string(), 99);
        controller.set_visibility(&sub_b1.to_string(), false);
        controller.set_title(&sub_streams.to_string(), "KidStreams");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let model = runtime.model().expect("runtime model readable");
            let sub = model
                .profiles_manager
                .profiles
                .iter()
                .find(|profile| profile.id.0 == "sub-1")
                .and_then(|profile| profile.content_settings.as_ref());
            let done = sub.is_some_and(|bucket| {
                bucket
                    .items
                    .get(&sub_b1)
                    .is_some_and(|item| item.position == 1 && item.hidden)
                    && bucket
                        .items
                        .get(&sub_b2)
                        .is_some_and(|item| item.position == 0 && !item.hidden)
                    && bucket
                        .items
                        .get(&sub_streams)
                        .is_some_and(|item| item.title.as_deref() == Some("KidStreams"))
            });
            if done {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for sub-profile edits; profiles: {:?}",
                model.profiles_manager.profiles
            );
            drop(model);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let model = runtime.model().expect("runtime model readable");
        assert_eq!(
            model.ctx.content_settings, active_bucket,
            "active bucket untouched by sub-profile edits"
        );
        drop(model);

        // Each sub-profile edit submitted a cloud save for sub-1, in
        // order, so their id-less completions bind to that profile.
        for _ in 0..3 {
            assert_eq!(
                ui_state.take_content_settings_cloud_save(),
                Some(Some("sub-1".to_owned()))
            );
        }
        assert_eq!(ui_state.take_content_settings_cloud_save(), None);

        // Unknown targets are ignored; targeting the active id and
        // clearing both resolve back to the active profile.
        controller.set_target_profile("nope");
        assert_eq!(
            ui_state.content_settings_edit_target().as_deref(),
            Some("sub-1")
        );
        controller.set_target_profile(&active_uid.0);
        let snapshot = snapshot_for_sync(
            &runtime.model().expect("runtime model readable"),
            ui_state.content_settings_edit_target().as_deref(),
        );
        assert!(
            snapshot.target_profile_id.is_empty(),
            "active id resolves to active editing"
        );
        assert_eq!(snapshot.bucket, active_bucket);

        // A profile whose addons were never fetched cannot be edited.
        controller.set_target_profile("unfetched-1");
        let snapshot = snapshot_for_sync(
            &runtime.model().expect("runtime model readable"),
            Some("unfetched-1"),
        );
        assert!(
            !snapshot.customize_allowed,
            "unfetched sub-profile is not editable"
        );
        controller.clear_target_profile();
        assert_eq!(ui_state.content_settings_edit_target(), None);
    }

    #[test]
    fn subprofile_edits_rejected_for_non_master_accounts() {
        use stremio_core::types::profile::UserProfile;

        let _sync_guard = SYNC_STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let sub_addon = crate::models::fixture_addon(
            "https://addon-sub.example/manifest.json",
            "Sub Addon",
            serde_json::json!([{"id": "b-one", "type": "movie", "name": "B One"}]),
        );
        let sub_key = ContentSettingsKey::from((
            &ContentSettingsGroup::Board,
            &sub_addon,
            &sub_addon.manifest.catalogs[0],
        ));
        let sub_bucket = bucket_with(vec![(
            sub_key.clone(),
            ContentSettings {
                group: ContentSettingsGroup::Board,
                position: 0,
                hidden: false,
                title: None,
            },
        )]);
        let mut profile = entitled_profile(true);
        // This signed-in user is a sub-profile of master-1, not the master.
        profile.auth.as_mut().expect("auth fixture").user.parent_id =
            Some(UserId("master-1".to_owned()));
        let mut model = crate::app_model::test_model(profile, ContentSettingsBucket::default());
        model.profiles_manager.profiles = vec![UserProfile {
            id: UserId("sibling-1".to_owned()),
            name: "Sibling".to_owned(),
            has_pin: false,
            can_manage_addons: true,
            locked: false,
            avatar: None,
            gravatar: None,
            is_master: Some(false),
            selected: Some(false),
            addons: Some(vec![sub_addon]),
            content_settings: Some(sub_bucket.clone()),
        }];
        let (runtime, controller, _ui_state) = runtime_controller_with_model(model);

        controller.set_target_profile("sibling-1");
        controller.set_title(&sub_key.to_string(), "Nope");
        controller.set_visibility(&sub_key.to_string(), false);
        std::thread::sleep(std::time::Duration::from_millis(150));

        let model = runtime.model().expect("runtime model readable");
        let sibling = model
            .profiles_manager
            .profiles
            .iter()
            .find(|profile| profile.id.0 == "sibling-1")
            .expect("sibling profile");
        assert_eq!(
            sibling.content_settings.as_ref(),
            Some(&sub_bucket),
            "non-master edits rejected without dispatching"
        );
        let snapshot = snapshot_for_sync(&model, Some("sibling-1"));
        assert!(!snapshot.customize_allowed);
    }

    #[test]
    fn sync_error_state_separates_kinds_targets_and_attempts() {
        let _sync_guard = SYNC_STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_sync_state();
        let sub = Some("sub-1".to_owned());

        // Device and cloud failures are tracked separately: a cloud
        // success clears only the cloud slot, leaving the device error
        // (still unsaved locally) visible.
        assert_eq!(
            record_device_sync_error("device boom".to_owned(), &None),
            "device boom"
        );
        assert_eq!(
            record_cloud_sync_error("cloud boom".to_owned(), None, &None),
            "cloud boom",
            "the newest failure for the target is visible"
        );
        assert_eq!(
            clear_cloud_sync_error(&None),
            Some("device boom".to_owned()),
            "cloud success does not clear the device-save error"
        );
        assert_eq!(clear_cloud_sync_error(&None), None);

        // Deduplication is by attempt, not message text: recording the
        // same failure again returns it again, so a failure after the
        // user dismissed the banner is emitted instead of swallowed.
        assert_eq!(
            record_cloud_sync_error("cloud boom".to_owned(), None, &None),
            "cloud boom"
        );
        assert_eq!(
            record_cloud_sync_error("cloud boom".to_owned(), None, &None),
            "cloud boom"
        );

        // Errors are bound to their profile: a sub-profile failure is
        // hidden while the active profile is targeted, and a cloud
        // success for the active profile does not clear it.
        assert_eq!(
            record_cloud_sync_error("sub boom".to_owned(), sub.clone(), &sub),
            "sub boom"
        );
        assert_eq!(
            visible_sync_error(&None),
            "cloud boom",
            "sub-profile error stays hidden on the active profile without overwriting its own"
        );
        assert_eq!(visible_sync_error(&sub), "sub boom");
        assert_eq!(
            clear_cloud_sync_error(&None),
            Some("device boom".to_owned()),
            "clearing the active cloud error reveals its device error"
        );
        assert_eq!(
            visible_sync_error(&sub),
            "sub boom",
            "active-profile success does not clear the sub-profile error"
        );

        // Retry candidate selection: the latest failure for the viewed
        // profile wins; with none for it, the latest failure overall is
        // the bound target (never a substitute profile).
        let mut state = SyncErrorState::default();
        state.cloud.insert(
            sub.clone(),
            TrackedSyncError {
                message: "sub cloud".to_owned(),
                target: sub.clone(),
                seq: 1,
            },
        );
        state.device.insert(
            None,
            TrackedSyncError {
                message: "active device".to_owned(),
                target: None,
                seq: 2,
            },
        );
        assert_eq!(
            state.retry_candidate(&sub),
            Some((SyncErrorKind::Cloud, sub.clone())),
            "retry for the viewed sub-profile targets its cloud failure"
        );
        assert_eq!(
            state.retry_candidate(&None),
            Some((SyncErrorKind::Device, None)),
            "retry for the active profile targets its device failure"
        );
        assert_eq!(
            state.retry_candidate(&Some("other-9".to_owned())),
            Some((SyncErrorKind::Device, None)),
            "with no failure for the viewed profile, retry binds to the latest failed profile"
        );

        assert!(clear_sync_state());
        assert_eq!(visible_sync_error(&None), "");
        assert_eq!(visible_sync_error(&sub), "");
        assert!(!clear_sync_state());
    }

    #[test]
    fn clear_cloud_sync_error_for_clears_submitted_and_reports_current() {
        let _sync_guard = SYNC_STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_sync_state();
        let sub = Some("sub-1".to_owned());
        record_cloud_sync_error("sub boom".to_owned(), sub.clone(), &sub);
        record_cloud_sync_error("active boom".to_owned(), None, &None);

        // The submitted (sub-profile) success clears only its own
        // error, while the returned visible error is the current
        // (active) target's.
        assert_eq!(
            clear_cloud_sync_error_for(&sub, &None),
            Some("active boom".to_owned())
        );
        assert_eq!(visible_sync_error(&sub), "");
        assert_eq!(visible_sync_error(&None), "active boom");
        assert_eq!(
            clear_cloud_sync_error_for(&sub, &None),
            None,
            "a second sub-profile success finds nothing left to clear"
        );
        clear_sync_state();
    }

    #[test]
    fn device_retry_redispatches_entry_to_rewrite_local_bucket() {
        let _sync_guard = SYNC_STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let addon = crate::models::fixture_addon(
            "https://addon-a.example/manifest.json",
            "Addon A",
            serde_json::json!([
                {"id": "top", "type": "movie", "name": "Top Movies"},
                {"id": "shows", "type": "series", "name": "Shows"},
            ]),
        );
        let top_key = ContentSettingsKey::from((
            &ContentSettingsGroup::Board,
            &addon,
            &addon.manifest.catalogs[0],
        ));
        let shows_key = ContentSettingsKey::from((
            &ContentSettingsGroup::Board,
            &addon,
            &addon.manifest.catalogs[1],
        ));
        // Non-contiguous stored positions: the retry touch re-dispatches
        // the first entry at its normalized index, which upstream
        // renormalizes to [0, 1] while re-running the storage write.
        let settings = |position: usize| ContentSettings {
            group: ContentSettingsGroup::Board,
            position,
            hidden: false,
            title: None,
        };
        let bucket = bucket_with(vec![
            (top_key.clone(), settings(5)),
            (shows_key.clone(), settings(9)),
        ]);
        let mut profile = entitled_profile(true);
        profile.addons = vec![addon];
        let (runtime, controller) = runtime_controller(profile, bucket);

        record_device_sync_error("device boom".to_owned(), &None);
        controller.retry_sync();

        let bucket = wait_for_bucket(&runtime, |bucket| {
            group_positions(bucket, &ContentSettingsGroup::Board)
                .iter()
                .map(|(_, position, _, _)| *position)
                .collect::<Vec<_>>()
                == [0, 1]
        });
        let board = group_positions(&bucket, &ContentSettingsGroup::Board);
        assert_eq!(board[0].0, top_key.to_string(), "order unchanged");
        assert_eq!(board[1].0, shows_key.to_string(), "order unchanged");
        clear_sync_state();
    }
}
