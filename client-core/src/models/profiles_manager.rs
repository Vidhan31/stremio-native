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

use core_env::DesktopEnv;
use stremio_core::{
    models::ctx::Ctx,
    runtime::{
        Runtime, RuntimeAction,
        msg::{Action, ActionCtx, ActionLoad, ActionProfilesManager},
    },
    types::profile::{Profile, User, UserId, UserProfile},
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
    /// settings) for the manage view.
    pub fn open_profiles_manager(&self) {
        self.runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::ProfilesManager),
            action: Action::Load(ActionLoad::ProfilesManager(None)),
        });
        self.ui_state.set_profile_picker_open(true);
        self.ui.emit(UiEvent::ProfilePickerState {
            open: true,
            error: String::new(),
        });
    }

    /// Closes the cloud profiles manager, unloading the upstream model.
    pub fn close_profiles_manager(&self) {
        self.runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::ProfilesManager),
            action: Action::Unload,
        });
        self.ui_state.set_profile_picker_open(false);
        let _ = self.ui_state.consume_profile_manager_operation();
        self.ui.emit(UiEvent::ProfilePickerState {
            open: false,
            error: String::new(),
        });
    }

    /// Switches the active cloud profile. An empty `profile_id`, or
    /// the master account's own id, switches back to the master
    /// account; an empty `pin` means no PIN was supplied. A wrong PIN
    /// surfaces as an `Event::Error` for `Event::ProfileSwitched` in
    /// the event loop, which keeps the picker open with the error.
    pub fn switch_profile(&self, profile_id: &str, pin: &str) {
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

/// Projects the full cloud-profile snapshot for the frontend from the
/// current model state.
#[must_use]
pub fn project_snapshot(model: &AppModel) -> CloudProfilesSnapshot {
    let ctx = &model.ctx;
    let active_id = ctx.profile.uid();
    let (is_master_account, can_manage_profiles, max_profiles, active_profile_id) =
        account_flags(ctx);

    let profiles = derive_user_profiles(&ctx.profile);
    let profiles = if profiles.is_empty() {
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

    CloudProfilesSnapshot {
        profiles,
        is_master_account,
        can_manage_profiles,
        max_profiles,
        active_profile_id,
        addons_locked: ctx.profile.addons_locked,
        can_manage_addons: active_can_manage,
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
}
