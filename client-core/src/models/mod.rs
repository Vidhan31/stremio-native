pub mod addons;
pub mod auth;
pub mod board;
pub mod calendar;
pub mod content_settings;
pub mod details;
pub mod discover;
pub mod events;
pub mod library;
pub mod onboarding;
pub mod pagination;
pub mod profiles_manager;
pub mod search;
pub mod settings;

use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, Mutex, OnceLock},
};

use core_env::DesktopEnv;
use stremio_core::{
    models::{
        catalogs_with_extra::{Catalog, CatalogsWithExtra},
        common::{Loadable, ResourceError},
    },
    runtime::{
        Runtime, RuntimeAction,
        msg::{Action, ActionCatalogsWithExtra},
    },
    types::{
        addon::Descriptor,
        content_settings::{ContentSettingsBucket, ContentSettingsGroup},
        resource::MetaItemPreview,
    },
};

use crate::{
    app_model::{AppModel, AppModelField},
    ui::{BoardSectionView, MediaCardView},
};

const CATALOG_PREVIEW_SIZE: usize = 10;
const CATALOG_PRELOAD_ROWS: usize = 5;
const CATALOG_VISIBILITY_QUEUE_CAPACITY: usize = 32;

#[derive(Clone, Copy, Debug)]
pub enum CatalogScope {
    Board,
    Search,
}

impl CatalogScope {
    fn catalogs(self, model: &AppModel) -> &CatalogsWithExtra {
        match self {
            Self::Board => &model.board,
            Self::Search => &model.search,
        }
    }

    fn field(self) -> AppModelField {
        match self {
            Self::Board => AppModelField::Board,
            Self::Search => AppModelField::Search,
        }
    }
}

pub type SyncFingerprint = [u8; 32];

pub struct Fingerprint(blake3::Hasher);

impl_opaque_debug!(Fingerprint);

impl Default for Fingerprint {
    fn default() -> Self {
        Self::new()
    }
}

impl Fingerprint {
    #[must_use]
    pub fn new() -> Self {
        Self(blake3::Hasher::new())
    }

    pub fn str(&mut self, value: &str) {
        self.usize(value.len());
        self.0.update(value.as_bytes());
    }

    pub fn bytes(&mut self, value: &[u8]) {
        self.usize(value.len());
        self.0.update(value);
    }

    pub fn optional_str(&mut self, value: Option<&str>) {
        self.bool(value.is_some());
        if let Some(value) = value {
            self.str(value);
        }
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "this method serializes a boolean as one component of the stable fingerprint format"
    )]
    pub fn bool(&mut self, value: bool) {
        self.0.update(&[u8::from(value)]);
    }

    pub fn usize(&mut self, value: usize) {
        self.0.update(&value.to_le_bytes());
    }

    pub fn u64(&mut self, value: u64) {
        self.0.update(&value.to_le_bytes());
    }

    pub fn i64(&mut self, value: i64) {
        self.0.update(&value.to_le_bytes());
    }

    #[must_use]
    pub fn finish(self) -> SyncFingerprint {
        *self.0.finalize().as_bytes()
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "UI progress values are intentionally represented as 32-bit floats"
)]
pub(crate) fn progress_to_f32(progress: f64) -> f32 {
    progress as f32
}

pub fn sync_fingerprint_changed(
    cache: &OnceLock<Mutex<Option<SyncFingerprint>>>,
    fingerprint: SyncFingerprint,
) -> bool {
    let cache = cache.get_or_init(|| Mutex::new(None));
    let mut previous = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if previous.as_ref() == Some(&fingerprint) {
        false
    } else {
        *previous = Some(fingerprint);
        true
    }
}

pub fn clear_sync_fingerprint(cache: &OnceLock<Mutex<Option<SyncFingerprint>>>) {
    if let Some(cache) = cache.get() {
        *cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}

#[must_use]
pub fn profile_addons_fingerprint(addons: &[Descriptor]) -> SyncFingerprint {
    let mut fingerprint = Fingerprint::new();
    for addon in addons {
        fingerprint.str(addon.transport_url.as_str());
        fingerprint.str(&addon.manifest.id);
        fingerprint.str(&addon.manifest.name);
        fingerprint.optional_str(addon.manifest.description.as_deref());
        fingerprint.optional_str(addon.manifest.logo.as_ref().map(url::Url::as_str));
        fingerprint.u64(addon.manifest.version.major);
        fingerprint.u64(addon.manifest.version.minor);
        fingerprint.u64(addon.manifest.version.patch);
        fingerprint.str(addon.manifest.version.pre.as_str());
        fingerprint.str(addon.manifest.version.build.as_str());
        for addon_type in &addon.manifest.types {
            fingerprint.str(addon_type);
        }
        fingerprint.bool(addon.manifest.behavior_hints.configurable);
        fingerprint.bool(addon.manifest.behavior_hints.configuration_required);
        for catalog in &addon.manifest.catalogs {
            fingerprint.str(&catalog.id);
            fingerprint.str(&catalog.r#type);
            fingerprint.optional_str(catalog.name.as_deref());
        }
    }
    fingerprint.finish()
}

#[must_use]
pub fn profile_catalogs_fingerprint(addons: &[Descriptor]) -> SyncFingerprint {
    let mut fingerprint = Fingerprint::new();
    for addon in addons {
        fingerprint.str(addon.transport_url.as_str());
        fingerprint.str(&addon.manifest.id);
        for catalog in &addon.manifest.catalogs {
            fingerprint.str(&catalog.id);
            fingerprint.str(&catalog.r#type);
            fingerprint.optional_str(catalog.name.as_deref());
        }
    }
    fingerprint.finish()
}

#[must_use]
pub fn catalog_name_index(addons: &[Descriptor]) -> HashMap<(&str, &str, &str), &str> {
    let entry_count = addons
        .iter()
        .map(|addon| addon.manifest.catalogs.len())
        .sum();
    let mut names = HashMap::with_capacity(entry_count);
    for addon in addons {
        for catalog in &addon.manifest.catalogs {
            names.insert(
                (
                    addon.transport_url.as_str(),
                    catalog.id.as_str(),
                    catalog.r#type.as_str(),
                ),
                catalog.name.as_deref().unwrap_or(catalog.id.as_str()),
            );
        }
    }
    names
}

/// Effective catalog titles keyed by `(transport_url, catalog_id, type)`:
/// the user's non-empty custom title for `group` when set, otherwise the
/// manifest catalog name, otherwise the catalog id. Mirrors the fallback of
/// [`catalog_name_index`] so projections only change where a custom title
/// actually applies.
pub fn catalog_effective_titles(
    addons: &[Descriptor],
    content_settings: &ContentSettingsBucket,
    group: &ContentSettingsGroup,
) -> HashMap<(String, String, String), String> {
    let entry_count = addons
        .iter()
        .map(|addon| addon.manifest.catalogs.len())
        .sum();
    let mut titles = HashMap::with_capacity(entry_count);
    for addon in addons {
        for catalog in &addon.manifest.catalogs {
            let custom = content_settings
                .catalog_title(group, addon, catalog)
                .filter(|title| !title.is_empty());
            let effective = custom
                .unwrap_or_else(|| catalog.name.clone().unwrap_or_else(|| catalog.id.clone()));
            titles.insert(
                (
                    addon.transport_url.to_string(),
                    catalog.id.clone(),
                    catalog.r#type.clone(),
                ),
                effective,
            );
        }
    }
    titles
}

/// Load range covering the first visible rows, for preloading after the
/// catalog list changes membership or order (e.g. a content-settings edit
/// unhides a row that has no loaded page yet). Returns `None` when the
/// window is already loaded.
#[must_use]
pub fn initial_catalog_load_range(catalogs: &CatalogsWithExtra) -> Option<Range<usize>> {
    visible_catalog_load_range(catalogs, 0, 0)
}

/// Turns visible virtual-list rows into one coalesced, bounded Core range load.
pub fn spawn_catalog_visibility_loader(
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    scope: CatalogScope,
) -> tokio::sync::mpsc::Sender<usize> {
    let (sender, mut receiver) =
        tokio::sync::mpsc::channel::<usize>(CATALOG_VISIBILITY_QUEUE_CAPACITY);
    let runtime = Arc::clone(runtime);
    tokio::spawn(async move {
        while let Some(first_index) = receiver.recv().await {
            // Let delegates created in the same layout pass enqueue their
            // indices before draining, producing one Core range action.
            tokio::task::yield_now().await;
            let mut first_visible = first_index;
            let mut last_visible = first_index;
            while let Ok(index) = receiver.try_recv() {
                first_visible = first_visible.min(index);
                last_visible = last_visible.max(index);
            }

            let range = runtime.model().ok().and_then(|model| {
                visible_catalog_load_range(scope.catalogs(&model), first_visible, last_visible)
            });
            let Some(range) = range else {
                continue;
            };

            tracing::debug!(?scope, ?range, "loading visible addon catalog rows");
            runtime.dispatch(RuntimeAction {
                field: Some(scope.field()),
                action: Action::CatalogsWithExtra(ActionCatalogsWithExtra::LoadRange(range)),
            });
        }
    });
    sender
}

pub fn queue_visible_catalog(sender: &tokio::sync::mpsc::Sender<usize>, index: i32) {
    let Ok(index) = usize::try_from(index) else {
        return;
    };
    let _ = sender.try_send(index);
}

fn visible_catalog_load_range(
    catalogs: &CatalogsWithExtra,
    first_visible: usize,
    last_visible: usize,
) -> Option<Range<usize>> {
    catalogs.selected.as_ref()?;
    bounded_catalog_load_range(
        catalogs.catalogs.len(),
        first_visible,
        last_visible,
        |index| {
            catalogs.catalogs[index]
                .first()
                .is_none_or(|page| page.content.is_none())
        },
    )
}

fn bounded_catalog_load_range(
    catalog_count: usize,
    first_visible: usize,
    last_visible: usize,
    mut is_unloaded: impl FnMut(usize) -> bool,
) -> Option<Range<usize>> {
    if catalog_count == 0 || first_visible >= catalog_count {
        return None;
    }
    let last_visible = last_visible.max(first_visible).min(catalog_count - 1);
    let start = first_visible.saturating_sub(CATALOG_PRELOAD_ROWS);
    let end = last_visible
        .saturating_add(CATALOG_PRELOAD_ROWS)
        .min(catalog_count - 1);
    (start..=end)
        .any(&mut is_unloaded)
        .then_some(start..end.saturating_add(1))
}

pub fn fingerprint_catalog_projection(fingerprint: &mut Fingerprint, catalogs: &CatalogsWithExtra) {
    fingerprint.usize(catalogs.catalogs.len());
    for catalog in &catalogs.catalogs {
        fingerprint.usize(catalog.len());
        let mut remaining_items = CATALOG_PREVIEW_SIZE;
        for page in catalog {
            fingerprint.str(page.request.base.as_str());
            fingerprint.str(&page.request.path.r#type);
            fingerprint.str(&page.request.path.id);
            for extra in &page.request.path.extra {
                fingerprint.str(&extra.name);
                fingerprint.str(&extra.value);
            }
            match &page.content {
                None => fingerprint.u64(0),
                Some(Loadable::Loading) => fingerprint.u64(1),
                Some(Loadable::Ready(items)) => {
                    fingerprint.u64(2);
                    for item in items.iter().take(remaining_items) {
                        fingerprint.str(&item.id);
                        fingerprint.str(&item.r#type);
                        fingerprint.str(&item.name);
                        fingerprint.optional_str(item.poster.as_ref().map(url::Url::as_str));
                        fingerprint.optional_str(item.release_info.as_deref());
                        fingerprint.optional_str(item.behavior_hints.default_video_id.as_deref());
                    }
                    remaining_items =
                        remaining_items.saturating_sub(items.len().min(remaining_items));
                }
                Some(Loadable::Err(error)) => {
                    fingerprint.u64(3);
                    fingerprint.str(&error.to_string());
                }
            }
        }
    }
}

/// Projects one UI-agnostic catalog section for one Core catalog.
pub fn project_catalog_section(
    catalog_index: usize,
    catalog: &Catalog<MetaItemPreview>,
    catalog_name: &str,
) -> Option<BoardSectionView> {
    let first_page = catalog.first()?;
    let request = &first_page.request;
    let (loading, error_message, project_items) = match &first_page.content {
        None | Some(Loadable::Loading) => (true, String::new(), false),
        Some(Loadable::Ready(_)) => (false, String::new(), true),
        Some(Loadable::Err(ResourceError::EmptyContent)) => return None,
        Some(Loadable::Err(error)) => (false, error.to_string(), false),
    };

    let mut cards = Vec::with_capacity(CATALOG_PREVIEW_SIZE);
    if project_items {
        for item in catalog
            .iter()
            .filter_map(|page| page.content.as_ref().and_then(Loadable::ready))
            .flatten()
            .take(CATALOG_PREVIEW_SIZE)
        {
            cards.push(catalog_media_card(item));
        }
    }

    let mut media_type = request.path.r#type.clone();
    if let Some(first) = media_type.get_mut(0..1) {
        first.make_ascii_uppercase();
    }

    let poster_shape = catalog
        .iter()
        .filter_map(|page| page.content.as_ref().and_then(Loadable::ready))
        .flatten()
        .next()
        .map_or("poster", |item| match item.poster_shape {
            stremio_core::types::resource::PosterShape::Landscape => "landscape",
            stremio_core::types::resource::PosterShape::Square => "square",
            stremio_core::types::resource::PosterShape::Poster => "poster",
        });

    Some(BoardSectionView {
        title: format!("{catalog_name} – {media_type}"),
        r_type: request.path.r#type.clone(),
        catalog_id: request.path.id.clone(),
        addon_base: request.base.to_string(),
        catalog_index: i32::try_from(catalog_index).unwrap_or(i32::MAX),
        loading,
        error_message,
        items: cards,
        is_continue_watching: false,
        poster_shape: poster_shape.to_owned(),
    })
}

#[must_use]
pub fn catalog_media_card(item: &MetaItemPreview) -> MediaCardView {
    MediaCardView {
        id: item.id.clone(),
        media_type: item.r#type.clone(),
        video_id: item
            .behavior_hints
            .default_video_id
            .clone()
            .unwrap_or_default(),
        title: item.name.clone(),
        poster_url: item
            .poster
            .as_ref()
            .map(url::Url::to_string)
            .unwrap_or_default(),
        poster: crate::image_cache::get_cached_image(item.poster.as_ref()),
        description: item.release_info.clone().unwrap_or_default(),
        show_checkmark: false,
        show_progress: false,
        progress_value: 0.0,
        new_videos: 0,
        can_play: false,
    }
}

/// Reproduce `LibraryItemDeepLinks` plus the web client's `detailsVideosFirst`
/// choice without allocating deep-link strings.
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "videos_first is a single upstream-compatible preference flag"
)]
pub fn library_details_video_id<'a>(
    state_video_id: Option<&'a str>,
    time_offset: u64,
    default_video_id: Option<&'a str>,
    videos_first: bool,
) -> Option<&'a str> {
    if videos_first {
        default_video_id
    } else {
        state_video_id
            .filter(|_| time_offset > 0)
            .or(default_video_id)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MediaGridMetrics {
    pub columns: usize,
}

/// Computes the responsive media-grid column count for a window logical width.
#[must_use]
pub fn media_grid_metrics_for_width(logical_width: f32) -> MediaGridMetrics {
    let provisional_unit = if logical_width > 2800.0 {
        18.0
    } else if logical_width > 2200.0 {
        16.0
    } else if logical_width > 1600.0 {
        15.0
    } else {
        14.0
    };
    let provisional_page_width = logical_width - 6.0 * provisional_unit;
    let unit = if provisional_page_width > 2700.0 {
        18.0
    } else if provisional_page_width > 2100.0 {
        16.0
    } else if provisional_page_width > 1500.0 {
        15.0
    } else {
        14.0
    };
    let page_width = (logical_width - 6.0 * unit).max(1.0);
    let columns = if page_width > 2100.0 {
        9
    } else if page_width > 1500.0 {
        8
    } else if page_width > 1200.0 {
        7
    } else if page_width > 900.0 {
        6
    } else {
        4
    };
    MediaGridMetrics { columns }
}

/// Chunks an owned vector into rows of `chunk_size` without cloning elements.
pub fn chunk_vector_owned<T>(items: Vec<T>, chunk_size: usize) -> Vec<Vec<T>> {
    if items.is_empty() {
        return Vec::new();
    }
    let chunk_size = chunk_size.max(1);
    let mut rows = Vec::with_capacity(items.len().div_ceil(chunk_size));
    let mut iter = items.into_iter();
    loop {
        let chunk: Vec<T> = iter.by_ref().take(chunk_size).collect();
        if chunk.is_empty() {
            break;
        }
        rows.push(chunk);
    }
    rows
}

#[cfg(test)]
#[expect(
    clippy::needless_pass_by_value,
    reason = "test call sites pass owned json! values directly into the fixture manifest"
)]
pub(crate) fn fixture_addon(
    transport_url: &str,
    name: &str,
    catalogs: serde_json::Value,
) -> Descriptor {
    serde_json::from_value(serde_json::json!({
        "transportUrl": transport_url,
        "manifest": {
            "id": "fixture-addon",
            "version": "0.0.1",
            "name": name,
            "types": ["movie"],
            "resources": ["catalog", "meta", "stream"],
            "catalogs": catalogs,
        }
    }))
    .expect("addon fixture")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_catalog_load_range_preloads_around_visible_rows() {
        let unloaded = [
            false, false, false, false, false, false, false, true, false, false,
        ];

        let range = bounded_catalog_load_range(unloaded.len(), 4, 4, |index| unloaded[index]);

        assert_eq!(range, Some(0..10));
    }

    #[test]
    fn initial_catalog_load_range_covers_unloaded_top_rows_only() {
        use stremio_core::{
            models::{
                catalogs_with_extra::Selected,
                common::{Loadable, ResourceLoadable},
            },
            types::{
                addon::{ResourcePath, ResourceRequest},
                resource::MetaItemPreview,
            },
        };

        type PageContent =
            Option<Loadable<Vec<MetaItemPreview>, stremio_core::models::common::ResourceError>>;
        let page = |content: PageContent| ResourceLoadable {
            request: ResourceRequest {
                base: url::Url::parse("https://addon-a.example/manifest.json").expect("valid url"),
                path: ResourcePath {
                    resource: "catalog".to_owned(),
                    r#type: "movie".to_owned(),
                    id: "top".to_owned(),
                    extra: vec![],
                },
            },
            content,
        };
        let catalogs = |contents: Vec<PageContent>| CatalogsWithExtra {
            selected: Some(Selected {
                r#type: None,
                extra: vec![],
            }),
            catalogs: contents
                .into_iter()
                .map(|content| vec![page(content)])
                .collect(),
            ..Default::default()
        };

        // 20 rows, none loaded (the state after unhiding rows until now
        // hidden): the top preload window is requested.
        let unloaded = catalogs(vec![None; 20]);
        assert_eq!(initial_catalog_load_range(&unloaded), Some(0..6));

        // Everything already loaded: no range, no redundant fetch.
        let loaded = catalogs(vec![
            Some(Loadable::Ready(Vec::<MetaItemPreview>::new()));
            20
        ]);
        assert_eq!(initial_catalog_load_range(&loaded), None);

        // No board selection: never load.
        let mut unselected = catalogs(vec![None; 3]);
        unselected.selected = None;
        assert_eq!(initial_catalog_load_range(&unselected), None);
    }

    #[test]
    fn bounded_catalog_load_range_skips_an_already_loaded_window() {
        let range = bounded_catalog_load_range(50, 20, 24, |_| false);

        assert_eq!(range, None);
    }

    #[test]
    fn catalog_media_card_preserves_addon_item_details_identity() {
        let item: MetaItemPreview = serde_json::from_value(serde_json::json!({
            "id": "addon-series-id",
            "type": "series",
            "name": "Addon series",
            "behaviorHints": {
                "defaultVideoId": "addon-episode-id"
            }
        }))
        .expect("valid metadata preview");

        let card = catalog_media_card(&item);

        assert_eq!(
            (card.media_type, card.video_id),
            ("series".to_owned(), "addon-episode-id".to_owned())
        );
    }

    #[test]
    fn regular_library_navigation_prefers_metadata_unless_core_has_a_default_video() {
        assert_eq!(
            library_details_video_id(Some("resume-video"), 5_000, None, true),
            None
        );
        assert_eq!(
            library_details_video_id(Some("resume-video"), 5_000, Some("default-video"), true),
            Some("default-video")
        );
    }

    #[test]
    fn continue_watching_navigation_prefers_progress_then_default_video() {
        assert_eq!(
            library_details_video_id(Some("resume-video"), 5_000, Some("default-video"), false),
            Some("resume-video")
        );
        assert_eq!(
            library_details_video_id(Some("stale-video"), 0, Some("default-video"), false),
            Some("default-video")
        );
    }
}
