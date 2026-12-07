use std::sync::{Arc, Mutex, OnceLock};

use core_env::DesktopEnv;
use stremio_core::{
    models::{
        catalog_with_filters::{CatalogWithFilters, Selected as CatalogSelected},
        common::Loadable,
    },
    runtime::{
        Runtime, RuntimeAction,
        msg::{Action, ActionCatalogWithFilters, ActionCtx, ActionLoad},
    },
    types::{addon::ExtraValue, resource::MetaItemPreview},
};

use crate::{
    app_model::{AppModel, AppModelField},
    models::{
        Fingerprint, SyncFingerprint, catalog_media_card, clear_sync_fingerprint,
        media_grid_metrics_for_width,
        pagination::{PaginationIdentity, PaginationScope, gate as pagination_gate},
        sync_fingerprint_changed,
    },
    navigation::{NavigationController, NavigationIntent},
    ui::{DiscoverFilterOptionView, DiscoverSyncView, UiEvent, UiHandle},
    ui_state::AppUiState,
};

static LAST_SYNC_STATE: OnceLock<Mutex<Option<SyncFingerprint>>> = OnceLock::new();

pub fn clear_sync_state() {
    clear_sync_fingerprint(&LAST_SYNC_STATE);
    pagination_gate().reset(PaginationScope::Discover);
}

#[derive(Clone)]
pub struct DiscoverController {
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: NavigationController,
    ui: UiHandle,
    ui_state: Arc<AppUiState>,
}

impl DiscoverController {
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
        let identity = self.runtime.model().ok().and_then(|model| {
            model
                .discover
                .selectable
                .next_page
                .as_ref()
                .and_then(|next_page| {
                    PaginationIdentity::new(
                        PaginationScope::Discover,
                        model
                            .discover
                            .selected
                            .as_ref()
                            .map(|selected| &selected.request),
                        &next_page.request,
                    )
                })
        });
        if pagination_gate().try_begin(identity) {
            self.runtime.dispatch(RuntimeAction {
                field: Some(AppModelField::Discover),
                action: Action::CatalogWithFilters(ActionCatalogWithFilters::LoadNextPage),
            });
        }
    }

    pub fn type_changed(&self, r_type: &str) {
        self.ui.emit(UiEvent::DiscoverResetScroll);
        clear_sync_state();
        let rt = Arc::clone(&self.runtime);
        let r_type = r_type.to_owned();
        tokio::spawn(async move {
            let model = rt.model().expect("model read failed");
            if let Some(selectable_type) = model
                .discover
                .selectable
                .types
                .iter()
                .find(|t| t.r#type.eq_ignore_ascii_case(&r_type))
            {
                let request = selectable_type.request.clone();
                drop(model);
                rt.dispatch(RuntimeAction {
                    field: None,
                    action: Action::Load(ActionLoad::CatalogWithFilters(Some(CatalogSelected {
                        request,
                    }))),
                });
            }
        });
    }

    pub fn catalog_changed(&self, cat_name: &str) {
        self.ui.emit(UiEvent::DiscoverResetScroll);
        clear_sync_state();
        let rt = Arc::clone(&self.runtime);
        let cat_name = cat_name.to_owned();
        tokio::spawn(async move {
            let model = rt.model().expect("model read failed");
            if let Some(selectable_cat) = model
                .discover
                .selectable
                .catalogs
                .iter()
                .find(|c| c.catalog == cat_name)
            {
                let request = selectable_cat.request.clone();
                drop(model);
                rt.dispatch(RuntimeAction {
                    field: None,
                    action: Action::Load(ActionLoad::CatalogWithFilters(Some(CatalogSelected {
                        request,
                    }))),
                });
            }
        });
    }

    pub fn genre_changed(&self, genre_val: &str) {
        self.ui.emit(UiEvent::DiscoverResetScroll);
        clear_sync_state();
        let rt = Arc::clone(&self.runtime);
        let genre_val = genre_val.to_owned();
        tokio::spawn(async move {
            let model = rt.model().expect("model read failed");
            if let Some(extra_field) = model
                .discover
                .selectable
                .extra
                .iter()
                .find(|e| e.name == "genre")
            {
                let val_opt = if genre_val == "Genre" || genre_val == "All Genres" {
                    None
                } else {
                    Some(genre_val)
                };
                if let Some(opt) = extra_field.options.iter().find(|o| o.value == val_opt) {
                    let request = opt.request.clone();
                    drop(model);
                    rt.dispatch(RuntimeAction {
                        field: None,
                        action: Action::Load(ActionLoad::CatalogWithFilters(Some(
                            CatalogSelected { request },
                        ))),
                    });
                }
            }
        });
    }

    pub fn extra_changed(&self, name: &str, value: &str) {
        self.ui.emit(UiEvent::DiscoverResetScroll);
        clear_sync_state();
        let request = self.runtime.model().ok().and_then(|model| {
            model
                .discover
                .selectable
                .extra
                .iter()
                .find(|extra| extra.name == name)
                .and_then(|extra| {
                    extra
                        .options
                        .iter()
                        .find(|option| option.value.as_deref().unwrap_or_default() == value)
                })
                .map(|option| option.request.clone())
        });
        if let Some(request) = request {
            self.runtime.dispatch(RuntimeAction {
                field: None,
                action: Action::Load(ActionLoad::CatalogWithFilters(Some(CatalogSelected {
                    request,
                }))),
            });
        }
    }

    pub fn install_selected_addon(&self) {
        let selected_base = self.runtime.model().ok().and_then(|model| {
            model
                .discover
                .selected
                .as_ref()
                .map(|selected| selected.request.base.clone())
        });
        let descriptor = selected_base.and_then(|base| {
            self.runtime.model().ok().and_then(|model| {
                model
                    .remote_addons
                    .catalog
                    .iter()
                    .filter_map(|page| page.content.as_ref().and_then(Loadable::ready))
                    .flatten()
                    .find(|addon| addon.transport_url == base)
                    .cloned()
            })
        });
        if let Some(descriptor) = descriptor {
            self.runtime.dispatch(RuntimeAction {
                field: None,
                action: Action::Ctx(ActionCtx::InstallAddon(descriptor)),
            });
        }
    }

    pub fn search_changed(&self, query: &str) {
        self.ui.emit(UiEvent::DiscoverResetScroll);
        clear_sync_state();
        let rt = Arc::clone(&self.runtime);
        let query = query.to_owned();
        tokio::spawn(async move {
            let model = rt.model().expect("model read failed");
            if query.is_empty() {
                let request = if let Some(selected) = model.discover.selected.as_ref() {
                    if !selected
                        .request
                        .path
                        .extra
                        .iter()
                        .any(|extra| extra.name == "search")
                    {
                        return;
                    }
                    let mut request = selected.request.clone();
                    request.path.extra.retain(|extra| extra.name != "search");
                    Some(request)
                } else {
                    model
                        .discover
                        .selectable
                        .types
                        .first()
                        .map(|t| t.request.clone())
                };
                drop(model);
                if let Some(request) = request {
                    rt.dispatch(RuntimeAction {
                        field: None,
                        action: Action::Load(ActionLoad::CatalogWithFilters(Some(
                            CatalogSelected { request },
                        ))),
                    });
                }
                return;
            }
            if catalog_supports_search(&model.discover, Some(&model)) {
                let mut request = model
                    .discover
                    .selected
                    .as_ref()
                    .map(|s| s.request.clone())
                    .or_else(|| {
                        model
                            .discover
                            .selectable
                            .types
                            .first()
                            .map(|t| t.request.clone())
                    });
                if let Some(ref mut request) = request {
                    request.path.extra.retain(|e| e.name != "search");
                    request.path.extra.push(ExtraValue {
                        name: "search".to_owned(),
                        value: query,
                    });
                }
                drop(model);
                if let Some(request) = request {
                    rt.dispatch(RuntimeAction {
                        field: None,
                        action: Action::Load(ActionLoad::CatalogWithFilters(Some(
                            CatalogSelected { request },
                        ))),
                    });
                }
            }
        });
    }

    pub fn select_item(&self, id: String, media_type: String, video_id: String) {
        let transition = self
            .navigation
            .dispatch(NavigationIntent::SelectDiscoverPreview {
                media_id: id.clone(),
            });
        if transition.changed {
            self.ui
                .emit(UiEvent::NavigationChanged(transition.after.clone()));
            let cached_ready = self.runtime.model().ok().is_some_and(|model| {
                if !crate::models::details::selected_details_are_ready(&model, &id) {
                    return false;
                }
                let is_in_library = model
                    .ctx
                    .library
                    .items
                    .get(&id)
                    .is_some_and(|item| !item.removed);
                crate::models::details::sync(
                    &model.meta_details,
                    is_in_library,
                    &self.navigation,
                    &self.ui,
                    crate::models::details::current_filter_revision(),
                    transition.after.revision,
                );
                true
            });
            if !cached_ready {
                crate::models::details::load_meta_details_for_video(
                    &self.runtime,
                    id,
                    Some(media_type),
                    (!video_id.is_empty()).then_some(video_id),
                );
            }
        }
    }

    pub fn activate_item(&self, id: String, media_type: String, video_id: String) {
        let details_ready =
            self.runtime.model().ok().is_some_and(|model| {
                crate::models::details::selected_details_are_ready(&model, &id)
            });
        if self.navigation.snapshot().discover_preview_id.as_deref() != Some(id.as_str()) {
            self.navigation
                .dispatch(NavigationIntent::SelectDiscoverPreview {
                    media_id: id.clone(),
                });
        }
        if !details_ready {
            crate::models::details::load_meta_details_for_video(
                &self.runtime,
                id.clone(),
                Some(media_type),
                (!video_id.is_empty()).then_some(video_id),
            );
        }
        crate::models::details::open_details_route(&self.ui, &self.runtime, &self.navigation, &id);
    }

    pub fn play_preview(&self) {
        let Some(media_id) = self.navigation.snapshot().discover_preview_id else {
            return;
        };
        crate::models::details::open_details_route(
            &self.ui,
            &self.runtime,
            &self.navigation,
            &media_id,
        );
    }

    pub fn toggle_library_preview(&self) {
        let rt = Arc::clone(&self.runtime);
        tokio::spawn(async move {
            let model = rt.model().expect("model read failed");
            if let Some(selected) = &model.meta_details.selected {
                let id = selected.meta_path.id.clone();
                let mut meta_preview = None;
                for resource in &model.meta_details.meta_items {
                    if let Some(Loadable::Ready(meta_item)) = &resource.content
                        && meta_item.preview.id == id
                    {
                        meta_preview = Some(meta_item.preview.clone());
                        break;
                    }
                }

                let is_in_library = model
                    .ctx
                    .library
                    .items
                    .get(&id)
                    .map(|item| !item.removed)
                    .unwrap_or(false);
                drop(model);

                if is_in_library {
                    rt.dispatch(RuntimeAction {
                        field: None,
                        action: Action::Ctx(ActionCtx::RemoveFromLibrary(id)),
                    });
                } else if let Some(preview) = meta_preview {
                    rt.dispatch(RuntimeAction {
                        field: None,
                        action: Action::Ctx(ActionCtx::AddToLibrary(preview)),
                    });
                }
            }
        });
    }

    #[must_use]
    pub fn ui_state(&self) -> &Arc<AppUiState> {
        &self.ui_state
    }
}

#[tracing::instrument(skip_all)]
pub fn build_sync(
    discover: &CatalogWithFilters<MetaItemPreview>,
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: &NavigationController,
    logical_width: f32,
) -> (bool, Option<DiscoverSyncView>) {
    let pagination_identity = discover
        .selectable
        .next_page
        .as_ref()
        .and_then(|next_page| {
            PaginationIdentity::new(
                PaginationScope::Discover,
                discover.selected.as_ref().map(|selected| &selected.request),
                &next_page.request,
            )
        });
    pagination_gate().observe(PaginationScope::Discover, pagination_identity);
    let has_next_page = pagination_identity.is_some();

    let estimated_count = discover
        .catalog
        .iter()
        .filter_map(|page| match &page.content {
            Some(Loadable::Ready(items)) => Some(items.len()),
            _ => None,
        })
        .sum::<usize>();

    let mut raw_items = Vec::with_capacity(estimated_count);
    for page in &discover.catalog {
        if let Some(Loadable::Ready(items)) = &page.content {
            for item in items {
                raw_items.push(item);
            }
        }
    }

    let metrics = media_grid_metrics_for_width(logical_width);
    let columns = metrics.columns.saturating_sub(2).max(4);

    let active_type_raw = discover
        .selected
        .as_ref()
        .map(|s| s.request.path.r#type.clone())
        .unwrap_or_else(|| "movie".to_owned());
    let active_type = {
        let mut value = active_type_raw;
        if let Some(first) = value.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        value
    };

    let active_catalog = discover
        .selectable
        .catalogs
        .iter()
        .find(|c| c.selected)
        .map(|c| c.catalog.clone())
        .unwrap_or_default();

    let mut active_genre = String::new();
    if let Some(genre_extra) = discover.selectable.extra.iter().find(|e| e.name == "genre") {
        for opt in &genre_extra.options {
            if opt.selected
                && let Some(val) = &opt.value
            {
                active_genre = val.clone();
            }
        }
    }

    let model_guard = runtime.model().ok();
    let supports_search = catalog_supports_search(discover, model_guard.as_deref());
    let active_search = discover
        .selected
        .as_ref()
        .and_then(|selected| {
            selected
                .request
                .path
                .extra
                .iter()
                .find(|extra| extra.name == "search")
                .map(|extra| extra.value.clone())
        })
        .unwrap_or_default();

    let (selected_addon_installed, selected_addon_name) = model_guard
        .as_deref()
        .map(|model| {
            let selected_base = discover
                .selected
                .as_ref()
                .map(|selected| &selected.request.base);
            let installed = selected_base.is_none_or(|base| {
                model
                    .ctx
                    .profile
                    .addons
                    .iter()
                    .any(|addon| &addon.transport_url == base)
            });
            let name = selected_base
                .and_then(|base| {
                    model
                        .remote_addons
                        .catalog
                        .iter()
                        .filter_map(|page| page.content.as_ref().and_then(Loadable::ready))
                        .flatten()
                        .find(|addon| &addon.transport_url == base)
                        .map(|addon| addon.manifest.name.clone())
                })
                .unwrap_or_default();
            (installed, name)
        })
        .unwrap_or((true, String::new()));
    drop(model_guard);

    let mut fingerprint = Fingerprint::new();
    fingerprint.usize(columns);
    fingerprint.bool(supports_search);
    fingerprint.str(&active_search);
    fingerprint.str(&active_type);
    fingerprint.str(&active_catalog);
    fingerprint.str(&active_genre);
    fingerprint.bool(selected_addon_installed);
    fingerprint.str(&selected_addon_name);
    for selectable_type in &discover.selectable.types {
        fingerprint.str(&selectable_type.r#type);
        fingerprint.bool(selectable_type.selected);
    }
    for catalog in &discover.selectable.catalogs {
        fingerprint.str(&catalog.catalog);
        fingerprint.bool(catalog.selected);
    }
    for extra in &discover.selectable.extra {
        fingerprint.str(&extra.name);
        fingerprint.bool(extra.is_required);
        for option in &extra.options {
            fingerprint.optional_str(option.value.as_deref());
            fingerprint.bool(option.selected);
        }
    }
    for item in &raw_items {
        fingerprint.str(&item.id);
        fingerprint.str(&item.r#type);
        fingerprint.str(&item.name);
        fingerprint.optional_str(item.poster.as_ref().map(url::Url::as_str));
        fingerprint.optional_str(item.release_info.as_deref());
        fingerprint.optional_str(item.behavior_hints.default_video_id.as_deref());
    }
    if !sync_fingerprint_changed(&LAST_SYNC_STATE, fingerprint.finish()) {
        return (has_next_page, None);
    }

    let types = discover
        .selectable
        .types
        .iter()
        .map(|t| {
            let mut value = t.r#type.clone();
            if let Some(first) = value.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            value
        })
        .collect();

    let catalogs = discover
        .selectable
        .catalogs
        .iter()
        .map(|c| c.catalog.clone())
        .collect();

    let mut genres = vec!["Genre".to_owned()];
    if let Some(genre_extra) = discover.selectable.extra.iter().find(|e| e.name == "genre") {
        for opt in &genre_extra.options {
            if let Some(val) = &opt.value {
                genres.push(val.clone());
            }
        }
    }

    let extra_options = discover
        .selectable
        .extra
        .iter()
        .filter(|extra| extra.name != "search" && extra.name != "genre")
        .flat_map(|extra| {
            let label = prettify_extra_name(&extra.name);
            extra
                .options
                .iter()
                .map(move |option| DiscoverFilterOptionView {
                    extra_name: extra.name.clone(),
                    extra_label: label.clone(),
                    value: option.value.clone().unwrap_or_default(),
                    label: option.value.as_deref().unwrap_or("All").to_owned(),
                    selected: option.selected,
                })
        })
        .collect();

    let visible_items = raw_items
        .iter()
        .map(|item| catalog_media_card(item))
        .collect();

    if navigation.snapshot().discover_preview_id.is_none()
        && let Some(first_item) = raw_items.first()
    {
        let media_id = first_item.id.clone();
        let media_type = first_item.r#type.clone();
        let video_id = first_item.behavior_hints.default_video_id.clone();
        let transition = navigation.dispatch(NavigationIntent::SelectDiscoverPreview {
            media_id: media_id.clone(),
        });
        if transition.changed {
            crate::models::details::load_meta_details_for_video(
                runtime,
                media_id,
                Some(media_type),
                video_id,
            );
        }
    }

    (
        has_next_page,
        Some(DiscoverSyncView {
            has_next_page,
            supports_search,
            active_search,
            types,
            active_type,
            catalogs,
            active_catalog,
            genres,
            active_genre,
            extra_options,
            selected_addon_installed,
            selected_addon_name,
            column_count: columns,
            items: visible_items,
        }),
    )
}

fn catalog_supports_search(
    discover: &CatalogWithFilters<MetaItemPreview>,
    model: Option<&AppModel>,
) -> bool {
    if discover
        .selectable
        .extra
        .iter()
        .any(|extra| extra.name == "search")
    {
        return true;
    }
    let Some(selected) = discover.selected.as_ref() else {
        return false;
    };
    let Some(model) = model else {
        return false;
    };
    let base = &selected.request.base;
    let cat_id = &selected.request.path.id;
    let cat_type = &selected.request.path.r#type;
    model
        .ctx
        .profile
        .addons
        .iter()
        .chain(
            model
                .remote_addons
                .catalog
                .iter()
                .filter_map(|page| page.content.as_ref().and_then(Loadable::ready))
                .flatten(),
        )
        .filter(|addon| &addon.transport_url == base)
        .flat_map(|addon| addon.manifest.catalogs.iter())
        .any(|catalog| {
            &catalog.id == cat_id
                && &catalog.r#type == cat_type
                && catalog.extra.iter().any(|extra| extra.name == "search")
        })
}

fn prettify_extra_name(name: &str) -> String {
    let mut label = name.replace(['_', '-'], " ");
    if let Some(first) = label.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    label
}
