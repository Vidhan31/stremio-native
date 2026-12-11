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
    types::{
        addon::{Descriptor, ExtraValue},
        content_settings::{ContentSettingsBucket, ContentSettingsGroup},
    },
};

use crate::{
    app_model::{AppModel, AppModelField},
    models::{
        CatalogScope, Fingerprint, SyncFingerprint, catalog_effective_titles,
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
    local_search_execution: Arc<tokio::sync::Mutex<()>>,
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
            local_search_execution: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    pub fn catalog_visible(&self, index: i32) {
        queue_visible_catalog(&self.catalog_loader, index);
    }

    pub fn query_edited(&self, query: &str, generation: u64) {
        self.ui_state
            .set_local_search_query(query.to_owned(), generation);
        let mut pending = self
            .pending_local_search
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(task) = pending.take() {
            task.abort();
        }
        let runtime = Arc::clone(&self.runtime);
        let ui = self.ui.clone();
        let ui_state = Arc::clone(&self.ui_state);
        let local_search_execution = Arc::clone(&self.local_search_execution);
        let request_query = query.to_owned();
        let query = query.trim().to_owned();
        *pending = Some(tokio::spawn(async move {
            tokio::time::sleep(LOCAL_SEARCH_DEBOUNCE).await;
            let _ = run_if_local_search_current(
                &local_search_execution,
                &ui_state,
                &request_query,
                generation,
                || {
                    runtime.dispatch(RuntimeAction {
                        field: Some(AppModelField::LocalSearch),
                        action: Action::Search(ActionSearch::Search {
                            search_query: query,
                            max_results: 5,
                        }),
                    });
                    let Ok(model) = runtime.model() else {
                        return;
                    };
                    if !ui_state.is_local_search_current(&request_query, generation) {
                        return;
                    }
                    if let Some(suggestions) =
                        build_local_search_sync(&model.local_search, &request_query, generation)
                    {
                        ui.emit(UiEvent::SearchLocalSynced(suggestions));
                    }
                },
            )
            .await;
        }));
    }

    pub fn submit_search(&self, query: &str, generation: u64) {
        self.ui_state
            .set_local_search_query(query.to_owned(), generation);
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

    pub fn open_item(&self, id: String, media_type: String, video_id: String, generation: u64) {
        self.ui_state
            .set_local_search_query(String::new(), generation);
        if let Some(task) = self
            .pending_local_search
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            task.abort();
        }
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

async fn run_if_local_search_current<R>(
    execution_lock: &tokio::sync::Mutex<()>,
    ui_state: &AppUiState,
    query: &str,
    generation: u64,
    action: impl FnOnce() -> R,
) -> Option<R> {
    let _guard = execution_lock.lock().await;
    if !ui_state.is_local_search_current(query, generation) {
        return None;
    }
    Some(action())
}

pub fn build_local_search_sync(
    local_search: &LocalSearch,
    query: &str,
    generation: u64,
) -> Option<Vec<SearchSuggestionView>> {
    let mut seen_queries = HashSet::with_capacity(local_search.search_results.len());
    let unique_results = local_search
        .search_results
        .iter()
        .filter(|item| seen_queries.insert(item.name.as_str()))
        .collect::<Vec<_>>();

    let mut fingerprint = Fingerprint::new();
    fingerprint.str(query);
    fingerprint.u64(generation);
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
                query: query.to_owned(),
                generation,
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
    content_settings: &ContentSettingsBucket,
) -> Option<SearchResultsSyncView> {
    let catalog_count = search.catalogs.len();
    let loading = search.catalogs.iter().any(|catalog| {
        catalog.first().is_none_or(|page| {
            page.content
                .as_ref()
                .is_none_or(|content| matches!(content, Loadable::Loading))
        })
    });

    // Search-group custom titles and hidden state live only in the bucket,
    // so they are fingerprinted here to re-emit on rename/hide edits.
    let effective_titles =
        catalog_effective_titles(addons, content_settings, &ContentSettingsGroup::Search);
    let mut fingerprint = Fingerprint::new();
    fingerprint.usize(catalog_count);
    fingerprint.bool(loading);
    for addon in addons {
        fingerprint.str(addon.transport_url.as_str());
        for catalog in &addon.manifest.catalogs {
            fingerprint.str(&catalog.id);
            fingerprint.str(&catalog.r#type);
            fingerprint.optional_str(catalog.name.as_deref());
            let key = (
                addon.transport_url.to_string(),
                catalog.id.clone(),
                catalog.r#type.clone(),
            );
            fingerprint.optional_str(effective_titles.get(&key).map(String::as_str));
            fingerprint.bool(content_settings.catalog_hidden(
                &ContentSettingsGroup::Search,
                addon,
                catalog,
            ));
        }
    }
    fingerprint_catalog_projection(&mut fingerprint, search);
    if !sync_fingerprint_changed(&LAST_RESULTS_SYNC_STATE, fingerprint.finish()) {
        return None;
    }

    let mut sections = Vec::with_capacity(search.catalogs.len());
    for (catalog_index, catalog) in search.catalogs.iter().enumerate() {
        let Some(page) = catalog.first() else {
            continue;
        };
        let catalog_name = effective_titles
            .get(&(
                page.request.base.to_string(),
                page.request.path.id.clone(),
                page.request.path.r#type.clone(),
            ))
            .map_or(page.request.path.id.as_str(), String::as_str);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_projection_reflects_custom_titles_and_reemits_on_rename() {
        use stremio_core::{
            models::common::{Loadable, ResourceLoadable},
            types::{
                addon::{ResourcePath, ResourceRequest},
                content_settings::{
                    ContentSettings, ContentSettingsBucket, ContentSettingsGroup,
                    ContentSettingsKey,
                },
                resource::MetaItemPreview,
            },
        };

        use crate::models::fixture_addon;

        let addon = fixture_addon(
            "https://addon-a.example/manifest.json",
            "Addon A",
            serde_json::json!([{"id": "top", "type": "movie", "name": "Top Movies"}]),
        );
        let item: MetaItemPreview = serde_json::from_value(
            serde_json::json!({"id": "m1", "type": "movie", "name": "Movie One"}),
        )
        .expect("meta fixture");
        let search = CatalogsWithExtra {
            catalogs: vec![vec![ResourceLoadable {
                request: ResourceRequest {
                    base: addon.transport_url.clone(),
                    path: ResourcePath {
                        resource: "catalog".to_owned(),
                        r#type: "movie".to_owned(),
                        id: "top".to_owned(),
                        extra: vec![],
                    },
                },
                content: Some(Loadable::Ready(vec![item])),
            }]],
            ..Default::default()
        };
        let bucket_with_title = |title: &str| {
            let mut bucket = ContentSettingsBucket::new(None);
            bucket.items.insert(
                ContentSettingsKey::from((
                    &ContentSettingsGroup::Search,
                    &addon,
                    &addon.manifest.catalogs[0],
                )),
                ContentSettings {
                    group: ContentSettingsGroup::Search,
                    position: 0,
                    hidden: false,
                    title: Some(title.to_owned()),
                },
            );
            bucket
        };

        invalidate_results_sync();
        let first = build_results_sync(
            &search,
            std::slice::from_ref(&addon),
            &bucket_with_title("Find Mine"),
        )
        .expect("first search projection emits");
        assert_eq!(first.sections.len(), 1);
        assert_eq!(first.sections[0].title, "Find Mine – Movie");

        let renamed = build_results_sync(
            &search,
            std::slice::from_ref(&addon),
            &bucket_with_title("Renamed Finds"),
        )
        .expect("rename re-emits despite an unchanged catalog model");
        assert_eq!(renamed.sections[0].title, "Renamed Finds – Movie");

        assert!(
            build_results_sync(
                &search,
                std::slice::from_ref(&addon),
                &bucket_with_title("Renamed Finds"),
            )
            .is_none(),
            "identical projection is deduplicated"
        );
    }

    #[test]
    fn stale_search_generation_is_rejected_after_query_edit() {
        let ui_state = AppUiState::new();
        ui_state.set_local_search_query("new query".to_owned(), 4);
        assert!(ui_state.is_local_search_current("new query", 4));

        ui_state.set_local_search_query("newer query".to_owned(), 5);
        assert!(!ui_state.is_local_search_current("new query", 4));
        assert!(ui_state.is_local_search_current("newer query", 5));
    }

    #[tokio::test]
    async fn stale_search_waiting_for_execution_lock_is_not_dispatched() {
        let ui_state = Arc::new(AppUiState::new());
        ui_state.set_local_search_query("first query".to_owned(), 1);
        let execution_lock = Arc::new(tokio::sync::Mutex::new(()));
        let guard = execution_lock.lock().await;

        let task = {
            let ui_state = Arc::clone(&ui_state);
            let execution_lock = Arc::clone(&execution_lock);
            tokio::spawn(async move {
                run_if_local_search_current(
                    &execution_lock,
                    &ui_state,
                    "first query",
                    1,
                    || "dispatched",
                )
                .await
            })
        };
        ui_state.set_local_search_query("second query".to_owned(), 2);
        drop(guard);

        assert_eq!(
            task.await.expect("local search task should complete"),
            None,
            "a stale query must not dispatch after waiting for the execution lock"
        );
    }
}
