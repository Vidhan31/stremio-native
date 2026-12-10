use std::{
    collections::HashSet,
    sync::{Arc, Mutex, OnceLock},
};

use core_env::DesktopEnv;
use stremio_core::{
    constants::PROFILE_STORAGE_KEY,
    models::{
        addon_details::{AddonDetails, Selected as AddonDetailsSelected},
        catalog_with_filters::CatalogWithFilters,
        common::Loadable,
    },
    runtime::{
        Env, Runtime, RuntimeAction,
        msg::{Action, ActionCatalogWithFilters, ActionCtx, ActionLoad},
    },
    types::{
        addon::Descriptor,
        api::{APIRequest, APIResult, AddonAction, SuccessResponse, fetch_api},
    },
};
use url::Url;

use crate::{
    app_model::{AppModel, AppModelField},
    models::{
        Fingerprint, SyncFingerprint,
        pagination::{PaginationIdentity, PaginationScope, gate as pagination_gate},
        sync_fingerprint_changed,
    },
    navigation::{NavigationController, NavigationIntent},
    ui::{AddonDetailsSyncView, AddonItemView, UiEvent, UiHandle},
    ui_state::AppUiState,
};

static LAST_SYNC_STATE: OnceLock<Mutex<Option<SyncFingerprint>>> = OnceLock::new();
type PendingAddonOrder = Mutex<Option<Vec<String>>>;

static PENDING_ADDON_ORDER: OnceLock<PendingAddonOrder> = OnceLock::new();
static ADDON_REORDER_WRITER: OnceLock<tokio::sync::mpsc::UnboundedSender<AddonReorderPersistTask>> =
    OnceLock::new();
const ADDON_ORDER_STORAGE_KEY: &str = "stremio-native-addon-order";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AddonInstallation {
    Installed,
    Available,
}

pub fn clear_pending_order() {
    if let Some(pending) = PENDING_ADDON_ORDER.get() {
        *pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}

struct AddonReorderPersistTask {
    profile: stremio_core::types::profile::Profile,
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    ui: UiHandle,
    ui_state: Arc<AppUiState>,
}

fn reorder_writer() -> &'static tokio::sync::mpsc::UnboundedSender<AddonReorderPersistTask> {
    ADDON_REORDER_WRITER.get_or_init(|| {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<AddonReorderPersistTask>();
        tokio::spawn(async move {
            while let Some(task) = rx.recv().await {
                persist_addon_reorder(task).await;
            }
        });
        tx
    })
}

async fn persist_addon_reorder(task: AddonReorderPersistTask) {
    let AddonReorderPersistTask {
        profile,
        runtime,
        ui,
        ui_state,
    } = task;
    let order = profile
        .addons
        .iter()
        .map(|addon| addon.transport_url.to_string())
        .collect::<Vec<_>>();
    if let Err(error) = core_env::set_profile_storage(ADDON_ORDER_STORAGE_KEY, Some(&order)).await {
        tracing::error!(%error, "failed to persist addon order");
    }

    let Some(auth_key) = profile.auth_key().cloned() else {
        let stored_profile =
            core_env::get_profile_storage::<stremio_core::types::profile::Profile>(
                PROFILE_STORAGE_KEY,
            )
            .await;
        let mut stored_profile = match stored_profile {
            Ok(Some(stored_profile)) => stored_profile,
            Ok(None) => profile,
            Err(error) => {
                tracing::error!(%error, "failed to read the local addon profile");
                return;
            }
        };
        apply_transport_order(&mut stored_profile.addons, &order);
        if let Err(error) =
            core_env::set_profile_storage(PROFILE_STORAGE_KEY, Some(&stored_profile)).await
        {
            tracing::error!(%error, "failed to persist the local addon profile");
        }
        return;
    };
    let request = APIRequest::AddonCollectionSet {
        auth_key,
        action: AddonAction::SetAddons {
            addons: profile.addons,
        },
    };
    match fetch_api::<DesktopEnv, _, _, SuccessResponse>(&request).await {
        Ok(APIResult::Ok(_)) => {
            // Serialized behind any in-flight pull; when busy the pull is
            // queued and dispatched by the event loop on its completion.
            let claim_key = runtime
                .model()
                .ok()
                .and_then(|model| model.ctx.profile.auth_key().cloned());
            if ui_state.try_claim_standalone_addon_pull(claim_key) {
                runtime.dispatch(RuntimeAction {
                    field: None,
                    action: Action::Ctx(ActionCtx::PullAddonsFromAPI),
                });
            }
        }
        Ok(APIResult::Err(error)) => {
            tracing::error!(?error, "addon order was rejected by the API");
            ui.emit(UiEvent::ErrorMessage(
                "Could not sync the new addon order to your account.".to_owned(),
            ));
        }
        Err(error) => {
            tracing::error!(%error, "failed to sync addon order");
            ui.emit(UiEvent::ErrorMessage(
                "Could not sync the new addon order to your account.".to_owned(),
            ));
        }
    }
}

fn normalize_manifest_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("stremio://") {
        format!("https://{rest}")
    } else {
        trimmed.to_owned()
    }
}

fn move_item<T>(items: &mut Vec<T>, from: i32, to: i32) -> bool {
    let (Ok(from), Ok(to)) = (usize::try_from(from), usize::try_from(to)) else {
        return false;
    };
    if from == to || from >= items.len() || to >= items.len() {
        return false;
    }
    let item = items.remove(from);
    items.insert(to, item);
    true
}

fn apply_transport_order(addons: &mut [Descriptor], order: &[String]) -> bool {
    if addons.len() != order.len() {
        return false;
    }
    let ranks = order
        .iter()
        .enumerate()
        .map(|(index, transport_url)| (transport_url.as_str(), index))
        .collect::<std::collections::HashMap<_, _>>();
    if addons
        .iter()
        .any(|addon| !ranks.contains_key(addon.transport_url.as_str()))
    {
        return false;
    }
    addons.sort_by_key(|addon| ranks[addon.transport_url.as_str()]);
    true
}

fn ordered_installed(addons: &[Descriptor]) -> Vec<Descriptor> {
    let mut ordered = addons.to_vec();
    let pending = PENDING_ADDON_ORDER
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(order) = pending.as_ref() {
        apply_transport_order(&mut ordered, order);
    }
    ordered
}

fn hash_addon(
    fingerprint: &mut Fingerprint,
    descriptor: &Descriptor,
    installation: AddonInstallation,
) {
    fingerprint.bool(matches!(installation, AddonInstallation::Installed));
    fingerprint.str(&descriptor.manifest.id);
    fingerprint.str(&descriptor.manifest.name);
    fingerprint.u64(descriptor.manifest.version.major);
    fingerprint.u64(descriptor.manifest.version.minor);
    fingerprint.u64(descriptor.manifest.version.patch);
    fingerprint.str(descriptor.manifest.version.pre.as_str());
    fingerprint.str(descriptor.manifest.version.build.as_str());
    fingerprint.optional_str(descriptor.manifest.description.as_deref());
    fingerprint.optional_str(descriptor.manifest.logo.as_ref().map(Url::as_str));
    fingerprint.optional_str(descriptor.manifest.background.as_ref().map(Url::as_str));
    fingerprint.str(descriptor.transport_url.as_str());
    for addon_type in &descriptor.manifest.types {
        fingerprint.str(addon_type);
    }
    fingerprint.bool(descriptor.manifest.behavior_hints.configurable);
    fingerprint.bool(descriptor.manifest.behavior_hints.configuration_required);
    fingerprint.bool(descriptor.manifest.behavior_hints.adult);
    fingerprint.bool(descriptor.manifest.behavior_hints.p2p);
    fingerprint.bool(descriptor.flags.official);
    fingerprint.bool(descriptor.flags.protected);
}

fn addon_types_label(descriptor: &Descriptor) -> String {
    let types = &descriptor.manifest.types;
    match types.as_slice() {
        [] => "Other".to_owned(),
        [only] => title_case_type(only),
        many => {
            let labels = many
                .iter()
                .map(|value| title_case_type(value))
                .collect::<Vec<_>>();
            format!(
                "{} & {}",
                labels[..labels.len() - 1].join(", "),
                labels.last().expect("non-empty types")
            )
        }
    }
}

fn title_case_type(value: &str) -> String {
    match value {
        "movie" => "Movie".to_owned(),
        "series" => "Series".to_owned(),
        "channel" | "tv" => "TV Channel".to_owned(),
        "anime" => "Anime".to_owned(),
        other => {
            let mut result = other.to_owned();
            if let Some(first) = result.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            result
        }
    }
}

#[must_use]
pub fn project_addon(descriptor: &Descriptor, installation: AddonInstallation) -> AddonItemView {
    let supports = |kind: &str| {
        descriptor
            .manifest
            .types
            .iter()
            .any(|value| value.eq_ignore_ascii_case(kind))
    };
    AddonItemView {
        id: descriptor.manifest.id.clone(),
        name: descriptor.manifest.name.clone(),
        version: format!("v.{}", descriptor.manifest.version),
        description: descriptor.manifest.description.clone().unwrap_or_default(),
        logo_url: descriptor
            .manifest
            .logo
            .as_ref()
            .map(Url::to_string)
            .unwrap_or_default(),
        logo: crate::image_cache::get_poster_image(descriptor.manifest.logo.as_ref()),
        is_installed: matches!(installation, AddonInstallation::Installed),
        transport_url: descriptor.transport_url.to_string(),
        configuration_url: descriptor
            .transport_url
            .as_str()
            .replace("manifest.json", "configure"),
        types_label: addon_types_label(descriptor),
        configurable: descriptor.manifest.behavior_hints.configurable,
        configuration_required: descriptor.manifest.behavior_hints.configuration_required,
        supports_movie: supports("movie"),
        supports_series: supports("series"),
        supports_anime: supports("anime"),
        supports_tv: supports("channel") || supports("tv"),
        background_url: descriptor
            .manifest
            .background
            .as_ref()
            .map(Url::to_string)
            .unwrap_or_default(),
        background_image: crate::image_cache::get_poster_image(
            descriptor.manifest.background.as_ref(),
        ),
        adult: descriptor.manifest.behavior_hints.adult,
        p2p: descriptor.manifest.behavior_hints.p2p,
        official: descriptor.flags.official,
        protected: descriptor.flags.protected,
    }
}

#[derive(Clone)]
pub struct AddonsController {
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: NavigationController,
    ui: UiHandle,
    ui_state: Arc<AppUiState>,
}

impl_opaque_debug!(AddonsController);

impl AddonsController {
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

    /// Whether the active profile may currently mutate add-ons.
    /// Upstream gates this on `addons_locked` and the profile's
    /// `can_manage_addons` permission; the UI mirrors the same flags
    /// via `UiEvent::AddonPermissionsUpdated`.
    fn mutations_allowed(&self) -> bool {
        self.runtime.model().map_or(true, |model| {
            crate::models::profiles_manager::can_mutate_addons(
                &crate::models::profiles_manager::project_snapshot(&model),
            )
        })
    }

    pub fn load_persisted_order(&self) {
        let runtime = Arc::clone(&self.runtime);
        let ui = self.ui.clone();
        let ui_state = Arc::clone(&self.ui_state);
        tokio::spawn(async move {
            let Ok(Some(order)) =
                core_env::get_profile_storage::<Vec<String>>(ADDON_ORDER_STORAGE_KEY).await
            else {
                return;
            };
            *PENDING_ADDON_ORDER
                .get_or_init(|| Mutex::new(None))
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(order);

            let Some((remote_addons, installed)) = runtime.model().ok().map(|model| {
                (
                    model.remote_addons.clone(),
                    model.ctx.profile.addons.clone(),
                )
            }) else {
                return;
            };
            if let Some((has_next_page, items)) =
                build_sync(&remote_addons, &installed, &ui_state.addons_search_query())
            {
                ui.emit(UiEvent::AddonsSynced {
                    has_next_page,
                    items,
                });
            }
        });
    }

    pub fn load_next_page(&self) {
        let identity = self.runtime.model().ok().and_then(|model| {
            model
                .remote_addons
                .selectable
                .next_page
                .as_ref()
                .and_then(|next_page| {
                    PaginationIdentity::new(
                        PaginationScope::Addons,
                        model
                            .remote_addons
                            .selected
                            .as_ref()
                            .map(|selected| &selected.request),
                        &next_page.request,
                    )
                })
        });
        if pagination_gate().try_begin(identity) {
            self.runtime.dispatch(RuntimeAction {
                field: Some(AppModelField::RemoteAddons),
                action: Action::CatalogWithFilters(ActionCatalogWithFilters::LoadNextPage),
            });
        }
    }

    pub fn install_addon(&self, manifest_url: String) {
        if !self.mutations_allowed() {
            self.ui.emit(UiEvent::ErrorMessage(
                "This profile cannot manage add-ons.".to_owned(),
            ));
            return;
        }
        self.ui.emit(UiEvent::Loading(true));
        let rt = Arc::clone(&self.runtime);
        let ui = self.ui.clone();
        tokio::spawn(async move {
            let normalized = normalize_manifest_url(&manifest_url);
            match Url::parse(&normalized) {
                Ok(url) => {
                    let request = http::Request::get(url.as_str())
                        .body(())
                        .expect("request builder failed");
                    match DesktopEnv::fetch::<(), stremio_core::types::addon::Manifest>(request)
                        .await
                    {
                        Ok(manifest) => {
                            let descriptor = Descriptor {
                                manifest,
                                transport_url: url,
                                flags: stremio_core::types::addon::DescriptorFlags::default(),
                            };
                            rt.dispatch(RuntimeAction {
                                field: None,
                                action: Action::Ctx(ActionCtx::InstallAddon(descriptor)),
                            });
                        }
                        Err(e) => {
                            tracing::error!("Failed to fetch manifest: {:?}", e);
                            ui.emit(UiEvent::Loading(false));
                            ui.emit(UiEvent::ErrorMessage(format!(
                                "Failed to fetch manifest: {e:?}"
                            )));
                        }
                    }
                }
                Err(e) => {
                    tracing::error!("Invalid manifest URL: {:?}", e);
                    ui.emit(UiEvent::Loading(false));
                    ui.emit(UiEvent::ErrorMessage("Invalid URL format".to_owned()));
                }
            }
        });
    }

    pub fn uninstall_addon(&self, transport_url: String) {
        if !self.mutations_allowed() {
            self.ui.emit(UiEvent::ErrorMessage(
                "This profile cannot manage add-ons.".to_owned(),
            ));
            return;
        }
        self.ui.emit(UiEvent::Loading(true));
        let rt = Arc::clone(&self.runtime);
        let ui = self.ui.clone();
        tokio::spawn(async move {
            let model = rt.model().expect("model read failed");
            if let Ok(url) = Url::parse(&transport_url)
                && let Some(descriptor) = model
                    .ctx
                    .profile
                    .addons
                    .iter()
                    .find(|a| a.transport_url == url)
            {
                let descriptor = descriptor.clone();
                drop(model);
                rt.dispatch(RuntimeAction {
                    field: None,
                    action: Action::Ctx(ActionCtx::UninstallAddon(descriptor)),
                });
            } else {
                ui.emit(UiEvent::Loading(false));
            }
        });
    }

    pub fn reorder_addon(&self, from: i32, to: i32) {
        if !self.mutations_allowed() {
            tracing::debug!("ignoring addon reorder while add-on mutations are not permitted");
            return;
        }
        let Some((mut profile, remote_addons)) = self
            .runtime
            .model()
            .ok()
            .map(|model| (model.ctx.profile.clone(), model.remote_addons.clone()))
        else {
            return;
        };
        {
            let mut pending = PENDING_ADDON_ORDER
                .get_or_init(|| Mutex::new(None))
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(order) = pending.as_ref() {
                apply_transport_order(&mut profile.addons, order);
            }
            if !move_item(&mut profile.addons, from, to) {
                return;
            }
            *pending = Some(
                profile
                    .addons
                    .iter()
                    .map(|addon| addon.transport_url.to_string())
                    .collect(),
            );
        }

        if let Some((has_next_page, items)) = build_sync(
            &remote_addons,
            &profile.addons,
            &self.ui_state.addons_search_query(),
        ) {
            self.ui.emit(UiEvent::AddonsSynced {
                has_next_page,
                items,
            });
        }

        let _ = reorder_writer().send(AddonReorderPersistTask {
            profile,
            runtime: Arc::clone(&self.runtime),
            ui: self.ui.clone(),
            ui_state: Arc::clone(&self.ui_state),
        });
    }

    pub fn open_details(&self, transport_url: &str) {
        let normalized = normalize_manifest_url(transport_url);
        let Ok(transport_url) = Url::parse(&normalized) else {
            return;
        };
        self.ui_state.set_addon_details_open(true);
        self.ui
            .emit(UiEvent::AddonDetailsSynced(AddonDetailsSyncView {
                loading: true,
                error: String::new(),
                addon: None,
                configurable: false,
                configuration_required: false,
            }));
        let transition = self
            .navigation
            .dispatch(NavigationIntent::OpenAddonDetails {
                transport_url: transport_url.to_string(),
            });
        self.ui.emit(UiEvent::NavigationChanged(transition.after));
        self.runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::AddonDetails),
            action: Action::Load(ActionLoad::AddonDetails(AddonDetailsSelected {
                transport_url,
            })),
        });
    }

    pub fn close_details(&self) {
        self.ui_state.set_addon_details_open(false);
        let transition = self.navigation.dispatch(NavigationIntent::Back);
        self.ui.emit(UiEvent::NavigationChanged(transition.after));
        self.runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::AddonDetails),
            action: Action::Unload,
        });
    }

    pub fn configure_addon(configuration_url: &str) {
        let Ok(configuration_url) = Url::parse(configuration_url) else {
            tracing::warn!("refused invalid addon configuration URL");
            return;
        };
        if configuration_url.scheme() != "https"
            && configuration_url.host_str() != Some("localhost")
        {
            tracing::warn!("refused untrusted addon configuration URL");
            return;
        }
        if let Err(error) = open::that(configuration_url.as_str()) {
            tracing::error!(%error, "failed to open addon configuration");
        }
    }

    pub fn share_addon(transport_url: &str) {
        match arboard::Clipboard::new()
            .and_then(|mut clipboard| clipboard.set_text(transport_url.to_owned()))
        {
            Ok(()) => tracing::info!(%transport_url, "addon link copied to clipboard"),
            Err(error) => tracing::error!(%error, "failed to copy addon link"),
        }
    }

    pub fn share_social(platform: &str, transport_url: &str) {
        let base = match platform {
            "facebook" => "https://www.facebook.com/sharer/sharer.php",
            "x" => "https://twitter.com/intent/tweet",
            "reddit" => "https://www.reddit.com/submit",
            _ => return,
        };
        let Ok(mut share_url) = Url::parse(base) else {
            return;
        };
        share_url
            .query_pairs_mut()
            .append_pair("url", transport_url);
        if let Err(error) = open::that(share_url.as_str()) {
            tracing::warn!(%error, %platform, "failed to open addon share URL");
        }
    }

    pub fn search_changed(&self, query: &str) {
        self.ui_state.set_addons_search_query(query.to_owned());
        let Ok(model) = self.runtime.model() else {
            return;
        };
        if let Some((has_next_page, items)) = build_sync(
            &model.remote_addons,
            &model.ctx.profile.addons,
            &self.ui_state.addons_search_query(),
        ) {
            self.ui.emit(UiEvent::AddonsSynced {
                has_next_page,
                items,
            });
        }
    }
}

#[tracing::instrument(skip_all)]
pub fn build_details_sync(details: &AddonDetails) -> AddonDetailsSyncView {
    let mut loading = details.selected.is_some();
    let mut error = String::new();
    let mut descriptor = details.local_addon.as_ref();

    if let Some(remote) = details.remote_addon.as_ref() {
        match &remote.content {
            Loadable::Loading => loading = true,
            Loadable::Ready(remote_descriptor) => {
                loading = false;
                descriptor = Some(remote_descriptor);
            }
            Loadable::Err(load_error) => {
                loading = false;
                if descriptor.is_none() {
                    error = format!("Failed to load addon manifest: {load_error:?}");
                }
            }
        }
    }

    let (addon, configurable, configuration_required) = if let Some(descriptor) = descriptor {
        let installation = if details.local_addon.is_some() {
            AddonInstallation::Installed
        } else {
            AddonInstallation::Available
        };
        (
            Some(project_addon(descriptor, installation)),
            descriptor.manifest.behavior_hints.configurable,
            descriptor.manifest.behavior_hints.configuration_required,
        )
    } else {
        (None, false, false)
    };

    AddonDetailsSyncView {
        loading,
        error,
        addon,
        configurable,
        configuration_required,
    }
}

#[tracing::instrument(skip_all)]
pub fn build_sync(
    remote_addons: &CatalogWithFilters<Descriptor>,
    installed: &[Descriptor],
    raw_query: &str,
) -> Option<(bool, Vec<AddonItemView>)> {
    let installed = ordered_installed(installed);
    let pagination_identity = remote_addons
        .selectable
        .next_page
        .as_ref()
        .and_then(|next_page| {
            PaginationIdentity::new(
                PaginationScope::Addons,
                remote_addons
                    .selected
                    .as_ref()
                    .map(|selected| &selected.request),
                &next_page.request,
            )
        });
    pagination_gate().observe(PaginationScope::Addons, pagination_identity);
    let has_next_page = pagination_identity.is_some();

    let query = raw_query.trim().to_lowercase();
    let mut fingerprint = Fingerprint::new();
    fingerprint.bool(has_next_page);
    fingerprint.str(&query);
    for addon in &installed {
        hash_addon(&mut fingerprint, addon, AddonInstallation::Installed);
    }
    for page in &remote_addons.catalog {
        match &page.content {
            Some(Loadable::Ready(items)) => {
                fingerprint.u64(1);
                for addon in items {
                    hash_addon(&mut fingerprint, addon, AddonInstallation::Available);
                }
            }
            _ => fingerprint.u64(0),
        }
    }
    if !sync_fingerprint_changed(&LAST_SYNC_STATE, fingerprint.finish()) {
        return None;
    }

    let matches_query = |descriptor: &Descriptor| {
        query.is_empty()
            || descriptor.manifest.name.to_lowercase().contains(&query)
            || descriptor
                .manifest
                .description
                .as_deref()
                .unwrap_or_default()
                .to_lowercase()
                .contains(&query)
    };
    let estimated_count = installed.len()
        + remote_addons
            .catalog
            .iter()
            .filter_map(|page| match &page.content {
                Some(Loadable::Ready(items)) => Some(items.len()),
                _ => None,
            })
            .sum::<usize>();

    let mut items_out = Vec::with_capacity(estimated_count);
    let installed_urls = installed
        .iter()
        .map(|addon| addon.transport_url.as_str())
        .collect::<HashSet<_>>();

    for addon in &installed {
        if matches_query(addon) {
            items_out.push(project_addon(addon, AddonInstallation::Installed));
        }
    }

    for page in &remote_addons.catalog {
        if let Some(Loadable::Ready(items)) = &page.content {
            for addon in items {
                if matches_query(addon) && !installed_urls.contains(addon.transport_url.as_str()) {
                    items_out.push(project_addon(addon, AddonInstallation::Available));
                }
            }
        }
    }

    Some((has_next_page, items_out))
}

#[cfg(test)]
mod tests {
    use super::move_item;

    #[test]
    fn move_item_places_the_source_at_the_requested_index() {
        let mut items = vec!["one", "two", "three", "four"];

        move_item(&mut items, 0, 2);

        assert_eq!(items, vec!["two", "three", "one", "four"]);
    }

    #[test]
    fn move_item_rejects_an_out_of_bounds_target() {
        let mut items = vec![1, 2, 3];

        assert!(!move_item(&mut items, 1, 3));
    }
}
