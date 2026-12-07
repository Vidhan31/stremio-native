use std::sync::{Arc, Mutex, OnceLock};

use core_env::DesktopEnv;
use stremio_core::{
    models::library_with_filters::{
        LibraryFilter, LibraryRequest, LibraryWithFilters, Selected, Sort,
    },
    runtime::{
        Runtime, RuntimeAction,
        msg::{Action, ActionCtx, ActionLibraryWithFilters, ActionLoad},
    },
    types::streams::StreamsItemKey,
};

use crate::{
    app_model::{AppModel, AppModelField},
    models::{
        Fingerprint, SyncFingerprint, clear_sync_fingerprint, library_details_video_id,
        media_grid_metrics_for_width,
        pagination::{PaginationIdentity, PaginationScope, gate as pagination_gate},
        sync_fingerprint_changed,
    },
    navigation::NavigationController,
    ui::{LibrarySyncView, MediaCardView, UiHandle},
    ui_state::AppUiState,
};

static SEARCH_QUERY: OnceLock<Mutex<String>> = OnceLock::new();
static ACTIVE_TYPE_LABEL: OnceLock<Mutex<String>> = OnceLock::new();
static ACTIVE_SORT_LABEL: OnceLock<Mutex<String>> = OnceLock::new();
static LAST_SYNC_STATE: OnceLock<Mutex<Option<SyncFingerprint>>> = OnceLock::new();

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LibraryViewMode {
    ContinueWatching,
    FullLibrary,
}

fn get_search_query() -> &'static Mutex<String> {
    SEARCH_QUERY.get_or_init(|| Mutex::new(String::new()))
}

fn active_type_slot() -> &'static Mutex<String> {
    ACTIVE_TYPE_LABEL.get_or_init(|| Mutex::new("All".to_owned()))
}

fn active_sort_slot() -> &'static Mutex<String> {
    ACTIVE_SORT_LABEL.get_or_init(|| Mutex::new("Last Watched".to_owned()))
}

fn sort_from_label(label: &str) -> Sort {
    match label {
        "A–Z" | "A-Z" => Sort::Name,
        "Z–A" | "Z-A" => Sort::NameReverse,
        "Most Watched" => Sort::TimesWatched,
        "Watched" => Sort::Watched,
        "Not Watched" => Sort::NotWatched,
        _ => Sort::LastWatched,
    }
}

fn sort_label(sort: &Sort) -> &'static str {
    match sort {
        Sort::LastWatched => "Last Watched",
        Sort::Name => "A–Z",
        Sort::NameReverse => "Z–A",
        Sort::TimesWatched => "Most Watched",
        Sort::Watched => "Watched",
        Sort::NotWatched => "Not Watched",
    }
}

fn type_from_label(label: &str) -> Option<String> {
    match label {
        "All" => None,
        "Movies" => Some("movie".to_owned()),
        "Series" => Some("series".to_owned()),
        "Others" => Some("other".to_owned()),
        value => Some(value.to_lowercase()),
    }
}

fn type_label(value: Option<&str>) -> &'static str {
    match value {
        Some("movie") => "Movies",
        Some("series") => "Series",
        Some("other") => "Others",
        _ => "All",
    }
}

pub fn clear_sync_state() {
    clear_sync_fingerprint(&LAST_SYNC_STATE);
    pagination_gate().reset(PaginationScope::Library);
    pagination_gate().reset(PaginationScope::ContinueWatching);
}

#[derive(Clone)]
pub struct LibraryController {
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: NavigationController,
    ui: UiHandle,
    ui_state: Arc<AppUiState>,
}

impl_opaque_debug!(LibraryController);

impl LibraryController {
    #[must_use]
    pub fn new(
        runtime: Arc<Runtime<DesktopEnv, AppModel>>,
        navigation: NavigationController,
        ui: UiHandle,
        ui_state: Arc<AppUiState>,
    ) -> Self {
        Self {
            runtime,
            navigation,
            ui,
            ui_state,
        }
    }

    pub fn load_next_page(&self) {
        let continue_watching = self.ui_state.continue_watching_mode();
        let identity = self.runtime.model().ok().and_then(|model| {
            if continue_watching {
                model
                    .continue_watching
                    .selectable
                    .next_page
                    .as_ref()
                    .and_then(|next_page| {
                        PaginationIdentity::new(
                            PaginationScope::ContinueWatching,
                            model
                                .continue_watching
                                .selected
                                .as_ref()
                                .map(|selected| &selected.request),
                            &next_page.request,
                        )
                    })
            } else {
                model
                    .library
                    .selectable
                    .next_page
                    .as_ref()
                    .and_then(|next_page| {
                        PaginationIdentity::new(
                            PaginationScope::Library,
                            model
                                .library
                                .selected
                                .as_ref()
                                .map(|selected| &selected.request),
                            &next_page.request,
                        )
                    })
            }
        });
        if pagination_gate().try_begin(identity) {
            self.runtime.dispatch(RuntimeAction {
                field: Some(if continue_watching {
                    AppModelField::ContinueWatching
                } else {
                    AppModelField::Library
                }),
                action: Action::LibraryWithFilters(ActionLibraryWithFilters::LoadNextPage),
            });
        }
    }

    pub fn type_changed(&self, label: &str) {
        self.ui.emit(crate::ui::UiEvent::LibraryResetScroll);
        label.clone_into(
            &mut *active_type_slot()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        if label == "Local" {
            tokio::spawn(crate::local_library::project(self.ui.clone()));
            return;
        }
        clear_sync_state();
        let rt = Arc::clone(&self.runtime);
        let r_type = type_from_label(label);
        let sort_text = active_sort_slot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let sort = sort_from_label(&sort_text);
        let continue_watching = self.ui_state.continue_watching_mode();

        tokio::spawn(async move {
            rt.dispatch(RuntimeAction {
                field: Some(if continue_watching {
                    AppModelField::ContinueWatching
                } else {
                    AppModelField::Library
                }),
                action: Action::Load(ActionLoad::LibraryWithFilters(Selected {
                    request: LibraryRequest {
                        r#type: r_type,
                        sort,
                        page:
                            stremio_core::models::library_with_filters::LibraryRequestPage::default(
                            ),
                    },
                })),
            });
        });
    }

    pub fn sort_changed(&self, label: &str) {
        self.ui.emit(crate::ui::UiEvent::LibraryResetScroll);
        label.clone_into(
            &mut *active_sort_slot()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        let type_text = active_type_slot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let r_type = type_from_label(&type_text);
        clear_sync_state();
        let rt = Arc::clone(&self.runtime);
        let sort = sort_from_label(label);
        let continue_watching = self.ui_state.continue_watching_mode();
        tokio::spawn(async move {
            rt.dispatch(RuntimeAction {
                field: Some(if continue_watching {
                    AppModelField::ContinueWatching
                } else {
                    AppModelField::Library
                }),
                action: Action::Load(ActionLoad::LibraryWithFilters(Selected {
                    request: LibraryRequest {
                        r#type: r_type,
                        sort,
                        page:
                            stremio_core::models::library_with_filters::LibraryRequestPage::default(
                            ),
                    },
                })),
            });
        });
    }

    pub fn search_changed(&self, query: &str) {
        self.ui.emit(crate::ui::UiEvent::LibraryResetScroll);
        clear_sync_state();
        query.clone_into(
            &mut *get_search_query()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );

        if let Ok(model) = self.runtime.model() {
            let logical_width = self.ui_state.logical_width();
            let sync_view = if self.ui_state.continue_watching_mode() {
                build_sync(
                    &model.continue_watching,
                    &self.runtime,
                    LibraryViewMode::ContinueWatching,
                    logical_width,
                )
            } else {
                build_sync(
                    &model.library,
                    &self.runtime,
                    LibraryViewMode::FullLibrary,
                    logical_width,
                )
            };
            if let Some(view) = sync_view.1 {
                self.ui.emit(crate::ui::UiEvent::LibrarySynced(view));
            }
        }
    }

    pub fn select_item(&self, id: String, media_type: String, video_id: String) {
        let video_id = (!video_id.is_empty()).then_some(video_id);
        crate::models::details::open_details_route(&self.ui, &self.runtime, &self.navigation, &id);
        crate::models::details::load_meta_details_for_video(
            &self.runtime,
            id,
            Some(media_type),
            video_id,
        );
    }

    pub fn remove_item(&self, id: String) {
        self.runtime.dispatch(RuntimeAction {
            field: None,
            action: Action::Ctx(ActionCtx::RemoveFromLibrary(id)),
        });
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the value is forwarded unchanged to stremio-core's watched-state action"
    )]
    pub fn set_watched(&self, id: String, is_watched: bool) {
        self.runtime.dispatch(RuntimeAction {
            field: None,
            action: Action::Ctx(ActionCtx::LibraryItemMarkAsWatched { id, is_watched }),
        });
    }

    pub fn dismiss_item(&self, id: String) {
        self.runtime.dispatch(RuntimeAction {
            field: None,
            action: Action::Ctx(ActionCtx::RewindLibraryItem(id.clone())),
        });
        self.runtime.dispatch(RuntimeAction {
            field: None,
            action: Action::Ctx(ActionCtx::DismissNotificationItem(id)),
        });
    }

    pub fn play_item(&self, id: &str) {
        let saved_stream = self.runtime.model().ok().and_then(|model| {
            let item = model.ctx.library.items.get(id)?;
            let video_id = item.state.video_id.as_ref()?;
            model
                .ctx
                .streams
                .items
                .get(&StreamsItemKey {
                    meta_id: id.to_owned(),
                    video_id: video_id.clone(),
                })
                .cloned()
        });
        if let Some(saved_stream) = saved_stream {
            crate::deep_link::open_saved_stream(
                &self.ui,
                &self.runtime,
                &self.navigation,
                saved_stream,
            );
        }
    }
}

#[tracing::instrument(skip_all)]
#[expect(
    clippy::too_many_lines,
    reason = "library projection combines pagination, authentication, and item state into one consistent snapshot"
)]
pub fn build_sync<F: LibraryFilter>(
    library: &LibraryWithFilters<F>,
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    view_mode: LibraryViewMode,
    logical_width: f32,
) -> ((bool, bool), Option<LibrarySyncView>) {
    let continue_watching_mode = matches!(view_mode, LibraryViewMode::ContinueWatching);
    let pagination_scope = match view_mode {
        LibraryViewMode::ContinueWatching => PaginationScope::ContinueWatching,
        LibraryViewMode::FullLibrary => PaginationScope::Library,
    };
    let pagination_identity = library.selectable.next_page.as_ref().and_then(|next_page| {
        PaginationIdentity::new(
            pagination_scope,
            library.selected.as_ref().map(|selected| &selected.request),
            &next_page.request,
        )
    });
    pagination_gate().observe(pagination_scope, pagination_identity);
    let has_next_page = pagination_identity.is_some();

    let query = get_search_query()
        .lock()
        .map(|q| q.clone())
        .unwrap_or_default();
    let normalized_query = query.to_lowercase();
    let (authenticated, notification_counts, saved_stream_keys) = runtime
        .model()
        .ok()
        .map(|model| {
            let counts = model
                .ctx
                .notifications
                .items
                .iter()
                .map(|(id, items)| (id.clone(), items.len()))
                .collect::<std::collections::HashMap<_, _>>();
            let saved_stream_keys = model
                .ctx
                .streams
                .items
                .keys()
                .cloned()
                .collect::<std::collections::HashSet<_>>();
            (model.ctx.profile.auth.is_some(), counts, saved_stream_keys)
        })
        .unwrap_or_default();

    let mut raw_items = Vec::with_capacity(library.catalog.len());
    for item in &library.catalog {
        if !normalized_query.is_empty() && !item.name.to_lowercase().contains(&normalized_query) {
            continue;
        }
        raw_items.push(item);
    }
    let columns = media_grid_metrics_for_width(logical_width).columns;

    let mut fingerprint = Fingerprint::new();
    fingerprint.usize(columns);
    fingerprint.str(&normalized_query);
    fingerprint.bool(authenticated);
    fingerprint.bool(continue_watching_mode);
    if let Some(selected) = &library.selected {
        fingerprint.optional_str(selected.request.r#type.as_deref());
        fingerprint.str(sort_label(&selected.request.sort));
    }
    for item in &raw_items {
        fingerprint.str(&item.id);
        fingerprint.str(&item.r#type);
        fingerprint.optional_str(item.behavior_hints.default_video_id.as_deref());
        fingerprint.bool(item.watched());
        fingerprint.u64(item.progress().to_bits());
        fingerprint.str(&item.name);
        fingerprint.optional_str(item.poster.as_ref().map(url::Url::as_str));
        fingerprint.usize(
            notification_counts
                .get(&item.id)
                .copied()
                .unwrap_or_default(),
        );
    }
    if !sync_fingerprint_changed(&LAST_SYNC_STATE, fingerprint.finish()) {
        return ((has_next_page, authenticated), None);
    }

    let active_type = library.selected.as_ref().and_then(|selected| {
        let is_local = active_type_slot()
            .lock()
            .is_ok_and(|t| t.as_str() == "Local");
        if is_local {
            None
        } else {
            let label = type_label(selected.request.r#type.as_deref()).to_owned();
            label.clone_into(
                &mut *active_type_slot()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            Some(label)
        }
    });
    let active_sort = library.selected.as_ref().map_or_else(
        || "Last Watched".to_owned(),
        |selected| {
            let label = sort_label(&selected.request.sort).to_owned();
            label.clone_into(
                &mut *active_sort_slot()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            label
        },
    );

    let visible_items = raw_items
        .into_iter()
        .map(|item| {
            let progress = item.progress();
            MediaCardView {
                id: item.id.clone(),
                media_type: item.r#type.clone(),
                video_id: library_details_video_id(
                    item.state.video_id.as_deref(),
                    item.state.time_offset,
                    item.behavior_hints.default_video_id.as_deref(),
                    !continue_watching_mode,
                )
                .unwrap_or_default()
                .to_owned(),
                title: item.name.clone(),
                poster_url: item
                    .poster
                    .as_ref()
                    .map(url::Url::to_string)
                    .unwrap_or_default(),
                poster: crate::image_cache::get_cached_image(item.poster.as_ref()),
                description: item.r#type.clone(),
                show_checkmark: item.watched(),
                show_progress: progress > 0.0,
                progress_value: crate::models::progress_to_f32((progress / 100.0).clamp(0.0, 1.0)),
                new_videos: i32::try_from(
                    notification_counts
                        .get(&item.id)
                        .copied()
                        .unwrap_or_default()
                        .min(99),
                )
                .unwrap_or(99),
                can_play: item.state.video_id.as_ref().is_some_and(|video_id| {
                    saved_stream_keys.contains(&StreamsItemKey {
                        meta_id: item.id.clone(),
                        video_id: video_id.clone(),
                    })
                }),
            }
        })
        .collect();

    (
        (has_next_page, authenticated),
        Some(LibrarySyncView {
            has_next_page,
            authenticated,
            active_type,
            active_sort,
            column_count: columns,
            items: visible_items,
        }),
    )
}
