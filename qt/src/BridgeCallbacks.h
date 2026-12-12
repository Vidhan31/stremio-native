#pragma once

#include "rust/cxx.h"

#include <cstddef>
#include <cstdint>

namespace stremio::bridge {

struct AddonDetailsSyncData;
struct AddonItemData;
struct BridgeContentSettingsSync;
struct AddonsSyncData;
struct AuthStateData;
struct BoardSyncData;
struct CalendarSyncData;
struct DetailsSyncData;
struct DetailsUserRatingData;
struct DiscoverSyncData;
struct ImageResultData;
struct LibrarySyncData;
struct NavigationStateData;
struct PlayerOpeningData;
struct SettingsSyncData;
struct SettingsBootstrapData;
struct StreamingServerConfigData;
struct CloudProfileItem;
struct CloudProfilesData;
struct SearchResultsSyncData;
struct SearchSuggestionData;
struct StreamLinkData;

void on_ui_loading(std::size_t receiver, bool loading);
void on_session_started(std::size_t receiver, bool ok, rust::Str error);
void on_ui_quit(std::size_t receiver);
void on_show_window(std::size_t receiver);
void on_error_message(std::size_t receiver, rust::Str message, bool is_core_error);
void on_server_status(std::size_t receiver, rust::Str url, rust::Str status);
void on_profile_switched_cleanup(std::size_t receiver);
void on_select_tab(std::size_t receiver, std::int32_t tab);

void on_cloud_profiles_updated(std::size_t receiver, const CloudProfilesData& data);
void on_addon_permissions_changed(std::size_t receiver, bool addons_locked, bool can_manage_addons);
void on_profile_picker_state(std::size_t receiver, bool open, bool locked, rust::Str error);
void on_profile_manager_message(std::size_t receiver, rust::Str message);
void on_profile_manager_completed(std::size_t receiver);

void on_auth_updated(std::size_t receiver, const AuthStateData& state);
void on_auth_loading(std::size_t receiver, bool loading);
void on_auth_error(std::size_t receiver, rust::Str error);
void on_guest_login(std::size_t receiver);
void on_logged_out(std::size_t receiver);
void on_data_export_synced(std::size_t receiver, bool loading, std::int32_t state, rust::Str detail);

void on_navigation_changed(std::size_t receiver, const NavigationStateData& state);

void on_board_synced(std::size_t receiver, const BoardSyncData& data);

void on_discover_synced(std::size_t receiver, const DiscoverSyncData& data);
void on_discover_has_next_page(std::size_t receiver, bool has_next_page);
void on_discover_reset_scroll(std::size_t receiver);

void on_library_synced(std::size_t receiver, const LibrarySyncData& data);
void on_library_meta(std::size_t receiver, bool has_next_page, bool authenticated);
void on_library_continue_watching_mode(std::size_t receiver, bool enabled);
void on_library_reset_scroll(std::size_t receiver);
void on_select_library_continue_watching(std::size_t receiver);

void on_calendar_loading(std::size_t receiver, bool loading);
void on_calendar_synced(std::size_t receiver, const CalendarSyncData& data);

void on_details_loading(std::size_t receiver, bool loading);
void on_details_synced(std::size_t receiver, const DetailsSyncData& data);
void on_details_user_rating(std::size_t receiver, const DetailsUserRatingData& data);
void on_details_library_flags(std::size_t receiver, bool is_in_library, bool is_watched, bool notifications_enabled);
void on_details_active_season(std::size_t receiver, std::int32_t season);
void on_details_trailer_id(std::size_t receiver, rust::Str selection_id);
void on_streams_synced(std::size_t receiver, rust::Slice<const StreamLinkData> streams,
                       rust::Slice<const rust::String> providers);
void on_details_stream_loading_count(std::size_t receiver, std::int32_t count);
void on_ranking_settings(std::size_t receiver, rust::Str mode, bool show_filtered);
void on_player_opening(std::size_t receiver, const PlayerOpeningData& data);

void on_search_local_synced(std::size_t receiver, rust::Slice<const SearchSuggestionData> suggestions);
void on_search_submitted(std::size_t receiver, rust::Str query);
void on_search_results_synced(std::size_t receiver, const SearchResultsSyncData& data);
void on_content_settings_synced(std::size_t receiver, const BridgeContentSettingsSync& data);
void on_content_settings_sync_error(std::size_t receiver, rust::Str message);
void on_settings_synced(std::size_t receiver, const SettingsSyncData& data);
void on_settings_bootstrapped(std::size_t receiver, const SettingsBootstrapData& data);
void on_streaming_server_config_updated(std::size_t receiver, const StreamingServerConfigData& data);
void on_torrent_cache_size(std::size_t receiver, rust::Str cache_size);

void on_addons_synced(std::size_t receiver, const AddonsSyncData& data);
void on_addon_details_synced(std::size_t receiver, const AddonDetailsSyncData& data);
void on_open_addon_details(std::size_t receiver, rust::Str transport_url);
void on_community_addons_loading(std::size_t receiver);
void on_community_addons_loaded(std::size_t receiver, rust::Slice<const AddonItemData> items, bool has_next_page,
                                bool append, std::uint64_t revision);
void on_community_addons_unavailable(std::size_t receiver, rust::Str message, std::uint64_t revision);
void on_community_adult_unlocked(std::size_t receiver);

void on_image_fetched(std::size_t receiver, const ImageResultData& result);

} // namespace stremio::bridge
