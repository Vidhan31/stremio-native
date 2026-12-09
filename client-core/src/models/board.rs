use std::sync::{Arc, Mutex, OnceLock};

use core_env::DesktopEnv;
use stremio_core::{
    models::{
        catalogs_with_extra::CatalogsWithExtra, common::board_plan,
        common::board_spotlight_requests, continue_watching_preview::ContinueWatchingPreview,
    },
    runtime::{
        Runtime, RuntimeAction,
        msg::{Action, ActionCtx, ActionLoad},
    },
    types::{
        addon::Descriptor, content_settings::ContentSettingsBucket, profile::Profile,
        streams::StreamsItemKey,
    },
};
use url::Url;

use crate::{
    app_model::AppModel,
    models::{
        CatalogScope, Fingerprint, SyncFingerprint, catalog_name_index,
        fingerprint_catalog_projection, library_details_video_id, project_catalog_section,
        queue_visible_catalog, spawn_catalog_visibility_loader, sync_fingerprint_changed,
    },
    navigation::NavigationController,
    ui::{BoardSectionView, BoardSyncView, MediaCardView, UiEvent, UiHandle},
    ui_state::AppUiState,
};

static LAST_SYNC_STATE: OnceLock<Mutex<Option<SyncFingerprint>>> = OnceLock::new();

pub fn clear_sync_state() {
    if let Some(state) = LAST_SYNC_STATE.get() {
        *state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}

#[derive(Clone)]
pub struct BoardController {
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: NavigationController,
    ui: UiHandle,
    ui_state: Arc<AppUiState>,
    catalog_loader: tokio::sync::mpsc::Sender<usize>,
}

impl_opaque_debug!(BoardController);

impl BoardController {
    #[must_use]
    pub fn new(
        runtime: Arc<Runtime<DesktopEnv, AppModel>>,
        navigation: NavigationController,
        ui: UiHandle,
        ui_state: Arc<AppUiState>,
    ) -> Self {
        let catalog_loader = spawn_catalog_visibility_loader(&runtime, CatalogScope::Board);
        Self {
            runtime,
            navigation,
            ui,
            ui_state,
            catalog_loader,
        }
    }

    pub fn catalog_visible(&self, index: i32) {
        queue_visible_catalog(&self.catalog_loader, index);
    }

    pub fn select_item(&self, id: String, media_type: String, video_id: String) {
        crate::models::details::open_details_route(&self.ui, &self.runtime, &self.navigation, &id);
        let video_id = (!video_id.is_empty()).then_some(video_id);
        crate::models::details::load_meta_details_for_video(
            &self.runtime,
            id,
            Some(media_type),
            video_id,
        );
    }

    pub fn remove_continue_watching(&self, id: String) {
        let rt = Arc::clone(&self.runtime);
        tokio::spawn(async move {
            rt.dispatch(RuntimeAction {
                field: None,
                action: Action::Ctx(ActionCtx::RewindLibraryItem(id.clone())),
            });
            rt.dispatch(RuntimeAction {
                field: None,
                action: Action::Ctx(ActionCtx::DismissNotificationItem(id)),
            });
        });
    }

    pub fn see_all_continue_watching(&self) {
        self.ui_state.mark_continue_watching_tab_entry();
        self.ui_state.set_continue_watching_mode(true);
        self.ui.emit(UiEvent::LibraryContinueWatchingMode(true));
        self.ui.emit(UiEvent::SelectLibraryContinueWatching);
    }

    pub fn see_all_catalog(&self, catalog_index: i32) {
        let Ok(catalog_index) = usize::try_from(catalog_index) else {
            return;
        };
        let request = self.runtime.model().ok().and_then(|model| {
            model
                .board
                .catalogs
                .get(catalog_index)
                .and_then(|catalog| catalog.first())
                .map(|page| page.request.clone())
        });
        let Some(request) = request else {
            tracing::warn!(catalog_index, "cannot navigate to a missing Board catalog");
            return;
        };
        crate::models::discover::clear_sync_state();
        self.ui.emit(UiEvent::DiscoverResetScroll);
        let transition = self
            .navigation
            .dispatch(crate::navigation::NavigationIntent::ClearDiscoverPreview);
        if transition.changed {
            self.ui.emit(UiEvent::NavigationChanged(transition.after));
        }
        self.runtime.dispatch(RuntimeAction {
            field: None,
            action: Action::Load(ActionLoad::CatalogWithFilters(Some(
                stremio_core::models::catalog_with_filters::Selected { request },
            ))),
        });
        self.ui
            .emit(UiEvent::SelectTab(crate::navigation::Tab::Discover));
    }

    pub fn play_item(&self, id: String) {
        let play_info = self.runtime.model().ok().and_then(|model| {
            model
                .continue_watching_preview
                .items
                .iter()
                .find(|i| i.library_item.id == id)
                .map(|item| {
                    let video_id = library_details_video_id(
                        item.library_item.state.video_id.as_deref(),
                        item.library_item.state.time_offset,
                        item.library_item.behavior_hints.default_video_id.as_deref(),
                        false,
                    );
                    let saved_stream = item
                        .library_item
                        .state
                        .video_id
                        .as_ref()
                        .and_then(|video_id| {
                            model.ctx.streams.items.get(&StreamsItemKey {
                                meta_id: item.library_item.id.clone(),
                                video_id: video_id.clone(),
                            })
                        })
                        .cloned();
                    (
                        item.library_item.r#type.clone(),
                        video_id.map(String::from),
                        saved_stream,
                    )
                })
        });
        if let Some((_media_type, _video_id, Some(saved_stream))) = play_info.as_ref() {
            crate::deep_link::open_saved_stream(
                &self.ui,
                &self.runtime,
                &self.navigation,
                saved_stream.clone(),
            );
            return;
        }
        crate::models::details::open_details_route(&self.ui, &self.runtime, &self.navigation, &id);
        if let Some((media_type, video_id, _saved_stream)) = play_info {
            crate::models::details::load_meta_details_for_video(
                &self.runtime,
                id,
                Some(media_type),
                video_id,
            );
        }
    }

    pub fn dismiss_server_warning() {
        if let Err(error) = open::that("https://www.stremio.com/download-service") {
            tracing::warn!(%error, "could not open the streaming-service download page");
        }
    }

    pub fn dismiss_server_warning_on_reload(&self) {
        self.dismiss_server_warning_for_months(1);
    }

    pub fn dismiss_server_warning_on_open_settings(&self) {
        self.dismiss_server_warning_for_months(600);
    }

    pub fn dismiss_server_warning_for_months(&self, months: u32) {
        let dismissed_until = chrono::Utc::now()
            .checked_add_months(chrono::Months::new(months))
            .unwrap_or_else(chrono::Utc::now);
        crate::models::settings::update_profile_settings(&self.runtime, |settings| {
            settings.streaming_server_warning_dismissed = Some(dismissed_until);
        });
    }
}

#[tracing::instrument(skip_all)]
#[cfg_attr(feature = "profiling", hotpath::measure)]
#[expect(
    clippy::too_many_lines,
    reason = "the board view is assembled from interdependent catalog and continue-watching projections"
)]
pub fn build_sync(
    continue_watching: &ContinueWatchingPreview,
    board: &CatalogsWithExtra,
    addons: &[Descriptor],
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    ui_state: &AppUiState,
) -> Option<BoardSyncView> {
    let show_server_warning = runtime.model().is_ok_and(|model| {
        model
            .ctx
            .profile
            .settings
            .streaming_server_warning_dismissed
            .is_none_or(|dismissed_until| dismissed_until < chrono::Utc::now())
            && matches!(
                &model.streaming_server.settings,
                stremio_core::models::common::Loadable::Err(_)
            )
    });

    // A consumed add-on pull may finish here only once the board plan
    // reflects the refreshed add-ons: core emits the pull event before
    // applying the new plan to the board, so an old (possibly empty) plan
    // must not be exposed as complete in between.
    let completed_sync_id = ui_state.profile_addons_pull_completed_sync_id();
    let plan_matches = completed_sync_id.is_some()
        && runtime.model().is_ok_and(|model| {
            board_plan_matches(board, &model.ctx.profile, &model.ctx.content_settings)
        });
    let first_sync_complete = first_sync_complete(board, ui_state, plan_matches);
    if let Some(sync_id) = completed_sync_id {
        // A newer sync superseded the sync whose completion this
        // projection was checked against: discard the stale
        // projection before it updates the fingerprint or reaches
        // the UI, and let the newer sync's own projection publish
        // instead.
        if ui_state.profile_addons_sync_superseded(sync_id) {
            return None;
        }
        if first_sync_complete {
            // Settle only the sync whose completion this plan was
            // checked against, distinguishing a concurrent
            // projector's settlement of that same sync (projection
            // stays valid) from a superseding sync begun meanwhile
            // (discard as above).
            match ui_state.settle_profile_addons_sync_for(sync_id) {
                crate::ui_state::ProfileAddonsSyncSettlement::Superseded => return None,
                crate::ui_state::ProfileAddonsSyncSettlement::Settled
                | crate::ui_state::ProfileAddonsSyncSettlement::AlreadySettled => {}
            }
        }
    }
    let mut fingerprint = Fingerprint::new();
    fingerprint.bool(first_sync_complete);
    fingerprint.bool(show_server_warning);
    for item in &continue_watching.items {
        let library_item = &item.library_item;
        fingerprint.str(&library_item.id);
        fingerprint.str(&library_item.r#type);
        fingerprint.optional_str(library_item.state.video_id.as_deref());
        fingerprint.optional_str(library_item.behavior_hints.default_video_id.as_deref());
        fingerprint.str(&library_item.name);
        fingerprint.optional_str(library_item.poster.as_ref().map(Url::as_str));
        fingerprint.u64(library_item.progress().to_bits());
        fingerprint.usize(item.notifications);
    }
    for addon in addons {
        fingerprint.str(addon.transport_url.as_str());
        for catalog in &addon.manifest.catalogs {
            fingerprint.str(&catalog.id);
            fingerprint.str(&catalog.r#type);
            fingerprint.optional_str(catalog.name.as_deref());
        }
    }
    fingerprint_catalog_projection(&mut fingerprint, board);
    if !sync_fingerprint_changed(&LAST_SYNC_STATE, fingerprint.finish()) {
        return None;
    }

    let saved_stream_keys = runtime
        .model()
        .ok()
        .map(|model| {
            model
                .ctx
                .streams
                .items
                .keys()
                .cloned()
                .collect::<std::collections::HashSet<_>>()
        })
        .unwrap_or_default();

    let continue_watching_items: Vec<MediaCardView> = continue_watching
        .items
        .iter()
        .map(|item| {
            let library_item = &item.library_item;
            let prog = library_item.progress();
            MediaCardView {
                id: library_item.id.clone(),
                media_type: library_item.r#type.clone(),
                video_id: library_details_video_id(
                    library_item.state.video_id.as_deref(),
                    library_item.state.time_offset,
                    library_item.behavior_hints.default_video_id.as_deref(),
                    false,
                )
                .unwrap_or_default()
                .to_owned(),
                title: library_item.name.clone(),
                poster_url: library_item
                    .poster
                    .as_ref()
                    .map(Url::to_string)
                    .unwrap_or_default(),
                poster: crate::image_cache::get_cached_image(library_item.poster.as_ref()),
                description: library_item.r#type.clone(),
                show_checkmark: false,
                show_progress: prog > 0.0,
                progress_value: crate::models::progress_to_f32((prog / 100.0).clamp(0.0, 1.0)),
                new_videos: i32::try_from(item.notifications.min(99)).unwrap_or(99),
                can_play: library_item
                    .state
                    .video_id
                    .as_ref()
                    .is_some_and(|video_id| {
                        saved_stream_keys.contains(&StreamsItemKey {
                            meta_id: library_item.id.clone(),
                            video_id: video_id.clone(),
                        })
                    }),
            }
        })
        .collect();

    let has_continue_watching = !continue_watching_items.is_empty();
    let catalog_names = catalog_name_index(addons);
    let mut sections =
        Vec::with_capacity(board.catalogs.len() + usize::from(has_continue_watching));
    if has_continue_watching {
        sections.push(BoardSectionView {
            title: "Continue watching".to_owned(),
            r_type: String::new(),
            catalog_id: String::new(),
            addon_base: String::new(),
            catalog_index: -1,
            loading: false,
            error_message: String::new(),
            items: continue_watching_items.clone(),
            is_continue_watching: true,
            poster_shape: "poster".to_owned(),
        });
    }
    for (catalog_index, catalog) in board.catalogs.iter().enumerate() {
        let Some(page) = catalog.first() else {
            continue;
        };
        let catalog_name = catalog_names
            .get(&(
                page.request.base.as_str(),
                page.request.path.id.as_str(),
                page.request.path.r#type.as_str(),
            ))
            .copied()
            .unwrap_or(page.request.path.id.as_str());
        if let Some(section) = project_catalog_section(catalog_index, catalog, catalog_name) {
            sections.push(section);
        }
    }

    Some(BoardSyncView {
        first_sync_complete,
        show_server_warning,
        continue_watching: continue_watching_items,
        sections,
    })
}

pub fn sync_from_runtime(
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    ui: &UiHandle,
    ui_state: &AppUiState,
) {
    let snapshot = runtime.model().ok().map(|model| {
        (
            model.continue_watching_preview.clone(),
            model.board.clone(),
            model.ctx.profile.addons.clone(),
        )
    });
    if let Some((continue_watching, board, addons)) = snapshot
        && let Some(view) = build_sync(&continue_watching, &board, &addons, runtime, ui_state)
    {
        ui.emit(UiEvent::BoardSynced(view));
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "plan_matches is the board-plan gate for an already-completed pull"
)]
fn first_sync_complete(
    board: &CatalogsWithExtra,
    ui_state: &AppUiState,
    plan_matches: bool,
) -> bool {
    board.selected.is_some()
        && (!ui_state.profile_addons_sync_pending()
            || (ui_state.profile_addons_pull_completed() && plan_matches))
}

/// Whether the board's catalog rows are the plan for `profile`'s current
/// add-ons. Only rows core itself may omit are tolerated when missing:
/// spotlight rows, and only while spotlight is enabled with catalog rows
/// hidden. Every other planned row must be present, and no stale row may
/// remain. A genuinely empty plan matches an empty board.
fn board_plan_matches(
    board: &CatalogsWithExtra,
    profile: &Profile,
    content_settings: &ContentSettingsBucket,
) -> bool {
    let Some(selected) = board.selected.as_ref() else {
        return false;
    };
    if selected.r#type.is_some() || !selected.extra.is_empty() {
        // Not the board selection: there is no board plan to await.
        return true;
    }
    let expected = board_plan(profile, content_settings)
        .into_iter()
        .map(|(_, _, request)| request)
        .collect::<Vec<_>>();
    let actual = board
        .catalogs
        .iter()
        .filter_map(|catalog| catalog.first())
        .map(|page| page.request.clone())
        .collect::<Vec<_>>();
    if actual.iter().any(|request| !expected.contains(request)) {
        return false;
    }
    // Core only computes spotlight requests (and only then hides those
    // rows from the board) when spotlight is enabled; with catalog rows
    // shown it omits nothing. Outside that combination no planned row is
    // optional, so the default spotlight candidate must not be treated as
    // omittable when spotlight is disabled.
    let spotlight_settings = &profile.settings.board_spotlight;
    let spotlight = if spotlight_settings.enabled && !spotlight_settings.show_catalog_rows {
        board_spotlight_requests(profile, content_settings)
    } else {
        Vec::new()
    };
    expected
        .iter()
        .filter(|request| !actual.contains(request))
        .all(|request| spotlight.contains(request))
}

/// Emits an empty, settled board without publishing the runtime model's
/// board, whose contents belong to another profile. The current snapshot
/// is still projected through [`build_sync`] (and discarded) so its
/// fingerprint stays primed and a later identical projection is deduped.
pub fn emit_cleared_sync(
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    ui: &UiHandle,
    ui_state: &AppUiState,
) {
    let snapshot = runtime.model().ok().map(|model| {
        (
            model.continue_watching_preview.clone(),
            model.board.clone(),
            model.ctx.profile.addons.clone(),
        )
    });
    let first_sync_complete = snapshot.as_ref().map_or_else(
        || !ui_state.profile_addons_sync_pending(),
        |(continue_watching, board, addons)| {
            build_sync(continue_watching, board, addons, runtime, ui_state)
                .map_or_else(|| board.selected.is_some(), |view| view.first_sync_complete)
        },
    );
    ui.emit(UiEvent::BoardSynced(BoardSyncView {
        first_sync_complete,
        show_server_warning: false,
        continue_watching: Vec::new(),
        sections: Vec::new(),
    }));
}

#[cfg(test)]
mod tests {
    use stremio_core::models::catalogs_with_extra::{CatalogsWithExtra, Selected};

    use super::first_sync_complete;
    use crate::ui_state::AppUiState;

    #[test]
    fn empty_board_waits_for_profile_addons_to_settle() {
        let ui_state = AppUiState::new();
        ui_state.begin_profile_addons_sync();
        let board = CatalogsWithExtra {
            selected: Some(Selected {
                r#type: None,
                extra: vec![],
            }),
            ..Default::default()
        };

        assert!(!first_sync_complete(&board, &ui_state, true));

        // The pull completed, but the old empty plan must not complete
        // until it reflects the refreshed add-ons.
        assert!(ui_state.arm_profile_addons_pull(None));
        let outcome = ui_state.consume_addon_pull_completion(true);
        assert!(outcome.board_sync_needed);
        assert!(!first_sync_complete(&board, &ui_state, false));
        assert!(first_sync_complete(&board, &ui_state, true));
    }
}
