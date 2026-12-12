//! CXX FFI bridge between `client-core` and the Qt 6.12 QML frontend.

mod convert;

#[expect(
    clippy::multiple_unsafe_ops_per_block,
    reason = "cxx::bridge macro generates FFI shims containing multiple unsafe calls"
)]
#[expect(
    unreachable_pub,
    reason = "cxx::bridge generates pub FFI shims inside crate-private ffi module"
)]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "CXX FFI callbacks mirror C++ bool parameters"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "CXX FFI callbacks mirror the multi-field C++ and upstream API signatures"
)]
#[cfg_attr(
    test,
    expect(
        dead_code,
        reason = "C++ FFI callbacks are linked only in CMake/Corrosion builds"
    )
)]
mod bridge_impl {
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex, OnceLock},
        time::Duration,
    };

    use client_core::{
        app_session::{AppSession, SessionStartOptions, StreamActionController, WindowController},
        community_addons::CommunityAddonsController,
        media_session::MediaSession,
        models::{
            addons::AddonsController,
            auth::AuthController,
            board::BoardController,
            calendar::CalendarController,
            content_settings::ContentSettingsController,
            details::DetailsController,
            discover::DiscoverController,
            library::LibraryController,
            profiles_manager::ProfilesManagerController,
            search::SearchController,
            settings::{SettingsBootstrapView, SettingsController},
        },
        navigation::NavigationController,
        paths,
        single_instance::{self, InstanceStartup, PrimaryInstance},
        ui::{UiEvent, UiHandle, UiSink},
        ui_state::AppUiState,
    };
    use tokio::{runtime::Runtime, task::JoinHandle};

    use crate::convert::{dispatch_initial_state, dispatch_ui_event};

    #[cxx::bridge(namespace = "stremio::bridge")]
    pub(crate) mod ffi {
        /// Basic runtime metadata returned from Rust to verify the CXX bridge.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct BridgeInfo {
            /// `qt-bridge` crate version string.
            version: String,
            /// Compile target `<os>-<arch>` triple summary.
            target: String,
            /// Bridge connectivity confirmation string.
            greeting: String,
        }

        /// Upstream cloud profile item sent to the Qt profile switcher/manager.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct CloudProfileItem {
            id: String,
            name: String,
            has_pin: bool,
            can_manage_addons: bool,
            locked: bool,
            avatar: i32,
            gravatar: String,
            is_master: bool,
            selected: bool,
        }

        /// Cloud profile directory plus account capability flags payload.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct CloudProfilesData {
            profiles: Vec<CloudProfileItem>,
            is_master_account: bool,
            can_manage_profiles: bool,
            max_profiles: u32,
            active_profile_id: String,
            addons_locked: bool,
            can_manage_addons: bool,
            profile_lock_timeout_ms: u32,
            can_edit_profile_lock_timeout: bool,
            idle_lock_eligible: bool,
            profile_lock_last_activity_ms: i64,
        }

        /// Authentication status and avatar metadata for Qt UI.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct AuthStateData {
            authenticated: bool,
            guest: bool,
            email: String,
            avatar_letter: String,
            avatar_url: String,
        }

        /// Snapshot of the current navigation route stack and back/forward capability.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct NavigationStateData {
            active_tab: i32,
            show_details: bool,
            show_player: bool,
            show_addon_details: bool,
            can_go_back: bool,
            can_go_forward: bool,
            search_query: String,
            discover_preview_id: String,
            details_media_id: String,
            revision: u64,
        }

        /// Shared media card projection used across Board, Discover, and Search.
        #[derive(Debug, Clone, PartialEq)]
        struct MediaCardData {
            id: String,
            media_type: String,
            video_id: String,
            title: String,
            poster_url: String,
            description: String,
            show_checkmark: bool,
            show_progress: bool,
            progress_value: f32,
            new_videos: i32,
            can_play: bool,
        }

        /// Catalog shelf / grid section used across Board and Search results.
        #[derive(Debug, Clone, PartialEq)]
        struct BoardSectionData {
            title: String,
            r_type: String,
            catalog_id: String,
            addon_base: String,
            catalog_index: i32,
            loading: bool,
            error_message: String,
            items: Vec<MediaCardData>,
            is_continue_watching: bool,
            poster_shape: String,
        }

        /// Full Board state snapshot.
        #[derive(Debug, Clone, PartialEq)]
        struct BoardSyncData {
            first_sync_complete: bool,
            show_server_warning: bool,
            continue_watching: Vec<MediaCardData>,
            sections: Vec<BoardSectionData>,
        }

        /// Extra catalog filter pill option on Discover.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct DiscoverExtraOption {
            extra_name: String,
            extra_label: String,
            value: String,
            label: String,
            selected: bool,
        }

        /// Full Discover catalog + filters snapshot.
        #[derive(Debug, Clone, PartialEq)]
        struct DiscoverSyncData {
            loading: bool,
            loading_next_page: bool,
            error_message: String,
            has_next_page: bool,
            supports_search: bool,
            active_search: String,
            types: Vec<String>,
            active_type: String,
            catalogs: Vec<String>,
            active_catalog: String,
            active_catalog_index: i32,
            genres: Vec<String>,
            active_genre: String,
            extra_options: Vec<DiscoverExtraOption>,
            selected_addon_installed: bool,
            selected_addon_name: String,
            poster_shape: String,
            items: Vec<MediaCardData>,
        }

        /// Full Library catalog + filters snapshot.
        #[derive(Debug, Clone, PartialEq)]
        struct LibrarySyncData {
            has_next_page: bool,
            authenticated: bool,
            has_active_type: bool,
            active_type: String,
            active_sort: String,
            items: Vec<MediaCardData>,
        }

        /// Single airing item on a calendar day.
        #[derive(Debug, Clone, PartialEq)]
        struct CalendarMediaItemData {
            meta_id: String,
            media_type: String,
            video_id: String,
            title: String,
            poster_url: String,
        }

        /// Single day cell in the calendar month grid.
        #[derive(Debug, Clone, PartialEq)]
        struct CalendarCellData {
            blank: bool,
            day: i32,
            today: bool,
            items: Vec<CalendarMediaItemData>,
        }

        /// Single week row (7 cells) in the calendar month grid.
        #[derive(Debug, Clone, PartialEq)]
        struct CalendarRowData {
            cells: Vec<CalendarCellData>,
        }

        /// Full Calendar month projection snapshot.
        #[derive(Debug, Clone, PartialEq)]
        struct CalendarSyncData {
            selected_year: i32,
            selected_month: String,
            previous_month: String,
            next_month: String,
            rows: Vec<CalendarRowData>,
        }

        /// Single episode entry projected for series Details view.
        #[derive(Debug, Clone, PartialEq)]
        struct EpisodeItemData {
            id: String,
            title: String,
            released: String,
            thumbnail_url: String,
            season: i32,
            episode_num: i32,
            is_upcoming: bool,
            is_watched: bool,
            is_scheduled: bool,
            progress: f32,
            can_play: bool,
        }

        /// Full Details / MetaPreview snapshot.
        #[derive(Debug, Clone, PartialEq)]
        struct DetailsSyncData {
            media_id: String,
            is_preview: bool,
            share_url: String,
            title: String,
            description: String,
            year: String,
            runtime: String,
            rating: String,
            poster_url: String,
            logo_url: String,
            background_url: String,
            has_trailer: bool,
            genres: Vec<String>,
            cast: Vec<String>,
            directors: Vec<String>,
            is_in_library: bool,
            is_watched: bool,
            notifications_enabled: bool,
            is_series: bool,
            route_reset: bool,
            seasons: Vec<i32>,
            active_season: i32,
            active_episode_idx: i32,
            active_episode_id: String,
            has_episodes: bool,
            episodes: Vec<EpisodeItemData>,
            filter_revision: u64,
            route_revision: u64,
            user_rating_supported: bool,
            user_rating_loading: bool,
            user_rating_status: String,
            user_rating_error: String,
        }

        /// Native Stremio user rating patch for the active details title.
        #[derive(Debug, Clone, PartialEq)]
        struct DetailsUserRatingData {
            media_id: String,
            supported: bool,
            loading: bool,
            status: String,
            error: String,
        }

        /// Stream entry shown in the Details stream selector panel.
        #[derive(Debug, Clone, PartialEq)]
        struct StreamLinkData {
            id: String,
            name: String,
            description: String,
            provider: String,
            thumbnail_url: String,
            progress: f32,
            score: i32,
            score_reasons: Vec<String>,
            score_summary: String,
            filtered: bool,
        }

        /// Synced profile + streaming-server settings for the settings page.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct SettingsSyncData {
            interface_language: String,
            subtitles_language: String,
            audio_language: String,
            hardware_acceleration: bool,
            binge_watching: bool,
            discord_rpc_enabled: bool,
            hide_spoilers: bool,
            gamepad_support: bool,
            trakt_authenticated: bool,
            streaming_server_urls: Vec<String>,
            streaming_https_endpoint: String,
            streaming_transcode_profile: String,
        }

        /// Streaming-server runtime configuration snapshot.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct StreamingServerConfigData {
            cache_size: String,
            seeding: bool,
            dht: bool,
            pex: bool,
            lsd: bool,
            server_version: String,
            torrent_profile: String,
        }

        /// Startup settings snapshot sent before the first sync lands.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct SettingsBootstrapData {
            interface_language_options: Vec<String>,
            thumbnail_previews_enabled: bool,
        }

        /// Player opening banner metadata.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct PlayerOpeningData {
            title: String,
            stream_name: String,
            is_series: bool,
            active_video_id: String,
        }

        /// Instant autocomplete suggestion in the top Search bar.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct SearchSuggestionData {
            id: String,
            media_type: String,
            title: String,
            release_info: String,
            poster_url: String,
            query: String,
            generation: u64,
        }

        /// Search results page snapshot.
        #[derive(Debug, Clone, PartialEq)]
        struct SearchResultsSyncData {
            catalog_count: i32,
            loading: bool,
            sections: Vec<BoardSectionData>,
        }

        /// Single installed, official, or community addon item projected for Qt.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct AddonItemData {
            id: String,
            name: String,
            version: String,
            description: String,
            logo_url: String,
            is_installed: bool,
            transport_url: String,
            configuration_url: String,
            types_label: String,
            configurable: bool,
            configuration_required: bool,
            supports_movie: bool,
            supports_series: bool,
            supports_anime: bool,
            supports_tv: bool,
            adult: bool,
            p2p: bool,
            official: bool,
            protected_addon: bool,
        }

        /// Installed + official remote addons snapshot.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct AddonsSyncData {
            has_next_page: bool,
            items: Vec<AddonItemData>,
        }

        /// One customizable catalog or stream-addon entry for Qt.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct BridgeContentSettingsItem {
            key: String,
            group: String,
            position: i32,
            visible: bool,
            custom_title: String,
            default_title: String,
            effective_title: String,
            addon_name: String,
            catalog_type: String,
            catalog_id: String,
            transport_url: String,
        }

        /// Active-profile content settings snapshot for Qt.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct BridgeContentSettingsSync {
            can_customize: bool,
            authenticated: bool,
            target_profile_id: String,
            target_profile_name: String,
            items: Vec<BridgeContentSettingsItem>,
            board_total: i32,
            board_visible: i32,
            search_total: i32,
            search_visible: i32,
            streams_total: i32,
            streams_visible: i32,
        }

        /// Addon details / manifest preview modal snapshot.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct AddonDetailsSyncData {
            loading: bool,
            error: String,
            has_addon: bool,
            addon: AddonItemData,
            configurable: bool,
            configuration_required: bool,
        }

        /// Async image delivery payload for `StremioImageProvider`.
        ///
        /// When `encoded` is true, `data` holds the raw compressed image
        /// bytes (JPEG/PNG/WebP/...) and `width`/`height` are 0; Qt decodes
        /// and scales it natively. When `encoded` is false, `data` holds
        /// decoded RGBA8888 pixels at `width` x `height` (the fallback for
        /// formats Qt cannot decode, e.g. WebP without the `qwebp` plugin).
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct ImageResultData {
            request_id: u64,
            ok: bool,
            encoded: bool,
            width: u32,
            height: u32,
            data: Vec<u8>,
            error: String,
        }

        unsafe extern "C++" {
            include!("BridgeCallbacks.h");

            fn on_ui_loading(receiver: usize, loading: bool);
            fn on_session_started(receiver: usize, ok: bool, error: &str);
            fn on_ui_quit(receiver: usize);
            fn on_show_window(receiver: usize);
            fn on_error_message(receiver: usize, message: &str, is_core_error: bool);
            fn on_server_status(receiver: usize, url: &str, status: &str);
            fn on_profile_switched_cleanup(receiver: usize);
            fn on_select_tab(receiver: usize, tab: i32);

            fn on_cloud_profiles_updated(receiver: usize, data: &CloudProfilesData);
            fn on_addon_permissions_changed(
                receiver: usize,
                addons_locked: bool,
                can_manage_addons: bool,
            );
            fn on_profile_picker_state(receiver: usize, open: bool, locked: bool, error: &str);
            fn on_profile_manager_message(receiver: usize, message: &str);
            fn on_profile_manager_completed(receiver: usize);

            fn on_auth_updated(receiver: usize, state: &AuthStateData);
            fn on_auth_loading(receiver: usize, loading: bool);
            fn on_auth_error(receiver: usize, error: &str);
            fn on_guest_login(receiver: usize);
            fn on_logged_out(receiver: usize);
            fn on_data_export_synced(receiver: usize, loading: bool, state: i32, detail: &str);

            fn on_navigation_changed(receiver: usize, state: &NavigationStateData);

            fn on_board_synced(receiver: usize, data: &BoardSyncData);

            fn on_discover_synced(receiver: usize, data: &DiscoverSyncData);
            fn on_discover_has_next_page(receiver: usize, has_next_page: bool);
            fn on_discover_reset_scroll(receiver: usize);

            fn on_library_synced(receiver: usize, data: &LibrarySyncData);
            fn on_library_meta(receiver: usize, has_next_page: bool, authenticated: bool);
            fn on_library_continue_watching_mode(receiver: usize, enabled: bool);
            fn on_library_reset_scroll(receiver: usize);
            fn on_select_library_continue_watching(receiver: usize);

            fn on_calendar_loading(receiver: usize, loading: bool);
            fn on_calendar_synced(receiver: usize, data: &CalendarSyncData);

            fn on_details_loading(receiver: usize, loading: bool);
            fn on_details_synced(receiver: usize, data: &DetailsSyncData);
            fn on_details_user_rating(receiver: usize, data: &DetailsUserRatingData);
            fn on_details_library_flags(
                receiver: usize,
                is_in_library: bool,
                is_watched: bool,
                notifications_enabled: bool,
            );
            fn on_details_active_season(receiver: usize, season: i32);
            fn on_details_trailer_id(receiver: usize, selection_id: &str);
            fn on_streams_synced(receiver: usize, streams: &[StreamLinkData], providers: &[String]);
            fn on_details_stream_loading_count(receiver: usize, count: i32);
            fn on_ranking_settings(receiver: usize, mode: &str, show_filtered: bool);
            fn on_player_opening(receiver: usize, data: &PlayerOpeningData);

            fn on_search_local_synced(receiver: usize, suggestions: &[SearchSuggestionData]);
            fn on_search_submitted(receiver: usize, query: &str);
            fn on_search_results_synced(receiver: usize, data: &SearchResultsSyncData);

            fn on_content_settings_synced(receiver: usize, data: &BridgeContentSettingsSync);
            fn on_content_settings_sync_error(receiver: usize, message: &str);
            fn on_settings_synced(receiver: usize, data: &SettingsSyncData);
            fn on_settings_bootstrapped(receiver: usize, data: &SettingsBootstrapData);
            fn on_streaming_server_config_updated(
                receiver: usize,
                data: &StreamingServerConfigData,
            );

            fn on_addons_synced(receiver: usize, data: &AddonsSyncData);
            fn on_addon_details_synced(receiver: usize, data: &AddonDetailsSyncData);
            fn on_open_addon_details(receiver: usize, transport_url: &str);
            fn on_community_addons_loading(receiver: usize);
            fn on_community_addons_loaded(
                receiver: usize,
                items: &[AddonItemData],
                has_next_page: bool,
                append: bool,
                revision: u64,
            );
            fn on_community_addons_unavailable(receiver: usize, message: &str, revision: u64);
            fn on_community_adult_unlocked(receiver: usize);

            fn on_image_fetched(receiver: usize, result: &ImageResultData);
        }

        extern "Rust" {
            type SessionHandle;

            /// Runs the out-of-process crash reporter when this process was launched in helper mode.
            fn run_crash_reporter_from_args() -> Result<bool>;

            /// Returns build and FFI version details for sanity checks.
            fn bridge_info() -> BridgeInfo;

            /// Echoes a trimmed greeting to verify Rust-to-Qt string round-tripping.
            fn ping(message: &str) -> String;

            /// Checks whether a queued Community addon response is still current.
            fn community_addons_revision_is_current(revision: u64) -> bool;

            /// Boots `AppSession` on a dedicated Tokio runtime owned by the returned handle.
            fn start_session(receiver: usize) -> Result<Box<SessionHandle>>;

            /// Switches the active upstream cloud profile (empty id = master).
            fn select_profile(&self, profile_id: &str, pin: &str) -> Result<()>;
            fn open_profiles_manager(&self) -> Result<()>;
            fn close_profiles_manager(&self) -> Result<()>;
            fn set_profile_lock_timeout(&self, timeout_ms: u32) -> Result<()>;
            fn lock_profile(&self) -> Result<()>;
            fn record_profile_activity(&self, now_ms: i64, force: bool) -> Result<()>;
            fn select_profile_for_edit(&self, profile_id: &str) -> Result<()>;
            fn create_profile(
                &self,
                name: &str,
                clone_addons: bool,
                pin: &str,
                can_manage_addons: bool,
                avatar: i32,
                gravatar_hash: &str,
            ) -> Result<()>;
            fn update_profile(
                &self,
                profile_id: &str,
                name: &str,
                pin: &str,
                remove_pin: bool,
                can_manage_addons: bool,
                avatar: i32,
                gravatar_hash: &str,
            ) -> Result<()>;
            fn delete_profile(&self, profile_id: &str) -> Result<()>;

            /// Fetches an image asynchronously through `client-core`'s image cache.
            ///
            /// `max_width`/`max_height` bound the Rust-side fallback decode;
            /// `qt_supports_webp` reports whether Qt has the `qwebp` plugin.
            fn fetch_image(
                &self,
                receiver: usize,
                request_id: u64,
                url: &str,
                max_width: u32,
                max_height: u32,
                qt_supports_webp: bool,
            ) -> Result<()>;
            /// Aborts the in-flight image fetch for `request_id`, if any.
            fn cancel_image(&self, request_id: u64);

            // Window / navigation lifecycle
            fn select_tab(&self, tab: i32) -> Result<()>;
            fn navigate_back(&self) -> Result<()>;
            fn navigate_forward(&self) -> Result<()>;
            fn open_external_url(&self, url: &str) -> Result<()>;
            fn play_clipboard_url(&self) -> Result<()>;
            fn dispatch_focus_sync(&self) -> Result<()>;
            fn sync_now(&self) -> Result<()>;
            fn export_account_data(&self) -> Result<()>;
            fn settings_change_interface_language(&self, lang: &str) -> Result<()>;
            fn settings_change_subtitles_language(&self, lang: &str) -> Result<()>;
            fn settings_change_audio_language(&self, lang: &str) -> Result<()>;
            fn settings_change_torrent_profile(&self, profile: &str) -> Result<()>;
            fn settings_change_hardware_acceleration(&self, enabled: bool) -> Result<()>;
            fn settings_change_thumbnail_previews(&self, enabled: bool) -> Result<()>;
            fn settings_change_binge_watching(&self, enabled: bool) -> Result<()>;
            fn settings_change_discord_rpc_enabled(&self, enabled: bool) -> Result<()>;
            fn settings_change_hide_spoilers(&self, enabled: bool) -> Result<()>;
            fn settings_change_gamepad_support(&self, enabled: bool) -> Result<()>;
            fn settings_clear_search_history(&self) -> Result<()>;
            fn settings_toggle_trakt(&self) -> Result<()>;
            fn settings_add_streaming_server_url(&self, value: &str) -> Result<()>;
            fn settings_delete_streaming_server_url(&self, value: &str) -> Result<()>;
            fn settings_change_streaming_https_endpoint(&self, value: &str) -> Result<()>;
            fn settings_change_streaming_transcode_profile(&self, value: &str) -> Result<()>;
            fn settings_change_seeding_enabled(&self, enabled: bool) -> Result<()>;
            fn settings_change_dht_enabled(&self, enabled: bool) -> Result<()>;
            fn settings_change_pex_enabled(&self, enabled: bool) -> Result<()>;
            fn settings_change_lsd_enabled(&self, enabled: bool) -> Result<()>;
            fn settings_apply_cache_settings(&self, gb: f32) -> Result<()>;

            // Authentication
            fn auth_submit_login(&self, email: &str, password: &str) -> Result<()>;
            fn auth_submit_register(
                &self,
                email: &str,
                password: &str,
                tos: bool,
                privacy: bool,
                marketing: bool,
            ) -> Result<()>;
            fn auth_facebook_login(&self) -> Result<()>;
            fn auth_apple_login(&self) -> Result<()>;
            fn auth_cancel(&self) -> Result<()>;
            fn auth_request_password_reset(&self, email: &str) -> Result<()>;
            fn auth_logout(&self) -> Result<()>;
            fn auth_guest_login(&self) -> Result<()>;
            fn auth_delete_account(&self, password: &str) -> Result<()>;

            // Board
            fn board_catalog_visible(&self, index: i32) -> Result<()>;
            fn board_select_item(&self, id: &str, media_type: &str, video_id: &str) -> Result<()>;
            fn board_play_item(&self, id: &str) -> Result<()>;
            fn board_remove_continue_watching(&self, id: &str) -> Result<()>;
            fn board_see_all_continue_watching(&self) -> Result<()>;
            fn board_see_all_catalog(&self, catalog_index: i32) -> Result<()>;
            fn board_dismiss_server_warning(&self) -> Result<()>;
            fn board_dismiss_server_warning_on_reload(&self) -> Result<()>;
            fn board_dismiss_server_warning_on_open_settings(&self) -> Result<()>;

            // Discover
            fn discover_load_next_page(&self) -> Result<()>;
            fn discover_type_changed(&self, r_type: &str) -> Result<()>;
            fn discover_catalog_changed(&self, cat_name: &str) -> Result<()>;
            fn discover_catalog_changed_at(&self, index: usize) -> Result<()>;
            fn discover_genre_changed(&self, genre: &str) -> Result<()>;
            fn discover_extra_changed(&self, name: &str, value: &str) -> Result<()>;
            fn discover_search_changed(&self, query: &str) -> Result<()>;
            fn discover_install_selected_addon(&self) -> Result<()>;
            fn discover_select_item(
                &self,
                id: &str,
                media_type: &str,
                video_id: &str,
            ) -> Result<()>;
            fn discover_activate_item(
                &self,
                id: &str,
                media_type: &str,
                video_id: &str,
            ) -> Result<()>;
            fn discover_play_preview(&self) -> Result<()>;
            fn discover_toggle_library_preview(&self, library_id: &str) -> Result<()>;

            // Library
            fn library_load_next_page(&self) -> Result<()>;
            fn library_type_changed(&self, label: &str) -> Result<()>;
            fn library_sort_changed(&self, label: &str) -> Result<()>;
            fn library_search_changed(&self, query: &str) -> Result<()>;
            fn library_select_item(&self, id: &str, media_type: &str, video_id: &str)
            -> Result<()>;
            fn library_remove_item(&self, id: &str) -> Result<()>;
            fn library_set_watched(&self, id: &str, is_watched: bool) -> Result<()>;
            fn library_dismiss_item(&self, id: &str) -> Result<()>;
            fn library_play_item(&self, id: &str) -> Result<()>;

            // Calendar
            fn calendar_previous(&self) -> Result<()>;
            fn calendar_next(&self) -> Result<()>;
            fn calendar_select_item(
                &self,
                id: &str,
                media_type: &str,
                video_id: &str,
            ) -> Result<()>;

            // Details & Streams
            fn details_toggle_library(&self) -> Result<()>;
            fn details_toggle_user_rating(&self, status: &str) -> Result<()>;
            fn details_toggle_watched(&self) -> Result<()>;
            fn details_open_link(&self, category: &str, name: &str) -> Result<()>;
            fn details_notifications_changed(&self, enabled: bool) -> Result<()>;
            fn details_season_changed(&self, season: i32) -> Result<()>;
            fn details_season_step(&self, direction: i32) -> Result<()>;
            fn details_episode_changed(&self, video_id: &str) -> Result<()>;
            fn details_manual_episode_selected(&self, season: i32, episode: i32) -> Result<()>;
            fn details_episode_search_changed(&self, query: &str) -> Result<()>;
            fn details_toggle_episode_watched(&self, video_id: &str) -> Result<()>;
            fn details_toggle_season_watched(&self, season: i32) -> Result<()>;
            fn details_share_copy(&self, share_url: &str) -> Result<()>;
            fn details_share_social(&self, platform: &str, share_url: &str) -> Result<()>;
            fn stream_play(&self, selection_id: &str) -> Result<()>;
            fn stream_ranking_mode_changed(&self, mode: &str) -> Result<()>;
            fn stream_show_filtered_changed(&self, show: bool) -> Result<()>;
            fn stream_copy_link(&self, selection_id: &str) -> bool;
            fn stream_copy_magnet(&self, selection_id: &str) -> bool;

            // Search
            fn search_query_edited(&self, query: &str, generation: u64) -> Result<()>;
            fn search_submit(&self, query: &str, generation: u64) -> Result<()>;
            fn search_open_item(
                &self,
                id: &str,
                media_type: &str,
                video_id: &str,
                generation: u64,
            ) -> Result<()>;
            fn search_catalog_visible(&self, index: i32) -> Result<()>;

            // Content Settings (catalog & stream-addon customization)
            fn move_content_item(&self, key: &str, target_position: u32) -> Result<()>;
            fn set_content_visibility(&self, key: &str, visible: bool) -> Result<()>;
            fn set_content_title(&self, key: &str, title: &str) -> Result<()>;
            fn retry_content_settings_sync(&self) -> Result<()>;
            fn set_content_settings_target(&self, profile_id: &str) -> Result<()>;

            // Addons & Community Addons
            fn addons_load_next_page(&self) -> Result<()>;
            fn addons_install(&self, manifest_url: &str) -> Result<()>;
            fn addons_uninstall(&self, transport_url: &str) -> Result<()>;
            fn addons_open_details(&self, transport_url: &str) -> Result<()>;
            fn addons_close_details(&self) -> Result<()>;
            fn addons_configure(&self, configuration_url: &str) -> Result<()>;
            fn addons_share(&self, transport_url: &str) -> Result<()>;
            fn addons_share_social(&self, platform: &str, transport_url: &str) -> Result<()>;
            fn addons_search_changed(&self, query: &str) -> Result<()>;
            fn addons_community_filters_changed(
                &self,
                media_type: &str,
                sort: &str,
                category: &str,
                query: &str,
            ) -> Result<()>;
            fn addons_community_load_next(
                &self,
                media_type: &str,
                sort: &str,
                category: &str,
                query: &str,
                page: i32,
            ) -> Result<()>;
            fn addons_community_unlock_adult(
                &self,
                pin: &str,
                media_type: &str,
                sort: &str,
                category: &str,
                query: &str,
            ) -> Result<()>;
            fn addons_community_open_directory(&self) -> Result<()>;

            /// Shuts down `AppSession` and checkpoints the Turso database cleanly.
            fn shutdown_session(handle: Box<SessionHandle>) -> Result<()>;
            /// Flushes and releases process-wide logger guards after Qt shutdown.
            fn finalize_logger_guards();
        }
    }

    #[derive(Clone)]
    pub(crate) struct ActiveControllers {
        pub(crate) runtime_handle: tokio::runtime::Handle,
        pub(crate) ui: UiHandle,
        pub(crate) navigation: NavigationController,
        pub(crate) ui_state: Arc<AppUiState>,
        pub(crate) auth: AuthController,
        pub(crate) board: BoardController,
        pub(crate) discover: DiscoverController,
        pub(crate) library: LibraryController,
        pub(crate) calendar: CalendarController,
        pub(crate) addons: AddonsController,
        pub(crate) content_settings: ContentSettingsController,
        pub(crate) community_addons: CommunityAddonsController,
        pub(crate) details: DetailsController,
        pub(crate) search: SearchController,
        pub(crate) settings: SettingsController,
        pub(crate) settings_bootstrap: SettingsBootstrapView,
        pub(crate) profiles: ProfilesManagerController,
        pub(crate) streams: StreamActionController,
        pub(crate) window: WindowController,
    }

    impl ActiveControllers {
        fn from_session(session: &AppSession, runtime_handle: tokio::runtime::Handle) -> Self {
            Self {
                runtime_handle,
                ui: session.ui.clone(),
                navigation: session.navigation.clone(),
                ui_state: Arc::clone(&session.ui_state),
                auth: session.auth.clone(),
                board: session.board.clone(),
                discover: session.discover.clone(),
                library: session.library.clone(),
                calendar: session.calendar.clone(),
                addons: session.addons.clone(),
                content_settings: session.content_settings.clone(),
                community_addons: session.community_addons.clone(),
                details: session.details.clone(),
                search: session.search.clone(),
                settings: session.settings.clone(),
                settings_bootstrap: session.settings_bootstrap.clone(),
                profiles: session.profiles.clone(),
                streams: session.streams.clone(),
                window: session.window.clone(),
            }
        }
    }

    /// Owns the running `AppSession` lifecycle handle across the FFI boundary.
    pub(crate) struct SessionHandle {
        runtime: Option<Runtime>,
        startup_task: Option<JoinHandle<Result<AppSession, String>>>,
        ui_state: Option<Arc<AppUiState>>,
        controllers: Arc<Mutex<Option<ActiveControllers>>>,
        /// In-flight image fetches by request id, so Qt can cancel them.
        image_tasks: Arc<Mutex<HashMap<u64, JoinHandle<()>>>>,
    }

    impl std::fmt::Debug for SessionHandle {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("SessionHandle")
                .field("has_runtime", &self.runtime.is_some())
                .field("has_startup_task", &self.startup_task.is_some())
                .finish_non_exhaustive()
        }
    }

    impl SessionHandle {
        fn with_controllers<T>(
            &self,
            action: impl FnOnce(&ActiveControllers) -> T,
        ) -> Result<T, String> {
            let active = self
                .controllers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
                .ok_or_else(|| "session is not active".to_owned())?;
            let _enter = active.runtime_handle.enter();
            Ok(action(&active))
        }

        fn shutdown_inner(&mut self) -> Result<(), String> {
            self.abort_image_tasks();
            self.ui_state = None;
            *self
                .controllers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;

            let Some(runtime) = self.runtime.take() else {
                return Ok(());
            };

            let shutdown_result = if let Some(startup_task) = self.startup_task.take() {
                runtime.block_on(async move {
                    match startup_task.await {
                        Ok(Ok(session)) => {
                            // Run AppSession::shutdown on a Tokio worker thread so
                            // `tokio::task::block_in_place` and `db::close_and_checkpoint_db`
                            // execute inside a multi-threaded runtime worker context.
                            tokio::spawn(async move { session.shutdown() })
                                .await
                                .map_err(|error| format!("session shutdown task failed: {error}"))?
                                .map_err(|error| format!("AppSession shutdown failed: {error}"))
                        }
                        Ok(Err(startup_error)) => {
                            if let Err(checkpoint_error) =
                                client_core::db::close_and_checkpoint_db().await
                            {
                                Err(format!(
                                    "{startup_error} (database WAL checkpoint failed: {checkpoint_error})"
                                ))
                            } else {
                                Err(startup_error)
                            }
                        }
                        Err(join_error) => {
                            if let Err(checkpoint_error) =
                                client_core::db::close_and_checkpoint_db().await
                            {
                                Err(format!(
                                    "AppSession startup task failed: {join_error} (database WAL checkpoint failed: {checkpoint_error})"
                                ))
                            } else {
                                Err(format!("AppSession startup task failed: {join_error}"))
                            }
                        }
                    }
                })
            } else {
                Ok(())
            };

            // Clear the global runtime handle before stopping worker threads so a
            // subsequent start_session never schedules work on a stopped runtime.
            client_core::app_session::clear_runtime_handle();

            // Stop all remaining Tokio worker threads before C++ teardown / exit().
            runtime.shutdown_timeout(Duration::from_secs(2));
            shutdown_result
        }

        fn select_profile(&self, profile_id: &str, pin: &str) -> Result<(), String> {
            self.with_controllers(|c| c.profiles.switch_profile(profile_id, pin))
        }

        fn select_profile_for_edit(&self, profile_id: &str) -> Result<(), String> {
            self.with_controllers(|c| c.profiles.select_for_edit(profile_id))
        }

        fn open_profiles_manager(&self) -> Result<(), String> {
            self.with_controllers(|c| c.profiles.open_profiles_manager())
        }

        fn close_profiles_manager(&self) -> Result<(), String> {
            self.with_controllers(|c| c.profiles.close_profiles_manager())
        }

        fn set_profile_lock_timeout(&self, timeout_ms: u32) -> Result<(), String> {
            self.with_controllers(|c| c.profiles.set_profile_lock_timeout(timeout_ms))
        }

        fn lock_profile(&self) -> Result<(), String> {
            self.with_controllers(|c| c.profiles.lock_profile())
        }

        fn record_profile_activity(&self, now_ms: i64, force: bool) -> Result<(), String> {
            self.with_controllers(|c| c.profiles.record_profile_activity(now_ms, force))
        }

        fn create_profile(
            &self,
            name: &str,
            clone_addons: bool,
            pin: &str,
            can_manage_addons: bool,
            avatar: i32,
            gravatar_hash: &str,
        ) -> Result<(), String> {
            self.with_controllers(|c| {
                c.profiles.create_profile(
                    name,
                    clone_addons,
                    pin,
                    can_manage_addons,
                    avatar,
                    gravatar_hash,
                );
            })
        }

        fn update_profile(
            &self,
            profile_id: &str,
            name: &str,
            pin: &str,
            remove_pin: bool,
            can_manage_addons: bool,
            avatar: i32,
            gravatar_hash: &str,
        ) -> Result<(), String> {
            self.with_controllers(|c| {
                c.profiles.update_profile(
                    profile_id,
                    name,
                    pin,
                    remove_pin,
                    can_manage_addons,
                    avatar,
                    gravatar_hash,
                );
            })
        }

        fn delete_profile(&self, profile_id: &str) -> Result<(), String> {
            self.with_controllers(|c| c.profiles.delete_profile(profile_id))
        }

        fn fetch_image(
            &self,
            receiver: usize,
            request_id: u64,
            url: &str,
            max_width: u32,
            max_height: u32,
            qt_supports_webp: bool,
        ) -> Result<(), String> {
            let Some(runtime) = self.runtime.as_ref() else {
                return Err("session runtime is not running".to_owned());
            };
            let url = url.to_owned();
            let image_tasks = Arc::clone(&self.image_tasks);
            let task_image_tasks = Arc::clone(&image_tasks);
            // Hold the task-map lock across spawn + insert: a fast fetch
            // can complete and reach its cleanup removal before this
            // function registers the handle, which would otherwise leave
            // the completed handle in the map until cancel or teardown.
            let mut tasks = image_tasks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let handle = runtime.spawn(async move {
                let result =
                    fetch_image_result(request_id, url, max_width, max_height, qt_supports_webp)
                        .await;
                crate::convert::dispatch_image_fetched(receiver, &result);
                task_image_tasks
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&request_id);
            });
            let previous = tasks.insert(request_id, handle);
            drop(tasks);
            if let Some(previous) = previous {
                previous.abort();
            }
            Ok(())
        }

        fn cancel_image(&self, request_id: u64) {
            let handle = self
                .image_tasks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&request_id);
            if let Some(handle) = handle {
                handle.abort();
            }
        }

        fn abort_image_tasks(&self) {
            let mut tasks = self
                .image_tasks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for (_, handle) in tasks.drain() {
                handle.abort();
            }
        }

        fn select_tab(&self, tab: i32) -> Result<(), String> {
            self.with_controllers(|c| c.streams.tab_changed(tab))
        }

        fn navigate_back(&self) -> Result<(), String> {
            self.with_controllers(|c| c.streams.navigation_back())
        }

        fn navigate_forward(&self) -> Result<(), String> {
            self.with_controllers(|c| c.streams.navigation_forward())
        }

        fn open_external_url(&self, url: &str) -> Result<(), String> {
            self.with_controllers(|c| c.streams.open_external_url(url))
        }

        fn play_clipboard_url(&self) -> Result<(), String> {
            self.with_controllers(|c| c.streams.play_url_magnet_from_clipboard())
        }

        fn dispatch_focus_sync(&self) -> Result<(), String> {
            self.with_controllers(|c| c.window.dispatch_focus_sync())
        }

        fn sync_now(&self) -> Result<(), String> {
            self.with_controllers(|c| c.window.sync_now())
        }

        fn export_account_data(&self) -> Result<(), String> {
            self.with_controllers(|c| c.settings.export_data())
        }

        fn settings_change_interface_language(&self, lang: &str) -> Result<(), String> {
            self.with_controllers(|c| c.settings.change_interface_language(lang))
        }

        fn settings_change_subtitles_language(&self, lang: &str) -> Result<(), String> {
            self.with_controllers(|c| c.settings.change_subtitles_language(lang))
        }

        fn settings_change_audio_language(&self, lang: &str) -> Result<(), String> {
            self.with_controllers(|c| c.settings.change_audio_language(lang))
        }

        fn settings_change_torrent_profile(&self, profile: &str) -> Result<(), String> {
            self.with_controllers(|c| c.settings.change_torrent_profile(profile))
        }

        fn settings_change_hardware_acceleration(&self, enabled: bool) -> Result<(), String> {
            self.with_controllers(|c| c.settings.change_hardware_acceleration(enabled))
        }

        fn settings_change_thumbnail_previews(&self, enabled: bool) -> Result<(), String> {
            self.with_controllers(|c| c.settings.change_thumbnail_previews(enabled))
        }

        fn settings_change_binge_watching(&self, enabled: bool) -> Result<(), String> {
            self.with_controllers(|c| c.settings.change_binge_watching(enabled))
        }

        fn settings_change_discord_rpc_enabled(&self, enabled: bool) -> Result<(), String> {
            self.with_controllers(|c| c.settings.change_discord_rpc_enabled(enabled))
        }

        fn settings_change_hide_spoilers(&self, enabled: bool) -> Result<(), String> {
            self.with_controllers(|c| c.settings.change_hide_spoilers(enabled))
        }

        fn settings_change_gamepad_support(&self, enabled: bool) -> Result<(), String> {
            self.with_controllers(|c| c.settings.change_gamepad_support(enabled))
        }

        fn settings_clear_search_history(&self) -> Result<(), String> {
            self.with_controllers(|c| c.settings.clear_search_history())
        }

        fn settings_toggle_trakt(&self) -> Result<(), String> {
            self.with_controllers(|c| c.settings.toggle_trakt())
        }

        fn settings_add_streaming_server_url(&self, value: &str) -> Result<(), String> {
            self.with_controllers(|c| c.settings.add_streaming_server_url(value))
        }

        fn settings_delete_streaming_server_url(&self, value: &str) -> Result<(), String> {
            self.with_controllers(|c| c.settings.delete_streaming_server_url(value))
        }

        fn settings_change_streaming_https_endpoint(&self, value: &str) -> Result<(), String> {
            self.with_controllers(|c| c.settings.change_streaming_https_endpoint(value))
        }

        fn settings_change_streaming_transcode_profile(&self, value: &str) -> Result<(), String> {
            self.with_controllers(|c| c.settings.change_streaming_transcode_profile(value))
        }

        fn settings_change_seeding_enabled(&self, enabled: bool) -> Result<(), String> {
            self.with_controllers(|c| c.settings.change_seeding_enabled(enabled))
        }

        fn settings_change_dht_enabled(&self, enabled: bool) -> Result<(), String> {
            self.with_controllers(|c| c.settings.change_dht_enabled(enabled))
        }

        fn settings_change_pex_enabled(&self, enabled: bool) -> Result<(), String> {
            self.with_controllers(|c| c.settings.change_pex_enabled(enabled))
        }

        fn settings_change_lsd_enabled(&self, enabled: bool) -> Result<(), String> {
            self.with_controllers(|c| c.settings.change_lsd_enabled(enabled))
        }

        fn settings_apply_cache_settings(&self, gb: f32) -> Result<(), String> {
            self.with_controllers(|c| c.settings.apply_cache_settings(gb))
        }

        fn auth_submit_login(&self, email: &str, password: &str) -> Result<(), String> {
            self.with_controllers(|c| c.auth.submit_login(email, password))
        }

        fn auth_submit_register(
            &self,
            email: &str,
            password: &str,
            tos: bool,
            privacy: bool,
            marketing: bool,
        ) -> Result<(), String> {
            self.with_controllers(|c| {
                c.auth
                    .submit_register(email, password, tos, privacy, marketing);
            })
        }

        fn auth_facebook_login(&self) -> Result<(), String> {
            self.with_controllers(|c| c.auth.facebook_login())
        }

        fn auth_apple_login(&self) -> Result<(), String> {
            self.with_controllers(|c| c.auth.apple_login())
        }

        fn auth_cancel(&self) -> Result<(), String> {
            self.with_controllers(|c| c.auth.cancel_auth())
        }

        fn auth_request_password_reset(&self, email: &str) -> Result<(), String> {
            self.with_controllers(|_| AuthController::request_password_reset(email))
        }

        fn auth_logout(&self) -> Result<(), String> {
            self.with_controllers(|c| c.auth.logout())
        }

        fn auth_guest_login(&self) -> Result<(), String> {
            self.with_controllers(|c| c.auth.guest_login())
        }

        fn auth_delete_account(&self, password: &str) -> Result<(), String> {
            self.with_controllers(|c| c.auth.delete_account(password))
        }

        fn board_catalog_visible(&self, index: i32) -> Result<(), String> {
            self.with_controllers(|c| c.board.catalog_visible(index))
        }

        fn board_select_item(
            &self,
            id: &str,
            media_type: &str,
            video_id: &str,
        ) -> Result<(), String> {
            self.with_controllers(|c| {
                c.board
                    .select_item(id.to_owned(), media_type.to_owned(), video_id.to_owned());
            })
        }

        fn board_play_item(&self, id: &str) -> Result<(), String> {
            self.with_controllers(|c| c.board.play_item(id.to_owned()))
        }

        fn board_remove_continue_watching(&self, id: &str) -> Result<(), String> {
            self.with_controllers(|c| c.board.remove_continue_watching(id.to_owned()))
        }

        fn board_see_all_continue_watching(&self) -> Result<(), String> {
            self.with_controllers(|c| c.board.see_all_continue_watching())
        }

        fn board_see_all_catalog(&self, catalog_index: i32) -> Result<(), String> {
            self.with_controllers(|c| c.board.see_all_catalog(catalog_index))
        }

        fn board_dismiss_server_warning(&self) -> Result<(), String> {
            self.with_controllers(|_| BoardController::dismiss_server_warning())
        }

        fn board_dismiss_server_warning_on_reload(&self) -> Result<(), String> {
            self.with_controllers(|c| c.board.dismiss_server_warning_on_reload())
        }

        fn board_dismiss_server_warning_on_open_settings(&self) -> Result<(), String> {
            self.with_controllers(|c| c.board.dismiss_server_warning_on_open_settings())
        }

        fn discover_load_next_page(&self) -> Result<(), String> {
            self.with_controllers(|c| c.discover.load_next_page())
        }

        fn discover_type_changed(&self, r_type: &str) -> Result<(), String> {
            self.with_controllers(|c| c.discover.type_changed(r_type))
        }

        fn discover_catalog_changed(&self, cat_name: &str) -> Result<(), String> {
            self.with_controllers(|c| c.discover.catalog_changed(cat_name))
        }

        fn discover_catalog_changed_at(&self, index: usize) -> Result<(), String> {
            self.with_controllers(|c| c.discover.catalog_changed_at(index))
        }

        fn discover_genre_changed(&self, genre: &str) -> Result<(), String> {
            self.with_controllers(|c| c.discover.genre_changed(genre))
        }

        fn discover_extra_changed(&self, name: &str, value: &str) -> Result<(), String> {
            self.with_controllers(|c| c.discover.extra_changed(name, value))
        }

        fn discover_search_changed(&self, query: &str) -> Result<(), String> {
            self.with_controllers(|c| c.discover.search_changed(query))
        }

        fn discover_install_selected_addon(&self) -> Result<(), String> {
            self.with_controllers(|c| c.discover.install_selected_addon())
        }

        fn discover_select_item(
            &self,
            id: &str,
            media_type: &str,
            video_id: &str,
        ) -> Result<(), String> {
            self.with_controllers(|c| {
                c.discover
                    .select_item(id.to_owned(), media_type.to_owned(), video_id.to_owned());
            })
        }

        fn discover_activate_item(
            &self,
            id: &str,
            media_type: &str,
            video_id: &str,
        ) -> Result<(), String> {
            self.with_controllers(|c| {
                c.discover
                    .activate_item(id.to_owned(), media_type.to_owned(), video_id.to_owned());
            })
        }

        fn discover_play_preview(&self) -> Result<(), String> {
            self.with_controllers(|c| c.discover.play_preview())
        }

        fn discover_toggle_library_preview(&self, library_id: &str) -> Result<(), String> {
            self.with_controllers(|c| c.discover.toggle_library_preview_for(library_id))
        }

        fn library_load_next_page(&self) -> Result<(), String> {
            self.with_controllers(|c| c.library.load_next_page())
        }

        fn library_type_changed(&self, label: &str) -> Result<(), String> {
            self.with_controllers(|c| c.library.type_changed(label))
        }

        fn library_sort_changed(&self, label: &str) -> Result<(), String> {
            self.with_controllers(|c| c.library.sort_changed(label))
        }

        fn library_search_changed(&self, query: &str) -> Result<(), String> {
            self.with_controllers(|c| c.library.search_changed(query))
        }

        fn library_select_item(
            &self,
            id: &str,
            media_type: &str,
            video_id: &str,
        ) -> Result<(), String> {
            self.with_controllers(|c| {
                c.library
                    .select_item(id.to_owned(), media_type.to_owned(), video_id.to_owned());
            })
        }

        fn library_remove_item(&self, id: &str) -> Result<(), String> {
            self.with_controllers(|c| c.library.remove_item(id.to_owned()))
        }

        fn library_set_watched(&self, id: &str, is_watched: bool) -> Result<(), String> {
            self.with_controllers(|c| c.library.set_watched(id.to_owned(), is_watched))
        }

        fn library_dismiss_item(&self, id: &str) -> Result<(), String> {
            self.with_controllers(|c| c.library.dismiss_item(id.to_owned()))
        }

        fn library_play_item(&self, id: &str) -> Result<(), String> {
            self.with_controllers(|c| c.library.play_item(id))
        }

        fn details_toggle_library(&self) -> Result<(), String> {
            self.with_controllers(|c| c.details.toggle_library())
        }

        fn details_toggle_user_rating(&self, status: &str) -> Result<(), String> {
            self.with_controllers(|c| c.details.toggle_user_rating(status))
        }

        fn details_toggle_watched(&self) -> Result<(), String> {
            self.with_controllers(|c| c.details.toggle_watched())
        }

        fn details_open_link(&self, category: &str, name: &str) -> Result<(), String> {
            self.with_controllers(|c| c.details.open_link(category, name))
        }

        fn details_notifications_changed(&self, enabled: bool) -> Result<(), String> {
            self.with_controllers(|c| c.details.notifications_changed(enabled))
        }

        fn details_season_changed(&self, season: i32) -> Result<(), String> {
            self.with_controllers(|c| c.details.season_changed(season))
        }

        fn details_season_step(&self, direction: i32) -> Result<(), String> {
            self.with_controllers(|c| c.details.season_step(direction))
        }

        fn details_episode_changed(&self, video_id: &str) -> Result<(), String> {
            self.with_controllers(|c| c.details.episode_changed(video_id.to_owned()))
        }

        fn details_manual_episode_selected(&self, season: i32, episode: i32) -> Result<(), String> {
            self.with_controllers(|c| c.details.manual_episode_selected(season, episode))
        }

        fn details_episode_search_changed(&self, query: &str) -> Result<(), String> {
            self.with_controllers(|c| c.details.episode_search_changed(query))
        }

        fn details_toggle_episode_watched(&self, video_id: &str) -> Result<(), String> {
            self.with_controllers(|c| c.details.toggle_episode_watched(video_id.to_owned()))
        }

        fn details_toggle_season_watched(&self, season: i32) -> Result<(), String> {
            self.with_controllers(|c| c.details.toggle_season_watched(season))
        }

        fn details_share_copy(&self, share_url: &str) -> Result<(), String> {
            self.with_controllers(|c| c.details.share_copy(share_url))
        }

        fn details_share_social(&self, platform: &str, share_url: &str) -> Result<(), String> {
            self.with_controllers(|c| c.details.share_social(platform, share_url))
        }

        fn stream_play(&self, selection_id: &str) -> Result<(), String> {
            self.with_controllers(|c| c.streams.play_stream(selection_id))
        }

        fn stream_ranking_mode_changed(&self, mode: &str) -> Result<(), String> {
            self.with_controllers(|c| c.streams.ranking_mode_changed(mode))
        }

        fn stream_show_filtered_changed(&self, show: bool) -> Result<(), String> {
            self.with_controllers(|c| c.streams.show_filtered_changed(show))
        }

        fn stream_copy_link(&self, selection_id: &str) -> bool {
            self.with_controllers(|c| c.streams.copy_stream_link(selection_id))
                .unwrap_or(false)
        }

        fn stream_copy_magnet(&self, selection_id: &str) -> bool {
            self.with_controllers(|c| c.streams.copy_magnet_link(selection_id))
                .unwrap_or(false)
        }

        fn search_query_edited(&self, query: &str, generation: u64) -> Result<(), String> {
            self.with_controllers(|c| c.search.query_edited(query, generation))
        }

        fn search_submit(&self, query: &str, generation: u64) -> Result<(), String> {
            self.with_controllers(|c| c.search.submit_search(query, generation))
        }

        fn search_open_item(
            &self,
            id: &str,
            media_type: &str,
            video_id: &str,
            generation: u64,
        ) -> Result<(), String> {
            self.with_controllers(|c| {
                c.search.open_item(
                    id.to_owned(),
                    media_type.to_owned(),
                    video_id.to_owned(),
                    generation,
                );
            })
        }

        fn addons_load_next_page(&self) -> Result<(), String> {
            self.with_controllers(|c| c.addons.load_next_page())
        }

        fn addons_install(&self, manifest_url: &str) -> Result<(), String> {
            self.with_controllers(|c| c.addons.install_addon(manifest_url.to_owned()))
        }

        fn addons_uninstall(&self, transport_url: &str) -> Result<(), String> {
            self.with_controllers(|c| c.addons.uninstall_addon(transport_url.to_owned()))
        }

        fn addons_open_details(&self, transport_url: &str) -> Result<(), String> {
            self.with_controllers(|c| c.addons.open_details(transport_url))
        }

        fn addons_close_details(&self) -> Result<(), String> {
            self.with_controllers(|c| c.addons.close_details())
        }

        fn addons_configure(&self, configuration_url: &str) -> Result<(), String> {
            self.with_controllers(|_| AddonsController::configure_addon(configuration_url))
        }

        fn addons_share(&self, transport_url: &str) -> Result<(), String> {
            self.with_controllers(|_| AddonsController::share_addon(transport_url))
        }

        fn addons_share_social(&self, platform: &str, transport_url: &str) -> Result<(), String> {
            self.with_controllers(|_| AddonsController::share_social(platform, transport_url))
        }

        fn addons_search_changed(&self, query: &str) -> Result<(), String> {
            self.with_controllers(|c| c.addons.search_changed(query))
        }

        fn addons_community_filters_changed(
            &self,
            media_type: &str,
            sort: &str,
            category: &str,
            query: &str,
        ) -> Result<(), String> {
            self.with_controllers(|c| {
                c.community_addons
                    .filters_changed(&c.ui, media_type, sort, category, query);
            })
        }

        fn addons_community_load_next(
            &self,
            media_type: &str,
            sort: &str,
            category: &str,
            query: &str,
            page: i32,
        ) -> Result<(), String> {
            self.with_controllers(|c| {
                c.community_addons
                    .load_next(&c.ui, media_type, sort, category, query, page);
            })
        }

        fn addons_community_unlock_adult(
            &self,
            pin: &str,
            media_type: &str,
            sort: &str,
            category: &str,
            query: &str,
        ) -> Result<(), String> {
            self.with_controllers(|c| {
                c.community_addons
                    .unlock_adult(&c.ui, pin, media_type, sort, category, query);
            })
        }

        fn addons_community_open_directory(&self) -> Result<(), String> {
            self.with_controllers(|_| CommunityAddonsController::open_directory())
        }

        fn search_catalog_visible(&self, index: i32) -> Result<(), String> {
            self.with_controllers(|c| c.search.catalog_visible(index))
        }

        fn move_content_item(&self, key: &str, target_position: u32) -> Result<(), String> {
            self.with_controllers(|c| {
                c.content_settings
                    .move_item(key, usize::try_from(target_position).unwrap_or(usize::MAX));
            })
        }

        fn set_content_visibility(&self, key: &str, visible: bool) -> Result<(), String> {
            self.with_controllers(|c| c.content_settings.set_visibility(key, visible))
        }

        fn set_content_title(&self, key: &str, title: &str) -> Result<(), String> {
            self.with_controllers(|c| c.content_settings.set_title(key, title))
        }

        fn retry_content_settings_sync(&self) -> Result<(), String> {
            self.with_controllers(|c| c.content_settings.retry_sync())
        }

        fn set_content_settings_target(&self, profile_id: &str) -> Result<(), String> {
            self.with_controllers(|c| c.content_settings.set_target_profile(profile_id))
        }

        fn calendar_previous(&self) -> Result<(), String> {
            self.with_controllers(|c| c.calendar.previous())
        }

        fn calendar_next(&self) -> Result<(), String> {
            self.with_controllers(|c| c.calendar.next())
        }

        fn calendar_select_item(
            &self,
            id: &str,
            media_type: &str,
            video_id: &str,
        ) -> Result<(), String> {
            self.with_controllers(|c| {
                c.calendar
                    .select_item(id.to_owned(), media_type.to_owned(), video_id.to_owned());
            })
        }
    }

    /// Whether Qt's bundled image plugins can decode `bytes` directly.
    ///
    /// JPEG, PNG, GIF, BMP, and TIFF are covered by the standard plugins;
    /// WebP additionally requires the `qwebp` plugin to be installed.
    fn qt_can_decode_bytes(bytes: &[u8], qt_supports_webp: bool) -> bool {
        if client_core::image_cache::is_webp_bytes(bytes) {
            return qt_supports_webp;
        }
        if bytes.len() >= 8 && bytes[..8] == [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'] {
            return true; // PNG
        }
        if bytes.len() >= 3 && bytes[..3] == [0xFF, 0xD8, 0xFF] {
            return true; // JPEG
        }
        if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
            return true; // GIF
        }
        if bytes.len() >= 2 && &bytes[..2] == b"BM" {
            return true; // BMP
        }
        if bytes.len() >= 4 && (&bytes[..4] == b"II\x2A\x00" || &bytes[..4] == b"MM\x00\x2A") {
            return true; // TIFF
        }
        false
    }

    /// Fetches compressed bytes for `url` and shapes the FFI result: raw
    /// encoded bytes when Qt can decode them natively, otherwise RGBA
    /// decoded (bounded) on a blocking thread via the Rust `image` crate.
    async fn fetch_image_result(
        request_id: u64,
        url: String,
        max_width: u32,
        max_height: u32,
        qt_supports_webp: bool,
    ) -> ffi::ImageResultData {
        let failure = |error: String| ffi::ImageResultData {
            request_id,
            ok: false,
            encoded: false,
            width: 0,
            height: 0,
            data: Vec::new(),
            error,
        };
        let bytes = match client_core::image_cache::request_image_bytes_async(url.clone()).await {
            Ok(bytes) => bytes,
            Err(error) => return failure(error),
        };
        if qt_can_decode_bytes(&bytes, qt_supports_webp) {
            return ffi::ImageResultData {
                request_id,
                ok: true,
                encoded: true,
                width: 0,
                height: 0,
                data: bytes.to_vec(),
                error: String::new(),
            };
        }
        // Bounded by client-core's shared decode semaphore, with the
        // permit held inside the blocking closure so an aborted request
        // cannot free the slot while its decode is still running.
        match client_core::image_cache::decode_bytes_to_rgba_async(bytes, max_width, max_height)
            .await
        {
            Ok(image) => ffi::ImageResultData {
                request_id,
                ok: true,
                encoded: false,
                width: image.width,
                height: image.height,
                data: image.pixels.to_vec(),
                error: String::new(),
            },
            Err(error) => {
                // The decoder rejected bytes the fetch layer admitted to
                // the shared caches; do not keep serving them.
                client_core::image_cache::invalidate_cached_image_bytes(&url);
                failure(error)
            }
        }
    }

    impl Drop for SessionHandle {
        fn drop(&mut self) {
            self.abort_image_tasks();
            if self.startup_task.is_some() {
                let _ = self.shutdown_inner();
            }
        }
    }

    /// [`UiSink`] implementation forwarding `client-core` events up to Qt C++.
    #[derive(Clone)]
    pub(super) struct QtUiSink {
        on_event: Arc<dyn Fn(&UiEvent) + Send + Sync>,
        on_quit: Arc<dyn Fn() + Send + Sync>,
    }

    impl QtUiSink {
        pub(super) fn new(
            on_event: impl Fn(&UiEvent) + Send + Sync + 'static,
            on_quit: impl Fn() + Send + Sync + 'static,
        ) -> Self {
            Self {
                on_event: Arc::new(on_event),
                on_quit: Arc::new(on_quit),
            }
        }
    }

    impl UiSink for QtUiSink {
        fn send(&self, event: UiEvent) {
            (self.on_event)(&event);
        }

        fn quit(&self) {
            (self.on_quit)();
        }
    }

    fn build_tokio_runtime() -> Result<Runtime, String> {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("stremio-qt-tokio")
            .build()
            .map_err(|error| format!("failed to start Tokio runtime: {error}"))
    }

    fn dispatch_session_started(receiver: usize, result: Result<(), &str>) {
        #[cfg(not(test))]
        match result {
            Ok(()) => ffi::on_session_started(receiver, true, ""),
            Err(error) => ffi::on_session_started(receiver, false, error),
        }
        #[cfg(test)]
        let _ = (receiver, result);
    }

    fn dispatch_ui_quit(receiver: usize) {
        #[cfg(not(test))]
        ffi::on_ui_quit(receiver);
        #[cfg(test)]
        let _ = receiver;
    }

    pub(super) fn bridge_info() -> ffi::BridgeInfo {
        ffi::BridgeInfo {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            target: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            greeting: "Connected to Rust via CXX".to_owned(),
        }
    }

    pub(super) fn run_crash_reporter_from_args() -> Result<bool, String> {
        client_core::crash_handler::run_helper_from_args(None).map_err(|error| error.to_string())
    }

    pub(super) fn community_addons_revision_is_current(revision: u64) -> bool {
        client_core::community_addons::is_revision_current(revision)
    }

    pub(super) fn ping(message: &str) -> String {
        let trimmed = message.trim();
        if trimmed.is_empty() {
            "Rust pong (empty message)".to_owned()
        } else {
            format!("Rust pong: {trimmed}")
        }
    }

    enum LoggerState {
        Uninitialized,
        Active {
            _guards: client_core::logger::LoggerGuards,
        },
        Finalized,
    }

    static LOGGER_GUARDS: OnceLock<Mutex<LoggerState>> = OnceLock::new();

    fn retain_logger_guards(paths: &client_core::paths::AppPaths) {
        let guards = LOGGER_GUARDS.get_or_init(|| Mutex::new(LoggerState::Uninitialized));
        let mut guards = guards
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !matches!(*guards, LoggerState::Uninitialized) {
            return;
        }

        let profile = client_core::performance::ProfileConfig::from_args(std::env::args());
        match client_core::logger::init_logger(&profile, paths) {
            Ok(logger_guards) => {
                *guards = LoggerState::Active {
                    _guards: logger_guards,
                };
            }
            Err(error) => {
                #[expect(
                    clippy::print_stderr,
                    reason = "Fallback when logger initialization itself fails"
                )]
                {
                    eprintln!("failed to initialize logger: {error}");
                }
            }
        }
    }

    pub(super) fn finalize_logger_guards() {
        let guards = LOGGER_GUARDS.get_or_init(|| Mutex::new(LoggerState::Uninitialized));
        let mut guards = guards
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous = std::mem::replace(&mut *guards, LoggerState::Finalized);
        drop(previous);
    }

    pub(super) fn start_session(receiver: usize) -> Result<Box<SessionHandle>, String> {
        let runtime = build_tokio_runtime()?;
        let PrimaryInstance {
            initial_command,
            commands,
            ..
        } = match runtime.block_on(single_instance::acquire(std::env::args_os())) {
            Ok(InstanceStartup::Primary(instance)) => instance,
            Ok(InstanceStartup::Forwarded) => {
                runtime.shutdown_timeout(Duration::from_secs(2));
                dispatch_ui_quit(receiver);
                return Ok(Box::new(SessionHandle {
                    runtime: None,
                    startup_task: None,
                    ui_state: None,
                    controllers: Arc::new(Mutex::new(None)),
                    image_tasks: Arc::new(Mutex::new(HashMap::new())),
                }));
            }
            Err(error) => {
                runtime.shutdown_timeout(Duration::from_secs(2));
                return Err(format!("failed to acquire single instance: {error}"));
            }
        };

        let app_paths = match paths::initialize() {
            Ok(paths) => paths,
            Err(error) => {
                runtime.shutdown_timeout(Duration::from_secs(2));
                return Err(format!("failed to initialize paths: {error}"));
            }
        };
        retain_logger_guards(app_paths);

        let navigation = NavigationController::new(0);
        let ui_state = Arc::new(AppUiState::default());
        let handle_ui_state = Arc::clone(&ui_state);
        let controllers = Arc::new(Mutex::new(None));

        let ui = UiHandle::new(QtUiSink::new(
            {
                let ui_state = Arc::clone(&ui_state);
                let controllers = Arc::downgrade(&controllers);
                move |event| {
                    dispatch_ui_event(receiver, &ui_state, &controllers, event);
                }
            },
            move || dispatch_ui_quit(receiver),
        ));
        ui.emit(UiEvent::Loading(true));

        let runtime_handle = runtime.handle().clone();
        let controllers_for_startup = Arc::clone(&controllers);
        let startup_task = runtime.spawn(async move {
            let media_session = Arc::new(MediaSession::new(Box::new(|_event| {})));

            match AppSession::start(SessionStartOptions {
                ui,
                navigation,
                ui_state,
                initial_command,
                commands,
                media_session,
            })
            .await
            {
                Ok(session) => {
                    let active = ActiveControllers::from_session(&session, runtime_handle);
                    *controllers_for_startup
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(active.clone());
                    dispatch_initial_state(receiver, &active);
                    dispatch_session_started(receiver, Ok(()));
                    Ok(session)
                }
                Err(error) => {
                    let mut message = error.to_string();
                    if let Err(checkpoint_error) = client_core::db::close_and_checkpoint_db().await
                    {
                        message = format!(
                            "{message} (database WAL checkpoint failed: {checkpoint_error})"
                        );
                    }
                    client_core::app_session::clear_runtime_handle();
                    dispatch_session_started(receiver, Err(&message));
                    Err(message)
                }
            }
        });

        Ok(Box::new(SessionHandle {
            runtime: Some(runtime),
            startup_task: Some(startup_task),
            ui_state: Some(handle_ui_state),
            controllers,
            image_tasks: Arc::new(Mutex::new(HashMap::new())),
        }))
    }

    #[expect(
        clippy::boxed_local,
        reason = "The CXX interface transfers the session handle as a Box"
    )]
    pub(super) fn shutdown_session(mut handle: Box<SessionHandle>) -> Result<(), String> {
        handle.shutdown_inner()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn qt_can_decode_bytes_matches_plugin_coverage() {
            // WebP is only decodable by Qt when the qwebp plugin is present.
            let webp = [b'R', b'I', b'F', b'F', 0, 0, 0, 0, b'W', b'E', b'B', b'P'];
            assert!(qt_can_decode_bytes(&webp, true));
            assert!(!qt_can_decode_bytes(&webp, false));

            // Standard plugin formats are always handed to Qt encoded.
            assert!(qt_can_decode_bytes(
                &[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'],
                false
            ));
            assert!(qt_can_decode_bytes(&[0xFF, 0xD8, 0xFF, 0xE0], false));
            assert!(qt_can_decode_bytes(b"GIF89a", false));
            assert!(qt_can_decode_bytes(b"BM....", false));
            assert!(qt_can_decode_bytes(b"II\x2A\x00", false));
            assert!(qt_can_decode_bytes(b"MM\x00\x2A", false));

            // Unknown payloads fall back to the Rust decoder.
            assert!(!qt_can_decode_bytes(b"not an image", true));
            assert!(!qt_can_decode_bytes(&[], true));
        }
    }
}

pub use bridge_impl::ffi::BridgeInfo;
