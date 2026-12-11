use std::{
    borrow::Cow,
    cell::Cell,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

use core_env::DesktopEnv;
use stremio_core::{
    models::{
        common::{Loadable, ResourceLoadable},
        meta_details::{MetaDetails, Selected as DetailsSelected},
    },
    runtime::{
        Runtime, RuntimeAction,
        msg::{Action, ActionCtx, ActionLoad, ActionMetaDetails},
    },
    types::{
        addon::ResourcePath,
        library::LibraryItem,
        rating::Rating,
        resource::{MetaItem, MetaItemPreview, Video},
    },
};

use crate::{
    app_model::AppModel,
    models::{Fingerprint, SyncFingerprint},
    navigation::{DetailsPresentation, NavigationController, NavigationIntent},
    ui::{DetailsSyncView, DetailsUserRatingView, EpisodeItemView, UiEvent, UiHandle},
};

/// Library state resolved by the meta item's actual (preview) ID, which may
/// differ from the selected ID. Carries the flags projected into details so
/// the complete snapshot agrees with the library-flags patch event.
#[derive(Clone, Debug, PartialEq)]
pub struct LibraryMembership {
    in_library: bool,
    watched: bool,
    notifications_enabled: bool,
    /// Resume video of the saved record under the resolved preview ID.
    resume_video_id: Option<String>,
    resume_progress: f64,
}

impl LibraryMembership {
    pub const NOT_IN_LIBRARY: Self = Self {
        in_library: false,
        watched: false,
        notifications_enabled: true,
        resume_video_id: None,
        resume_progress: 0.0,
    };

    #[must_use]
    pub fn from_resolved_item(item: Option<&LibraryItem>) -> Self {
        item.map_or(Self::NOT_IN_LIBRARY, |item| Self {
            in_library: !item.removed,
            watched: item.watched(),
            notifications_enabled: !item.state.no_notif,
            resume_video_id: item.state.video_id.clone(),
            resume_progress: item.progress(),
        })
    }

    pub(crate) const fn is_member(&self) -> bool {
        self.in_library
    }

    pub(crate) const fn is_watched(&self) -> bool {
        self.watched
    }

    pub(crate) const fn notifications_enabled(&self) -> bool {
        self.notifications_enabled
    }

    pub(crate) fn resume_video_id(&self) -> Option<&str> {
        self.resume_video_id.as_deref()
    }

    pub(crate) const fn resume_progress(&self) -> f64 {
        self.resume_progress
    }
}

static ACTIVE_SEASON: OnceLock<Mutex<i32>> = OnceLock::new();
static FILTER_REVISION: AtomicU64 = AtomicU64::new(0);

#[must_use]
pub fn current_filter_revision() -> u64 {
    FILTER_REVISION.load(Ordering::Acquire)
}

fn bump_filter_revision() -> u64 {
    FILTER_REVISION.fetch_add(1, Ordering::AcqRel) + 1
}

/// Revision of the latest episode-selection stream reload. Episode
/// clicks dispatch their reload from a spawned task, so two rapid
/// clicks can run their tasks out of order; only the task still
/// owning the current revision may dispatch its stream request.
static EPISODE_REQUEST_REVISION: AtomicU64 = AtomicU64::new(0);

/// Serializes episode-reload dispatch with revision claims: claiming
/// a newer revision and dispatching a reload are one shared path,
/// so an older reload whose task passed its ownership check cannot
/// dispatch after a newer selection claimed ownership.
static EPISODE_RELOAD_DISPATCH_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn episode_reload_dispatch_lock() -> &'static Mutex<()> {
    EPISODE_RELOAD_DISPATCH_LOCK.get_or_init(|| Mutex::new(()))
}

fn next_episode_request_revision() -> u64 {
    let _guard = episode_reload_dispatch_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    EPISODE_REQUEST_REVISION.fetch_add(1, Ordering::AcqRel) + 1
}

fn episode_request_revision_is_current(revision: u64) -> bool {
    EPISODE_REQUEST_REVISION.load(Ordering::Acquire) == revision
}

/// Dispatches an episode stream reload only if `revision` still
/// owns episode selection at dispatch time, checked under the same
/// lock that claims new revisions.
fn dispatch_episode_reload(
    rt: &Arc<Runtime<DesktopEnv, AppModel>>,
    video_id: String,
    meta_path: ResourcePath,
    revision: u64,
) -> bool {
    let _guard = episode_reload_dispatch_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !episode_request_revision_is_current(revision) {
        return false;
    }
    reload_stream_for_video_with_path(rt, video_id, meta_path);
    true
}
static ACTIVE_EPISODE_IDX: OnceLock<Mutex<usize>> = OnceLock::new();
static EPISODE_SEARCH_QUERY: OnceLock<Mutex<String>> = OnceLock::new();
static LAST_LOADED_ID: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static PENDING_SEASON_SELECTION_ID: OnceLock<Mutex<Option<String>>> = OnceLock::new();
thread_local! {
    static LAST_SYNCED_EPISODES: Cell<Option<SyncFingerprint>> = const { Cell::new(None) };
}

fn get_active_season() -> &'static Mutex<i32> {
    ACTIVE_SEASON.get_or_init(|| Mutex::new(1))
}

fn get_active_episode_idx() -> &'static Mutex<usize> {
    ACTIVE_EPISODE_IDX.get_or_init(|| Mutex::new(0))
}

fn get_search_query() -> &'static Mutex<String> {
    EPISODE_SEARCH_QUERY.get_or_init(|| Mutex::new(String::new()))
}

pub(crate) fn find_ready_meta_item<'a>(
    meta_items: &'a [ResourceLoadable<MetaItem>],
    selected_id: &str,
) -> Option<&'a MetaItem> {
    find_ready_meta_item_for_selected(meta_items, selected_id).or_else(|| {
        meta_items
            .iter()
            .find_map(|resource| match &resource.content {
                Some(Loadable::Ready(item)) => Some(item),
                _ => None,
            })
    })
}

/// Resolves the ready meta item for `selected_id` without an any-item
/// fallback: an exact preview-ID match wins across all resources, then
/// a request-path-ID match. Library membership and the library toggle
/// share this resolution so the rendered button state and the item the
/// toggle adds/removes always agree, and an unrelated ready item (e.g.
/// the previously displayed title) can never determine either.
pub(crate) fn find_ready_meta_item_for_selected<'a>(
    meta_items: &'a [ResourceLoadable<MetaItem>],
    selected_id: &str,
) -> Option<&'a MetaItem> {
    meta_items
        .iter()
        .find_map(|resource| match &resource.content {
            Some(Loadable::Ready(item)) if item.preview.id == selected_id => Some(item),
            _ => None,
        })
        .or_else(|| {
            meta_items
                .iter()
                .find_map(|resource| match &resource.content {
                    Some(Loadable::Ready(item)) if resource.request.path.id == selected_id => {
                        Some(item)
                    }
                    _ => None,
                })
        })
}

pub(crate) fn resolved_library_item_id(
    meta_items: &[ResourceLoadable<MetaItem>],
    selected_id: &str,
) -> String {
    find_ready_meta_item_for_selected(meta_items, selected_id)
        .map_or_else(|| selected_id.to_owned(), |item| item.preview.id.clone())
}

/// Resolves library membership from the meta item's actual ID, matching
/// `meta_details.library_item`'s source item when the IDs are the same.
pub(crate) fn resolved_library_membership(
    model: &AppModel,
    selected_id: &str,
) -> LibraryMembership {
    let library_id = resolved_library_item_id(&model.meta_details.meta_items, selected_id);
    LibraryMembership::from_resolved_item(model.ctx.library.items.get(&library_id))
}

/// Watched state of the saved record under the resolved preview ID, matching
/// the UI projection; `false` when there is no selection or no saved record.
pub(crate) fn resolved_is_watched(model: &AppModel) -> bool {
    let Some(selected) = model.meta_details.selected.as_ref() else {
        return false;
    };
    let library_id =
        resolved_library_item_id(&model.meta_details.meta_items, &selected.meta_path.id);
    model
        .ctx
        .library
        .items
        .get(&library_id)
        .is_some_and(LibraryItem::watched)
}

pub(crate) fn selected_details_are_ready(model: &AppModel, id: &str) -> bool {
    model
        .meta_details
        .selected
        .as_ref()
        .is_some_and(|selected| selected.meta_path.id == id)
        && find_ready_meta_item(&model.meta_details.meta_items, id).is_some()
}

/// Controller for details-page mutations and metadata projection.
#[derive(Clone)]
pub struct DetailsController {
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: NavigationController,
    ui: UiHandle,
}

impl_opaque_debug!(DetailsController);

impl DetailsController {
    /// Creates a details controller bound to the core runtime, navigation, and UI sink.
    #[must_use]
    pub fn new(
        runtime: Arc<Runtime<DesktopEnv, AppModel>>,
        navigation: NavigationController,
        ui: UiHandle,
    ) -> Self {
        Self {
            runtime,
            navigation,
            ui,
        }
    }

    /// Opens the details route and immediately projects cached metadata if ready.
    pub fn open_details_route(&self, id: &str) {
        open_details_route(&self.ui, &self.runtime, &self.navigation, id);
    }

    /// Dispatches details metadata and optional explicit stream selection to core.
    pub fn load_meta_details_for_video(
        &self,
        id: String,
        media_type: Option<String>,
        video_id: Option<String>,
    ) {
        load_meta_details_for_video(&self.runtime, id, media_type, video_id);
    }

    /// Toggles the active title in the user's library.
    pub fn toggle_library(&self) {
        let rt = Arc::clone(&self.runtime);
        tokio::spawn(async move {
            let Ok(model) = rt.model() else {
                return;
            };
            let Some(selected) = &model.meta_details.selected else {
                return;
            };
            let selected_id = selected.meta_path.id.clone();
            // Strict resolution (exact preview ID, then request-path ID):
            // an unrelated ready item must not be the one toggled.
            let meta_preview =
                find_ready_meta_item_for_selected(&model.meta_details.meta_items, &selected_id)
                    .map(|meta_item| meta_item.preview.clone());
            // Use the resolved preview identity for both the membership check and the
            // action so a request whose selected id differs from its preview id stays consistent.
            let library_id = meta_preview
                .as_ref()
                .map_or_else(|| selected_id.clone(), |preview| preview.id.clone());

            let is_in_library = model
                .ctx
                .library
                .items
                .get(&library_id)
                .is_some_and(|item| !item.removed);
            drop(model);

            if is_in_library {
                rt.dispatch(RuntimeAction {
                    field: None,
                    action: Action::Ctx(ActionCtx::RemoveFromLibrary(library_id)),
                });
            } else if let Some(preview) = meta_preview {
                rt.dispatch(RuntimeAction {
                    field: None,
                    action: Action::Ctx(ActionCtx::AddToLibrary(preview)),
                });
            }
        });
    }

    /// Toggles the watched flag for the active title.
    pub fn toggle_watched(&self) {
        // Read the same saved record the UI projection uses: the one stored
        // under the resolved preview ID, which may differ from the selected
        // ID (`meta_details.library_item` is derived from the selected ID).
        // Titles without a saved record stay unwatched, as before.
        let resolution = self.runtime.model().ok().and_then(|model| {
            let selected = model.meta_details.selected.as_ref()?;
            let library_id =
                resolved_library_item_id(&model.meta_details.meta_items, &selected.meta_path.id);
            let saved = model.ctx.library.items.get(&library_id).cloned();
            let ids_differ = library_id != selected.meta_path.id;
            let is_watched = resolved_is_watched(&model);
            Some((library_id, saved, ids_differ, is_watched))
        });
        let Some((library_id, saved, ids_differ, is_watched)) = resolution else {
            return;
        };
        if ids_differ && saved.is_some() {
            // Seed the mutation from the saved record under the resolved
            // ID: dispatching `MarkAsWatched` would instead merge core's
            // default temporary `meta_details.library_item` (derived from
            // the selected ID) over it and lose the saved state.
            self.runtime.dispatch(RuntimeAction {
                field: None,
                action: Action::Ctx(ActionCtx::LibraryItemMarkAsWatched {
                    id: library_id,
                    is_watched: !is_watched,
                }),
            });
        } else {
            self.runtime.dispatch(RuntimeAction {
                field: None,
                action: Action::MetaDetails(ActionMetaDetails::MarkAsWatched(!is_watched)),
            });
        }
    }

    /// Toggles the native Stremio user rating: selecting the rating that
    /// is already current clears it (`Rate(None)`), selecting a different
    /// one sends it. `status` is a canonical lowercase value (`"watched"`,
    /// `"liked"`, `"loved"`); unknown strings are a no-op.
    pub fn toggle_user_rating(&self, status: &str) {
        self.dispatch_user_rating(status, true);
    }

    /// Sets the native Stremio user rating directly; `""` clears it.
    /// Unknown strings are a no-op.
    pub fn set_user_rating(&self, status: &str) {
        self.dispatch_user_rating(status, false);
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "toggle selects between set and toggle semantics for one command"
    )]
    fn dispatch_user_rating(&self, status: &str, toggle: bool) {
        let Some(requested) = parse_user_rating_status(status) else {
            return;
        };
        let Ok(model) = self.runtime.model() else {
            return;
        };
        let authenticated = model.ctx.profile.auth.is_some();
        let Some(command) =
            user_rating_dispatch(&model.meta_details, authenticated, requested, toggle)
        else {
            return;
        };
        drop(model);
        self.runtime.dispatch(RuntimeAction {
            field: Some(crate::app_model::AppModelField::MetaDetails),
            action: Action::MetaDetails(ActionMetaDetails::Rate(command.rating())),
        });
    }

    /// Opens a metadata link (genre, cast, director) via deep-link routing.
    pub fn open_link(&self, category: &str, name: &str) {
        let categories: &[&str] = match category.to_ascii_lowercase().as_str() {
            "genre" | "genres" => &["genre", "genres"],
            "cast" | "actor" | "actors" => &["actor", "actors", "cast"],
            "director" | "directors" => &["director", "directors"],
            _ => &[category],
        };
        let link_url = self.runtime.model().ok().and_then(|model| {
            let selected = model.meta_details.selected.as_ref()?;
            let meta_item =
                find_ready_meta_item(&model.meta_details.meta_items, &selected.meta_path.id)?;
            meta_item
                .preview
                .links
                .iter()
                .find(|link| {
                    category_matches(&link.category, categories)
                        && link.name.eq_ignore_ascii_case(name)
                })
                .map(|link| link.url.clone())
        });
        let Some(url) = link_url else {
            return;
        };
        if url.scheme() == "stremio" {
            let ui_state = crate::ui_state::AppUiState::default();
            crate::deep_link::handle_command(
                crate::single_instance::AppCommand::Open(url.to_string()),
                &self.ui,
                &self.runtime,
                &self.navigation,
                &ui_state,
            );
        }
    }

    /// Updates new-episode notification preferences for the active library item.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "enabled is the direct value of the notification preference checkbox"
    )]
    pub fn notifications_changed(&self, enabled: bool) {
        let item_id = self.runtime.model().ok().and_then(|model| {
            // Use the saved record under the resolved preview ID whenever
            // it differs from the selected ID, matching the projection;
            // fall back to `meta_details.library_item` otherwise.
            let selected = model.meta_details.selected.as_ref()?;
            let library_id =
                resolved_library_item_id(&model.meta_details.meta_items, &selected.meta_path.id);
            if library_id != selected.meta_path.id
                && model.ctx.library.items.contains_key(&library_id)
            {
                return Some(library_id);
            }
            model
                .meta_details
                .library_item
                .as_ref()
                .map(|item| item.id.clone())
        });
        if let Some(item_id) = item_id {
            self.runtime.dispatch(RuntimeAction {
                field: None,
                action: Action::Ctx(ActionCtx::ToggleLibraryItemNotifications(item_id, !enabled)),
            });
        }
    }

    /// Switches the active series season and reprojects cached episodes immediately.
    pub fn season_changed(&self, season: i32) {
        *get_active_season()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = season;
        *get_active_episode_idx()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = 0;
        bump_filter_revision();

        self.sync_from_runtime();
    }

    /// Steps the active series season backward (`direction < 0`) or forward.
    pub fn season_step(&self, direction: i32) {
        let seasons = self.runtime.model().ok().and_then(|model| {
            let selected_id = model
                .meta_details
                .selected
                .as_ref()
                .map(|selected| selected.meta_path.id.as_str())?;
            let meta = find_ready_meta_item(&model.meta_details.meta_items, selected_id)?;
            Some(ordered_series_seasons(meta))
        });
        let Some(seasons) = seasons else {
            return;
        };
        let current = *get_active_season()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let season = adjacent_series_season(&seasons, current, direction);
        if season != current {
            self.ui.emit(UiEvent::DetailsActiveSeason(season));
            self.season_changed(season);
        }
    }

    /// Selects an episode by ID and reloads its streams.
    pub fn episode_changed(&self, video_id: String) {
        let active_season = *get_active_season()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Reject an episode ID that does not belong to the currently
        // selected title: reloading would combine whatever title is
        // selected by then with this foreign video ID.
        let Some((episode_idx, selected_id, meta_path)) =
            self.runtime.model().ok().and_then(|model| {
                let selected = model.meta_details.selected.as_ref()?;
                let selected_id = selected.meta_path.id.clone();
                let meta_path = selected.meta_path.clone();
                let meta_item = find_ready_meta_item(&model.meta_details.meta_items, &selected_id)?;
                let videos = series_videos(meta_item, active_season);
                episode_index_by_id(videos.iter().map(|video| video.id.as_str()), &video_id)
                    .map(|idx| (idx, selected_id, meta_path))
            })
        else {
            return;
        };
        *get_active_episode_idx()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = episode_idx;
        bump_filter_revision();
        // Claim the episode-request revision for this click: a queued
        // reload task from an earlier click must not dispatch after
        // this one, even if it happens to run last.
        let revision = next_episode_request_revision();
        let rt = Arc::clone(&self.runtime);
        tokio::spawn(async move {
            // The title must still be the one the episode was picked
            // from, and no newer episode click may have superseded
            // this reload; a navigation or newer click meanwhile
            // retargets the load.
            let still_selected = rt.model().is_ok_and(|model| {
                model
                    .meta_details
                    .selected
                    .as_ref()
                    .is_some_and(|selected| selected.meta_path.id == selected_id)
            });
            if still_selected {
                // Ownership is rechecked at dispatch under the
                // reload-dispatch lock, not just here.
                dispatch_episode_reload(&rt, video_id, meta_path, revision);
            }
        });
    }

    /// Resolves and loads streams for a manually entered `(season, episode)` pair.
    pub fn manual_episode_selected(&self, season: i32, episode: i32) {
        if episode < 1 || season < 0 {
            return;
        }
        // Supersede any queued episode-click reload so it cannot
        // dispatch its (older) episode after this manual selection.
        let revision = next_episode_request_revision();
        let resolution = self.runtime.model().ok().and_then(|model| {
            let selected = model.meta_details.selected.as_ref()?;
            let meta_path = selected.meta_path.clone();
            // Resolve with the same strict order as the library
            // actions: the requested metadata may carry an opaque
            // episode ID under a preview ID that differs from the
            // selected ID, and only the synthesized fallback may
            // use the selected ID as a prefix.
            let ready_meta = find_ready_meta_item_for_selected(
                &model.meta_details.meta_items,
                &selected.meta_path.id,
            );
            let video_id = ready_meta
                .and_then(|meta| {
                    meta.videos.iter().find_map(|video| {
                        video.series_info.as_ref().and_then(|info| {
                            (i32::try_from(info.season).ok() == Some(season)
                                && i32::try_from(info.episode).ok() == Some(episode))
                            .then(|| video.id.clone())
                        })
                    })
                })
                .unwrap_or_else(|| format!("{}:{season}:{episode}", selected.meta_path.id));
            Some((video_id, meta_path))
        });
        if let Some((video_id, meta_path)) = resolution {
            dispatch_episode_reload(&self.runtime, video_id, meta_path, revision);
        }
    }

    /// Updates the episode filter query and reprojects the filtered episode list.
    pub fn episode_search_changed(&self, query: &str) {
        query.clone_into(
            &mut *get_search_query()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        bump_filter_revision();
        self.sync_from_runtime();
    }

    /// Toggles the watched state for a single episode by `video_id`.
    pub fn toggle_episode_watched(&self, video_id: String) {
        let rt = Arc::clone(&self.runtime);
        tokio::spawn(async move {
            let Ok(model) = rt.model() else {
                return;
            };
            let target_video = model.meta_details.meta_items.iter().find_map(|resource| {
                if let Some(Loadable::Ready(meta_item)) = &resource.content {
                    meta_item
                        .videos
                        .iter()
                        .find(|video| video.id == video_id)
                        .cloned()
                } else {
                    None
                }
            });

            if let Some(video) = target_video {
                let is_watched = model
                    .meta_details
                    .watched
                    .as_ref()
                    .is_some_and(|watched| watched.get_video(&video.id));
                drop(model);

                rt.dispatch(RuntimeAction {
                    field: None,
                    action: Action::MetaDetails(ActionMetaDetails::MarkVideoAsWatched(
                        video,
                        !is_watched,
                    )),
                });
            }
        });
    }

    /// Toggles watched state for every episode in `season`.
    pub fn toggle_season_watched(&self, season: i32) {
        // Saved-record facts needed to repair the mutation below when the
        // resolved preview ID differs from the selected ID.
        struct SeasonToggleRepair {
            library_id: String,
            preview: MetaItemPreview,
            was_member: bool,
            no_notif: bool,
        }
        struct SeasonToggle {
            all_watched: bool,
            repair: Option<SeasonToggleRepair>,
        }

        let rt = Arc::clone(&self.runtime);
        tokio::spawn(async move {
            let Ok(model) = rt.model() else {
                return;
            };
            let toggle = model.meta_details.selected.as_ref().and_then(|selected| {
                let meta = find_ready_meta_item_for_selected(
                    &model.meta_details.meta_items,
                    &selected.meta_path.id,
                )?;
                let is_target_season = |video: &&Video| {
                    video
                        .series_info
                        .as_ref()
                        .is_some_and(|info| i32::try_from(info.season).ok() == Some(season))
                };
                let season_videos: Vec<&Video> =
                    meta.videos.iter().filter(is_target_season).collect();
                let has_videos = !season_videos.is_empty();
                has_videos.then(|| {
                    // Seed the toggle direction from the saved record
                    // under the resolved preview ID when it differs
                    // from the selected ID: `meta_details.watched`
                    // derives from core's temporary item for the
                    // selected ID and would misreport this season.
                    let library_id = resolved_library_item_id(
                        &model.meta_details.meta_items,
                        &selected.meta_path.id,
                    );
                    if library_id != selected.meta_path.id
                        && let Some(saved) = model.ctx.library.items.get(&library_id)
                    {
                        let owned_videos: Vec<Video> =
                            season_videos.iter().map(|video| (*video).clone()).collect();
                        let bitfield = saved.state.watched_bitfield(&owned_videos);
                        return SeasonToggle {
                            all_watched: season_videos
                                .iter()
                                .all(|video| bitfield.get_video(&video.id)),
                            repair: Some(SeasonToggleRepair {
                                library_id,
                                preview: meta.preview.clone(),
                                was_member: !saved.removed,
                                no_notif: saved.state.no_notif,
                            }),
                        };
                    }
                    SeasonToggle {
                        all_watched: model.meta_details.watched.as_ref().is_some_and(|watched| {
                            season_videos
                                .iter()
                                .all(|video| watched.get_video(&video.id))
                        }),
                        repair: None,
                    }
                })
            });
            drop(model);

            if let (Some(toggle), Ok(season)) = (toggle, u32::try_from(season)) {
                rt.dispatch(RuntimeAction {
                    field: None,
                    action: Action::MetaDetails(ActionMetaDetails::MarkSeasonAsWatched(
                        season,
                        !toggle.all_watched,
                    )),
                });
                // When the preview ID differed from the selected ID, the
                // season mark above was applied to core's temporary item
                // for the selected ID and saved under the preview ID,
                // losing the saved record's membership and notification
                // preference. Restore both on the saved record: adding
                // it back builds from the just-marked item (preserving
                // the watched state) with membership restored, and the
                // notification toggle re-applies the saved preference
                // (the temporary item defaults to notifications on).
                // A saved record that was not a member stays removed:
                // the temporary item already carries `removed: true`.
                if let Some(repair) = toggle.repair {
                    if repair.was_member {
                        rt.dispatch(RuntimeAction {
                            field: None,
                            action: Action::Ctx(ActionCtx::AddToLibrary(repair.preview)),
                        });
                    }
                    if repair.no_notif {
                        rt.dispatch(RuntimeAction {
                            field: None,
                            action: Action::Ctx(ActionCtx::ToggleLibraryItemNotifications(
                                repair.library_id,
                                true,
                            )),
                        });
                    }
                }
            }
        });
    }

    /// Copies the Stremio web share link to the OS clipboard.
    pub fn share_copy(&self, share_url: &str) {
        if let Err(error) = arboard::Clipboard::new()
            .and_then(|mut clipboard| clipboard.set_text(share_url.to_owned()))
        {
            tracing::warn!(%error, "failed to copy details share link");
        }
    }

    /// Opens the social sharing URL for `platform` in the system browser.
    pub fn share_social(&self, platform: &str, share_url: &str) {
        let base = match platform {
            "facebook" => "https://www.facebook.com/sharer/sharer.php",
            "x" => "https://twitter.com/intent/tweet",
            "reddit" => "https://www.reddit.com/submit",
            _ => return,
        };
        let Ok(mut url) = url::Url::parse(base) else {
            return;
        };
        url.query_pairs_mut().append_pair("url", share_url);
        if let Err(error) = open::that(url.as_str()) {
            tracing::warn!(%error, %platform, "failed to open details share URL");
        }
    }

    /// Reprojects the active `MetaDetails` slice into a [`DetailsSyncView`].
    pub fn sync(&self, meta_details: &MetaDetails, membership: &LibraryMembership) {
        let authenticated = self
            .runtime
            .model()
            .is_ok_and(|model| model.ctx.profile.auth.is_some());
        self.sync_with_authenticated(meta_details, membership, authenticated);
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "authenticated is one of the two rating-gate inputs"
    )]
    fn sync_with_authenticated(
        &self,
        meta_details: &MetaDetails,
        membership: &LibraryMembership,
        authenticated: bool,
    ) {
        let filter_revision = current_filter_revision();
        let route_revision = self.navigation.snapshot().revision;
        sync(
            meta_details,
            membership,
            &self.navigation,
            &self.ui,
            filter_revision,
            route_revision,
            authenticated,
        );
    }

    fn sync_from_runtime(&self) {
        let Ok(model) = self.runtime.model() else {
            return;
        };
        let membership = model
            .meta_details
            .selected
            .as_ref()
            .map_or(LibraryMembership::NOT_IN_LIBRARY, |selected| {
                resolved_library_membership(&model, &selected.meta_path.id)
            });
        // Derive the flag from the model guard already held here instead
        // of re-reading the model lock inside `sync`.
        let authenticated = model.ctx.profile.auth.is_some();
        self.sync_with_authenticated(&model.meta_details, &membership, authenticated);
    }
}

/// Opens the full details route and immediately reprojects a matching cached
/// selection. Core may intentionally emit no state change for a cached reload,
/// so every navigation entry point must use this instead of waiting for an
/// event that may never arrive.
pub fn open_details_route(
    ui: &UiHandle,
    rt: &Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: &NavigationController,
    id: &str,
) {
    *PENDING_SEASON_SELECTION_ID
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(id.to_owned());
    let transition = navigation.dispatch(NavigationIntent::OpenDetails {
        media_id: id.to_owned(),
    });
    let route_revision = transition.after.revision;
    if transition.changed {
        ui.emit(UiEvent::NavigationChanged(transition.after));
    }

    let filter_revision = current_filter_revision();
    let ready = rt.model().is_ok_and(|model| {
        if !selected_details_are_ready(&model, id) {
            return false;
        }
        let membership = resolved_library_membership(&model, id);
        let authenticated = model.ctx.profile.auth.is_some();
        sync(
            &model.meta_details,
            &membership,
            navigation,
            ui,
            filter_revision,
            route_revision,
            authenticated,
        );
        true
    });
    ui.emit(UiEvent::DetailsLoading(!ready));
    tracing::info!(media_id = id, ready, route_revision, "open_details_route");
}

pub fn load_meta_details_for_video(
    rt: &Arc<Runtime<DesktopEnv, AppModel>>,
    id: String,
    media_type: Option<String>,
    video_id: Option<String>,
) {
    let r_type = match media_type.filter(|value| !value.is_empty()) {
        Some(media_type) => media_type,
        None => rt
            .model()
            .ok()
            .and_then(|model| {
                model
                    .discover
                    .selected
                    .as_ref()
                    .map(|selected| selected.request.path.r#type.clone())
            })
            .unwrap_or_else(|| "movie".to_owned()),
    };

    let meta_path = ResourcePath {
        resource: "meta".to_owned(),
        r#type: r_type,
        id,
        extra: vec![],
    };

    rt.dispatch(RuntimeAction {
        field: None,
        action: Action::Load(ActionLoad::MetaDetails(details_selection(
            meta_path, video_id,
        ))),
    });
}

/// Match the web adapter's details route contract: an explicit video opens
/// that video's streams, while a metadata-only route lets Core select the
/// appropriate video after the metadata response arrives.
fn details_selection(meta_path: ResourcePath, video_id: Option<String>) -> DetailsSelected {
    let stream_path = video_id
        .filter(|value| !value.is_empty())
        .map(|id| ResourcePath {
            resource: "stream".to_owned(),
            r#type: meta_path.r#type.clone(),
            id,
            extra: vec![],
        });

    DetailsSelected {
        meta_path,
        stream_path,
        guess_stream: true,
    }
}

/// Reloads streams for `video_id` under the meta path captured when
/// the episode was picked. Callers that dispatch from a spawned task
/// must pass the captured path, never reread the selection at
/// dispatch time: the title may have changed meanwhile, and pairing
/// the old video with a new title would load the wrong streams.
fn reload_stream_for_video_with_path(
    rt: &Arc<Runtime<DesktopEnv, AppModel>>,
    video_id: String,
    meta_path: ResourcePath,
) {
    rt.dispatch(RuntimeAction {
        field: None,
        action: Action::Load(ActionLoad::MetaDetails(details_selection(
            meta_path,
            Some(video_id),
        ))),
    });
}

#[must_use]
pub(crate) fn ordered_series_seasons(meta: &MetaItem) -> Vec<i32> {
    let mut seasons = meta
        .videos
        .iter()
        .filter_map(|video| {
            video
                .series_info
                .as_ref()
                .and_then(|info| i32::try_from(info.season).ok())
        })
        .collect::<Vec<_>>();
    seasons.sort_unstable_by_key(|season| if *season == 0 { i32::MAX } else { *season });
    seasons.dedup();
    seasons
}

#[must_use]
pub(crate) fn adjacent_series_season(seasons: &[i32], current: i32, direction: i32) -> i32 {
    let current_index = seasons
        .iter()
        .position(|season| *season == current)
        .unwrap_or_default();
    let next_index = if direction < 0 {
        current_index.saturating_sub(1)
    } else {
        (current_index + 1).min(seasons.len().saturating_sub(1))
    };
    seasons.get(next_index).copied().unwrap_or(current)
}

#[must_use]
fn preferred_series_season(seasons: &[i32], resumed_season: Option<i32>) -> Option<i32> {
    resumed_season
        .filter(|season| *season != 0 && seasons.contains(season))
        .or_else(|| seasons.iter().copied().find(|season| *season != 0))
        .or_else(|| seasons.first().copied())
}

#[must_use]
pub(crate) fn series_videos(meta: &MetaItem, season: i32) -> Vec<&Video> {
    let mut videos = meta
        .videos
        .iter()
        .filter(|video| {
            video
                .series_info
                .as_ref()
                .is_some_and(|info| i32::try_from(info.season).ok() == Some(season))
        })
        .collect::<Vec<_>>();
    videos.sort_unstable_by(|left, right| {
        left.series_info
            .as_ref()
            .map(|info| info.episode)
            .unwrap_or_default()
            .cmp(
                &right
                    .series_info
                    .as_ref()
                    .map(|info| info.episode)
                    .unwrap_or_default(),
            )
            .then_with(|| left.id.cmp(&right.id))
    });
    videos
}

fn episode_index_by_id<'a>(
    episode_ids: impl IntoIterator<Item = &'a str>,
    selected_id: &str,
) -> Option<usize> {
    episode_ids
        .into_iter()
        .position(|episode_id| episode_id == selected_id)
}

fn category_matches(category: &str, candidates: &[&str]) -> bool {
    candidates
        .iter()
        .any(|candidate| category.eq_ignore_ascii_case(candidate))
}

fn projected_links(meta: &MetaItem, categories: &[&str]) -> Vec<String> {
    meta.preview
        .links
        .iter()
        .filter(|link| category_matches(&link.category, categories))
        .map(|link| link.name.clone())
        .collect()
}

/// Fingerprint only the details state projected by [`sync()`]. Stream addon
/// results are deliberately excluded: they update the stream selector, but do
/// not require cloning and rebuilding all metadata, chips, seasons, and
/// episodes for every individual addon response.
pub(crate) fn projection_fingerprint(
    meta_details: &MetaDetails,
    membership: &LibraryMembership,
    presentation: DetailsPresentation,
) -> SyncFingerprint {
    let mut fingerprint = Fingerprint::new();
    fingerprint.bool(membership.is_member());
    fingerprint.u64(match presentation {
        DetailsPresentation::Preview => 0,
        DetailsPresentation::Full => 1,
    });

    if let Some(selected) = &meta_details.selected {
        fingerprint.bool(true);
        fingerprint.str(&selected.meta_path.r#type);
        fingerprint.str(&selected.meta_path.id);
        fingerprint.optional_str(selected.stream_path.as_ref().map(|path| path.id.as_str()));
    } else {
        fingerprint.bool(false);
    }

    fingerprint.bool(membership.is_watched());
    fingerprint.bool(membership.notifications_enabled());
    // Resume state comes from the saved record under the resolved preview
    // ID (`membership`), not `meta_details.library_item` (selected ID).
    fingerprint.optional_str(membership.resume_video_id());
    fingerprint.u64(membership.resume_progress().to_bits());
    fingerprint.usize(meta_details.meta_items.len());
    for resource in &meta_details.meta_items {
        fingerprint.str(resource.request.base.as_str());
        fingerprint.str(&resource.request.path.r#type);
        fingerprint.str(&resource.request.path.id);
        match &resource.content {
            None => fingerprint.u64(0),
            Some(Loadable::Loading) => fingerprint.u64(1),
            Some(Loadable::Err(_)) => fingerprint.u64(2),
            Some(Loadable::Ready(meta)) => {
                fingerprint.u64(3);
                fingerprint.str(&meta.preview.id);
                fingerprint.str(&meta.preview.name);
                fingerprint.optional_str(meta.preview.logo.as_ref().map(url::Url::as_str));
                fingerprint.optional_str(meta.preview.description.as_deref());
                fingerprint.optional_str(meta.preview.release_info.as_deref());
                fingerprint.optional_str(meta.preview.runtime.as_deref());
                fingerprint.optional_str(meta.preview.poster.as_ref().map(url::Url::as_str));
                fingerprint.optional_str(meta.preview.background.as_ref().map(url::Url::as_str));
                fingerprint.bool(!meta.preview.trailer_streams.is_empty());
                if let Some(released) = meta.preview.released {
                    fingerprint.bool(true);
                    fingerprint.i64(released.timestamp_millis());
                } else {
                    fingerprint.bool(false);
                }
                for link in &meta.preview.links {
                    fingerprint.str(&link.category);
                    fingerprint.str(&link.name);
                }
                fingerprint.usize(meta.videos.len());
                for video in &meta.videos {
                    fingerprint.str(&video.id);
                    fingerprint.str(&video.title);
                    fingerprint.optional_str(video.thumbnail.as_deref());
                    if let Some(released) = video.released {
                        fingerprint.bool(true);
                        fingerprint.i64(released.timestamp_millis());
                    } else {
                        fingerprint.bool(false);
                    }
                    if let Some(series_info) = &video.series_info {
                        fingerprint.bool(true);
                        fingerprint.u64(u64::from(series_info.season));
                        fingerprint.u64(u64::from(series_info.episode));
                    } else {
                        fingerprint.bool(false);
                    }
                    fingerprint.bool(
                        meta_details
                            .watched
                            .as_ref()
                            .is_some_and(|watched| watched.get_video(&video.id)),
                    );
                }
            }
        }
    }

    fingerprint.i64(i64::from(
        *get_active_season()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    ));
    fingerprint.usize(
        *get_active_episode_idx()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    let query = get_search_query()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    fingerprint.str(&query);
    fingerprint.finish()
}

/// Projects `meta_details` into [`UiEvent::DetailsSynced`] via `ui`.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "authenticated mirrors the sync inputs; the rating gate needs it"
)]
#[tracing::instrument(skip_all)]
pub fn sync(
    meta_details: &MetaDetails,
    membership: &LibraryMembership,
    navigation: &NavigationController,
    ui: &UiHandle,
    filter_revision: u64,
    route_revision: u64,
    authenticated: bool,
) {
    if let Some(view) = build_sync(
        meta_details,
        membership,
        navigation,
        ui,
        filter_revision,
        route_revision,
        authenticated,
    ) {
        if view.filter_revision != current_filter_revision()
            || !navigation.snapshot().matches_details_view(
                view.route_revision,
                &view.media_id,
                view.presentation,
            )
        {
            LAST_SYNCED_EPISODES.with(|cache| cache.set(None));
            return;
        }
        ui.emit(UiEvent::DetailsLoading(false));
        ui.emit(UiEvent::DetailsSynced(view));
    } else if let Some(selected) = meta_details.selected.as_ref() {
        let in_route = navigation
            .details_presentation(&selected.meta_path.id)
            .is_some();
        let still_loading = meta_details
            .meta_items
            .iter()
            .any(|resource| matches!(resource.content, None | Some(Loadable::Loading)));
        tracing::info!(
            selected_id = %selected.meta_path.id,
            in_route,
            still_loading,
            meta_items_len = meta_details.meta_items.len(),
            "details::sync had no ready meta item"
        );
        if in_route && !still_loading {
            ui.emit(UiEvent::DetailsLoading(false));
        }
    }
}

/// Builds a [`DetailsSyncView`] snapshot and triggers enrichment/rating side
/// effects when navigating into a new full details item.
#[expect(
    clippy::too_many_lines,
    reason = "this builds one complete details snapshot and coordinates its route-scoped enrichment side effects"
)]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "authenticated mirrors the sync inputs; the rating gate needs it"
)]
pub fn build_sync(
    meta_details: &MetaDetails,
    membership: &LibraryMembership,
    navigation: &NavigationController,
    ui: &UiHandle,
    filter_revision: u64,
    route_revision: u64,
    authenticated: bool,
) -> Option<DetailsSyncView> {
    let selected = meta_details.selected.as_ref()?;
    let selected_id = selected.meta_path.id.as_str();
    let encoded_type: String =
        url::form_urlencoded::byte_serialize(selected.meta_path.r#type.as_bytes()).collect();
    let encoded_id: String =
        url::form_urlencoded::byte_serialize(selected.meta_path.id.as_bytes()).collect();
    let share_url = format!("https://web.stremio.com/#/detail/{encoded_type}/{encoded_id}");

    let Some(presentation) = navigation.details_presentation(selected_id) else {
        tracing::debug!(%selected_id, "discarding metadata for an inactive route");
        return None;
    };

    let span = tracing::info_span!("extract_meta_resource").entered();
    let meta_item = find_ready_meta_item(&meta_details.meta_items, selected_id)?;
    let title = meta_item.preview.name.clone();
    let description = meta_item.preview.description.clone().unwrap_or_default();
    let year = meta_item
        .preview
        .release_info
        .as_deref()
        .map(Cow::Borrowed)
        .or_else(|| {
            meta_item
                .preview
                .released
                .map(|date| Cow::Owned(date.format("%Y").to_string()))
        })
        .unwrap_or(Cow::Borrowed(""))
        .into_owned();
    let runtime = meta_item.preview.runtime.clone().unwrap_or_default();
    let rating = meta_item
        .preview
        .links
        .iter()
        .find(|link| category_matches(&link.category, &["imdb"]))
        .map(|link| link.name.clone())
        .unwrap_or_default();
    drop(span);

    let poster_url = meta_item
        .preview
        .poster
        .as_ref()
        .map(url::Url::as_str)
        .unwrap_or_default()
        .to_owned();
    let poster = crate::image_cache::get_poster_image(meta_item.preview.poster.as_ref());
    let logo_url = meta_item
        .preview
        .logo
        .as_ref()
        .map(url::Url::as_str)
        .unwrap_or_default()
        .to_owned();
    let logo = crate::image_cache::get_poster_image(meta_item.preview.logo.as_ref());
    let background_ref = meta_item
        .preview
        .background
        .as_ref()
        .or(meta_item.preview.poster.as_ref());
    let background_url = background_ref
        .map(url::Url::as_str)
        .unwrap_or_default()
        .to_owned();
    let background = crate::image_cache::get_poster_image(background_ref);
    let has_trailer = !meta_item.preview.trailer_streams.is_empty();
    let genres = projected_links(meta_item, &["genre", "genres"]);
    let cast = projected_links(meta_item, &["actor", "actors", "cast"]);
    let directors = projected_links(meta_item, &["director", "directors"]);
    // Use the resolved item's flags (the same source as `membership.is_member()`),
    // not `meta_details.library_item`, which is derived from the selected ID.
    let is_watched = membership.is_watched();
    let notifications_enabled = membership.notifications_enabled();

    if presentation == DetailsPresentation::Preview {
        let _span = tracing::info_span!("sync_preview_panel").entered();
        return Some(DetailsSyncView {
            media_id: selected.meta_path.id.clone(),
            presentation,
            share_url,
            title,
            description,
            year,
            runtime,
            rating,
            poster_url,
            poster,
            logo_url,
            logo,
            background_url,
            background,
            has_trailer,
            genres,
            cast,
            directors,
            is_in_library: membership.is_member(),
            is_watched,
            notifications_enabled,
            is_series: false,
            route_reset: false,
            seasons: Vec::new(),
            active_season: 1,
            episode_names: Vec::new(),
            active_episode_idx: 0,
            active_episode_id: String::new(),
            episodes: None,
            filter_revision,
            route_revision,
            user_rating: build_user_rating_view(meta_details, authenticated),
        });
    }

    let _span = tracing::info_span!("sync_full_details").entered();
    let is_series = selected.meta_path.r#type == "series";

    let id_changed = {
        let mut last_id_guard = LAST_LOADED_ID
            .get_or_init(|| Mutex::new(None))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if last_id_guard.as_deref() == Some(selected_id) {
            false
        } else {
            *last_id_guard = Some(selected_id.to_owned());
            true
        }
    };
    let route_opened = {
        let mut pending = PENDING_SEASON_SELECTION_ID
            .get_or_init(|| Mutex::new(None))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if pending.as_deref() == Some(selected_id) {
            *pending = None;
            true
        } else {
            false
        }
    };

    if id_changed {
        crate::metadata_enrichment::request(ui.clone(), selected_id.to_owned());
        let is_anime = selected_id.starts_with("kitsu:")
            || meta_item.preview.r#type.eq_ignore_ascii_case("anime")
            || meta_item.preview.links.iter().any(|link| {
                category_matches(&link.category, &["genre", "genres"])
                    && (link.name.eq_ignore_ascii_case("anime")
                        || link.name.eq_ignore_ascii_case("animation"))
            });
        let release_year = meta_item.preview.release_info.clone().or_else(|| {
            meta_item
                .preview
                .released
                .map(|date| date.format("%Y").to_string())
        });
        let rated_media_kind = match (is_series, is_anime) {
            (false, false) => crate::ratings::RatedMediaKind::Movie,
            (true, false) => crate::ratings::RatedMediaKind::Series,
            (false, true) => crate::ratings::RatedMediaKind::AnimeMovie,
            (true, true) => crate::ratings::RatedMediaKind::AnimeSeries,
        };
        crate::ratings::fetch_and_project(
            ui.clone(),
            selected_id.to_owned(),
            meta_item.preview.name.clone(),
            release_year,
            rated_media_kind,
        );
    }

    let route_reset = id_changed || route_opened;
    if route_reset {
        // The explicitly selected stream episode (e.g. a Continue
        // Watching deep link) owns both the season and the projected
        // active episode; the saved resume position is only the
        // fallback when no stream episode was explicitly selected.
        let stream_video_id = selected.stream_path.as_ref().map(|path| path.id.as_str());
        let explicit_season = stream_video_id
            .and_then(|video_id| meta_item.videos.iter().find(|video| video.id == video_id))
            .and_then(|video| video.series_info.as_ref())
            .and_then(|info| i32::try_from(info.season).ok());
        let resumed_season = explicit_season.or_else(|| {
            membership
                .resume_video_id()
                .and_then(|video_id| meta_item.videos.iter().find(|video| video.id == video_id))
                .and_then(|video| video.series_info.as_ref())
                .and_then(|info| i32::try_from(info.season).ok())
        });
        let ordered_seasons = ordered_series_seasons(meta_item);
        // An explicitly selected episode's season is honored even
        // when it is season 0 (specials); the default-season policy
        // (first non-zero season) applies only when no explicit
        // episode resolves.
        let preferred_season = is_series
            .then(|| {
                explicit_season
                    .filter(|season| ordered_seasons.contains(season))
                    .or_else(|| preferred_series_season(&ordered_seasons, resumed_season))
            })
            .flatten()
            .unwrap_or(1);
        *get_active_season()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = preferred_season;
        let resumed_episode_idx = stream_video_id
            .and_then(|video_id| {
                let videos = series_videos(meta_item, preferred_season);
                episode_index_by_id(videos.iter().map(|video| video.id.as_str()), video_id)
            })
            .unwrap_or(0);
        *get_active_episode_idx()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = resumed_episode_idx;
        if let Ok(mut query) = get_search_query().lock() {
            query.clear();
        }
        LAST_SYNCED_EPISODES.with(|cache| {
            cache.set(None);
        });
    }

    let mut episode_views = Vec::new();
    let mut episode_fingerprint = Fingerprint::new();
    episode_fingerprint.u64(filter_revision);
    episode_fingerprint.u64(route_revision);
    let mut seasons = Vec::new();
    let mut active_season = *get_active_season()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut episode_names = Vec::new();
    let mut active_episode_idx = 0_i32;
    let mut active_episode_id = String::new();

    if is_series {
        seasons = ordered_series_seasons(meta_item);
        active_season = {
            let mut season = get_active_season()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !seasons.contains(&*season) {
                *season = preferred_series_season(&seasons, None).unwrap_or(1);
            }
            *season
        };
        let videos_for_active_season = series_videos(meta_item, active_season);

        episode_names = videos_for_active_season
            .iter()
            .map(|video| {
                let ep_num = video.series_info.as_ref().map_or(0, |info| info.episode);
                format!("Episode {ep_num}: {}", video.title)
            })
            .collect();

        active_episode_idx = {
            let mut ep = get_active_episode_idx()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if *ep >= videos_for_active_season.len() {
                *ep = 0;
            }
            i32::try_from(*ep).unwrap_or(i32::MAX)
        };
        active_episode_id = usize::try_from(active_episode_idx)
            .ok()
            .and_then(|index| videos_for_active_season.get(index))
            .map_or_else(String::new, |video| video.id.clone());

        let search_query = get_search_query()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .to_lowercase();
        let now = chrono::Utc::now();

        for video in &videos_for_active_season {
            let ep_num = video.series_info.as_ref().map_or(0, |info| info.episode);
            let released_str = video
                .released
                .map(|dt| dt.format("%b %d, %Y").to_string())
                .unwrap_or_default();

            if !search_query.is_empty() {
                let matches_title = video.title.to_lowercase().contains(&search_query);
                let matches_num = ep_num.to_string().contains(&search_query);
                let matches_released = released_str.to_lowercase().contains(&search_query);
                if !matches_title && !matches_num && !matches_released {
                    continue;
                }
            }

            let is_ep_watched = meta_details
                .watched
                .as_ref()
                .is_some_and(|watched| watched.get_video(&video.id));
            let is_scheduled = meta_item.preview.behavior_hints.has_scheduled_videos;
            let is_upcoming = is_scheduled && video.released.is_some_and(|released| released > now);
            let progress = if membership.resume_video_id() == Some(video.id.as_str()) {
                crate::models::progress_to_f32(membership.resume_progress())
            } else {
                Default::default()
            };

            let thumb_url = video
                .thumbnail
                .as_ref()
                .and_then(|url_str| url::Url::parse(url_str).ok());
            let thumb_img = crate::image_cache::get_poster_image(thumb_url.as_ref());

            episode_fingerprint.str(&video.id);
            episode_fingerprint.str(&video.title);
            episode_fingerprint.str(&released_str);
            episode_fingerprint.optional_str(thumb_url.as_ref().map(url::Url::as_str));
            episode_fingerprint.i64(i64::from(active_season));
            episode_fingerprint.u64(u64::from(ep_num));
            episode_fingerprint.bool(is_upcoming);
            episode_fingerprint.bool(is_ep_watched);
            episode_fingerprint.bool(is_scheduled);
            episode_fingerprint.u64(u64::from(progress.to_bits()));

            episode_views.push(EpisodeItemView {
                id: video.id.clone(),
                title: video.title.clone(),
                released: released_str,
                thumbnail_url: thumb_url
                    .as_ref()
                    .map(url::Url::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                thumbnail: thumb_img,
                season: active_season,
                episode_num: i32::try_from(ep_num).unwrap_or(i32::MAX),
                is_upcoming,
                is_watched: is_ep_watched,
                is_scheduled,
                progress,
                can_play: false,
            });
        }
    }

    let episode_fingerprint = episode_fingerprint.finish();
    let episodes_changed = LAST_SYNCED_EPISODES.with(|cache| {
        let changed = cache.get() != Some(episode_fingerprint);
        if changed {
            cache.set(Some(episode_fingerprint));
        }
        changed
    });

    Some(DetailsSyncView {
        media_id: selected.meta_path.id.clone(),
        presentation,
        share_url,
        title,
        description,
        year,
        runtime,
        rating,
        poster_url,
        poster,
        logo_url,
        logo,
        background_url,
        background,
        has_trailer,
        genres,
        cast,
        directors,
        is_in_library: membership.is_member(),
        is_watched,
        notifications_enabled,
        is_series,
        route_reset,
        seasons,
        active_season,
        episode_names,
        active_episode_idx,
        active_episode_id,
        episodes: episodes_changed.then_some(episode_views),
        filter_revision,
        route_revision,
        user_rating: build_user_rating_view(meta_details, authenticated),
    })
}

/// Friendly rating failure text. The raw upstream `EnvError` must never
/// reach the UI: rating requests carry the auth token in the URL query.
const USER_RATING_ERROR_MESSAGE: &str = "Your rating couldn't be updated. Please try again.";

/// Canonical lowercase wire value for an upstream [`Rating`].
fn rating_status_str(rating: &Rating) -> &'static str {
    match rating {
        Rating::Watched => "watched",
        Rating::Liked => "liked",
        Rating::Loved => "loved",
    }
}

/// One rating command from the UI: clear the current rating, or set a
/// specific one. Parsing yields `None` for unknown status strings.
#[derive(Clone, Debug, PartialEq, Eq)]
enum UserRatingCommand {
    Clear,
    Set(Rating),
}

impl UserRatingCommand {
    fn rating(&self) -> Option<Rating> {
        match self {
            Self::Clear => None,
            Self::Set(rating) => Some(rating.clone()),
        }
    }
}

/// Parses a canonical lowercase rating status (`""` clears).
fn parse_user_rating_status(status: &str) -> Option<UserRatingCommand> {
    match status.trim().to_ascii_lowercase().as_str() {
        "" => Some(UserRatingCommand::Clear),
        "watched" => Some(UserRatingCommand::Set(Rating::Watched)),
        "liked" => Some(UserRatingCommand::Set(Rating::Liked)),
        "loved" => Some(UserRatingCommand::Set(Rating::Loved)),
        _ => None,
    }
}

/// Projects `MetaDetails::rating_info` into a [`DetailsUserRatingView`].
///
/// `supported` requires authentication and upstream's `rating_info`
/// gate to have produced a value (loading, ready, or error all count,
/// so retry after failure stays possible). A `Ready` status is reported
/// only when it belongs to the selected title; stale results project
/// as unrated.
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "authenticated is one of the two rating-gate inputs"
)]
pub fn build_user_rating_view(
    meta_details: &MetaDetails,
    authenticated: bool,
) -> DetailsUserRatingView {
    let selected_id = meta_details
        .selected
        .as_ref()
        .map(|selected| selected.meta_path.id.clone());
    let mut view = DetailsUserRatingView {
        media_id: selected_id.clone().unwrap_or_default(),
        ..DetailsUserRatingView::default()
    };
    let (Some(selected_id), Some(rating_info)) = (selected_id.as_ref(), &meta_details.rating_info)
    else {
        return view;
    };
    if !authenticated {
        return view;
    }
    view.supported = true;
    match rating_info {
        Loadable::Loading => view.loading = true,
        Loadable::Err(_) => USER_RATING_ERROR_MESSAGE.clone_into(&mut view.error),
        Loadable::Ready(info) => {
            if info.meta_id == *selected_id {
                view.status = info
                    .status
                    .as_ref()
                    .map_or_else(String::new, |status| rating_status_str(status).to_owned());
            }
        }
    }
    view
}

static LAST_USER_RATING_VIEW: OnceLock<Mutex<Option<DetailsUserRatingView>>> = OnceLock::new();

fn last_user_rating_view() -> &'static Mutex<Option<DetailsUserRatingView>> {
    LAST_USER_RATING_VIEW.get_or_init(|| Mutex::new(None))
}

/// Emits [`UiEvent::DetailsUserRatingSynced`] when the projected rating
/// changed since the last patch, so Ctx-only updates that leave the
/// rating untouched stay silent.
pub fn sync_user_rating_patch(ui: &UiHandle, view: DetailsUserRatingView) {
    {
        let mut last = last_user_rating_view()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if last.as_ref() == Some(&view) {
            return;
        }
        *last = Some(view.clone());
    }
    ui.emit(UiEvent::DetailsUserRatingSynced(view));
}

/// Forgets the last emitted rating patch so the next projection always
/// emits. Called on profile switch and logout.
pub fn clear_user_rating_sync_state() {
    *last_user_rating_view()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

/// Decides the `ActionMetaDetails::Rate` payload for a requested rating,
/// or `None` when the request must be ignored: signed out, nothing
/// selected, upstream's rating gate closed (`rating_info` is `None`),
/// or a rating request is already in flight. With `toggle`, requesting
/// the current rating clears it. A stale `Ready` result counts as
/// unrated, and an `Err` state allows retry.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "authenticated and toggle are independent decision inputs"
)]
fn user_rating_dispatch(
    meta_details: &MetaDetails,
    authenticated: bool,
    requested: UserRatingCommand,
    toggle: bool,
) -> Option<UserRatingCommand> {
    if !authenticated {
        return None;
    }
    let selected = meta_details.selected.as_ref()?;
    let rating_info = meta_details.rating_info.as_ref()?;
    if matches!(rating_info, Loadable::Loading) {
        return None;
    }
    let current = match rating_info {
        Loadable::Ready(info) if info.meta_id == selected.meta_path.id => info.status.clone(),
        _ => None,
    };
    if toggle && requested.rating().is_some() && current == requested.rating() {
        return Some(UserRatingCommand::Clear);
    }
    Some(requested)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta_path() -> ResourcePath {
        ResourcePath {
            resource: "meta".to_owned(),
            r#type: "series".to_owned(),
            id: "series-id".to_owned(),
            extra: vec![],
        }
    }

    #[test]
    fn metadata_route_leaves_stream_selection_to_core() {
        let selected = details_selection(meta_path(), None);

        assert!(selected.stream_path.is_none());
        assert!(selected.guess_stream);
    }

    fn meta_details_with_rating(
        rating_info: Option<
            Loadable<stremio_core::types::rating::RatingInfo, stremio_core::runtime::EnvError>,
        >,
    ) -> MetaDetails {
        MetaDetails {
            selected: Some(DetailsSelected {
                meta_path: ResourcePath {
                    resource: "meta".to_owned(),
                    r#type: "movie".to_owned(),
                    id: "tt123".to_owned(),
                    extra: vec![],
                },
                stream_path: None,
                guess_stream: true,
            }),
            rating_info,
            ..MetaDetails::default()
        }
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "fixture returns the Option<Loadable> shape the projection consumes"
    )]
    fn ready_rating(
        meta_id: &str,
        status: Option<Rating>,
    ) -> Option<Loadable<stremio_core::types::rating::RatingInfo, stremio_core::runtime::EnvError>>
    {
        Some(Loadable::Ready(stremio_core::types::rating::RatingInfo {
            meta_id: meta_id.to_owned(),
            status,
        }))
    }

    #[test]
    fn user_rating_view_projects_supported_ready_status() {
        let meta_details = meta_details_with_rating(ready_rating("tt123", Some(Rating::Loved)));

        let view = build_user_rating_view(&meta_details, true);

        assert!(view.supported);
        assert!(!view.loading);
        assert_eq!(view.media_id, "tt123");
        assert_eq!(view.status, "loved");
        assert_eq!(view.error, "");
    }

    #[test]
    fn user_rating_view_maps_watched_and_unrated() {
        let watched = meta_details_with_rating(ready_rating("tt123", Some(Rating::Watched)));
        assert_eq!(build_user_rating_view(&watched, true).status, "watched");

        let unrated = meta_details_with_rating(ready_rating("tt123", None));
        let view = build_user_rating_view(&unrated, true);
        assert!(view.supported);
        assert_eq!(view.status, "");
    }

    #[test]
    fn user_rating_view_unsupported_when_signed_out_or_gate_closed() {
        let ready = meta_details_with_rating(ready_rating("tt123", Some(Rating::Liked)));
        assert!(
            !build_user_rating_view(&ready, false).supported,
            "signed-out users never see rating controls"
        );

        let gated = meta_details_with_rating(None);
        assert!(
            !build_user_rating_view(&gated, true).supported,
            "upstream rating_info=None (unsupported id/type) hides controls"
        );
    }

    #[test]
    fn user_rating_view_loading_and_error_stay_supported_without_leaking_raw_error() {
        use stremio_core::runtime::EnvError;

        let loading = meta_details_with_rating(Some(Loadable::Loading));
        let view = build_user_rating_view(&loading, true);
        assert!(view.supported && view.loading);

        let failed = meta_details_with_rating(Some(Loadable::Err(EnvError::Other(
            "secret-token-url".to_owned(),
        ))));
        let view = build_user_rating_view(&failed, true);
        assert!(view.supported, "error state must keep controls for retry");
        assert!(!view.loading);
        assert_ne!(view.error, "");
        assert!(
            !view.error.contains("secret-token-url"),
            "raw upstream error text (may embed auth token) must not be projected"
        );
    }

    #[test]
    fn user_rating_view_never_projects_stale_ready_status() {
        let stale = meta_details_with_rating(ready_rating("tt999", Some(Rating::Loved)));

        let view = build_user_rating_view(&stale, true);

        assert!(view.supported);
        assert_eq!(
            view.status, "",
            "a rating for another title is unrated here"
        );
    }

    #[test]
    fn user_rating_toggle_and_set_semantics() {
        use UserRatingCommand::Set;

        let unrated = meta_details_with_rating(ready_rating("tt123", None));
        assert_eq!(
            user_rating_dispatch(&unrated, true, Set(Rating::Liked), true),
            Some(Set(Rating::Liked)),
            "clicking Liked when unrated sends Liked"
        );

        let liked = meta_details_with_rating(ready_rating("tt123", Some(Rating::Liked)));
        assert_eq!(
            user_rating_dispatch(&liked, true, Set(Rating::Liked), true),
            Some(UserRatingCommand::Clear),
            "clicking Liked again clears the rating"
        );
        assert_eq!(
            user_rating_dispatch(&liked, true, Set(Rating::Loved), true),
            Some(Set(Rating::Loved)),
            "clicking Loved while Liked upgrades directly"
        );
        assert_eq!(
            user_rating_dispatch(&liked, true, Set(Rating::Liked), false),
            Some(Set(Rating::Liked)),
            "direct set re-sends the same rating"
        );

        assert_eq!(parse_user_rating_status(""), Some(UserRatingCommand::Clear));
        assert_eq!(parse_user_rating_status("loved"), Some(Set(Rating::Loved)));
        assert_eq!(parse_user_rating_status("bogus"), None);
    }

    #[test]
    fn user_rating_dispatch_guards_and_retry() {
        use stremio_core::runtime::EnvError;

        use UserRatingCommand::Set;

        let loading = meta_details_with_rating(Some(Loadable::Loading));
        assert_eq!(
            user_rating_dispatch(&loading, true, Set(Rating::Liked), true),
            None,
            "no double-submit while a rating request is in flight"
        );

        let failed =
            meta_details_with_rating(Some(Loadable::Err(EnvError::Other("boom".to_owned()))));
        assert_eq!(
            user_rating_dispatch(&failed, true, Set(Rating::Liked), true),
            Some(Set(Rating::Liked)),
            "error state allows retry"
        );

        let ready = meta_details_with_rating(ready_rating("tt123", None));
        assert_eq!(
            user_rating_dispatch(&ready, false, Set(Rating::Liked), true),
            None,
            "signed-out dispatch is a no-op"
        );
        let gated = meta_details_with_rating(None);
        assert_eq!(
            user_rating_dispatch(&gated, true, Set(Rating::Liked), true),
            None,
            "rating_info=None dispatch is a no-op"
        );
    }

    #[test]
    fn explicit_video_route_preserves_episode_identity() {
        let selected = details_selection(meta_path(), Some("series-id:2:4".to_owned()));
        let stream_path = selected.stream_path.expect("explicit stream path");

        assert_eq!(stream_path.r#type, "series");
        assert_eq!(stream_path.id, "series-id:2:4");
        assert!(selected.guess_stream);
    }

    #[test]
    fn preferred_season_uses_resume_then_first_non_special() {
        let seasons = [1, 2, 3, 0];

        assert_eq!(preferred_series_season(&seasons, Some(3)), Some(3));
        assert_eq!(preferred_series_season(&seasons, Some(9)), Some(1));
        assert_eq!(preferred_series_season(&[0], Some(0)), Some(0));
    }

    #[test]
    fn season_steps_follow_core_order_including_specials() {
        let seasons = [1, 3, 0];

        assert_eq!(adjacent_series_season(&seasons, 1, 1), 3);
        assert_eq!(adjacent_series_season(&seasons, 3, 1), 0);
        assert_eq!(adjacent_series_season(&seasons, 0, 1), 0);
        assert_eq!(adjacent_series_season(&seasons, 1, -1), 1);
    }

    #[test]
    fn filtered_episode_selection_resolves_to_its_full_season_index() {
        let all_season_episode_ids = ["episode-1", "episode-2", "episode-3"];
        let filtered_episode_ids = ["episode-3"];

        assert_eq!(
            episode_index_by_id(
                all_season_episode_ids.iter().copied(),
                filtered_episode_ids[0]
            ),
            Some(2)
        );
    }

    #[test]
    fn find_ready_meta_item_falls_back_when_preview_id_differs_from_selected_id() {
        use stremio_core::{
            models::common::ResourceLoadable,
            types::{addon::ResourceRequest, resource::MetaItemPreview},
        };
        use url::Url;

        let base = Url::parse("https://addon.example/manifest.json").expect("valid url");
        let meta_item = MetaItem {
            preview: MetaItemPreview {
                id: "tt123456".to_owned(),
                r#type: "series".to_owned(),
                name: "VisionQuest".to_owned(),
                poster: None,
                background: None,
                logo: None,
                description: Some("Test".to_owned()),
                release_info: None,
                runtime: None,
                released: None,
                poster_shape: stremio_core::types::resource::PosterShape::default(),
                links: vec![],
                trailer_streams: vec![],
                behavior_hints: stremio_core::types::resource::MetaItemBehaviorHints::default(),
            },
            videos: vec![],
        };
        let resources = vec![ResourceLoadable {
            request: ResourceRequest {
                base,
                path: ResourcePath {
                    resource: "meta".to_owned(),
                    r#type: "series".to_owned(),
                    id: "tmdb:202555".to_owned(),
                    extra: vec![],
                },
            },
            content: Some(Loadable::Ready(meta_item)),
        }];

        let found = find_ready_meta_item(&resources, "tmdb:202555")
            .expect("should match meta item by request path id");
        assert_eq!(found.preview.name, "VisionQuest");
        assert_eq!(
            resolved_library_item_id(&resources, "tmdb:202555"),
            "tt123456"
        );
        assert_eq!(resolved_library_item_id(&resources, "tt123456"), "tt123456");
    }

    #[test]
    fn library_resolution_prefers_exact_preview_over_earlier_path_match() {
        use stremio_core::{
            models::common::ResourceLoadable,
            types::{addon::ResourceRequest, resource::MetaItemPreview},
        };
        use url::Url;

        let base = Url::parse("https://addon.example/manifest.json").expect("valid url");
        let make_item = |id: &str, name: &str| MetaItem {
            preview: MetaItemPreview {
                id: id.to_owned(),
                r#type: "movie".to_owned(),
                name: name.to_owned(),
                poster: None,
                background: None,
                logo: None,
                description: None,
                release_info: None,
                runtime: None,
                released: None,
                poster_shape: stremio_core::types::resource::PosterShape::default(),
                links: vec![],
                trailer_streams: vec![],
                behavior_hints: stremio_core::types::resource::MetaItemBehaviorHints::default(),
            },
            videos: vec![],
        };
        let make_resource = |path_id: &str, item: MetaItem| ResourceLoadable {
            request: ResourceRequest {
                base: base.clone(),
                path: ResourcePath {
                    resource: "meta".to_owned(),
                    r#type: "movie".to_owned(),
                    id: path_id.to_owned(),
                    extra: vec![],
                },
            },
            content: Some(Loadable::Ready(item)),
        };
        // The path-only match for the selected ID comes first; the exact
        // preview-ID match comes later. A single-pass resolution would
        // pick the path-only item (and toggle its different preview ID).
        let resources = vec![
            make_resource("tmdb:1", make_item("tt-path-only", "PathOnly")),
            make_resource("tmdb:other", make_item("tmdb:1", "Exact")),
        ];

        let found = find_ready_meta_item_for_selected(&resources, "tmdb:1")
            .expect("exact preview match should win");
        assert_eq!(found.preview.name, "Exact");
        assert_eq!(resolved_library_item_id(&resources, "tmdb:1"), "tmdb:1");

        // An unrelated ready item never resolves for library purposes:
        // the strict lookup is empty and the library ID falls back to
        // the selected ID itself.
        assert!(find_ready_meta_item_for_selected(&resources, "unrelated").is_none());
        assert_eq!(
            resolved_library_item_id(&resources, "unrelated"),
            "unrelated"
        );
    }

    #[test]
    fn sync_clears_details_loading_when_all_meta_requests_failed() {
        use std::sync::mpsc;
        use stremio_core::models::common::{ResourceError, ResourceLoadable};
        use stremio_core::runtime::EnvError;
        use stremio_core::types::addon::ResourceRequest;
        use url::Url;

        use crate::ui::UiSink;

        struct ChannelSink(Mutex<mpsc::Sender<UiEvent>>);
        impl UiSink for ChannelSink {
            fn send(&self, event: UiEvent) {
                let _ = self.0.lock().expect("lock").send(event);
            }
            fn quit(&self) {}
        }

        let (tx, rx) = mpsc::channel();
        let ui = UiHandle::new(ChannelSink(Mutex::new(tx)));
        let navigation = NavigationController::new(0);
        let transition = navigation.dispatch(NavigationIntent::OpenDetails {
            media_id: "tmdb:999".to_owned(),
        });

        let mut meta_details = MetaDetails {
            selected: Some(DetailsSelected {
                meta_path: ResourcePath {
                    resource: "meta".to_owned(),
                    r#type: "series".to_owned(),
                    id: "tmdb:999".to_owned(),
                    extra: vec![],
                },
                stream_path: None,
                guess_stream: true,
            }),
            ..Default::default()
        };
        meta_details.meta_items.push(ResourceLoadable {
            request: ResourceRequest {
                base: Url::parse("https://addon.example/manifest.json").expect("valid url"),
                path: ResourcePath {
                    resource: "meta".to_owned(),
                    r#type: "series".to_owned(),
                    id: "tmdb:999".to_owned(),
                    extra: vec![],
                },
            },
            content: Some(Loadable::Err(ResourceError::Env(EnvError::Other(
                "404".to_owned(),
            )))),
        });

        sync(
            &meta_details,
            &LibraryMembership::NOT_IN_LIBRARY,
            &navigation,
            &ui,
            current_filter_revision(),
            transition.after.revision,
            true,
        );

        let events: Vec<_> = rx.try_iter().collect();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, UiEvent::DetailsLoading(false))),
            "expected DetailsLoading(false) when all meta requests fail, got {events:?}"
        );
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "one fixture covers the resolved item, membership, and complete snapshot"
    )]
    async fn complete_details_uses_resolved_library_item_flags() {
        use std::sync::mpsc;

        use stremio_core::{
            models::common::ResourceLoadable,
            types::{
                addon::ResourceRequest,
                library::LibraryItemState,
                resource::{MetaItem, MetaItemBehaviorHints, MetaItemPreview, PosterShape},
            },
        };
        use url::Url;

        use crate::ui::UiSink;

        struct ChannelSink(Mutex<mpsc::Sender<UiEvent>>);

        impl UiSink for ChannelSink {
            fn send(&self, event: UiEvent) {
                let _ = self.0.lock().expect("lock").send(event);
            }
            fn quit(&self) {}
        }

        let (tx, _rx) = mpsc::channel();
        let ui = UiHandle::new(ChannelSink(Mutex::new(tx)));
        let navigation = NavigationController::new(0);
        let transition = navigation.dispatch(NavigationIntent::OpenDetails {
            media_id: "tmdb:999".to_owned(),
        });

        // The resolved item (preview ID) differs from the selected ID, and
        // `meta_details.library_item` (derived from the selected ID) is absent.
        let resolved_item = LibraryItem {
            id: "tt123456".to_owned(),
            name: String::new(),
            r#type: "series".to_owned(),
            poster: None,
            poster_shape: PosterShape::default(),
            removed: false,
            temp: false,
            ctime: None,
            mtime: chrono::Utc::now(),
            state: LibraryItemState {
                times_watched: 2,
                no_notif: true,
                ..Default::default()
            },
            behavior_hints: MetaItemBehaviorHints::default(),
        };
        let membership = LibraryMembership::from_resolved_item(Some(&resolved_item));
        assert!(membership.is_member());
        assert!(membership.is_watched());
        assert!(!membership.notifications_enabled());
        assert_eq!(
            LibraryMembership::from_resolved_item(None),
            LibraryMembership::NOT_IN_LIBRARY
        );

        let mut meta_details = MetaDetails {
            selected: Some(DetailsSelected {
                meta_path: ResourcePath {
                    resource: "meta".to_owned(),
                    r#type: "series".to_owned(),
                    id: "tmdb:999".to_owned(),
                    extra: vec![],
                },
                stream_path: None,
                guess_stream: true,
            }),
            ..Default::default()
        };
        meta_details.meta_items.push(ResourceLoadable {
            request: ResourceRequest {
                base: Url::parse("https://addon.example/manifest.json").expect("valid url"),
                path: ResourcePath {
                    resource: "meta".to_owned(),
                    r#type: "series".to_owned(),
                    id: "tmdb:999".to_owned(),
                    extra: vec![],
                },
            },
            content: Some(Loadable::Ready(MetaItem {
                preview: MetaItemPreview {
                    id: "tt123456".to_owned(),
                    r#type: "series".to_owned(),
                    name: String::new(),
                    poster: None,
                    background: None,
                    logo: None,
                    description: None,
                    release_info: None,
                    runtime: None,
                    released: None,
                    poster_shape: PosterShape::default(),
                    links: vec![],
                    trailer_streams: vec![],
                    behavior_hints: MetaItemBehaviorHints::default(),
                },
                videos: vec![],
            })),
        });

        let view = build_sync(
            &meta_details,
            &membership,
            &navigation,
            &ui,
            current_filter_revision(),
            transition.after.revision,
            true,
        )
        .expect("complete details snapshot");
        assert!(view.is_in_library);
        assert!(view.is_watched);
        assert!(!view.notifications_enabled);
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one fixture covers the resolved preview record and the no-record fallback"
    )]
    fn resolved_is_watched_reads_saved_record_under_preview_id() {
        use stremio_core::{
            models::common::ResourceLoadable,
            types::{
                addon::ResourceRequest,
                content_settings::ContentSettingsBucket,
                events::DismissedEventsBucket,
                library::{LibraryBucket, LibraryItemState},
                notifications::NotificationsBucket,
                profile::Profile,
                resource::{MetaItemBehaviorHints, PosterShape},
                search_history::SearchHistoryBucket,
                server_urls::ServerUrlsBucket,
                stream_presets::StreamPresetsBucket,
                streams::StreamsBucket,
            },
        };
        let profile = Profile::default();
        let uid = profile.uid();
        let watched_item = |id: &str, times_watched: u32| LibraryItem {
            id: id.to_owned(),
            name: String::new(),
            r#type: "series".to_owned(),
            poster: None,
            poster_shape: PosterShape::default(),
            removed: false,
            temp: false,
            ctime: None,
            mtime: chrono::Utc::now(),
            state: LibraryItemState {
                times_watched,
                ..Default::default()
            },
            behavior_hints: MetaItemBehaviorHints::default(),
        };
        let (streaming_server, _) = stremio_core::models::streaming_server::StreamingServer::new::<
            core_env::DesktopEnv,
        >(&profile);
        let mut model = AppModel {
            ctx: stremio_core::models::ctx::Ctx::new(
                profile,
                LibraryBucket::new(uid.clone(), vec![watched_item("tt123456", 1)]),
                StreamsBucket::new(uid.clone()),
                ContentSettingsBucket::new(uid.clone()),
                StreamPresetsBucket::new(uid.clone()),
                ServerUrlsBucket::new::<core_env::DesktopEnv>(uid.clone()),
                NotificationsBucket::new::<core_env::DesktopEnv>(uid.clone(), vec![]),
                SearchHistoryBucket::new(uid.clone()),
                DismissedEventsBucket::new(uid),
            ),
            auth_link: stremio_core::models::link::Link::default(),
            data_export: stremio_core::models::data_export::DataExport::default(),
            continue_watching_preview:
                stremio_core::models::continue_watching_preview::ContinueWatchingPreview::default(),
            board: stremio_core::models::catalogs_with_extra::CatalogsWithExtra::default(),
            discover: stremio_core::models::catalog_with_filters::CatalogWithFilters::default(),
            library: stremio_core::models::library_with_filters::LibraryWithFilters::default(),
            continue_watching:
                stremio_core::models::library_with_filters::LibraryWithFilters::default(),
            search: stremio_core::models::catalogs_with_extra::CatalogsWithExtra::default(),
            local_search: stremio_core::models::local_search::LocalSearch::default(),
            calendar: stremio_core::models::calendar::Calendar::default(),
            meta_details: MetaDetails {
                selected: Some(DetailsSelected {
                    meta_path: ResourcePath {
                        resource: "meta".to_owned(),
                        r#type: "series".to_owned(),
                        id: "tmdb:999".to_owned(),
                        extra: vec![],
                    },
                    stream_path: None,
                    guess_stream: true,
                }),
                ..Default::default()
            },
            player: stremio_core::models::player::Player::default(),
            remote_addons: stremio_core::models::catalog_with_filters::CatalogWithFilters::default(),
            installed_addons:
                stremio_core::models::installed_addons_with_filters::InstalledAddonsWithFilters::default(),
            addon_details: stremio_core::models::addon_details::AddonDetails::default(),
            streaming_server,
            profiles_manager: stremio_core::models::profiles_manager::ProfilesManager::default(),
        };
        model.meta_details.meta_items.push(ResourceLoadable {
            request: ResourceRequest {
                base: url::Url::parse("https://addon.example/manifest.json").expect("valid url"),
                path: ResourcePath {
                    resource: "meta".to_owned(),
                    r#type: "series".to_owned(),
                    id: "tmdb:999".to_owned(),
                    extra: vec![],
                },
            },
            content: Some(Loadable::Ready(MetaItem {
                preview: stremio_core::types::resource::MetaItemPreview {
                    id: "tt123456".to_owned(),
                    r#type: "series".to_owned(),
                    name: "VisionQuest".to_owned(),
                    poster: None,
                    background: None,
                    logo: None,
                    description: None,
                    release_info: None,
                    runtime: None,
                    released: None,
                    poster_shape: PosterShape::default(),
                    links: vec![],
                    trailer_streams: vec![],
                    behavior_hints: MetaItemBehaviorHints::default(),
                },
                videos: vec![],
            })),
        });

        // The selected-ID record core derives `library_item` from is absent;
        // the saved record lives under the preview ID and is watched.
        assert!(model.meta_details.library_item.is_none());
        assert!(resolved_is_watched(&model));

        // Without the preview resolving to it, the same title has no saved
        // record under the selected ID and reads as unwatched.
        model.meta_details.meta_items.clear();
        assert!(!resolved_is_watched(&model));
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one fixture covers the differing-ID repair and the matching-ID path"
    )]
    #[tokio::test]
    async fn season_toggle_preserves_saved_membership_and_notifications() {
        use std::{sync::mpsc, time::Duration};

        use stremio_core::{
            models::common::ResourceLoadable,
            runtime::Runtime,
            types::{
                addon::ResourceRequest,
                content_settings::ContentSettingsBucket,
                events::DismissedEventsBucket,
                library::{LibraryBucket, LibraryItemState},
                notifications::NotificationsBucket,
                profile::Profile,
                resource::{SeriesInfo, Video},
                search_history::SearchHistoryBucket,
                server_urls::ServerUrlsBucket,
                stream_presets::StreamPresetsBucket,
                streams::StreamsBucket,
            },
        };
        use url::Url;

        use crate::ui::UiSink;

        struct ChannelSink(Mutex<mpsc::Sender<UiEvent>>);
        impl UiSink for ChannelSink {
            fn send(&self, event: UiEvent) {
                let _ = self.0.lock().expect("lock").send(event);
            }
            fn quit(&self) {}
        }

        fn episode(id: &str, season: u32, episode: u32) -> Video {
            Video {
                id: id.to_owned(),
                title: id.to_owned(),
                released: None,
                overview: None,
                thumbnail: None,
                streams: vec![],
                series_info: Some(SeriesInfo { season, episode }),
                epg_info: None,
                trailer_streams: vec![],
            }
        }

        #[expect(
            clippy::fn_params_excessive_bools,
            reason = "the three flags are the exact LibraryItem fields this fixture varies"
        )]
        fn library_item(id: &str, removed: bool, temp: bool, no_notif: bool) -> LibraryItem {
            LibraryItem {
                id: id.to_owned(),
                name: "VisionQuest".to_owned(),
                r#type: "series".to_owned(),
                poster: None,
                poster_shape: stremio_core::types::resource::PosterShape::default(),
                removed,
                temp,
                ctime: None,
                mtime: chrono::Utc::now(),
                state: LibraryItemState {
                    no_notif,
                    ..Default::default()
                },
                behavior_hints: stremio_core::types::resource::MetaItemBehaviorHints::default(),
            }
        }

        // `selected_id` is the request ID (the saved record always lives
        // under the preview ID `tt123456`), and `core_item` is the item
        // core derived `meta_details.library_item`/`watched` from (the
        // temporary item when the IDs differ, the saved record itself
        // when they match).
        fn season_runtime(
            selected_id: &str,
            core_item: LibraryItem,
        ) -> Arc<Runtime<DesktopEnv, AppModel>> {
            let videos = vec![episode("ep1", 1, 1), episode("ep2", 1, 2)];
            let saved = library_item("tt123456", false, false, true);
            let profile = Profile::default();
            let uid = profile.uid();
            let (streaming_server, _) =
                stremio_core::models::streaming_server::StreamingServer::new::<DesktopEnv>(
                    &profile,
                );
            let watched = core_item.state.watched_bitfield(&videos);
            let model = AppModel {
                ctx: stremio_core::models::ctx::Ctx::new(
                    profile,
                    LibraryBucket::new(uid.clone(), vec![saved]),
                    StreamsBucket::new(uid.clone()),
                    ContentSettingsBucket::new(uid.clone()),
                    StreamPresetsBucket::new(uid.clone()),
                    ServerUrlsBucket::new::<DesktopEnv>(uid.clone()),
                    NotificationsBucket::new::<DesktopEnv>(uid.clone(), vec![]),
                    SearchHistoryBucket::new(uid.clone()),
                    DismissedEventsBucket::new(uid),
                ),
                auth_link: stremio_core::models::link::Link::default(),
                data_export: stremio_core::models::data_export::DataExport::default(),
                continue_watching_preview:
                    stremio_core::models::continue_watching_preview::ContinueWatchingPreview::default(),
                board: stremio_core::models::catalogs_with_extra::CatalogsWithExtra::default(),
                discover:
                    stremio_core::models::catalog_with_filters::CatalogWithFilters::default(),
                library: stremio_core::models::library_with_filters::LibraryWithFilters::default(),
                continue_watching:
                    stremio_core::models::library_with_filters::LibraryWithFilters::default(),
                search: stremio_core::models::catalogs_with_extra::CatalogsWithExtra::default(),
                local_search: stremio_core::models::local_search::LocalSearch::default(),
                calendar: stremio_core::models::calendar::Calendar::default(),
                meta_details: MetaDetails {
                    selected: Some(DetailsSelected {
                        meta_path: ResourcePath {
                            resource: "meta".to_owned(),
                            r#type: "series".to_owned(),
                            id: selected_id.to_owned(),
                            extra: vec![],
                        },
                        stream_path: None,
                        guess_stream: true,
                    }),
                    library_item: Some(core_item),
                    watched: Some(watched),
                    meta_items: vec![ResourceLoadable {
                        request: ResourceRequest {
                            base: Url::parse("https://addon.example/manifest.json")
                                .expect("valid url"),
                            path: ResourcePath {
                                resource: "meta".to_owned(),
                                r#type: "series".to_owned(),
                                id: selected_id.to_owned(),
                                extra: vec![],
                            },
                        },
                        content: Some(Loadable::Ready(MetaItem {
                            preview: stremio_core::types::resource::MetaItemPreview {
                                id: "tt123456".to_owned(),
                                r#type: "series".to_owned(),
                                name: "VisionQuest".to_owned(),
                                poster: None,
                                background: None,
                                logo: None,
                                description: None,
                                release_info: None,
                                runtime: None,
                                released: None,
                                poster_shape: stremio_core::types::resource::PosterShape::default(),
                                links: vec![],
                                trailer_streams: vec![],
                                behavior_hints:
                                    stremio_core::types::resource::MetaItemBehaviorHints::default(),
                            },
                            videos,
                        })),
                    }],
                    ..Default::default()
                },
                player: stremio_core::models::player::Player::default(),
                remote_addons:
                    stremio_core::models::catalog_with_filters::CatalogWithFilters::default(),
                installed_addons:
                    stremio_core::models::installed_addons_with_filters::InstalledAddonsWithFilters::default(),
                addon_details: stremio_core::models::addon_details::AddonDetails::default(),
                streaming_server,
                profiles_manager: stremio_core::models::profiles_manager::ProfilesManager::default(),
            };
            let (runtime, rx) = Runtime::<DesktopEnv, _>::new(model, vec![], 16);
            // Keep the receiver open: the toggle's storage effects emit
            // library events and the runtime panics on a closed channel.
            std::mem::forget(rx);
            Arc::new(runtime)
        }

        async fn toggle_season(runtime: &Arc<Runtime<DesktopEnv, AppModel>>) {
            let (tx, _rx) = mpsc::channel();
            let controller = DetailsController::new(
                Arc::clone(runtime),
                NavigationController::new(0),
                UiHandle::new(ChannelSink(Mutex::new(tx))),
            );
            controller.toggle_season_watched(1);
            // The toggle dispatches from a spawned task; poll until the
            // season mark (and any repair) has landed in the model.
            for _ in 0..100 {
                tokio::time::sleep(Duration::from_millis(10)).await;
                let marked = runtime.model().is_ok_and(|model| {
                    model.ctx.library.items.get("tt123456").is_some_and(|item| {
                        let videos = vec![episode("ep1", 1, 1), episode("ep2", 1, 2)];
                        let bitfield = item.state.watched_bitfield(&videos);
                        bitfield.get_video("ep1")
                            && bitfield.get_video("ep2")
                            && !item.removed
                            && item.state.no_notif
                    })
                });
                if marked {
                    return;
                }
            }
        }

        fn assert_season_marked_saved_record(runtime: &Arc<Runtime<DesktopEnv, AppModel>>) {
            let model = runtime.model().expect("model read");
            let item = model
                .ctx
                .library
                .items
                .get("tt123456")
                .expect("saved record still present");
            let videos = vec![episode("ep1", 1, 1), episode("ep2", 1, 2)];
            let bitfield = item.state.watched_bitfield(&videos);
            assert!(bitfield.get_video("ep1"), "season episode 1 marked");
            assert!(bitfield.get_video("ep2"), "season episode 2 marked");
            assert!(!item.removed, "saved record stays in the library");
            assert!(item.state.no_notif, "notification preference preserved");
        }

        // Differing IDs: core's temporary item (removed, notifications
        // on) seeds the season mark. Without the repair the saved
        // record would be overwritten by it.
        let differing = season_runtime("tmdb:999", library_item("tt123456", true, true, false));
        toggle_season(&differing).await;
        assert_season_marked_saved_record(&differing);

        // Matching IDs: the mark applies to the saved record itself, as
        // before.
        let matching = season_runtime("tt123456", library_item("tt123456", false, false, true));
        toggle_season(&matching).await;
        assert_season_marked_saved_record(&matching);
    }
}
