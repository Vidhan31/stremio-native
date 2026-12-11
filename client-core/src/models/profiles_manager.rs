//! Upstream cloud-profile switching and management controller.
//!
//! All profile semantics (PIN verification, session keys, per-profile
//! settings archiving, CRUD) live in upstream `stremio-core`: this
//! module only dispatches actions and projects model state into
//! UI-agnostic snapshots. The quick-switch list is derived from
//! `ctx.profile.auth.user.premium_prefs.user_profiles`, matching
//! `derive_user_profiles_from_ctx` in stremio-core-web; the full
//! manage list (with per-profile add-ons/content settings) comes from
//! the upstream `ProfilesManager` model.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use core_env::DesktopEnv;
use stremio_core::{
    models::ctx::Ctx,
    runtime::{
        Runtime, RuntimeAction,
        msg::{Action, ActionCtx, ActionLoad, ActionProfilesManager},
    },
    types::profile::{Profile, Settings, User, UserId, UserProfile},
};

use crate::{
    app_model::{AppModel, AppModelField},
    ui::{CloudProfileView, CloudProfilesSnapshot, UiEvent, UiHandle},
    ui_state::AppUiState,
};

/// Controller for switching between, and managing, upstream cloud profiles.
#[derive(Clone)]
pub struct ProfilesManagerController {
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    ui: UiHandle,
    ui_state: Arc<AppUiState>,
}

impl_opaque_debug!(ProfilesManagerController);

impl ProfilesManagerController {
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

    /// Opens the cloud profiles manager and asks upstream to load the
    /// full `ProfilesManager` state (per-profile add-ons and content
    /// settings) for the manage view. While idle-locked, the picker
    /// opens in lock mode only: the manage model is not loaded, so no
    /// management surface exists behind the lock screen.
    pub fn open_profiles_manager(&self) {
        let locked = self.ui_state.profile_picker_locked();
        if !locked {
            self.runtime.dispatch(RuntimeAction {
                field: Some(AppModelField::ProfilesManager),
                action: Action::Load(ActionLoad::ProfilesManager(None)),
            });
        }
        self.ui_state.set_profile_picker_open(true);
        self.ui.emit(UiEvent::ProfilePickerState {
            open: true,
            locked,
            error: String::new(),
        });
    }

    /// Closes the cloud profiles manager, unloading the upstream model.
    /// Refused while idle-locked: the lock screen cannot be dismissed.
    pub fn close_profiles_manager(&self) {
        if self.ui_state.profile_picker_locked() {
            return;
        }
        self.runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::ProfilesManager),
            action: Action::Unload,
        });
        self.ui_state.set_profile_picker_open(false);
        let _ = self.ui_state.consume_profile_manager_operation();
        self.ui.emit(UiEvent::ProfilePickerState {
            open: false,
            locked: false,
            error: String::new(),
        });
    }

    /// Engages the idle/manual profile lock when the account has more
    /// than one profile or any PIN-protected profile. Works even with
    /// the auto-lock timeout disabled (manual lock from the UI).
    pub fn lock_profile(&self) {
        lock_profile_idle(&self.runtime, &self.ui, &self.ui_state);
    }

    /// Records user activity for the idle lock, persisting it to
    /// `Settings::profile_lock_last_activity` (throttled unless forced).
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "force selects between throttled and immediate persistence"
    )]
    pub fn record_profile_activity(&self, now_ms: i64, force: bool) {
        record_profile_activity(&self.runtime, &self.ui_state, now_ms, force);
    }

    /// Changes the device-wide idle auto-lock timeout (master account
    /// only; upstream reverts the field for sub-profiles). Enabling a
    /// timeout stamps the current time as last activity so a stale
    /// timestamp never locks the user immediately.
    pub fn set_profile_lock_timeout(&self, timeout_ms: u32) {
        if self.ui_state.profile_picker_locked() {
            return;
        }
        let action = self.runtime.model().ok().and_then(|model| {
            let auth = model.ctx.profile.auth.as_ref()?;
            if !auth.user.is_master_account() {
                return None;
            }
            let mut settings = model.ctx.profile.settings.clone();
            let was_enabled = profile_lock_timeout_ms(&settings) > 0;
            settings.profile_lock_timeout = Some(timeout_ms);
            let stamp_now = !was_enabled && timeout_ms > 0;
            if stamp_now {
                settings.profile_lock_last_activity = Some(Utc::now());
            }
            Some((settings, stamp_now))
        });
        let Some((settings, stamp_now)) = action else {
            if self
                .runtime
                .model()
                .is_ok_and(|model| model.ctx.profile.auth.is_some())
            {
                self.ui.emit(UiEvent::ProfileManagerError(
                    "Only the master account can change auto-lock.".to_owned(),
                ));
            }
            return;
        };
        if stamp_now {
            let now = now_ms();
            self.ui_state.note_profile_activity(now);
            self.ui_state.note_profile_lock_persisted(now);
        }
        self.ui.emit(UiEvent::ProfileManagerError(String::new()));
        self.runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::Ctx),
            action: Action::Ctx(ActionCtx::UpdateSettings(settings)),
        });
    }

    /// Switches the active cloud profile. An empty `profile_id`, or
    /// the master account's own id, switches back to the master
    /// account; an empty `pin` means no PIN was supplied. A wrong PIN
    /// surfaces as an `Event::Error` for `Event::ProfileSwitched` in
    /// the event loop, which keeps the picker open with the error.
    pub fn switch_profile(&self, profile_id: &str, pin: &str) {
        if self.ui_state.profile_picker_locked()
            && let Some(plan) = self
                .runtime
                .model()
                .ok()
                .and_then(|model| plan_locked_selection(&model.ctx.profile, profile_id, pin))
        {
            self.ui.emit(UiEvent::ProfileManagerError(String::new()));
            match plan {
                ProfileSelectionPlan::LocalUnlock => {
                    // Already on this profile and it has no PIN: unlock
                    // locally without an upstream profile switch (which
                    // would wipe and reload addons/library for nothing).
                    self.ui_state.set_profile_picker_locked(false);
                    self.ui_state.set_profile_picker_open(false);
                    record_profile_activity(&self.runtime, &self.ui_state, now_ms(), true);
                    self.ui.emit(UiEvent::ProfilePickerState {
                        open: false,
                        locked: false,
                        error: String::new(),
                    });
                }
                ProfileSelectionPlan::Switch { profile_id, pin } => {
                    self.dispatch_switch_profile(profile_id, pin);
                }
                ProfileSelectionPlan::SwitchToMasterById { master_id, pin } => {
                    // On the master account, `SwitchProfile{None,..}` hits
                    // upstream's `(master_key=None, None)` arm and fails
                    // with UserNotLoggedIn. Selecting the master by its
                    // own id routes through `authenticate_profile` with
                    // the current master key — the same backend call
                    // `switch_to_master_account` makes — so the PIN is
                    // verified server-side.
                    self.dispatch_switch_profile(Some(master_id), pin);
                }
            }
            return;
        }
        let profile_id = parse_user_id(profile_id);
        let profile_id = match profile_id {
            Some(candidate) => {
                let master_id = self.runtime.model().ok().and_then(|model| {
                    model.ctx.profile.auth.as_ref().map(|auth| {
                        auth.user
                            .parent_id
                            .clone()
                            .unwrap_or_else(|| auth.user.id.clone())
                    })
                });
                if master_id.as_ref() == Some(&candidate) {
                    None
                } else {
                    Some(candidate)
                }
            }
            None => None,
        };
        let pin = (!pin.is_empty()).then(|| pin.to_owned());
        self.ui.emit(UiEvent::ProfileManagerError(String::new()));
        self.dispatch_switch_profile(profile_id, pin);
    }

    fn dispatch_switch_profile(&self, profile_id: Option<UserId>, pin: Option<String>) {
        self.runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::Ctx),
            action: Action::Ctx(ActionCtx::SwitchProfile { profile_id, pin }),
        });
    }

    /// Selects a profile for viewing/editing in the manage view.
    pub fn select_for_edit(&self, profile_id: &str) {
        let profile_id = parse_user_id(profile_id);
        self.runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::ProfilesManager),
            action: Action::ProfilesManager(ActionProfilesManager::ProfileSelected { profile_id }),
        });
    }

    /// Creates a cloud profile on the signed-in master account.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "clone_addons and can_manage_addons are independent creation options"
    )]
    pub fn create_profile(
        &self,
        name: &str,
        clone_addons: bool,
        pin: &str,
        can_manage_addons: bool,
        avatar: i32,
        gravatar_hash: &str,
    ) {
        if self.ui_state.profile_picker_locked() {
            return;
        }
        self.ui_state.begin_profile_manager_operation();
        self.ui.emit(UiEvent::ProfileManagerError(String::new()));
        self.runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::ProfilesManager),
            action: Action::ProfilesManager(ActionProfilesManager::CreateProfile {
                name: optional_text(name),
                clone_addons,
                pin: optional_text(pin),
                can_manage_addons: Some(can_manage_addons),
                avatar: Some(avatar),
                gravatar_hash: optional_text(gravatar_hash),
            }),
        });
    }

    /// Updates a cloud profile's name, PIN, add-on permission, and avatar.
    /// `remove_pin` clears the existing PIN instead of keeping it (empty
    /// `pin` without `remove_pin`) or replacing it (non-empty `pin`).
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "can_manage_addons and remove_pin are independent update options"
    )]
    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors the upstream UpdateProfile fields plus the explicit remove_pin option"
    )]
    pub fn update_profile(
        &self,
        profile_id: &str,
        name: &str,
        pin: &str,
        remove_pin: bool,
        can_manage_addons: bool,
        avatar: i32,
        gravatar_hash: &str,
    ) {
        if self.ui_state.profile_picker_locked() {
            return;
        }
        let Some(profile_id) = parse_user_id(profile_id) else {
            self.ui
                .emit(UiEvent::ProfileManagerError("Invalid profile".to_owned()));
            return;
        };
        self.ui_state.begin_profile_manager_operation();
        self.ui.emit(UiEvent::ProfileManagerError(String::new()));
        self.runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::ProfilesManager),
            action: Action::ProfilesManager(ActionProfilesManager::UpdateProfile {
                profile_id,
                name: optional_text(name),
                pin: update_pin_value(pin, remove_pin),
                can_manage_addons: Some(can_manage_addons),
                avatar: Some(avatar),
                gravatar_hash: optional_text(gravatar_hash),
            }),
        });
    }

    /// Deletes a cloud profile from the signed-in master account.
    pub fn delete_profile(&self, profile_id: &str) {
        if self.ui_state.profile_picker_locked() {
            return;
        }
        let Some(profile_id) = parse_user_id(profile_id) else {
            self.ui
                .emit(UiEvent::ProfileManagerError("Invalid profile".to_owned()));
            return;
        };
        self.ui_state.begin_profile_manager_operation();
        self.ui.emit(UiEvent::ProfileManagerError(String::new()));
        self.runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::ProfilesManager),
            action: Action::ProfilesManager(ActionProfilesManager::DeleteProfile { profile_id }),
        });
    }
}

fn parse_user_id(value: &str) -> Option<UserId> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(UserId(trimmed.to_owned()))
    }
}

fn optional_text(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// Maps the edit form's PIN fields to the upstream `UpdateProfile` value:
/// `None` keeps the existing PIN (including a blank new-PIN field),
/// `Some(pin)` replaces it, and an explicit removal sends `Some("")`, the
/// empty-string clear value upstream uses for `UpdateProfile` string fields
/// (see its `gravatar_hash` serialization test).
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "remove_pin selects between keeping/replacing and clearing the PIN"
)]
fn update_pin_value(pin: &str, remove_pin: bool) -> Option<String> {
    if remove_pin {
        Some(String::new())
    } else {
        optional_text(pin)
    }
}

/// Derives the quick-switch profile list from the signed-in account,
/// mirroring upstream `build_profiles_from_user` / web
/// `derive_user_profiles_from_ctx`: master first, then by id.
#[must_use]
pub fn derive_user_profiles(profile: &Profile) -> Vec<CloudProfileView> {
    let Some(auth) = &profile.auth else {
        return Vec::new();
    };
    let user = &auth.user;
    let Some(user_profiles) = user
        .premium_prefs
        .as_ref()
        .and_then(|prefs| prefs.user_profiles.as_ref())
    else {
        return Vec::new();
    };
    let master_id = user.parent_id.as_ref().unwrap_or(&user.id);
    let current_id = &user.id;

    let mut profiles: Vec<CloudProfileView> = user_profiles
        .iter()
        .map(|(id_str, data)| {
            let profile_id = UserId(id_str.clone());
            CloudProfileView {
                id: profile_id.0.clone(),
                name: data.name.clone().unwrap_or_else(|| "Profile".to_owned()),
                has_pin: data.has_pin.unwrap_or(false),
                can_manage_addons: data.can_manage_addons.unwrap_or(true),
                locked: data.locked.unwrap_or(false),
                avatar: data.avatar.unwrap_or_default(),
                gravatar: data.gravatar.clone().unwrap_or_default(),
                is_master: &profile_id == master_id,
                selected: &profile_id == current_id,
            }
        })
        .collect();
    profiles.sort_by(|a, b| b.is_master.cmp(&a.is_master).then_with(|| a.id.cmp(&b.id)));
    profiles
}

fn view_from_user_profile(profile: &UserProfile, active_id: Option<&UserId>) -> CloudProfileView {
    CloudProfileView {
        id: profile.id.0.clone(),
        name: profile.name.clone(),
        has_pin: profile.has_pin,
        can_manage_addons: profile.can_manage_addons,
        locked: profile.locked,
        avatar: profile.avatar.unwrap_or_default(),
        gravatar: profile.gravatar.clone().unwrap_or_default(),
        is_master: profile.is_master.unwrap_or(false),
        selected: active_id.is_some_and(|active| active == &profile.id),
    }
}

/// Capability flags for the account that owns the active profile.
fn account_flags(ctx: &Ctx) -> (bool, bool, u32, Option<String>) {
    let Some(auth) = &ctx.profile.auth else {
        return (false, false, 0, None);
    };
    let user: &User = &auth.user;
    let is_master_account = user.is_master_account();
    let max_profiles = user
        .features
        .as_ref()
        .map_or(0, |features| features.profiles);
    let can_manage_profiles = is_master_account
        && ctx
            .profile
            .has_feature::<DesktopEnv>(|features| features.profiles > 1);
    (
        is_master_account,
        can_manage_profiles,
        max_profiles,
        ctx.profile.uid().map(|uid| uid.0),
    )
}

/// Minimum gap between persisted idle-lock activity writes. Each write
/// dispatches `UpdateSettings`, which persists the whole profile to
/// storage upstream, so activity must not be persisted per input event.
pub const ACTIVITY_PERSIST_INTERVAL_MS: i64 = 60_000;

/// Current time as Unix epoch milliseconds.
#[must_use]
pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

/// Effective idle-lock timeout from upstream settings: `None` and
/// `Some(0)` (the upstream default) both mean disabled.
#[must_use]
pub fn profile_lock_timeout_ms(settings: &Settings) -> u32 {
    settings
        .profile_lock_timeout
        .filter(|timeout| *timeout > 0)
        .unwrap_or(0)
}

/// Whether the idle window elapsed since `last_activity_ms`.
#[must_use]
pub fn idle_lock_expired(now_ms: i64, timeout_ms: u32, last_activity_ms: i64) -> bool {
    timeout_ms > 0
        && last_activity_ms > 0
        && now_ms.saturating_sub(last_activity_ms) >= i64::from(timeout_ms)
}

/// Whether an activity timestamp should be persisted now, given the
/// last persisted one. Forced writes (unlock, login, shutdown) always
/// persist.
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "force selects between throttled and immediate persistence"
)]
pub const fn should_persist_profile_activity(
    now_ms: i64,
    last_persisted_ms: i64,
    force: bool,
) -> bool {
    force
        || last_persisted_ms <= 0
        || now_ms.saturating_sub(last_persisted_ms) >= ACTIVITY_PERSIST_INTERVAL_MS
}

/// Idle-lock fields projected into [`CloudProfilesSnapshot`]:
/// `(timeout_ms, can_edit_timeout, idle_lock_eligible, last_activity_ms)`.
fn profile_lock_fields(ctx: &Ctx, profiles: &[CloudProfileView]) -> (u32, bool, bool, i64) {
    let timeout_ms = profile_lock_timeout_ms(&ctx.profile.settings);
    let authenticated = ctx.profile.auth.is_some();
    let is_master_account = ctx
        .profile
        .auth
        .as_ref()
        .is_some_and(|auth| auth.user.is_master_account());
    let has_pin = profiles.iter().any(|profile| profile.has_pin);
    let eligible = authenticated && timeout_ms > 0 && (profiles.len() > 1 || has_pin);
    let last_activity_ms = ctx
        .profile
        .settings
        .profile_lock_last_activity
        .map_or(0, |ts| ts.timestamp_millis());
    (
        timeout_ms,
        authenticated && is_master_account,
        eligible,
        last_activity_ms,
    )
}

/// Records activity in UI state and throttled-persists it into
/// `Settings::profile_lock_last_activity` via `UpdateSettings`. The
/// upstream revert for sub-profiles covers only the timeout, so any
/// active profile may persist activity.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "force selects between throttled and immediate persistence"
)]
pub fn record_profile_activity(
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    ui_state: &AppUiState,
    activity_now_ms: i64,
    force: bool,
) {
    let stored_ms = ui_state.note_profile_activity(activity_now_ms);
    let last_persisted_ms = ui_state.profile_lock_last_persisted_ms();
    if !should_persist_profile_activity(stored_ms, last_persisted_ms, force) {
        return;
    }
    let Ok(model) = runtime.model() else {
        return;
    };
    if model.ctx.profile.auth.is_none() || profile_lock_timeout_ms(&model.ctx.profile.settings) == 0
    {
        return;
    }
    let already = model
        .ctx
        .profile
        .settings
        .profile_lock_last_activity
        .is_some_and(|ts| ts.timestamp_millis() == stored_ms);
    if already {
        ui_state.note_profile_lock_persisted(stored_ms);
        return;
    }
    let mut settings = model.ctx.profile.settings.clone();
    settings.profile_lock_last_activity = DateTime::from_timestamp_millis(stored_ms);
    drop(model);
    ui_state.note_profile_lock_persisted(stored_ms);
    runtime.dispatch(RuntimeAction {
        field: Some(AppModelField::Ctx),
        action: Action::Ctx(ActionCtx::UpdateSettings(settings)),
    });
}

/// Clears persisted idle-lock activity (logout / account deletion) and
/// the in-memory timestamps. The timeout itself is device-shared and
/// survives, matching upstream `settings_for` propagation.
pub fn clear_profile_lock_activity(
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    ui_state: &AppUiState,
) {
    ui_state.reset_profile_lock_activity();
    let Ok(model) = runtime.model() else {
        return;
    };
    if model
        .ctx
        .profile
        .settings
        .profile_lock_last_activity
        .is_none()
    {
        return;
    }
    let mut settings = model.ctx.profile.settings.clone();
    settings.profile_lock_last_activity = None;
    drop(model);
    runtime.dispatch(RuntimeAction {
        field: Some(AppModelField::Ctx),
        action: Action::Ctx(ActionCtx::UpdateSettings(settings)),
    });
}

/// Engages the profile lock (manual or cold-start expiry) when the
/// signed-in account has more than one profile or any PIN-protected
/// profile. Returns whether the lock engaged.
pub fn lock_profile_idle(
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    ui: &UiHandle,
    ui_state: &AppUiState,
) -> bool {
    let eligible = runtime.model().is_ok_and(|model| {
        model.ctx.profile.auth.is_some() && {
            let profiles = derive_user_profiles(&model.ctx.profile);
            profiles.len() > 1 || profiles.iter().any(|profile| profile.has_pin)
        }
    });
    if !eligible {
        return false;
    }
    ui_state.set_profile_picker_locked(true);
    ui_state.set_profile_picker_open(true);
    ui.emit(UiEvent::ProfilePickerState {
        open: true,
        locked: true,
        error: String::new(),
    });
    true
}

/// How a locked-state profile selection must proceed.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ProfileSelectionPlan {
    /// Target is the active profile and has no PIN: unlock locally, no
    /// upstream dispatch.
    LocalUnlock,
    /// Normal upstream switch (producer already normalized the master
    /// target to `None` where upstream expects it).
    Switch {
        profile_id: Option<UserId>,
        pin: Option<String>,
    },
    /// Target is the master account while already on it: switch by id
    /// so upstream verifies the PIN via `authenticate_profile` instead
    /// of hitting the `(None, None)` `UserNotLoggedIn` arm.
    SwitchToMasterById {
        master_id: UserId,
        pin: Option<String>,
    },
}

/// Plans a profile selection made while the picker is locked. Returns
/// `None` when signed out (caller falls back to the normal path).
fn plan_locked_selection(
    profile: &Profile,
    target_id: &str,
    pin: &str,
) -> Option<ProfileSelectionPlan> {
    let auth = profile.auth.as_ref()?;
    let user = &auth.user;
    let master_id = user.parent_id.clone().unwrap_or_else(|| user.id.clone());
    let target = parse_user_id(target_id).unwrap_or_else(|| master_id.clone());
    let profiles = derive_user_profiles(profile);
    let has_pin = profiles
        .iter()
        .find(|entry| entry.id == target.0)
        .is_some_and(|entry| entry.has_pin);
    let pin = (!pin.is_empty()).then(|| pin.to_owned());
    if target == user.id && !has_pin {
        return Some(ProfileSelectionPlan::LocalUnlock);
    }
    if user.is_master_account() && target == master_id {
        return Some(ProfileSelectionPlan::SwitchToMasterById { master_id, pin });
    }
    let profile_id = if target == master_id {
        None
    } else {
        Some(target)
    };
    Some(ProfileSelectionPlan::Switch { profile_id, pin })
}

/// Projects the full cloud-profile snapshot for the frontend from the
/// current model state.
#[must_use]
pub fn project_snapshot(model: &AppModel) -> CloudProfilesSnapshot {
    let ctx = &model.ctx;
    let active_id = ctx.profile.uid();
    let (is_master_account, can_manage_profiles, max_profiles, active_profile_id) =
        account_flags(ctx);

    let profiles = derive_user_profiles(&ctx.profile);
    // The manager-model fallback only applies while signed in: after
    // sign-out it would resurrect the previous account's stale profile
    // list from the still-loaded manager model.
    let profiles = if profiles.is_empty() && ctx.profile.auth.is_some() {
        model
            .profiles_manager
            .profiles
            .iter()
            .map(|profile| view_from_user_profile(profile, active_id.as_ref()))
            .collect::<Vec<_>>()
    } else {
        profiles
    };

    let active_can_manage = profiles
        .iter()
        .find(|profile| profile.selected)
        .is_none_or(|profile| profile.can_manage_addons);

    let (
        profile_lock_timeout_ms,
        can_edit_profile_lock_timeout,
        idle_lock_eligible,
        profile_lock_last_activity_ms,
    ) = profile_lock_fields(ctx, &profiles);

    CloudProfilesSnapshot {
        profiles,
        is_master_account,
        can_manage_profiles,
        max_profiles,
        active_profile_id,
        addons_locked: ctx.profile.addons_locked,
        can_manage_addons: active_can_manage,
        profile_lock_timeout_ms,
        can_edit_profile_lock_timeout,
        idle_lock_eligible,
        profile_lock_last_activity_ms,
    }
}

/// Whether the active profile may mutate add-ons right now. Upstream
/// gates mutations on `addons_locked` and the profile's
/// `can_manage_addons` permission; guests (no signed-in profile)
/// manage their local add-on list freely.
#[must_use]
pub fn can_mutate_addons(snapshot: &CloudProfilesSnapshot) -> bool {
    !snapshot.addons_locked && snapshot.can_manage_addons
}

#[cfg(test)]
mod tests {
    use super::*;
    use stremio_core::types::profile::{Auth, PremiumPrefs, ProfileData, UserFeatures};

    fn profile_with_user(parent_id: Option<&str>, features_profiles: u32) -> Profile {
        let mut user: User = serde_json::from_value(serde_json::json!({
            "_id": "master-1",
            "email": "master@example.com",
            "lastModified": "2024-01-01T00:00:00Z",
            "dateRegistered": "2024-01-01T00:00:00Z",
            "gdpr_consent": {"tos": true, "privacy": true, "marketing": false}
        }))
        .expect("user fixture");
        user.parent_id = parent_id.map(|id| UserId(id.to_owned()));
        user.features = Some(UserFeatures {
            profiles: features_profiles,
            catalog_weights: true,
            stream_presets: true,
            downloads: true,
        });
        let prefs = PremiumPrefs {
            user_profiles: Some(
                [
                    (
                        "master-1",
                        ProfileData {
                            name: Some("Master".to_owned()),
                            ..ProfileData::default()
                        },
                    ),
                    (
                        "sub-2",
                        ProfileData {
                            name: Some("Kids".to_owned()),
                            has_pin: Some(true),
                            can_manage_addons: Some(false),
                            locked: Some(true),
                            avatar: Some(3),
                            gravatar: Some("hash".to_owned()),
                        },
                    ),
                ]
                .into_iter()
                .map(|(id, data)| (id.to_owned(), data))
                .collect(),
            ),
            ..PremiumPrefs::default()
        };
        user.premium_prefs = Some(prefs);
        Profile {
            auth: Some(Auth {
                key: stremio_core::types::profile::AuthKey("key".to_owned()),
                user,
            }),
            ..Profile::default()
        }
    }

    #[test]
    fn derive_user_profiles_marks_master_and_selection() {
        let profile = profile_with_user(None, 5);
        let views = derive_user_profiles(&profile);
        assert_eq!(views.len(), 2);
        assert!(views[0].is_master, "master sorts first");
        assert!(views[0].selected, "signed-in master is selected");
        assert_eq!(views[1].name, "Kids");
        assert!(views[1].has_pin && views[1].locked);
        assert!(!views[1].can_manage_addons);
    }

    #[test]
    fn derive_user_profiles_empty_when_logged_out() {
        assert_eq!(derive_user_profiles(&Profile::default()), Vec::new());
    }

    #[test]
    fn account_flags_gate_management_to_master_with_feature() {
        use stremio_core::types::{
            content_settings::ContentSettingsBucket, events::DismissedEventsBucket,
            library::LibraryBucket, notifications::NotificationsBucket,
            search_history::SearchHistoryBucket, server_urls::ServerUrlsBucket,
            stream_presets::StreamPresetsBucket, streams::StreamsBucket,
        };

        let uid = None;
        let ctx = Ctx::new(
            profile_with_user(Some("master-1"), 5),
            LibraryBucket::new(uid.clone(), vec![]),
            StreamsBucket::new(uid.clone()),
            ContentSettingsBucket::new(uid.clone()),
            StreamPresetsBucket::new(uid.clone()),
            ServerUrlsBucket::new::<DesktopEnv>(uid.clone()),
            NotificationsBucket::new::<DesktopEnv>(uid.clone(), vec![]),
            SearchHistoryBucket::new(uid.clone()),
            DismissedEventsBucket::new(uid),
        );
        let (is_master, can_manage, max, active) = account_flags(&ctx);
        assert!(!is_master, "sub-profile user is not the master account");
        assert!(!can_manage);
        assert_eq!(max, 5);
        assert_eq!(active.as_deref(), Some("master-1"));
    }

    #[test]
    fn update_pin_value_distinguishes_keep_replace_and_remove() {
        assert_eq!(update_pin_value("", false), None, "blank keeps the PIN");
        assert_eq!(
            update_pin_value(" 4821 ", false),
            Some("4821".to_owned()),
            "a new PIN replaces the existing one"
        );
        assert_eq!(
            update_pin_value("", true),
            Some(String::new()),
            "removal sends the explicit empty-string clear value"
        );
        assert_eq!(
            update_pin_value("4821", true),
            Some(String::new()),
            "removal wins over a typed PIN"
        );
    }

    #[test]
    fn parse_user_id_treats_empty_as_master() {
        assert_eq!(parse_user_id(""), None);
        assert_eq!(parse_user_id("  "), None);
        assert_eq!(parse_user_id("u1").map(|id| id.0).as_deref(), Some("u1"));
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "test fixture with independent profile-shape switches"
    )]
    fn lock_test_profile(
        parent_id: Option<&str>,
        master_has_pin: bool,
        sub_has_pin: bool,
        include_sub: bool,
    ) -> Profile {
        let active_id = if parent_id.is_some() {
            "sub-2"
        } else {
            "master-1"
        };
        let mut user: User = serde_json::from_value(serde_json::json!({
            "_id": active_id,
            "email": "master@example.com",
            "lastModified": "2024-01-01T00:00:00Z",
            "dateRegistered": "2024-01-01T00:00:00Z",
            "gdpr_consent": {"tos": true, "privacy": true, "marketing": false}
        }))
        .expect("user fixture");
        user.parent_id = parent_id.map(|id| UserId(id.to_owned()));
        let mut entries = vec![(
            "master-1".to_owned(),
            ProfileData {
                name: Some("Master".to_owned()),
                has_pin: Some(master_has_pin),
                ..ProfileData::default()
            },
        )];
        if include_sub {
            entries.push((
                "sub-2".to_owned(),
                ProfileData {
                    name: Some("Kids".to_owned()),
                    has_pin: Some(sub_has_pin),
                    ..ProfileData::default()
                },
            ));
        }
        user.premium_prefs = Some(PremiumPrefs {
            user_profiles: Some(entries.into_iter().collect()),
            ..PremiumPrefs::default()
        });
        Profile {
            auth: Some(Auth {
                key: stremio_core::types::profile::AuthKey("key".to_owned()),
                user,
            }),
            ..Profile::default()
        }
    }

    fn ctx_for(profile: Profile) -> Ctx {
        use stremio_core::types::{
            content_settings::ContentSettingsBucket, events::DismissedEventsBucket,
            library::LibraryBucket, notifications::NotificationsBucket,
            search_history::SearchHistoryBucket, server_urls::ServerUrlsBucket,
            stream_presets::StreamPresetsBucket, streams::StreamsBucket,
        };

        let uid = profile.uid();
        Ctx::new(
            profile,
            LibraryBucket::new(uid.clone(), vec![]),
            StreamsBucket::new(uid.clone()),
            ContentSettingsBucket::new(uid.clone()),
            StreamPresetsBucket::new(uid.clone()),
            ServerUrlsBucket::new::<DesktopEnv>(uid.clone()),
            NotificationsBucket::new::<DesktopEnv>(uid.clone(), vec![]),
            SearchHistoryBucket::new(uid.clone()),
            DismissedEventsBucket::new(uid),
        )
    }

    #[test]
    fn profile_lock_fields_gate_timeout_and_eligibility() {
        // No timeout configured: disabled and ineligible even with 2 profiles.
        let profile = lock_test_profile(None, false, false, true);
        let profiles = derive_user_profiles(&profile);
        let (timeout, can_edit, eligible, last) = profile_lock_fields(&ctx_for(profile), &profiles);
        assert_eq!(timeout, 0);
        assert!(can_edit, "master may edit the timeout");
        assert!(!eligible);
        assert_eq!(last, 0);

        // Some(0) is the upstream disabled default.
        let mut profile = lock_test_profile(None, false, false, true);
        profile.settings.profile_lock_timeout = Some(0);
        let profiles = derive_user_profiles(&profile);
        let (timeout, _, eligible, _) = profile_lock_fields(&ctx_for(profile), &profiles);
        assert_eq!(timeout, 0);
        assert!(!eligible);

        // 15 minutes with two profiles: eligible.
        let mut profile = lock_test_profile(None, false, false, true);
        profile.settings.profile_lock_timeout = Some(900_000);
        let profiles = derive_user_profiles(&profile);
        let (timeout, can_edit, eligible, _) = profile_lock_fields(&ctx_for(profile), &profiles);
        assert_eq!(timeout, 900_000);
        assert!(can_edit);
        assert!(eligible);

        // Sub-profile active: same device timeout, but cannot edit it.
        let mut profile = lock_test_profile(Some("master-1"), false, false, true);
        profile.settings.profile_lock_timeout = Some(900_000);
        let profiles = derive_user_profiles(&profile);
        let (_, can_edit, eligible, _) = profile_lock_fields(&ctx_for(profile), &profiles);
        assert!(!can_edit, "sub-profiles cannot change the shared timeout");
        assert!(eligible);

        // Single profile without PIN: nothing to lock between.
        let mut profile = lock_test_profile(None, false, false, false);
        profile.settings.profile_lock_timeout = Some(900_000);
        let profiles = derive_user_profiles(&profile);
        let (_, _, eligible, _) = profile_lock_fields(&ctx_for(profile), &profiles);
        assert!(!eligible);

        // Single PIN-protected master profile: lockable.
        let mut profile = lock_test_profile(None, true, false, false);
        profile.settings.profile_lock_timeout = Some(900_000);
        let profiles = derive_user_profiles(&profile);
        let (_, _, eligible, _) = profile_lock_fields(&ctx_for(profile), &profiles);
        assert!(eligible);
    }

    #[test]
    fn locked_selection_unlocks_locally_only_for_active_pinless_profile() {
        let sub_no_pin = lock_test_profile(Some("master-1"), false, false, true);
        assert_eq!(
            plan_locked_selection(&sub_no_pin, "sub-2", ""),
            Some(ProfileSelectionPlan::LocalUnlock)
        );

        let master_no_pin = lock_test_profile(None, false, false, true);
        assert_eq!(
            plan_locked_selection(&master_no_pin, "master-1", ""),
            Some(ProfileSelectionPlan::LocalUnlock)
        );
    }

    #[test]
    fn locked_selection_dispatches_upstream_switches() {
        // Sub-profile active with PIN: reselection verifies server-side.
        let sub_pin = lock_test_profile(Some("master-1"), false, true, true);
        assert_eq!(
            plan_locked_selection(&sub_pin, "sub-2", "4821"),
            Some(ProfileSelectionPlan::Switch {
                profile_id: Some(UserId("sub-2".to_owned())),
                pin: Some("4821".to_owned()),
            })
        );

        // Sub-profile switching back to master uses profile_id None with
        // the stored master key upstream.
        assert_eq!(
            plan_locked_selection(&sub_pin, "", "1234"),
            Some(ProfileSelectionPlan::Switch {
                profile_id: None,
                pin: Some("1234".to_owned()),
            })
        );

        // Master active switching to a sub-profile.
        let master = lock_test_profile(None, false, true, true);
        assert_eq!(
            plan_locked_selection(&master, "sub-2", "4821"),
            Some(ProfileSelectionPlan::Switch {
                profile_id: Some(UserId("sub-2".to_owned())),
                pin: Some("4821".to_owned()),
            })
        );
    }

    #[test]
    fn locked_selection_on_master_with_pin_switches_by_master_id() {
        // The trap case: already on the master account (upstream
        // master_key is None), so profile_id None would fail with
        // UserNotLoggedIn. The plan must select the master by its own
        // id so upstream authenticate_profile verifies the PIN.
        let master_pin = lock_test_profile(None, true, false, true);
        assert_eq!(
            plan_locked_selection(&master_pin, "master-1", "9999"),
            Some(ProfileSelectionPlan::SwitchToMasterById {
                master_id: UserId("master-1".to_owned()),
                pin: Some("9999".to_owned()),
            })
        );
        // Empty selection also resolves to the master tile.
        assert_eq!(
            plan_locked_selection(&master_pin, "", "9999"),
            Some(ProfileSelectionPlan::SwitchToMasterById {
                master_id: UserId("master-1".to_owned()),
                pin: Some("9999".to_owned()),
            })
        );
    }

    #[test]
    fn locked_selection_signed_out_has_no_plan() {
        assert_eq!(
            plan_locked_selection(&Profile::default(), "sub-2", ""),
            None
        );
    }

    #[test]
    fn idle_lock_expired_boundaries() {
        assert!(
            idle_lock_expired(10_000, 5_000, 4_000),
            "6000ms idle >= 5000ms"
        );
        assert!(
            idle_lock_expired(10_000, 5_000, 5_000),
            "exactly at the boundary locks"
        );
        assert!(!idle_lock_expired(10_000, 5_000, 5_001));
        assert!(
            !idle_lock_expired(10_000, 0, 4_000),
            "disabled never expires"
        );
        assert!(
            !idle_lock_expired(10_000, 5_000, 0),
            "no recorded activity never expires"
        );
    }

    #[test]
    fn project_snapshot_fallback_requires_authentication() {
        use stremio_core::types::content_settings::ContentSettingsBucket;

        let stale = UserProfile {
            id: UserId("sub-2".to_owned()),
            name: "Kids".to_owned(),
            has_pin: true,
            can_manage_addons: false,
            locked: true,
            avatar: Some(3),
            gravatar: Some("hash".to_owned()),
            is_master: Some(false),
            selected: None,
            addons: None,
            content_settings: None,
        };

        // Signed out: the still-loaded manager list must not be projected.
        let mut signed_out =
            crate::app_model::test_model(Profile::default(), ContentSettingsBucket::new(None));
        signed_out.profiles_manager.profiles = vec![stale.clone()];
        assert!(
            project_snapshot(&signed_out).profiles.is_empty(),
            "signed-out snapshots never fall back to stale manager profiles"
        );

        // Signed in without premium prefs: the fallback still applies.
        let mut profile = lock_test_profile(None, false, false, false);
        profile
            .auth
            .as_mut()
            .expect("signed-in fixture")
            .user
            .premium_prefs = None;
        let mut signed_in = crate::app_model::test_model(profile, ContentSettingsBucket::new(None));
        signed_in.profiles_manager.profiles = vec![stale];
        let snapshot = project_snapshot(&signed_in);
        assert_eq!(snapshot.profiles.len(), 1);
        assert_eq!(snapshot.profiles[0].id, "sub-2");
    }

    #[test]
    fn profile_activity_persistence_throttle() {
        assert!(!should_persist_profile_activity(100_000, 99_000, false));
        assert!(!should_persist_profile_activity(158_999, 99_000, false));
        assert!(should_persist_profile_activity(159_000, 99_000, false));
        assert!(
            should_persist_profile_activity(100_000, 99_000, true),
            "forced always persists"
        );
        assert!(
            should_persist_profile_activity(100_000, 0, false),
            "first write persists"
        );
    }
}
