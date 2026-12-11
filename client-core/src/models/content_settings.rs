//! Active-profile content-settings controller and projection.
//!
//! Wraps the upstream [`ContentSettingsBucket`] (Board, Search, and Streams
//! groups) behind validated mutations and a UI-agnostic snapshot. Mutations
//! are gated on the upstream `catalog_weights` entitlement exactly as
//! upstream gates them; when the profile is not entitled the bucket is empty
//! and edits are rejected here instead of silently snapping back upstream.

use std::{
    collections::HashMap,
    str::FromStr,
    sync::{Arc, Mutex, OnceLock},
};

use core_env::DesktopEnv;
use stremio_core::{
    runtime::{
        Runtime, RuntimeAction,
        msg::{Action, ActionCtx},
    },
    types::{
        addon::Descriptor,
        content_settings::{
            ContentSettings, ContentSettingsBucket, ContentSettingsGroup, ContentSettingsKey,
        },
        profile::Profile,
    },
};

use crate::{
    app_model::{AppModel, AppModelField},
    models::{Fingerprint, SyncFingerprint, sync_fingerprint_changed},
    ui::{ContentSettingsItemView, ContentSettingsSyncView, UiEvent, UiHandle},
    ui_state::AppUiState,
};

static LAST_SYNC_STATE: OnceLock<Mutex<Option<SyncFingerprint>>> = OnceLock::new();
static LAST_SYNC_ERROR: OnceLock<Mutex<Option<String>>> = OnceLock::new();

/// Clears the projection fingerprint (and any recorded sync error) so the
/// next projection emits afresh. Call on profile switches and logout, where
/// identical-looking settings belong to a different profile.
pub fn clear_sync_state() {
    if let Some(state) = LAST_SYNC_STATE.get() {
        *state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
    clear_sync_error();
}

/// Records a sync error message, returning whether it changed.
pub fn note_sync_error(message: String) -> bool {
    let state = LAST_SYNC_ERROR.get_or_init(|| Mutex::new(None));
    let mut guard = state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let changed = guard.as_ref() != Some(&message);
    *guard = Some(message);
    changed
}

/// Clears any recorded sync error, returning whether one was present.
pub fn clear_sync_error() -> bool {
    let Some(state) = LAST_SYNC_ERROR.get() else {
        return false;
    };
    let mut guard = state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.take().is_some()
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
) -> SyncFingerprint {
    let mut fingerprint = Fingerprint::new();
    fingerprint.bool(customize_allowed);
    fingerprint.bool(authenticated);
    for addon in addons {
        fingerprint.str(addon.transport_url.as_str());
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
                let default = catalog
                    .name
                    .clone()
                    .unwrap_or_else(|| addon.manifest.name.clone());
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
        items,
        board_total,
        board_visible,
        search_total,
        search_visible,
        streams_total,
        streams_visible,
    })
}

/// Projects the live runtime's content settings into [`UiEvent::ContentSettingsSynced`].
pub fn sync_from_runtime(runtime: &Arc<Runtime<DesktopEnv, AppModel>>, ui: &UiHandle) {
    let snapshot = runtime.model().ok().map(|model| {
        (
            model.ctx.profile.addons.clone(),
            model.ctx.content_settings.clone(),
            can_customize(&model.ctx.profile),
            model.ctx.profile.auth.is_some(),
        )
    });
    if let Some((addons, bucket, customize_allowed, authenticated)) = snapshot
        && let Some(view) = build_sync(&addons, &bucket, customize_allowed, authenticated)
    {
        ui.emit(UiEvent::ContentSettingsSynced(view));
    }
}

/// Controller for active-profile catalog and stream-addon customization.
#[derive(Clone)]
pub struct ContentSettingsController {
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    ui: UiHandle,
    _ui_state: Arc<AppUiState>,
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
            _ui_state: ui_state,
        }
    }

    /// Re-projects the current snapshot (e.g. when a customization page is shown).
    pub fn refresh(&self) {
        sync_from_runtime(&self.runtime, &self.ui);
    }

    /// Moves an item within its group, clamping the target into bounds and
    /// ignoring no-op moves. Unknown keys and non-entitled profiles are
    /// rejected without dispatching.
    pub fn move_item(&self, key: &str, target_position: usize) {
        let Some((key, item, group_len)) = self.validated_item(key) else {
            return;
        };
        let Some(position) = clamp_move_position(item.position, target_position, group_len) else {
            return;
        };
        self.dispatch(ActionCtx::UpdateContentPosition { key, position });
    }

    /// Shows or hides an item. Upstream semantics: `state: true` means
    /// visible (not hidden).
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "visible is the direct upstream visibility state for this item"
    )]
    pub fn set_visibility(&self, key: &str, visible: bool) {
        let Some((key, item, _)) = self.validated_item(key) else {
            return;
        };
        if item.hidden != visible {
            return;
        }
        self.dispatch(ActionCtx::UpdateContentVisibility {
            key,
            state: visible,
        });
    }

    /// Sets a custom title, treating blank input as a reset to the default.
    pub fn set_title(&self, key: &str, title: &str) {
        let Some((key, item, _)) = self.validated_item(key) else {
            return;
        };
        let title = normalize_title(title);
        if item.title == title {
            return;
        }
        self.dispatch(ActionCtx::UpdateContentTitle { key, title });
    }

    /// Re-pushes the full bucket to the cloud API for manual recovery after
    /// a failed automatic push.
    pub fn retry_sync(&self) {
        self.dispatch(ActionCtx::PushContentSettingsToAPI);
    }

    fn dispatch(&self, action: ActionCtx) {
        self.runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::Ctx),
            action: Action::Ctx(action),
        });
    }

    /// Parses the opaque key string and confirms the active profile is
    /// entitled and still carries that entry. Returns the parsed key, the
    /// stored settings, and the entry's group size for bounds checks.
    fn validated_item(&self, key: &str) -> Option<(ContentSettingsKey, ContentSettings, usize)> {
        let parsed = match ContentSettingsKey::from_str(key) {
            Ok(parsed) => parsed,
            Err(error) => {
                tracing::warn!(%error, "ignoring malformed content settings key");
                return None;
            }
        };
        let model = self.runtime.model().ok()?;
        if !can_customize(&model.ctx.profile) {
            tracing::debug!("ignoring content settings edit for a non-entitled profile");
            return None;
        }
        let item = model.ctx.content_settings.items.get(&parsed)?.clone();
        let group_len = model
            .ctx
            .content_settings
            .items
            .values()
            .filter(|settings| settings.group == item.group)
            .count();
        Some((parsed, item, group_len))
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
    fn build_sync_projects_groups_titles_counts_and_drops_orphans() {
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

        let view = build_sync(&[addon], &bucket, true, true).expect("first projection emits");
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
                true
            )
            .is_none()
        );
    }

    #[test]
    fn build_sync_guest_projection_is_not_customizable() {
        clear_sync_state();
        let view = build_sync(&[], &ContentSettingsBucket::default(), false, false)
            .expect("guest projection emits");
        assert!(!view.can_customize);
        assert!(!view.authenticated);
        assert_eq!(view.items.len(), 0);
    }

    #[test]
    fn clear_sync_state_resets_projection_and_error() {
        // Profile-switch reset: a recorded error is dropped and the next
        // projection emits again instead of deduplicating against the
        // previous profile's fingerprint.
        clear_sync_state();
        note_sync_error("stale".to_owned());
        clear_sync_state();
        assert!(!clear_sync_error(), "reset drops the recorded error");
        let view = build_sync(&[], &ContentSettingsBucket::default(), false, false);
        assert!(view.is_some(), "projection re-emits after reset");
    }

    #[test]
    fn sync_error_state_tracks_and_clears() {
        clear_sync_state();
        assert!(note_sync_error("boom".to_owned()));
        assert!(
            !note_sync_error("boom".to_owned()),
            "identical error is not a change"
        );
        assert!(clear_sync_error());
        assert!(!clear_sync_error(), "second clear finds nothing");
    }
}
