use std::{
    collections::HashSet,
    sync::{Arc, Mutex, OnceLock},
};

use core_env::DesktopEnv;
use stremio_core::{
    models::{
        catalogs_with_extra::{CatalogsWithExtra, Selected},
        common::Loadable,
        local_search::LocalSearch,
    },
    runtime::{
        Runtime, RuntimeAction,
        msg::{Action, ActionLoad, ActionSearch},
    },
    types::addon::{Descriptor, ExtraValue},
};

use crate::{
    app_model::{AppModel, AppModelField},
    models::{
        CatalogScope, Fingerprint, SyncFingerprint, catalog_name_index,
        fingerprint_catalog_projection, project_catalog_section, queue_visible_catalog,
        spawn_catalog_visibility_loader, sync_fingerprint_changed,
    },
    navigation::{NavigationController, NavigationIntent},
    ui::{SearchResultsSyncView, SearchSuggestionView, UiEvent, UiHandle},
    ui_state::AppUiState,
};

static LAST_LOCAL_SYNC_STATE: OnceLock<Mutex<Option<SyncFingerprint>>> = OnceLock::new();
static LAST_RESULTS_SYNC_STATE: OnceLock<Mutex<Option<SyncFingerprint>>> = OnceLock::new();
const LOCAL_SEARCH_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(250);

#[derive(Clone)]
pub struct SearchController {
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: NavigationController,
    ui: UiHandle,
    ui_state: Arc<AppUiState>,
    catalog_loader: tokio::sync::mpsc::Sender<usize>,
    pending_local_search: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
}

impl_opaque_debug!(SearchController);

impl SearchController {
    #[must_use]
    pub fn new(
        runtime: Arc<Runtime<DesktopEnv, AppModel>>,
        navigation: NavigationController,
        ui: UiHandle,
        ui_state: Arc<AppUiState>,
    ) -> Self {
        let catalog_loader = spawn_catalog_visibility_loader(&runtime, CatalogScope::Search);
        Self {
            runtime,
            navigation,
            ui,
            ui_state,
            catalog_loader,
            pending_local_search: Arc::new(Mutex::new(None)),
        }
    }

    pub fn catalog_visible(&self, index: i32) {
        queue_visible_catalog(&self.catalog_loader, index);
    }

    pub fn query_edited(&self, query: &str) {
        let mut pending = self
            .pending_local_search
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(task) = pending.take() {
            task.abort();
        }
        let runtime = Arc::clone(&self.runtime);
        let query = query.trim().to_owned();
        *pending = Some(tokio::spawn(async move {
            tokio::time::sleep(LOCAL_SEARCH_DEBOUNCE).await;
            runtime.dispatch(RuntimeAction {
                field: Some(AppModelField::LocalSearch),
                action: Action::Search(ActionSearch::Search {
                    search_query: query,
                    max_results: 5,
                }),
            });
        }));
    }

    pub fn submit_search(&self, query: &str) {
        if let Some(task) = self
            .pending_local_search
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            task.abort();
        }
        let query = query.trim().to_owned();
        if query.is_empty() {
            return;
        }

        if query.starts_with("magnet:") || query.starts_with("stremio:") {
            crate::deep_link::handle_command(
                crate::single_instance::AppCommand::Open(query),
                &self.ui,
                &self.runtime,
                &self.navigation,
                &self.ui_state,
            );
            return;
        }

        if let Some(state) = LAST_LOCAL_SYNC_STATE.get() {
            *state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        }
        if let Some(state) = LAST_RESULTS_SYNC_STATE.get() {
            *state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        }
        self.ui.emit(UiEvent::SearchSubmitted {
            query: query.clone(),
        });
        let transition = self.navigation.dispatch(NavigationIntent::OpenSearch {
            query: query.clone(),
        });
        self.ui.emit(UiEvent::NavigationChanged(transition.after));

        self.runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::Search),
            action: Action::Load(ActionLoad::CatalogsWithExtra(Selected {
                r#type: None,
                extra: vec![ExtraValue {
                    name: "search".to_owned(),
                    value: query,
                }],
            })),
        });
    }

    pub fn open_item(&self, id: String, media_type: String, video_id: String) {
        self.ui.emit(UiEvent::SearchLocalSynced(Vec::new()));
        crate::models::details::open_details_route(&self.ui, &self.runtime, &self.navigation, &id);
        crate::models::details::load_meta_details_for_video(
            &self.runtime,
            id,
            Some(media_type),
            (!video_id.is_empty()).then_some(video_id),
        );
    }
}

pub fn build_local_search_sync(local_search: &LocalSearch) -> Option<Vec<SearchSuggestionView>> {
    let mut seen_queries = HashSet::with_capacity(local_search.search_results.len());
    let unique_results = local_search
        .search_results
        .iter()
        .filter(|item| seen_queries.insert(item.name.as_str()))
        .collect::<Vec<_>>();

    let mut fingerprint = Fingerprint::new();
    for item in &unique_results {
        fingerprint.str(&item.id);
        fingerprint.str(&item.r#type);
        fingerprint.str(&item.name);
        fingerprint.optional_str(item.release_info.as_deref());
        fingerprint.optional_str(item.poster.as_ref().map(url::Url::as_str));
    }
    if !sync_fingerprint_changed(&LAST_LOCAL_SYNC_STATE, fingerprint.finish()) {
        return None;
    }

    Some(
        unique_results
            .iter()
            .map(|item| SearchSuggestionView {
                id: item.id.clone(),
                media_type: item.r#type.clone(),
                title: item.name.clone(),
                release_info: item.release_info.clone().unwrap_or_default(),
                poster_url: item
                    .poster
                    .as_ref()
                    .map(url::Url::to_string)
                    .unwrap_or_default(),
                poster: crate::image_cache::get_poster_image(item.poster.as_ref()),
            })
            .collect(),
    )
}

pub fn invalidate_results_sync() {
    if let Some(state) = LAST_RESULTS_SYNC_STATE.get() {
        *state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}

pub fn build_results_sync(
    search: &CatalogsWithExtra,
    addons: &[Descriptor],
) -> Option<SearchResultsSyncView> {
    let catalog_count = search.catalogs.len();
    let loading = search.catalogs.iter().any(|catalog| {
        catalog.first().is_none_or(|page| {
            page.content
                .as_ref()
                .is_none_or(|content| matches!(content, Loadable::Loading))
        })
    });

    let mut fingerprint = Fingerprint::new();
    fingerprint.usize(catalog_count);
    fingerprint.bool(loading);
    for addon in addons {
        fingerprint.str(addon.transport_url.as_str());
        for catalog in &addon.manifest.catalogs {
            fingerprint.str(&catalog.id);
            fingerprint.str(&catalog.r#type);
            fingerprint.optional_str(catalog.name.as_deref());
        }
    }
    fingerprint_catalog_projection(&mut fingerprint, search);
    if !sync_fingerprint_changed(&LAST_RESULTS_SYNC_STATE, fingerprint.finish()) {
        return None;
    }

    let mut sections = Vec::with_capacity(search.catalogs.len());
    let catalog_names = catalog_name_index(addons);
    for (catalog_index, catalog) in search.catalogs.iter().enumerate() {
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

    Some(SearchResultsSyncView {
        catalog_count: i32::try_from(catalog_count).unwrap_or(i32::MAX),
        loading,
        sections,
    })
}
