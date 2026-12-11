use stremio_core::{
    Model,
    models::{
        addon_details::AddonDetails,
        calendar::Calendar,
        catalog_with_filters::CatalogWithFilters,
        catalogs_with_extra::CatalogsWithExtra,
        continue_watching_preview::ContinueWatchingPreview,
        ctx::Ctx,
        data_export::DataExport,
        installed_addons_with_filters::InstalledAddonsWithFilters,
        library_with_filters::{ContinueWatchingFilter, LibraryWithFilters, NotRemovedFilter},
        link::Link,
        local_search::LocalSearch,
        meta_details::MetaDetails,
        player::Player,
        profiles_manager::ProfilesManager,
        streaming_server::StreamingServer,
    },
    types::{addon::Descriptor, api::LinkAuthKey, resource::MetaItemPreview},
};

use core_env::DesktopEnv;

#[derive(Model, Clone)]
#[model(DesktopEnv)]
pub struct AppModel {
    pub ctx: Ctx,
    pub auth_link: Link<LinkAuthKey>,
    pub data_export: DataExport,
    pub continue_watching_preview: ContinueWatchingPreview,
    pub board: CatalogsWithExtra,
    pub discover: CatalogWithFilters<MetaItemPreview>,
    pub library: LibraryWithFilters<NotRemovedFilter>,
    pub continue_watching: LibraryWithFilters<ContinueWatchingFilter>,
    pub search: CatalogsWithExtra,
    pub local_search: LocalSearch,
    pub calendar: Calendar,
    pub meta_details: MetaDetails,
    pub player: Player,
    pub remote_addons: CatalogWithFilters<Descriptor>,
    pub installed_addons: InstalledAddonsWithFilters,
    pub addon_details: AddonDetails,
    pub streaming_server: StreamingServer,
    pub profiles_manager: ProfilesManager,
}

impl_opaque_debug!(AppModel);

#[cfg(test)]
pub(crate) fn test_model(
    profile: stremio_core::types::profile::Profile,
    content_settings: stremio_core::types::content_settings::ContentSettingsBucket,
) -> AppModel {
    use stremio_core::types::{
        events::DismissedEventsBucket, library::LibraryBucket, notifications::NotificationsBucket,
        search_history::SearchHistoryBucket, server_urls::ServerUrlsBucket,
        stream_presets::StreamPresetsBucket, streams::StreamsBucket,
    };

    let (streaming_server, _) = StreamingServer::new::<DesktopEnv>(&profile);
    let uid = profile.uid();
    AppModel {
        ctx: Ctx::new(
            profile,
            LibraryBucket::new(uid.clone(), vec![]),
            StreamsBucket::new(uid.clone()),
            content_settings,
            StreamPresetsBucket::new(uid.clone()),
            ServerUrlsBucket::new::<DesktopEnv>(uid.clone()),
            NotificationsBucket::new::<DesktopEnv>(uid.clone(), vec![]),
            SearchHistoryBucket::new(uid.clone()),
            DismissedEventsBucket::new(uid),
        ),
        auth_link: stremio_core::models::link::Link::default(),
        data_export: DataExport::default(),
        continue_watching_preview: ContinueWatchingPreview::default(),
        board: CatalogsWithExtra::default(),
        discover: CatalogWithFilters::default(),
        library: LibraryWithFilters::default(),
        continue_watching: LibraryWithFilters::default(),
        search: CatalogsWithExtra::default(),
        local_search: LocalSearch::default(),
        calendar: Calendar::default(),
        meta_details: MetaDetails::default(),
        player: Player::default(),
        remote_addons: CatalogWithFilters::default(),
        installed_addons: InstalledAddonsWithFilters::default(),
        addon_details: AddonDetails::default(),
        streaming_server,
        profiles_manager: ProfilesManager::default(),
    }
}

pub fn format_rate(bytes_per_second: f64) -> String {
    const KIB: f64 = 1_024.0;
    const MIB: f64 = KIB * 1_024.0;
    if bytes_per_second >= MIB {
        format!("{:.1} MiB/s", bytes_per_second / MIB)
    } else {
        format!("{:.0} KiB/s", bytes_per_second.max(0.0) / KIB)
    }
}
