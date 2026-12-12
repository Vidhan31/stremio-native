use std::sync::{Arc, Mutex, Weak};

use client_core::{
    navigation::{DetailsPresentation, NavigationSnapshot, Route},
    ui::{
        AddonDetailsSyncView, AddonItemView, BoardSectionView, BoardSyncView, CalendarCellView,
        CalendarMediaItemView, CalendarRowView, CalendarSyncView, ContentSettingsItemView,
        ContentSettingsSyncView, DetailsSyncView, DetailsUserRatingView, DiscoverSyncView,
        EpisodeItemView, LibrarySyncView, MediaCardView, PlayerOpeningView, SearchResultsSyncView,
        SearchSuggestionView, SettingsSyncView, StreamLinkView, UiEvent,
    },
    ui_state::AppUiState,
};

use crate::bridge_impl::{ActiveControllers, ffi};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum AuthPresence {
    Authenticated,
    Guest,
    SignedOut,
}

pub(crate) fn to_navigation_state(snapshot: &NavigationSnapshot) -> ffi::NavigationStateData {
    let search_query = snapshot
        .routes
        .iter()
        .rev()
        .find_map(|route| match route {
            Route::Search { query } => Some(query.clone()),
            _ => None,
        })
        .unwrap_or_default();
    let details_media_id = snapshot
        .routes
        .iter()
        .rev()
        .find_map(|route| match route {
            Route::Details { media_id } => Some(media_id.clone()),
            _ => None,
        })
        .unwrap_or_default();

    ffi::NavigationStateData {
        active_tab: snapshot.active_tab_index(),
        show_details: snapshot.show_details(),
        show_player: snapshot.show_player(),
        show_addon_details: snapshot.show_addon_details(),
        can_go_back: snapshot.can_go_back(),
        can_go_forward: snapshot.can_go_forward,
        search_query,
        discover_preview_id: snapshot.discover_preview_id.clone().unwrap_or_default(),
        details_media_id,
        revision: snapshot.revision,
    }
}

pub(crate) fn to_media_card(card: &MediaCardView) -> ffi::MediaCardData {
    ffi::MediaCardData {
        id: card.id.clone(),
        media_type: card.media_type.clone(),
        video_id: card.video_id.clone(),
        title: card.title.clone(),
        poster_url: card.poster_url.clone(),
        description: card.description.clone(),
        show_checkmark: card.show_checkmark,
        show_progress: card.show_progress,
        progress_value: card.progress_value,
        new_videos: card.new_videos,
        can_play: card.can_play,
    }
}

pub(crate) fn to_board_section(section: &BoardSectionView) -> ffi::BoardSectionData {
    ffi::BoardSectionData {
        title: section.title.clone(),
        r_type: section.r_type.clone(),
        catalog_id: section.catalog_id.clone(),
        addon_base: section.addon_base.clone(),
        catalog_index: section.catalog_index,
        loading: section.loading,
        error_message: section.error_message.clone(),
        items: section.items.iter().map(to_media_card).collect(),
        is_continue_watching: section.is_continue_watching,
        poster_shape: section.poster_shape.clone(),
    }
}

pub(crate) fn to_board_sync(view: &BoardSyncView) -> ffi::BoardSyncData {
    ffi::BoardSyncData {
        first_sync_complete: view.first_sync_complete,
        show_server_warning: view.show_server_warning,
        continue_watching: view.continue_watching.iter().map(to_media_card).collect(),
        sections: view.sections.iter().map(to_board_section).collect(),
    }
}

pub(crate) fn to_discover_sync(view: &DiscoverSyncView) -> ffi::DiscoverSyncData {
    ffi::DiscoverSyncData {
        loading: view.loading,
        loading_next_page: view.loading_next_page,
        error_message: view.error_message.clone(),
        has_next_page: view.has_next_page,
        supports_search: view.supports_search,
        active_search: view.active_search.clone(),
        types: view.types.clone(),
        active_type: view.active_type.clone(),
        catalogs: view.catalogs.clone(),
        active_catalog: view.active_catalog.clone(),
        active_catalog_index: view.active_catalog_index,
        genres: view.genres.clone(),
        active_genre: view.active_genre.clone(),
        extra_options: view
            .extra_options
            .iter()
            .map(|opt| ffi::DiscoverExtraOption {
                extra_name: opt.extra_name.clone(),
                extra_label: opt.extra_label.clone(),
                value: opt.value.clone(),
                label: opt.label.clone(),
                selected: opt.selected,
            })
            .collect(),
        selected_addon_installed: view.selected_addon_installed,
        selected_addon_name: view.selected_addon_name.clone(),
        poster_shape: view.poster_shape.clone(),
        items: view.items.iter().map(to_media_card).collect(),
    }
}

pub(crate) fn to_library_sync(view: &LibrarySyncView) -> ffi::LibrarySyncData {
    ffi::LibrarySyncData {
        has_next_page: view.has_next_page,
        authenticated: view.authenticated,
        has_active_type: view.active_type.is_some(),
        active_type: view.active_type.clone().unwrap_or_default(),
        active_sort: view.active_sort.clone(),
        items: view.items.iter().map(to_media_card).collect(),
    }
}

fn to_calendar_media_item(item: &CalendarMediaItemView) -> ffi::CalendarMediaItemData {
    ffi::CalendarMediaItemData {
        meta_id: item.meta_id.clone(),
        media_type: item.media_type.clone(),
        video_id: item.video_id.clone(),
        title: item.title.clone(),
        poster_url: item.poster_url.clone(),
    }
}

fn to_calendar_cell(cell: &CalendarCellView) -> ffi::CalendarCellData {
    ffi::CalendarCellData {
        blank: cell.blank,
        day: cell.day,
        today: cell.today,
        items: cell.items.iter().map(to_calendar_media_item).collect(),
    }
}

fn to_calendar_row(row: &CalendarRowView) -> ffi::CalendarRowData {
    ffi::CalendarRowData {
        cells: row.cells.iter().map(to_calendar_cell).collect(),
    }
}

pub(crate) fn to_calendar_sync(view: &CalendarSyncView) -> ffi::CalendarSyncData {
    ffi::CalendarSyncData {
        selected_year: view.selected_year,
        selected_month: view.selected_month.clone(),
        previous_month: view.previous_month.clone(),
        next_month: view.next_month.clone(),
        rows: view.rows.iter().map(to_calendar_row).collect(),
    }
}

fn to_episode_item(ep: &EpisodeItemView) -> ffi::EpisodeItemData {
    ffi::EpisodeItemData {
        id: ep.id.clone(),
        title: ep.title.clone(),
        released: ep.released.clone(),
        thumbnail_url: ep.thumbnail_url.clone(),
        season: ep.season,
        episode_num: ep.episode_num,
        is_upcoming: ep.is_upcoming,
        is_watched: ep.is_watched,
        is_scheduled: ep.is_scheduled,
        progress: ep.progress,
        can_play: ep.can_play,
    }
}

pub(crate) fn to_details_sync(view: &DetailsSyncView) -> ffi::DetailsSyncData {
    ffi::DetailsSyncData {
        media_id: view.media_id.clone(),
        is_preview: matches!(view.presentation, DetailsPresentation::Preview),
        share_url: view.share_url.clone(),
        title: view.title.clone(),
        description: view.description.clone(),
        year: view.year.clone(),
        runtime: view.runtime.clone(),
        rating: view.rating.clone(),
        poster_url: view.poster_url.clone(),
        logo_url: view.logo_url.clone(),
        background_url: view.background_url.clone(),
        has_trailer: view.has_trailer,
        genres: view.genres.clone(),
        cast: view.cast.clone(),
        directors: view.directors.clone(),
        is_in_library: view.is_in_library,
        is_watched: view.is_watched,
        notifications_enabled: view.notifications_enabled,
        is_series: view.is_series,
        route_reset: view.route_reset,
        seasons: view.seasons.clone(),
        active_season: view.active_season,
        active_episode_idx: view.active_episode_idx,
        active_episode_id: view.active_episode_id.clone(),
        has_episodes: view.episodes.is_some(),
        episodes: view
            .episodes
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(to_episode_item)
            .collect(),
        filter_revision: view.filter_revision,
        route_revision: view.route_revision,
        user_rating_supported: view.user_rating.supported,
        user_rating_loading: view.user_rating.loading,
        user_rating_status: view.user_rating.status.clone(),
        user_rating_error: view.user_rating.error.clone(),
    }
}

pub(crate) fn to_details_user_rating(view: &DetailsUserRatingView) -> ffi::DetailsUserRatingData {
    ffi::DetailsUserRatingData {
        media_id: view.media_id.clone(),
        supported: view.supported,
        loading: view.loading,
        status: view.status.clone(),
        error: view.error.clone(),
    }
}

pub(crate) fn to_stream_link(stream: &StreamLinkView) -> ffi::StreamLinkData {
    ffi::StreamLinkData {
        id: stream.id.clone(),
        name: stream.name.clone(),
        description: stream.description.clone(),
        provider: stream.provider.clone(),
        thumbnail_url: stream.thumbnail_url.clone(),
        progress: stream.progress,
        score: stream.score,
        score_reasons: stream.score_reasons.clone(),
        score_summary: stream.score_summary.clone(),
        filtered: stream.filtered,
    }
}

pub(crate) fn to_search_suggestion(s: &SearchSuggestionView) -> ffi::SearchSuggestionData {
    ffi::SearchSuggestionData {
        id: s.id.clone(),
        media_type: s.media_type.clone(),
        title: s.title.clone(),
        release_info: s.release_info.clone(),
        poster_url: s.poster_url.clone(),
        query: s.query.clone(),
        generation: s.generation,
    }
}

pub(crate) fn to_search_results(view: &SearchResultsSyncView) -> ffi::SearchResultsSyncData {
    ffi::SearchResultsSyncData {
        catalog_count: view.catalog_count,
        loading: view.loading,
        sections: view.sections.iter().map(to_board_section).collect(),
    }
}

pub(crate) fn to_content_settings_item(
    item: &ContentSettingsItemView,
) -> ffi::BridgeContentSettingsItem {
    ffi::BridgeContentSettingsItem {
        key: item.key.clone(),
        group: item.group.clone(),
        position: item.position,
        visible: item.visible,
        custom_title: item.custom_title.clone(),
        default_title: item.default_title.clone(),
        effective_title: item.effective_title.clone(),
        addon_name: item.addon_name.clone(),
        catalog_type: item.catalog_type.clone(),
        catalog_id: item.catalog_id.clone(),
        transport_url: item.transport_url.clone(),
    }
}

pub(crate) fn to_content_settings_sync(
    view: &ContentSettingsSyncView,
) -> ffi::BridgeContentSettingsSync {
    ffi::BridgeContentSettingsSync {
        can_customize: view.can_customize,
        authenticated: view.authenticated,
        target_profile_id: view.target_profile_id.clone(),
        target_profile_name: view.target_profile_name.clone(),
        items: view.items.iter().map(to_content_settings_item).collect(),
        board_total: view.board_total,
        board_visible: view.board_visible,
        search_total: view.search_total,
        search_visible: view.search_visible,
        streams_total: view.streams_total,
        streams_visible: view.streams_visible,
    }
}

pub(crate) fn to_settings_sync(view: &SettingsSyncView) -> ffi::SettingsSyncData {
    ffi::SettingsSyncData {
        interface_language: view.interface_language.clone(),
        subtitles_language: view.subtitles_language.clone(),
        audio_language: view.audio_language.clone(),
        hardware_acceleration: view.hardware_acceleration,
        binge_watching: view.binge_watching,
        discord_rpc_enabled: view.discord_rpc_enabled,
        hide_spoilers: view.hide_spoilers,
        gamepad_support: view.gamepad_support,
        trakt_authenticated: view.trakt_authenticated,
        streaming_server_urls: view.streaming_server_urls.clone(),
        streaming_https_endpoint: view.streaming_https_endpoint.clone().unwrap_or_default(),
        streaming_transcode_profile: view.streaming_transcode_profile.clone().unwrap_or_default(),
    }
}

pub(crate) fn to_settings_bootstrap(
    view: &client_core::models::settings::SettingsBootstrapView,
) -> ffi::SettingsBootstrapData {
    ffi::SettingsBootstrapData {
        interface_language_options: view.interface_language_options.clone(),
        thumbnail_previews_enabled: view.thumbnail_previews_enabled,
    }
}

pub(crate) fn to_auth_state(
    presence: AuthPresence,
    email: String,
    avatar_letter: String,
    avatar_url: String,
) -> ffi::AuthStateData {
    ffi::AuthStateData {
        authenticated: presence == AuthPresence::Authenticated,
        guest: presence == AuthPresence::Guest,
        email,
        avatar_letter,
        avatar_url,
    }
}

pub(crate) fn to_player_opening(view: &PlayerOpeningView) -> ffi::PlayerOpeningData {
    ffi::PlayerOpeningData {
        title: view.title.clone(),
        stream_name: view.stream_name.clone(),
        is_series: view.is_series,
        active_video_id: view.active_video_id.clone(),
    }
}

pub(crate) fn to_addon_item(view: &AddonItemView) -> ffi::AddonItemData {
    ffi::AddonItemData {
        id: view.id.clone(),
        name: view.name.clone(),
        version: view.version.clone(),
        description: view.description.clone(),
        logo_url: view.logo_url.clone(),
        is_installed: view.is_installed,
        transport_url: view.transport_url.clone(),
        configuration_url: view.configuration_url.clone(),
        types_label: view.types_label.clone(),
        configurable: view.configurable,
        configuration_required: view.configuration_required,
        supports_movie: view.supports_movie,
        supports_series: view.supports_series,
        supports_anime: view.supports_anime,
        supports_tv: view.supports_tv,
        adult: view.adult,
        p2p: view.p2p,
        official: view.official,
        protected_addon: view.protected,
    }
}

fn empty_addon_item_data() -> ffi::AddonItemData {
    ffi::AddonItemData {
        id: String::new(),
        name: String::new(),
        version: String::new(),
        description: String::new(),
        logo_url: String::new(),
        is_installed: false,
        transport_url: String::new(),
        configuration_url: String::new(),
        types_label: String::new(),
        configurable: false,
        configuration_required: false,
        supports_movie: false,
        supports_series: false,
        supports_anime: false,
        supports_tv: false,
        adult: false,
        p2p: false,
        official: false,
        protected_addon: false,
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "Matches UiEvent::AddonsSync fields"
)]
pub(crate) fn to_addons_sync(has_next_page: bool, items: &[AddonItemView]) -> ffi::AddonsSyncData {
    ffi::AddonsSyncData {
        has_next_page,
        items: items.iter().map(to_addon_item).collect(),
    }
}

pub(crate) fn to_addon_details_sync(view: &AddonDetailsSyncView) -> ffi::AddonDetailsSyncData {
    ffi::AddonDetailsSyncData {
        loading: view.loading,
        error: view.error.clone(),
        has_addon: view.addon.is_some(),
        addon: view
            .addon
            .as_ref()
            .map_or_else(empty_addon_item_data, to_addon_item),
        configurable: view.configurable,
        configuration_required: view.configuration_required,
    }
}

pub(crate) fn dispatch_image_fetched(receiver: usize, result: &ffi::ImageResultData) {
    #[cfg(not(test))]
    ffi::on_image_fetched(receiver, result);
    #[cfg(test)]
    let _ = (receiver, result);
}

#[cfg_attr(
    test,
    expect(
        dead_code,
        reason = "startup state dispatch is only active in production FFI linkage"
    )
)]
pub(crate) fn dispatch_initial_state(receiver: usize, active: &ActiveControllers) {
    #[cfg(not(test))]
    {
        let auth_snapshot = active.auth.current_snapshot();
        let presence = if auth_snapshot.authenticated {
            AuthPresence::Authenticated
        } else if active.ui_state.guest_mode() {
            AuthPresence::Guest
        } else {
            AuthPresence::SignedOut
        };
        let auth_state = to_auth_state(
            presence,
            auth_snapshot.email,
            auth_snapshot.avatar_letter,
            auth_snapshot.avatar_url.unwrap_or_default(),
        );
        ffi::on_auth_updated(receiver, &auth_state);

        let bootstrap = to_settings_bootstrap(&active.settings_bootstrap);
        ffi::on_settings_bootstrapped(receiver, &bootstrap);

        let nav_snapshot = active.navigation.snapshot();
        let nav_state = to_navigation_state(&nav_snapshot);
        ffi::on_navigation_changed(receiver, &nav_state);
    }
    #[cfg(test)]
    let _ = (receiver, active);
}

#[cfg(not(test))]
fn dispatch_auth_event(
    receiver: usize,
    ui_state: &Arc<AppUiState>,
    controllers: &Weak<Mutex<Option<ActiveControllers>>>,
    event: &UiEvent,
) -> bool {
    match event {
        UiEvent::AuthUpdated {
            email,
            avatar_letter,
        } => {
            let avatar_url = if email.is_empty() {
                String::new()
            } else {
                let auth = controllers.upgrade().and_then(|controllers| {
                    controllers
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .as_ref()
                        .map(|c| c.auth.clone())
                });
                auth.and_then(|a| a.current_snapshot().avatar_url)
                    .unwrap_or_default()
            };
            let presence = if !email.is_empty() {
                AuthPresence::Authenticated
            } else if ui_state.guest_mode() {
                AuthPresence::Guest
            } else {
                AuthPresence::SignedOut
            };
            let state = to_auth_state(presence, email.clone(), avatar_letter.clone(), avatar_url);
            ffi::on_auth_updated(receiver, &state);
            true
        }
        UiEvent::AuthLoading(loading) => {
            ffi::on_auth_loading(receiver, *loading);
            true
        }
        UiEvent::AuthError(error) => {
            ffi::on_auth_error(receiver, error);
            true
        }
        UiEvent::GuestLogin => {
            ffi::on_guest_login(receiver);
            true
        }
        UiEvent::LoggedOut => {
            ffi::on_logged_out(receiver);
            true
        }
        _ => false,
    }
}

#[cfg(not(test))]
fn dispatch_details_event(receiver: usize, event: &UiEvent) -> bool {
    match event {
        UiEvent::DetailsLoading(loading) => ffi::on_details_loading(receiver, *loading),
        UiEvent::DetailsSynced(view) => {
            let data = to_details_sync(view);
            ffi::on_details_synced(receiver, &data);
        }
        UiEvent::DetailsUserRatingSynced(view) => {
            let data = to_details_user_rating(view);
            ffi::on_details_user_rating(receiver, &data);
        }
        UiEvent::DetailsLibraryFlagsUpdated {
            is_in_library,
            is_watched,
            notifications_enabled,
        } => ffi::on_details_library_flags(
            receiver,
            *is_in_library,
            *is_watched,
            *notifications_enabled,
        ),
        UiEvent::DetailsActiveSeason(season) => ffi::on_details_active_season(receiver, *season),
        UiEvent::DetailsTrailerSelectionId(selection_id) => {
            ffi::on_details_trailer_id(receiver, selection_id);
        }
        UiEvent::StreamSelectionsSynced { streams, providers } => {
            let converted: Vec<ffi::StreamLinkData> = streams.iter().map(to_stream_link).collect();
            ffi::on_streams_synced(receiver, &converted, providers);
        }
        UiEvent::DetailsStreamLoadingCount(count) => {
            ffi::on_details_stream_loading_count(receiver, *count);
        }
        UiEvent::RankingSettings {
            mode,
            show_filtered,
        } => ffi::on_ranking_settings(receiver, mode, *show_filtered),
        UiEvent::PlayerOpening(view) => {
            let data = to_player_opening(view);
            ffi::on_player_opening(receiver, &data);
        }
        _ => return false,
    }
    true
}

#[cfg(not(test))]
#[expect(
    clippy::too_many_lines,
    reason = "one match per catalog/search/settings domain event keeps the dispatch arms together"
)]
fn dispatch_catalog_and_search_event(receiver: usize, event: &UiEvent) -> bool {
    match event {
        UiEvent::BoardSynced(view) => {
            let data = to_board_sync(view);
            ffi::on_board_synced(receiver, &data);
        }
        UiEvent::DiscoverSynced(view) => {
            let data = to_discover_sync(view);
            ffi::on_discover_synced(receiver, &data);
        }
        UiEvent::DiscoverHasNextPage(has_next_page) => {
            ffi::on_discover_has_next_page(receiver, *has_next_page);
        }
        UiEvent::DiscoverResetScroll => ffi::on_discover_reset_scroll(receiver),
        UiEvent::LibrarySynced(view) => {
            let data = to_library_sync(view);
            ffi::on_library_synced(receiver, &data);
        }
        UiEvent::LibraryMeta {
            has_next_page,
            authenticated,
        } => ffi::on_library_meta(receiver, *has_next_page, *authenticated),
        UiEvent::LibraryContinueWatchingMode(enabled) => {
            ffi::on_library_continue_watching_mode(receiver, *enabled);
        }
        UiEvent::LibraryResetScroll => ffi::on_library_reset_scroll(receiver),
        UiEvent::SelectLibraryContinueWatching => {
            ffi::on_select_library_continue_watching(receiver);
        }
        UiEvent::CalendarLoading(loading) => ffi::on_calendar_loading(receiver, *loading),
        UiEvent::CalendarSynced(view) => {
            let data = to_calendar_sync(view);
            ffi::on_calendar_synced(receiver, &data);
        }
        UiEvent::SearchLocalSynced(suggestions) => {
            let converted: Vec<ffi::SearchSuggestionData> =
                suggestions.iter().map(to_search_suggestion).collect();
            ffi::on_search_local_synced(receiver, &converted);
        }
        UiEvent::SearchSubmitted { query } => ffi::on_search_submitted(receiver, query),
        UiEvent::SearchResultsSynced(view) => {
            let data = to_search_results(view);
            ffi::on_search_results_synced(receiver, &data);
        }
        UiEvent::ContentSettingsSynced(view) => {
            let data = to_content_settings_sync(view);
            ffi::on_content_settings_synced(receiver, &data);
        }
        UiEvent::ContentSettingsSyncError(message) => {
            ffi::on_content_settings_sync_error(receiver, message);
        }
        UiEvent::SettingsSynced(view) => {
            let data = to_settings_sync(view);
            ffi::on_settings_synced(receiver, &data);
        }
        UiEvent::SettingsBootstrapped(view) => {
            let data = to_settings_bootstrap(view);
            ffi::on_settings_bootstrapped(receiver, &data);
        }
        UiEvent::StreamingServerConfigUpdated {
            cache_size,
            seeding,
            dht,
            pex,
            lsd,
            server_version,
            torrent_profile,
        } => {
            let data = ffi::StreamingServerConfigData {
                cache_size: cache_size.clone(),
                seeding: *seeding,
                dht: *dht,
                pex: *pex,
                lsd: *lsd,
                server_version: server_version.clone(),
                torrent_profile: torrent_profile.clone(),
            };
            ffi::on_streaming_server_config_updated(receiver, &data);
        }
        UiEvent::AddonsSynced {
            has_next_page,
            items,
        } => {
            let data = to_addons_sync(*has_next_page, items);
            ffi::on_addons_synced(receiver, &data);
        }
        UiEvent::AddonDetailsSynced(view) => {
            let data = to_addon_details_sync(view);
            ffi::on_addon_details_synced(receiver, &data);
        }
        UiEvent::OpenAddonDetails(transport_url) => {
            ffi::on_open_addon_details(receiver, transport_url);
        }
        UiEvent::CommunityAddonsLoading => ffi::on_community_addons_loading(receiver),
        UiEvent::CommunityAddonsLoaded {
            items,
            has_next_page,
            append,
            revision,
        } => {
            if !client_core::community_addons::is_revision_current(*revision) {
                return true;
            }
            let converted: Vec<ffi::AddonItemData> = items.iter().map(to_addon_item).collect();
            ffi::on_community_addons_loaded(
                receiver,
                &converted,
                *has_next_page,
                *append,
                *revision,
            );
        }
        UiEvent::CommunityAddonsUnavailable { message, revision } => {
            if !client_core::community_addons::is_revision_current(*revision) {
                return true;
            }
            ffi::on_community_addons_unavailable(receiver, message, *revision);
        }
        UiEvent::CommunityAdultUnlocked => ffi::on_community_adult_unlocked(receiver),
        _ => return false,
    }
    true
}

#[cfg_attr(
    test,
    expect(
        dead_code,
        reason = "UiEvent FFI forwarding targets C++ callbacks not linked in unit tests"
    )
)]
pub(crate) fn dispatch_ui_event(
    receiver: usize,
    ui_state: &Arc<AppUiState>,
    controllers: &Weak<Mutex<Option<ActiveControllers>>>,
    event: &UiEvent,
) {
    #[cfg(not(test))]
    {
        if dispatch_auth_event(receiver, ui_state, controllers, event)
            || dispatch_details_event(receiver, event)
            || dispatch_catalog_and_search_event(receiver, event)
        {
            return;
        }
        match event {
            UiEvent::ShowWindow => ffi::on_show_window(receiver),
            UiEvent::Loading(loading) => ffi::on_ui_loading(receiver, *loading),
            UiEvent::ErrorMessage(message) => ffi::on_error_message(receiver, message, false),
            UiEvent::CoreError(message) => ffi::on_error_message(receiver, message, true),
            UiEvent::ServerStatus { url, status } => ffi::on_server_status(receiver, url, status),
            UiEvent::ProfileSwitchedCleanup => ffi::on_profile_switched_cleanup(receiver),
            UiEvent::SelectTab(tab) => ffi::on_select_tab(receiver, tab.index()),
            UiEvent::NavigationChanged(snapshot) => {
                let state = to_navigation_state(snapshot);
                ffi::on_navigation_changed(receiver, &state);
            }
            UiEvent::CloudProfilesUpdated(snapshot) => {
                let items: Vec<ffi::CloudProfileItem> = snapshot
                    .profiles
                    .iter()
                    .map(|profile| ffi::CloudProfileItem {
                        id: profile.id.clone(),
                        name: profile.name.clone(),
                        has_pin: profile.has_pin,
                        can_manage_addons: profile.can_manage_addons,
                        locked: profile.locked,
                        avatar: profile.avatar,
                        gravatar: profile.gravatar.clone(),
                        is_master: profile.is_master,
                        selected: profile.selected,
                    })
                    .collect();
                ffi::on_cloud_profiles_updated(
                    receiver,
                    &ffi::CloudProfilesData {
                        profiles: items,
                        is_master_account: snapshot.is_master_account,
                        can_manage_profiles: snapshot.can_manage_profiles,
                        max_profiles: snapshot.max_profiles,
                        active_profile_id: snapshot.active_profile_id.clone().unwrap_or_default(),
                        addons_locked: snapshot.addons_locked,
                        can_manage_addons: snapshot.can_manage_addons,
                        profile_lock_timeout_ms: snapshot.profile_lock_timeout_ms,
                        can_edit_profile_lock_timeout: snapshot.can_edit_profile_lock_timeout,
                        idle_lock_eligible: snapshot.idle_lock_eligible,
                        profile_lock_last_activity_ms: snapshot.profile_lock_last_activity_ms,
                    },
                );
            }
            UiEvent::AddonPermissionsUpdated {
                addons_locked,
                can_manage_addons,
            } => {
                ffi::on_addon_permissions_changed(receiver, *addons_locked, *can_manage_addons);
            }
            UiEvent::ProfilePickerState {
                open,
                locked,
                error,
            } => {
                ffi::on_profile_picker_state(receiver, *open, *locked, error);
            }
            UiEvent::ProfileManagerError(message) => {
                ffi::on_profile_manager_message(receiver, message);
            }
            UiEvent::ProfileManagerCompleted => {
                ffi::on_profile_manager_completed(receiver);
            }
            UiEvent::DataExportSynced(view) => {
                ffi::on_data_export_synced(
                    receiver,
                    view.loading,
                    view.state.unwrap_or(0),
                    view.detail.as_deref().unwrap_or(""),
                );
            }
            _ => {}
        }
    }

    #[cfg(test)]
    let _ = (receiver, ui_state, controllers, event);
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    use client_core::{
        navigation::{DetailsPresentation, NavigationSnapshot, Route, Tab},
        ui::{
            AddonDetailsSyncView, AddonItemView, BoardSectionView, BoardSyncView, CalendarCellView,
            CalendarMediaItemView, CalendarRowView, CalendarSyncView, ContentSettingsItemView,
            ContentSettingsSyncView, DetailsSyncView, DetailsUserRatingView,
            DiscoverFilterOptionView, DiscoverSyncView, EpisodeItemView, LibrarySyncView,
            MediaCardView, PlayerOpeningView, SearchResultsSyncView, SearchSuggestionView,
            SettingsSyncView, StreamLinkView, UiEvent, UiHandle,
        },
    };

    use super::{
        AuthPresence, to_addon_details_sync, to_addons_sync, to_auth_state, to_board_sync,
        to_calendar_sync, to_content_settings_sync, to_details_sync, to_details_user_rating,
        to_discover_sync, to_library_sync, to_navigation_state, to_player_opening,
        to_search_results, to_search_suggestion, to_settings_bootstrap, to_settings_sync,
        to_stream_link,
    };
    use crate::bridge_impl::{QtUiSink, bridge_info, ping};

    fn sample_card() -> MediaCardView {
        MediaCardView {
            id: "tt01".to_owned(),
            media_type: "movie".to_owned(),
            video_id: "tt01".to_owned(),
            title: "Odyssey".to_owned(),
            poster_url: "https://example.com/p.jpg".to_owned(),
            description: "Epic".to_owned(),
            show_checkmark: true,
            show_progress: true,
            progress_value: 0.5,
            new_videos: 2,
            can_play: true,
        }
    }

    #[test]
    fn bridge_info_reports_crate_version_and_target() {
        let info = bridge_info();
        assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
        assert_ne!(info.target, "");
        assert!(info.greeting.contains("CXX"));
    }

    #[test]
    fn ping_echoes_trimmed_message_and_handles_blank_input() {
        assert_eq!(ping("  hello qt  "), "Rust pong: hello qt");
        assert_eq!(ping("   "), "Rust pong (empty message)");
    }

    #[test]
    fn qt_ui_sink_forwards_loading_and_quit_events() {
        let loading_seen = Arc::new(AtomicBool::new(true));
        let quit_seen = Arc::new(AtomicBool::new(false));

        let sink = QtUiSink::new(
            {
                let loading_seen = Arc::clone(&loading_seen);
                move |event| {
                    if let UiEvent::Loading(value) = event {
                        loading_seen.store(*value, Ordering::SeqCst);
                    }
                }
            },
            {
                let quit_seen = Arc::clone(&quit_seen);
                move || {
                    quit_seen.store(true, Ordering::SeqCst);
                }
            },
        );

        let handle = UiHandle::new(sink);
        handle.emit(UiEvent::Loading(false));
        handle.quit();

        assert!(!loading_seen.load(Ordering::SeqCst));
        assert!(quit_seen.load(Ordering::SeqCst));
    }

    #[test]
    fn maps_navigation_snapshot_routes_and_flags() {
        let mut snapshot = NavigationSnapshot {
            routes: vec![
                Route::Tab(Tab::Discover),
                Route::Search {
                    query: "odyssey".to_owned(),
                },
                Route::Details {
                    media_id: "tt12345".to_owned(),
                },
            ],
            revision: 4,
            discover_preview_id: Some("tt999".to_owned()),
            can_go_forward: true,
        };

        let mapped = to_navigation_state(&snapshot);
        assert_eq!(mapped.active_tab, 6);
        assert!(mapped.show_details);
        assert!(!mapped.show_player);
        assert!(mapped.can_go_back);
        assert!(mapped.can_go_forward);
        assert_eq!(mapped.search_query, "odyssey");
        assert_eq!(mapped.details_media_id, "tt12345");
        assert_eq!(mapped.discover_preview_id, "tt999");

        snapshot.can_go_forward = false;
        let no_forward = to_navigation_state(&snapshot);
        assert!(!no_forward.can_go_forward);
    }

    #[test]
    fn converts_auth_state() {
        let state = to_auth_state(
            AuthPresence::Authenticated,
            "user@example.com".to_owned(),
            "U".to_owned(),
            "https://example.com/avatar.png".to_owned(),
        );
        assert!(state.authenticated);
        assert!(!state.guest);
        assert_eq!(state.avatar_url, "https://example.com/avatar.png");

        let signed_out = to_auth_state(
            AuthPresence::SignedOut,
            String::new(),
            String::new(),
            String::new(),
        );
        assert!(!signed_out.authenticated);
        assert!(!signed_out.guest);
    }

    #[test]
    fn maps_settings_projection() {
        let view = SettingsSyncView {
            locale: "en-US".to_owned(),
            interface_language: "English".to_owned(),
            subtitles_language: "Spanish".to_owned(),
            hardware_acceleration: true,
            binge_watching: false,
            discord_rpc_enabled: true,
            hide_spoilers: false,
            gamepad_support: true,
            play_in_background: false,
            subtitles_auto_select: true,
            subtitles_font: "Arial".to_owned(),
            subtitles_size: "100%".to_owned(),
            subtitles_bold: false,
            subtitles_offset: "0".to_owned(),
            seek_duration: "10".to_owned(),
            seek_short_duration: "5".to_owned(),
            next_video_popup_duration: "3".to_owned(),
            external_player: String::new(),
            audio_language: "English".to_owned(),
            ass_subtitles_styling: false,
            subtitles_text_color: None,
            subtitles_background_color: None,
            subtitles_outline_color: None,
            user_id: "user-1".to_owned(),
            trakt_authenticated: true,
            streaming_server_urls: vec!["https://server.example".to_owned()],
            streaming_https_endpoint: Some("https://remote.example".to_owned()),
            streaming_transcode_profile: None,
            pause_on_minimize: false,
            quit_on_close: true,
            player_seek_step_seconds: 10.0,
            player_subtitle_size_percent: 100.0,
            player_subtitle_offset_percent: 100.0,
            profile_lock_timeout_ms: 0,
        };
        let data = to_settings_sync(&view);
        assert_eq!(data.interface_language, "English");
        assert_eq!(data.subtitles_language, "Spanish");
        assert!(data.hardware_acceleration);
        assert!(!data.binge_watching);
        assert!(data.trakt_authenticated);
        assert_eq!(data.streaming_server_urls, vec!["https://server.example"]);
        assert_eq!(data.streaming_https_endpoint, "https://remote.example");
        assert_eq!(data.streaming_transcode_profile, "");

        let bootstrap =
            to_settings_bootstrap(&client_core::models::settings::SettingsBootstrapView {
                interface_language_options: vec!["English".to_owned(), "Spanish".to_owned()],
                thumbnail_previews_enabled: true,
                spatial_audio_mode_label: String::new(),
                spatial_audio_status: String::new(),
            });
        assert_eq!(bootstrap.interface_language_options.len(), 2);
        assert!(bootstrap.thumbnail_previews_enabled);
    }

    #[test]
    fn maps_content_settings_projection() {
        let view = ContentSettingsSyncView {
            can_customize: true,
            authenticated: true,
            target_profile_id: "sub-1".to_owned(),
            target_profile_name: "Kids".to_owned(),
            items: vec![ContentSettingsItemView {
                key: "Board|https://addon.example/manifest.json|movie|top".to_owned(),
                group: "Board".to_owned(),
                position: 2,
                visible: false,
                custom_title: "Mine".to_owned(),
                default_title: "Top Movies".to_owned(),
                effective_title: "Mine".to_owned(),
                addon_name: "Addon A".to_owned(),
                catalog_type: "movie".to_owned(),
                catalog_id: "top".to_owned(),
                transport_url: "https://addon.example/manifest.json".to_owned(),
            }],
            board_total: 3,
            board_visible: 2,
            search_total: 1,
            search_visible: 1,
            streams_total: 0,
            streams_visible: 0,
        };

        let data = to_content_settings_sync(&view);
        assert!(data.can_customize && data.authenticated);
        assert_eq!(data.target_profile_id, "sub-1");
        assert_eq!(data.target_profile_name, "Kids");
        assert_eq!(data.items.len(), 1);
        let item = &data.items[0];
        assert_eq!(item.key, view.items[0].key);
        assert_eq!(item.group, "Board");
        assert_eq!(item.position, 2);
        assert!(!item.visible);
        assert_eq!(item.custom_title, "Mine");
        assert_eq!(item.effective_title, "Mine");
        assert_eq!(item.catalog_id, "top");
        assert_eq!(
            (data.board_total, data.board_visible),
            (3, 2),
            "hidden board catalogs stay distinguishable from an empty board"
        );
        assert_eq!((data.search_total, data.search_visible), (1, 1));
        assert_eq!((data.streams_total, data.streams_visible), (0, 0));
    }

    #[test]
    fn maps_board_and_discover_projections() {
        let card = sample_card();
        let board = to_board_sync(&BoardSyncView {
            first_sync_complete: true,
            show_server_warning: false,
            continue_watching: vec![card.clone()],
            sections: vec![BoardSectionView {
                title: "Popular".to_owned(),
                r_type: "movie".to_owned(),
                catalog_id: "top".to_owned(),
                addon_base: "https://cinemeta.example".to_owned(),
                catalog_index: 0,
                loading: false,
                error_message: String::new(),
                items: vec![card.clone()],
                is_continue_watching: false,
                poster_shape: "poster".to_owned(),
            }],
        });
        assert_eq!(board.continue_watching.len(), 1);
        assert_eq!(board.sections[0].items[0].title, "Odyssey");

        let discover = to_discover_sync(&DiscoverSyncView {
            loading: false,
            loading_next_page: false,
            error_message: String::new(),
            has_next_page: true,
            supports_search: true,
            active_search: "odyssey".to_owned(),
            types: vec!["movie".to_owned()],
            active_type: "movie".to_owned(),
            catalogs: vec!["Popular".to_owned()],
            active_catalog: "Popular".to_owned(),
            active_catalog_index: 0,
            genres: vec!["Action".to_owned()],
            active_genre: "Action".to_owned(),
            extra_options: vec![DiscoverFilterOptionView {
                extra_name: "genre".to_owned(),
                extra_label: "Genre".to_owned(),
                value: "Action".to_owned(),
                label: "Action".to_owned(),
                selected: true,
            }],
            selected_addon_installed: true,
            selected_addon_name: "Cinemeta".to_owned(),
            poster_shape: "poster".to_owned(),
            items: vec![card],
        });
        assert!(discover.has_next_page);
        assert_eq!(discover.extra_options.len(), 1);
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "End-to-end projection test across details, streams, and search"
    )]
    fn maps_details_streams_and_search_projections() {
        let details = to_details_sync(&DetailsSyncView {
            media_id: "tt01".to_owned(),
            presentation: DetailsPresentation::Full,
            share_url: "https://strem.io/m/tt01".to_owned(),
            title: "Odyssey".to_owned(),
            description: "Epic".to_owned(),
            year: "2026".to_owned(),
            runtime: "173 min".to_owned(),
            rating: "8.4".to_owned(),
            poster_url: String::new(),
            logo_url: String::new(),
            background_url: String::new(),
            has_trailer: true,
            genres: vec!["Action".to_owned()],
            cast: vec!["Cast".to_owned()],
            directors: vec!["Director".to_owned()],
            is_in_library: true,
            is_watched: false,
            notifications_enabled: false,
            is_series: true,
            route_reset: true,
            seasons: vec![1],
            active_season: 1,
            episode_names: vec!["Ep 1".to_owned()],
            active_episode_idx: 0,
            active_episode_id: "tt01:1:1".to_owned(),
            episodes: Some(vec![EpisodeItemView {
                id: "tt01:1:1".to_owned(),
                title: "Ep 1".to_owned(),
                released: "2026-01-01".to_owned(),
                thumbnail_url: String::new(),
                season: 1,
                episode_num: 1,
                is_upcoming: false,
                is_watched: false,
                is_scheduled: false,
                progress: 0.0,
                can_play: true,
            }]),
            filter_revision: 1,
            route_revision: 2,
            user_rating: client_core::ui::DetailsUserRatingView {
                media_id: "tt01".to_owned(),
                supported: true,
                loading: false,
                status: "liked".to_owned(),
                error: String::new(),
            },
        });
        assert!(details.has_episodes);
        assert!(!details.is_preview);
        assert!(details.user_rating_supported);
        assert!(!details.user_rating_loading);
        assert_eq!(details.user_rating_status, "liked");
        assert_eq!(details.user_rating_error, "");

        let rating = to_details_user_rating(&DetailsUserRatingView {
            media_id: "tt01".to_owned(),
            supported: true,
            loading: true,
            status: "loved".to_owned(),
            error: "nope".to_owned(),
        });
        assert_eq!(rating.media_id, "tt01");
        assert!(rating.supported);
        assert!(rating.loading);
        assert_eq!(rating.status, "loved");
        assert_eq!(rating.error, "nope");

        let stream = to_stream_link(&StreamLinkView {
            id: "s1".to_owned(),
            name: "1080p".to_owned(),
            description: "HDR".to_owned(),
            provider: "Addon".to_owned(),
            thumbnail_url: String::new(),
            progress: 0.2,
            score: 10,
            score_reasons: vec!["1080p".to_owned()],
            score_summary: "+10".to_owned(),
            filtered: false,
        });
        assert_eq!(stream.score, 10);

        let suggestion = to_search_suggestion(&SearchSuggestionView {
            id: "tt01".to_owned(),
            media_type: "movie".to_owned(),
            title: "Odyssey".to_owned(),
            release_info: "2026".to_owned(),
            poster_url: String::new(),
            query: "odyssey".to_owned(),
            generation: 1,
        });
        assert_eq!(suggestion.release_info, "2026");

        let search_results = to_search_results(&SearchResultsSyncView {
            catalog_count: 1,
            loading: false,
            sections: vec![],
        });
        assert_eq!(search_results.catalog_count, 1);

        let opening = to_player_opening(&PlayerOpeningView {
            title: "Odyssey".to_owned(),
            stream_name: "1080p".to_owned(),
            is_series: false,
            active_video_id: "tt01".to_owned(),
            clear_menus: true,
        });
        assert_eq!(opening.stream_name, "1080p");

        let library = to_library_sync(&LibrarySyncView {
            has_next_page: true,
            authenticated: true,
            active_type: Some("Movies".to_owned()),
            active_sort: "A–Z".to_owned(),
            items: vec![sample_card()],
        });
        assert!(library.has_next_page);
        assert!(library.authenticated);
        assert!(library.has_active_type);
        assert_eq!(library.active_type, "Movies");
        assert_eq!(library.active_sort, "A–Z");
        assert_eq!(library.items.len(), 1);

        let calendar = to_calendar_sync(&CalendarSyncView {
            selected_year: 2026,
            selected_month: "December".to_owned(),
            previous_month: "November".to_owned(),
            next_month: "January".to_owned(),
            rows: vec![CalendarRowView {
                cells: vec![
                    CalendarCellView {
                        blank: true,
                        day: 0,
                        today: false,
                        items: Vec::new(),
                    },
                    CalendarCellView {
                        blank: false,
                        day: 7,
                        today: true,
                        items: vec![CalendarMediaItemView {
                            meta_id: "tt0944947".to_owned(),
                            media_type: "series".to_owned(),
                            video_id: "tt0944947:1:1".to_owned(),
                            title: "Winter Is Coming".to_owned(),
                            poster_url: "https://example.com/got.jpg".to_owned(),
                        }],
                    },
                ],
            }],
        });
        assert_eq!(calendar.selected_year, 2026);
        assert_eq!(calendar.selected_month, "December");
        assert_eq!(calendar.previous_month, "November");
        assert_eq!(calendar.next_month, "January");
        assert_eq!(calendar.rows.len(), 1);
        assert_eq!(calendar.rows[0].cells.len(), 2);
        assert!(calendar.rows[0].cells[0].blank);
        assert_eq!(calendar.rows[0].cells[1].day, 7);
        assert!(calendar.rows[0].cells[1].today);
        assert_eq!(calendar.rows[0].cells[1].items.len(), 1);
        assert_eq!(calendar.rows[0].cells[1].items[0].meta_id, "tt0944947");

        let sample_addon = AddonItemView {
            id: "com.stremio.cinemeta".to_owned(),
            name: "Cinemeta".to_owned(),
            version: "v.3.0.14".to_owned(),
            description: "The official addon".to_owned(),
            logo_url: "https://example.com/logo.png".to_owned(),
            is_installed: true,
            transport_url: "https://v3-cinemeta.strem.io/manifest.json".to_owned(),
            configuration_url: "https://v3-cinemeta.strem.io/configure".to_owned(),
            types_label: "Movie & Series".to_owned(),
            configurable: true,
            configuration_required: false,
            supports_movie: true,
            supports_series: true,
            supports_anime: false,
            supports_tv: false,
            background_url: String::new(),
            adult: false,
            p2p: false,
            official: true,
            protected: true,
        };
        let addons_sync = to_addons_sync(true, std::slice::from_ref(&sample_addon));
        assert!(addons_sync.has_next_page);
        assert_eq!(addons_sync.items.len(), 1);
        assert!(addons_sync.items[0].official);
        assert!(addons_sync.items[0].protected_addon);
        assert!(addons_sync.items[0].configurable);

        let details_sync = to_addon_details_sync(&AddonDetailsSyncView {
            loading: false,
            error: String::new(),
            addon: Some(sample_addon),
            configurable: true,
            configuration_required: false,
        });
        assert!(!details_sync.loading);
        assert!(details_sync.has_addon);
        assert_eq!(details_sync.addon.name, "Cinemeta");
    }
}
