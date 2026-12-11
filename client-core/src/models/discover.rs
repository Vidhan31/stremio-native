use std::{
    collections::HashSet,
    sync::{Arc, Mutex, OnceLock},
};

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
    types::{
        addon::{ExtraValue, ResourceRequest},
        resource::{MetaItemPreview, PosterShape},
    },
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

impl_opaque_debug!(DiscoverController);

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

    fn reset_for_filter_change(&self) {
        self.ui.emit(UiEvent::DiscoverResetScroll);
        clear_sync_state();
        let transition = self
            .navigation
            .dispatch(NavigationIntent::ClearDiscoverPreview);
        if transition.changed {
            self.ui.emit(UiEvent::NavigationChanged(transition.after));
        }
    }

    fn dispatch_catalog_selection(&self, request: ResourceRequest) {
        self.runtime.dispatch(RuntimeAction {
            field: None,
            action: Action::Load(ActionLoad::CatalogWithFilters(Some(CatalogSelected {
                request,
            }))),
        });
    }

    pub fn type_changed(&self, r_type: &str) {
        self.reset_for_filter_change();
        let request = self.runtime.model().ok().and_then(|model| {
            model
                .discover
                .selectable
                .types
                .iter()
                .find(|t| t.r#type.eq_ignore_ascii_case(r_type))
                .map(|t| t.request.clone())
        });
        if let Some(request) = request {
            self.dispatch_catalog_selection(request);
        }
    }

    pub fn catalog_changed(&self, cat_name: &str) {
        self.reset_for_filter_change();
        let request = self.runtime.model().ok().and_then(|model| {
            model
                .discover
                .selectable
                .catalogs
                .iter()
                .find(|c| c.catalog == cat_name)
                .map(|c| c.request.clone())
        });
        if let Some(request) = request {
            self.dispatch_catalog_selection(request);
        }
    }

    pub fn catalog_changed_at(&self, index: usize) {
        self.reset_for_filter_change();
        let request = self.runtime.model().ok().and_then(|model| {
            model
                .discover
                .selectable
                .catalogs
                .get(index)
                .map(|c| c.request.clone())
        });
        if let Some(request) = request {
            self.dispatch_catalog_selection(request);
        }
    }

    pub fn genre_changed(&self, genre_val: &str) {
        self.reset_for_filter_change();
        let request = self.runtime.model().ok().and_then(|model| {
            let extra_field = model
                .discover
                .selectable
                .extra
                .iter()
                .find(|e| e.name == "genre")?;
            let val_opt =
                (genre_val != "Genre" && genre_val != "All Genres" && !genre_val.is_empty())
                    .then(|| genre_val.to_owned());
            extra_field
                .options
                .iter()
                .find(|o| o.value == val_opt)
                .map(|o| o.request.clone())
        });
        if let Some(request) = request {
            self.dispatch_catalog_selection(request);
        }
    }

    pub fn extra_changed(&self, name: &str, value: &str) {
        self.reset_for_filter_change();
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
            self.dispatch_catalog_selection(request);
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
        let request = self.runtime.model().ok().and_then(|model| {
            if query.is_empty() {
                if let Some(selected) = model.discover.selected.as_ref() {
                    if !selected
                        .request
                        .path
                        .extra
                        .iter()
                        .any(|extra| extra.name == "search")
                    {
                        return None;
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
                }
            } else if catalog_supports_search(&model.discover, Some(&model)) {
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
                    })?;
                request.path.extra.retain(|e| e.name != "search");
                request.path.extra.push(ExtraValue {
                    name: "search".to_owned(),
                    value: query.to_owned(),
                });
                Some(request)
            } else {
                None
            }
        });
        if !should_reset_after_search_change(query, request.as_ref()) {
            return;
        }
        self.reset_for_filter_change();
        if let Some(request) = request {
            self.dispatch_catalog_selection(request);
        }
    }

    pub fn select_item(&self, id: String, media_type: String, video_id: String) {
        if self.navigation.snapshot().discover_preview_id.as_deref() == Some(id.as_str()) {
            self.activate_item(id, media_type, video_id);
            return;
        }
        let transition = self
            .navigation
            .dispatch(NavigationIntent::SelectDiscoverPreview {
                media_id: id.clone(),
            });
        if transition.changed {
            self.ui
                .emit(UiEvent::NavigationChanged(transition.after.clone()));
            let cached_ready = self.runtime.model().is_ok_and(|model| {
                if !crate::models::details::selected_details_are_ready(&model, &id) {
                    return false;
                }
                let membership = crate::models::details::resolved_library_membership(&model, &id);
                crate::models::details::sync(
                    &model.meta_details,
                    &membership,
                    &self.navigation,
                    &self.ui,
                    crate::models::details::current_filter_revision(),
                    transition.after.revision,
                    model.ctx.profile.auth.is_some(),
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
        let details_ready = self
            .runtime
            .model()
            .is_ok_and(|model| crate::models::details::selected_details_are_ready(&model, &id));
        crate::models::details::open_details_route(&self.ui, &self.runtime, &self.navigation, &id);
        if !details_ready {
            crate::models::details::load_meta_details_for_video(
                &self.runtime,
                id,
                Some(media_type),
                (!video_id.is_empty()).then_some(video_id),
            );
        }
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
        self.toggle_library_preview_for("");
    }

    /// Toggles the preview the UI actually rendered. `rendered_id` is the
    /// ID shown in the preview pane at click time; when it is empty the
    /// navigation snapshot supplies the displayed preview, as before.
    pub fn toggle_library_preview_for(&self, rendered_id: &str) {
        // Capture the displayed preview and route revision at click time:
        // the spawned task must not act on a different title if the
        // selection moves before it runs.
        let snapshot = self.navigation.snapshot();
        let displayed_id = if rendered_id.is_empty() {
            let Some(displayed_id) = snapshot.discover_preview_id else {
                return;
            };
            displayed_id
        } else {
            rendered_id.to_owned()
        };
        let route_revision = snapshot.revision;
        let rt = Arc::clone(&self.runtime);
        let navigation = self.navigation.clone();
        tokio::spawn(async move {
            let current = navigation.snapshot();
            if current.revision != route_revision
                || current.discover_preview_id.as_deref() != Some(displayed_id.as_str())
            {
                return;
            }
            let model = rt.model().expect("model read failed");
            if let Some(selected) = &model.meta_details.selected
                && selected.meta_path.id == displayed_id
            {
                let selected_id = selected.meta_path.id.clone();
                // Only a ready item that resolved for the displayed
                // selection may drive the toggle, using the same
                // resolution as the library-button projection: an exact
                // preview-ID match first, then a request-path-ID match.
                // A single-pass OR could let an earlier path-only match
                // (a different preview) win over a later exact match,
                // and an any-item fallback could still hold the
                // previously displayed title and toggle that instead.
                let meta_preview = crate::models::details::find_ready_meta_item_for_selected(
                    &model.meta_details.meta_items,
                    &selected_id,
                )
                .map(|item| item.preview.clone());
                // Match full Details: membership and removal use the resolved
                // preview's library ID, falling back to the selected ID when
                // no preview metadata is ready yet.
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
            }
        });
    }

    #[must_use]
    pub fn ui_state(&self) -> &Arc<AppUiState> {
        &self.ui_state
    }
}

#[tracing::instrument(skip_all)]
#[expect(
    clippy::too_many_lines,
    reason = "this projects the selected catalog, filters, and pagination as one consistent discover snapshot"
)]
pub fn build_sync(
    discover: &CatalogWithFilters<MetaItemPreview>,
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: &NavigationController,
    ui: &UiHandle,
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

    let first_page = discover.catalog.first();
    let is_epg_guide = discover
        .selectable
        .catalogs
        .iter()
        .any(|catalog| catalog.selected && catalog.is_epg_guide);
    let loading = discover.selected.is_some()
        && !is_epg_guide
        && matches!(
            first_page.and_then(|page| page.content.as_ref()),
            None | Some(Loadable::Loading)
        );
    let loading_next_page = discover.catalog.len() > 1
        && discover
            .catalog
            .last()
            .is_some_and(|page| matches!(page.content.as_ref(), None | Some(Loadable::Loading)));
    let error_message = match first_page.and_then(|page| page.content.as_ref()) {
        Some(Loadable::Err(error)) => error.to_string(),
        _ => String::new(),
    };

    let estimated_count = discover
        .catalog
        .iter()
        .filter_map(|page| match &page.content {
            Some(Loadable::Ready(items)) => Some(items.len()),
            _ => None,
        })
        .sum::<usize>();

    let mut raw_items = Vec::with_capacity(estimated_count);
    let mut seen_ids = HashSet::with_capacity(estimated_count);
    for page in &discover.catalog {
        if let Some(Loadable::Ready(items)) = &page.content {
            for item in items {
                if seen_ids.insert(item.id.as_str()) {
                    raw_items.push(item);
                }
            }
        }
    }

    let metrics = media_grid_metrics_for_width(logical_width);
    let columns = metrics.columns.saturating_sub(2).max(4);
    let poster_shape = raw_items
        .first()
        .map_or("poster", |item| match item.poster_shape {
            PosterShape::Landscape => "landscape",
            PosterShape::Square => "square",
            PosterShape::Poster => "poster",
        })
        .to_owned();

    let active_type_raw = discover
        .selected
        .as_ref()
        .map_or_else(|| "movie".to_owned(), |s| s.request.path.r#type.clone());
    let active_type = {
        let mut value = active_type_raw;
        if let Some(first) = value.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        value
    };

    let active_catalog_index = discover
        .selectable
        .catalogs
        .iter()
        .position(|c| c.selected)
        .and_then(|idx| i32::try_from(idx).ok())
        .unwrap_or(-1);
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
                val.clone_into(&mut active_genre);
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

    let (selected_addon_installed, selected_addon_name) =
        model_guard
            .as_deref()
            .map_or((true, String::new()), |model| {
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
            });
    let watched_flags: Vec<bool> = raw_items
        .iter()
        .map(|item| {
            model_guard
                .as_deref()
                .and_then(|model| model.ctx.library.items.get(&item.id))
                .is_some_and(stremio_core::types::library::LibraryItem::watched)
        })
        .collect();
    drop(model_guard);

    let mut fingerprint = Fingerprint::new();
    fingerprint.usize(columns);
    fingerprint.bool(loading);
    fingerprint.bool(loading_next_page);
    fingerprint.str(&error_message);
    fingerprint.str(&poster_shape);
    fingerprint.bool(supports_search);
    fingerprint.str(&active_search);
    fingerprint.str(&active_type);
    fingerprint.str(&active_catalog);
    fingerprint.u64(u64::try_from(active_catalog_index).unwrap_or(u64::MAX));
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
    for (item, &watched) in raw_items.iter().zip(&watched_flags) {
        fingerprint.str(&item.id);
        fingerprint.str(&item.r#type);
        fingerprint.str(&item.name);
        fingerprint.optional_str(item.poster.as_ref().map(url::Url::as_str));
        fingerprint.optional_str(item.release_info.as_deref());
        fingerprint.optional_str(item.behavior_hints.default_video_id.as_deref());
        fingerprint.bool(watched);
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

    let mut genres = Vec::new();
    if let Some(genre_extra) = discover.selectable.extra.iter().find(|e| e.name == "genre") {
        if genre_extra.options.iter().any(|opt| opt.value.is_none()) {
            genres.push("Genre".to_owned());
        }
        for opt in &genre_extra.options {
            if let Some(val) = &opt.value {
                genres.push(val.clone());
            }
        }
    } else {
        genres.push("Genre".to_owned());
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
        .zip(&watched_flags)
        .map(|(item, &watched)| {
            let mut card = catalog_media_card(item);
            card.show_checkmark = watched;
            card
        })
        .collect();

    let current_preview = navigation.snapshot().discover_preview_id;
    let preview_missing = current_preview
        .as_deref()
        .is_none_or(|id| !raw_items.iter().any(|item| item.id == id));
    if preview_missing && let Some(first_item) = raw_items.first() {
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
            ui.emit(UiEvent::NavigationChanged(transition.after));
        }
    }

    (
        has_next_page,
        Some(DiscoverSyncView {
            loading,
            loading_next_page,
            error_message,
            has_next_page,
            supports_search,
            active_search,
            types,
            active_type,
            catalogs,
            active_catalog,
            active_catalog_index,
            genres,
            active_genre,
            extra_options,
            selected_addon_installed,
            selected_addon_name,
            poster_shape,
            column_count: columns,
            items: visible_items,
        }),
    )
}

fn should_reset_after_search_change(
    query: &str,
    replacement_request: Option<&ResourceRequest>,
) -> bool {
    !query.is_empty() || replacement_request.is_some()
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

#[cfg(test)]
mod tests {
    use super::should_reset_after_search_change;
    use stremio_core::types::addon::{ResourcePath, ResourceRequest};

    #[test]
    fn clearing_an_unsubmitted_search_keeps_the_current_preview() {
        assert!(!should_reset_after_search_change("", None));
        assert!(should_reset_after_search_change("dune", None));

        let replacement_request = ResourceRequest {
            base: url::Url::parse("https://example.com").expect("valid test URL"),
            path: ResourcePath {
                resource: "catalog".to_owned(),
                r#type: "movie".to_owned(),
                id: "popular".to_owned(),
                extra: vec![],
            },
        };
        assert!(should_reset_after_search_change(
            "",
            Some(&replacement_request)
        ));
    }
}
