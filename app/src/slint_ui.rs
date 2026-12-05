//! Slint presentation adapter implementing [`client_core::ui::UiSink`].
//!
//! All business-logic mutations flow out of `client-core` as typed [`UiEvent`]
//! values and are marshaled onto the Slint UI thread here via
//! [`slint::invoke_from_event_loop`].

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    sync::{Arc, Mutex},
};

use client_core::{
    config::{AppConfig, RgbaColor},
    customization::{HomeLayoutPreset, ThemeManifestV1},
    image_cache,
    models::{media_grid_metrics_for_width, settings::SettingsBootstrapView},
    mpv_integration::NativePlaybackBridge,
    navigation::{DetailsPresentation, NavigationController, NavigationSnapshot},
    playback::TrailerPreview,
    ui::{
        AddonDetailsSyncView, AddonItemView, BoardSectionView, BoardSyncView, CalendarCellView,
        CalendarMediaItemView, CalendarRowView, CalendarSyncView, CastDeviceView,
        DataExportSyncView, DetailsSyncView, DiscoverFilterOptionView, DiscoverSyncView,
        DownloadItemView, EpisodeItemView, LibrarySyncView, MediaCardView,
        OmniphonyAudioSettingsView, PlayerEpisodeSelectorView, PlayerOpeningView, PlayerStateDelta,
        PluginActionView, ProfileItemView, RgbaImage, SearchResultsSyncView, SearchSuggestionView,
        SettingsSyncView, StartupConfigView, StreamLinkView, TaskbarButtonState,
        ThemeAppearanceUpdate, UiEvent, UiSink, UpdateAvailableView, UpdateDialogStatus,
        UpdateSettingsState, UpdateSettingsView,
    },
    ui_state::AppUiState,
};
use slint::{
    ComponentHandle, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel, Weak,
    winit_030::WinitWindowAccessor as _,
};

use crate::{
    AddonItem, BoardSection, CalendarCell, CalendarMediaItem, CalendarRow, CastDevice,
    DiscoverFilterOption, DiscoverRow, DownloadItem, EpisodeItem, LibraryRow, MainWindow,
    MediaCardItem, OmniphonyAudioSettings, PluginAction, ProfileItem, SearchSuggestion, StreamLink,
    Theme,
    player_renderer::{PipController, set_player_cursor_hidden},
    taskbar_media, tray,
};

thread_local! {
    static PIP_CONTROLLER: RefCell<PipController> = RefCell::new(PipController::default());
}

/// Bridges thread-safe [`UiEvent`] emissions from `client-core` into `MainWindow`
/// properties and platform UI helpers.
#[derive(Clone)]
pub struct SlintUiSink(Arc<SlintUiSinkInner>);

struct SlintUiSinkInner {
    ui: Weak<MainWindow>,
    tray_view: Mutex<Option<tray::TrayView>>,
    navigation: NavigationController,
    ui_state: Arc<AppUiState>,
    playback_bridge: Mutex<Option<NativePlaybackBridge>>,
}

impl SlintUiSink {
    pub fn new(
        ui: Weak<MainWindow>,
        navigation: NavigationController,
        ui_state: Arc<AppUiState>,
    ) -> Self {
        Self(Arc::new(SlintUiSinkInner {
            ui,
            tray_view: Mutex::new(None),
            navigation,
            ui_state,
            playback_bridge: Mutex::new(None),
        }))
    }

    pub fn set_tray_view(&self, tray_view: tray::TrayView) {
        *self
            .0
            .tray_view
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tray_view);
    }

    pub fn attach_playback_bridge(&self, bridge: Option<NativePlaybackBridge>) {
        *self
            .0
            .playback_bridge
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = bridge;
    }

    fn tray_view_clone(&self) -> Option<tray::TrayView> {
        self.0
            .tray_view
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn playback_bridge_clone(&self) -> Option<NativePlaybackBridge> {
        self.0
            .playback_bridge
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl UiSink for SlintUiSink {
    fn send(&self, event: UiEvent) {
        match &event {
            UiEvent::TaskbarMediaState(state) => {
                taskbar_media::set_state(map_taskbar_state(*state));
                return;
            }
            UiEvent::TaskbarMediaProgress {
                position_secs,
                duration_secs,
            } => {
                taskbar_media::set_progress(*position_secs, *duration_secs);
                return;
            }
            UiEvent::PlayLocalFile { path, title } => {
                if let Some(bridge) = self.playback_bridge_clone() {
                    bridge.play_local_file(&self.0.navigation, path, title);
                }
                return;
            }
            _ => {}
        }

        let ui_weak = self.0.ui.clone();
        let tray_view = self.tray_view_clone();
        let ui_state = Arc::clone(&self.0.ui_state);
        let navigation = self.0.navigation.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            apply_ui_event(&ui, &ui_state, &navigation, tray_view.as_ref(), event);
        });
    }

    fn quit(&self) {
        let _ = slint::quit_event_loop();
    }
}

pub fn toggle_pip(ui: &MainWindow) {
    let active = PIP_CONTROLLER.with_borrow_mut(|pip| {
        ui.window()
            .with_winit_window(|window| pip.toggle(window))
            .unwrap_or_else(|| pip.is_active())
    });
    ui.set_player_pip_active(active);
    ui.set_is_fullscreen(ui.window().is_fullscreen());
}

pub fn restore_player_window_mode(ui: &MainWindow) {
    exit_pip(ui);
    if ui.window().is_fullscreen() {
        ui.window().set_fullscreen(false);
        ui.set_is_fullscreen(false);
    }
}

pub fn exit_pip(ui: &MainWindow) {
    let active = PIP_CONTROLLER.with_borrow_mut(|pip| {
        if pip.is_active() {
            ui.window().with_winit_window(|window| pip.exit(window));
        }
        pip.is_active()
    });
    ui.set_player_pip_active(active);
    ui.set_is_fullscreen(ui.window().is_fullscreen());
}

pub fn project_navigation(ui: &MainWindow, state: &NavigationSnapshot) {
    ui.set_active_tab(state.active_tab_index());
    ui.set_show_details(state.show_details());
    ui.set_show_player(state.show_player());
    ui.set_addon_details_open(state.show_addon_details());
}

pub fn rgba_to_slint(c: RgbaColor) -> slint::Color {
    slint::Color::from_argb_u8(c.a, c.r, c.g, c.b)
}

pub fn slint_to_rgba(c: slint::Color) -> RgbaColor {
    RgbaColor {
        r: c.red(),
        g: c.green(),
        b: c.blue(),
        a: c.alpha(),
    }
}

pub fn parse_slint_color(hex: &str) -> Option<slint::Color> {
    client_core::config::parse_rgba_hex(hex).map(rgba_to_slint)
}

pub fn apply_theme(ui: &MainWindow, config: &AppConfig) {
    let theme = ui.global::<Theme>();
    macro_rules! set_color {
        ($value:expr, $setter:ident) => {
            if let Some(color) = parse_slint_color($value) {
                theme.$setter(color);
            }
        };
    }

    set_color!(&config.theme.background, set_background);
    set_color!(&config.theme.secondary_background, set_secondary_background);
    set_color!(&config.theme.sidebar_background, set_sidebar_background);
    set_color!(&config.theme.modal_background, set_modal_background);
    set_color!(&config.theme.drawer_background, set_drawer_background);
    set_color!(&config.theme.control_background, set_control_background);
    set_color!(&config.theme.overlay, set_overlay);
    set_color!(&config.theme.overlay_hover, set_overlay_hover);
    set_color!(&config.theme.overlay_pressed, set_overlay_pressed);
    set_color!(&config.theme.divider, set_divider);
    set_color!(&config.theme.scrim, set_scrim);
    set_color!(&config.theme.accent, set_accent);
    set_color!(&config.theme.accent_hover, set_accent_hover);
    set_color!(&config.theme.success, set_success);
    set_color!(&config.theme.warning, set_warning);
    set_color!(&config.theme.info, set_info);
    set_color!(&config.theme.danger, set_danger);
    set_color!(&config.theme.focus, set_focus);
    set_color!(&config.theme.title_bar, set_title_bar);
    set_color!(&config.theme.card_background, set_card_background);
    set_color!(&config.theme.card_border, set_card_border);
    set_color!(&config.theme.text_primary, set_text_primary);
    set_color!(&config.theme.text_secondary, set_text_secondary);
    set_color!(&config.theme.text_muted, set_text_muted);
    set_color!(&config.theme.skeleton_base, set_skeleton_base);
    set_color!(&config.theme.skeleton_shimmer, set_skeleton_shimmer);
    if !config.theme.font_family.is_empty() {
        theme.set_font_family(config.theme.font_family.as_str().into());
    }
    theme.set_active_preset_idx(config.theme.active_preset_idx);
}

pub fn apply_theme_manifest(ui: &MainWindow, manifest: &ThemeManifestV1) {
    if manifest.validate().is_err() {
        return;
    }
    let theme = ui.global::<Theme>();
    if let Some(color) = parse_slint_color(&manifest.colors.background) {
        theme.set_background(color);
    }
    if let Some(color) = parse_slint_color(&manifest.colors.surface) {
        theme.set_card_background(color);
        theme.set_modal_background(color);
    }
    if let Some(color) = parse_slint_color(&manifest.colors.text) {
        theme.set_text_primary(color);
        theme.set_primary_foreground(color);
    }
    if let Some(color) = parse_slint_color(&manifest.colors.accent) {
        theme.set_accent(color);
        theme.set_primary_accent(color);
    }
    if let Some(color) = parse_slint_color(&manifest.colors.focus) {
        theme.set_focus(color);
    }
    theme.set_root_font_size(16.0 * manifest.density);
    ui.set_home_layout_preset(home_layout_label(manifest.layout).into());
}

fn home_layout_label(layout: HomeLayoutPreset) -> &'static str {
    match layout {
        HomeLayoutPreset::SideRail => "Side Rail",
        HomeLayoutPreset::TopBar => "Top Bar",
        HomeLayoutPreset::Minimal => "Minimal",
        HomeLayoutPreset::Classic => "Classic Home",
    }
}

fn map_taskbar_state(state: TaskbarButtonState) -> taskbar_media::ButtonState {
    match state {
        TaskbarButtonState::Hidden => taskbar_media::ButtonState::Hidden,
        TaskbarButtonState::Playing => taskbar_media::ButtonState::Playing,
        TaskbarButtonState::Paused => taskbar_media::ButtonState::Paused,
    }
}

fn apply_ui_event(
    ui: &MainWindow,
    ui_state: &AppUiState,
    navigation: &client_core::navigation::NavigationController,
    tray_view: Option<&tray::TrayView>,
    event: UiEvent,
) {
    match event {
        UiEvent::ShowWindow => tray::show_window(ui),
        UiEvent::Loading(loading) => ui.set_loading(loading),
        UiEvent::ErrorMessage(msg) => ui.set_error_message(msg.into()),
        UiEvent::CoreError(msg) => {
            ui.set_error_message(msg.into());
            ui.set_loading(false);
            ui.set_details_loading(false);
        }
        UiEvent::SetLocale(locale) => {
            if let Err(error) = slint::select_bundled_translation(&locale) {
                tracing::warn!(%error, %locale, "failed to select bundled translation");
            }
        }
        UiEvent::ImagesRefreshed(urls) => refresh_cached_media_images(ui, &urls),
        UiEvent::StartupConfigLoaded(view) => apply_startup_config(ui, view),
        UiEvent::ThemeAppearance(ThemeAppearanceUpdate::Config(cfg)) => apply_theme(ui, &cfg),
        UiEvent::ThemeAppearance(ThemeAppearanceUpdate::Manifest(manifest)) => {
            apply_theme_manifest(ui, &manifest)
        }
        UiEvent::HomeLayoutPreset(preset) => ui.set_home_layout_preset(preset.into()),
        UiEvent::ServerStatus { url, status } => {
            ui.set_server_url(url.into());
            ui.set_server_status(status.into());
        }
        UiEvent::RankingSettings {
            mode,
            show_filtered,
        } => {
            ui.set_detail_ranking_mode(mode.into());
            ui.set_detail_show_filtered(show_filtered);
        }
        UiEvent::HoverPreviewConfig { enabled, delay_ms } => {
            ui.set_hover_preview_enabled(enabled);
            ui.set_hover_preview_delay_ms(delay_ms);
        }
        UiEvent::SettingsBootstrapped(view) => apply_settings_bootstrap(ui, view),

        UiEvent::NavigationChanged(snapshot) => {
            ui_state.set_addon_details_open(snapshot.show_addon_details());
            project_navigation(ui, &snapshot);
        }
        UiEvent::SelectTab(tab) => ui.invoke_tab_changed(tab as i32),
        UiEvent::SelectLibraryContinueWatching => {
            ui_state.mark_continue_watching_tab_entry();
            ui.invoke_tab_changed(client_core::navigation::Tab::Library as i32);
        }

        UiEvent::AuthUpdated {
            email,
            avatar_letter,
            avatar_image,
            has_avatar_image,
        } => {
            ui.set_username(email.into());
            ui.set_avatar_letter(avatar_letter.into());
            ui.set_has_avatar_image(has_avatar_image);
            ui.set_avatar_image(avatar_image.map(rgba_image_to_slint).unwrap_or_default());
            ui.set_loading(false);
            ui.set_error_message("".into());
        }
        UiEvent::AuthLoading(loading) => {
            ui.set_loading(loading);
            if loading {
                ui.set_error_message("".into());
            }
        }
        UiEvent::AuthError(error) => {
            ui.set_loading(false);
            ui.set_error_message(error.into());
        }
        UiEvent::GuestLogin => {
            ui.set_username("Guest".into());
            ui.set_avatar_letter("G".into());
            ui.set_has_avatar_image(false);
            ui.set_avatar_image(slint::Image::default());
            ui.set_loading(false);
            ui.set_error_message("".into());
        }
        UiEvent::LoggedOut => {
            ui.set_username("".into());
            ui.set_avatar_letter("U".into());
            ui.set_has_avatar_image(false);
            ui.set_avatar_image(slint::Image::default());
            ui.set_loading(false);
            ui.set_error_message("".into());
        }

        UiEvent::EventModalUpdated(modal) => match modal {
            Some(modal) => {
                ui_state.set_event_modal_addon_manifest_url(modal.addon_manifest_url.clone());
                ui.set_event_modal_id(modal.id.into());
                ui.set_event_modal_title(modal.title.into());
                ui.set_event_modal_message(modal.message.into());
                ui.set_event_modal_addon_name(modal.addon_name.into());
                ui.set_event_modal_addon_manifest_url(modal.addon_manifest_url.into());
                ui.set_event_modal_external_url(modal.external_url.into());
                ui.set_event_modal_artwork(
                    modal.artwork.map(rgba_image_to_slint).unwrap_or_default(),
                );
                ui.set_event_modal_open(true);
            }
            None => {
                ui_state.set_event_modal_addon_manifest_url(String::new());
                ui.set_event_modal_open(false);
            }
        },
        UiEvent::OnboardingOpen(open) => ui.set_onboarding_dialog_open(open),
        UiEvent::OnboardingChangelog(text) => {
            ui.set_onboarding_changelog_text(to_styled_text(&text));
        }

        UiEvent::BoardSynced(view) => apply_board_sync(ui, view),
        UiEvent::DiscoverSynced(view) => apply_discover_sync(ui, view),
        UiEvent::DiscoverHasNextPage(has_next) => ui.set_discover_has_next_page(has_next),
        UiEvent::DiscoverResetScroll => ui.set_discover_scroll_y(0.0),
        UiEvent::LibraryResetScroll => ui.set_library_scroll_y(0.0),
        UiEvent::LibrarySynced(view) => apply_library_sync(ui, ui_state, view),
        UiEvent::LibraryMeta {
            has_next_page,
            authenticated,
        } => {
            ui.set_library_has_next_page(has_next_page);
            ui.set_library_authenticated(authenticated);
        }
        UiEvent::LibraryContinueWatchingMode(enabled) => {
            ui.set_library_continue_watching_mode(enabled);
        }
        UiEvent::CalendarLoading(loading) => ui.set_calendar_loading(loading),
        UiEvent::CalendarSynced(view) => apply_calendar_sync(ui, view),
        UiEvent::SearchLocalSynced(suggestions) => {
            let items: Vec<SearchSuggestion> =
                suggestions.into_iter().map(to_search_suggestion).collect();
            ui.set_search_suggestions(ModelRc::new(VecModel::from(items)));
        }
        UiEvent::SearchSubmitted { query } => {
            thread_local! {
                static LAST_SUBMITTED_QUERY: RefCell<Option<String>> = const { RefCell::new(None) };
            }
            let query_changed = LAST_SUBMITTED_QUERY.with(|last| {
                let mut last = last.borrow_mut();
                let changed = last.as_deref() != Some(query.as_str());
                *last = Some(query.clone());
                changed
            });
            ui.set_search_query(query.into());
            ui.set_search_suggestions(ModelRc::new(VecModel::default()));
            if query_changed {
                ui.set_search_sections(ModelRc::new(VecModel::default()));
                ui.set_search_catalog_count(0);
            }
        }
        UiEvent::SearchResultsSynced(view) => apply_search_results_sync(ui, view),

        UiEvent::AddonsSynced {
            has_next_page,
            items,
        } => {
            let addons: Vec<AddonItem> = items.into_iter().map(to_addon_item).collect();
            ui.set_addons_list(ModelRc::new(VecModel::from(addons)));
            ui.set_addons_has_next_page(has_next_page);
        }
        UiEvent::AddonDetailsSynced(view) => apply_addon_details_sync(ui, view),
        UiEvent::OpenAddonDetails(url) => ui.invoke_open_addon_details(url.into()),
        UiEvent::CommunityAddonsLoading => {
            ui.set_addons_community_loading(true);
            ui.set_addons_community_available(true);
        }
        UiEvent::CommunityAddonsLoaded {
            items,
            has_next_page,
            append,
            revision,
        } => {
            if !client_core::community_addons::is_revision_current(revision) {
                return;
            }
            let mapped: Vec<AddonItem> = items.into_iter().map(to_addon_item).collect();
            if append {
                let mut existing: Vec<AddonItem> = ui.get_addons_community_list().iter().collect();
                existing.extend(mapped);
                ui.set_addons_community_list(ModelRc::new(VecModel::from(existing)));
            } else {
                ui.set_addons_community_list(ModelRc::new(VecModel::from(mapped)));
            }
            ui.set_addons_community_has_next_page(has_next_page);
            ui.set_addons_community_available(true);
            ui.set_addons_community_loading(false);
        }
        UiEvent::CommunityAddonsUnavailable { message, revision } => {
            if !client_core::community_addons::is_revision_current(revision) {
                return;
            }
            ui.set_addons_community_loading(false);
            ui.set_addons_community_available(false);
            ui.set_error_message(message.into());
        }
        UiEvent::CommunityAdultUnlocked => ui.set_addons_community_adult_unlocked(true),

        UiEvent::DetailsLoading(loading) => ui.set_details_loading(loading),
        UiEvent::DetailsSynced(view) => apply_details_sync(ui, navigation, view),
        UiEvent::DetailsLibraryFlagsUpdated {
            is_in_library,
            is_watched,
            notifications_enabled,
        } => {
            ui.set_detail_is_in_library(is_in_library);
            ui.set_detail_is_watched(is_watched);
            ui.set_detail_notifications_enabled(notifications_enabled);
        }
        UiEvent::DetailsActiveSeason(season) => ui.set_detail_active_season(season),
        UiEvent::DetailsTrailerSelectionId(id) => ui.set_detail_trailer_selection_id(id.into()),
        UiEvent::StreamSelectionsSynced { streams, providers } => {
            let links: Vec<StreamLink> = streams.into_iter().map(to_stream_link).collect();
            ui.set_stream_links(ModelRc::new(VecModel::from(links)));
            let provider_list: Vec<SharedString> =
                providers.into_iter().map(SharedString::from).collect();
            ui.set_detail_stream_providers(ModelRc::new(VecModel::from(provider_list)));
        }
        UiEvent::DetailsStreamLoadingCount(count) => ui.set_detail_stream_loading_count(count),
        UiEvent::StreamingStatsUpdated(stats) => match stats {
            Some(stats) => {
                ui.set_player_download_speed(stats.download_speed.into());
                ui.set_player_upload_speed(stats.upload_speed.into());
                ui.set_player_peer_count(stats.peer_count);
                ui.set_player_stream_progress(stats.stream_progress);
            }
            None => {
                ui.set_player_download_speed("".into());
                ui.set_player_upload_speed("".into());
                ui.set_player_peer_count(0);
                ui.set_player_stream_progress(0.0);
            }
        },
        UiEvent::CastDevicesUpdated { devices, loading } => {
            let mapped: Vec<CastDevice> = devices
                .into_iter()
                .map(|d: CastDeviceView| CastDevice {
                    id: d.id.into(),
                    name: d.name.into(),
                })
                .collect();
            ui.set_player_cast_devices(ModelRc::new(VecModel::from(mapped)));
            ui.set_player_cast_devices_loading(loading);
        }

        UiEvent::RatingsCleared => {
            ui.set_detail_rt_rating("".into());
            ui.set_detail_metacritic_rating("".into());
            ui.set_detail_letterboxd_rating("".into());
            ui.set_detail_anilist_rating("".into());
            ui.set_detail_kitsu_rating("".into());
        }
        UiEvent::RatingsUpdated { media_id, ratings } => {
            if client_core::ratings::is_media_current(&media_id) {
                ui.set_detail_rt_rating(ratings.rotten_tomatoes.unwrap_or_default().into());
                ui.set_detail_metacritic_rating(ratings.metacritic.unwrap_or_default().into());
                ui.set_detail_letterboxd_rating(ratings.letterboxd.unwrap_or_default().into());
                ui.set_detail_anilist_rating(ratings.anilist.unwrap_or_default().into());
                ui.set_detail_kitsu_rating(ratings.kitsu.unwrap_or_default().into());
            }
        }
        UiEvent::EnrichmentStarted { external_id, token } => {
            if client_core::metadata_enrichment::is_token_current(token) {
                ui.set_detail_enrichment_id(external_id.into());
                ui.set_detail_enrichment_summary("".into());
                ui.set_detail_enrichment_attribution_url("".into());
            }
        }
        UiEvent::EnrichmentUpdated {
            external_id,
            summary,
            attribution_url,
            token,
        } => {
            if client_core::metadata_enrichment::is_token_current(token)
                && ui.get_detail_enrichment_id().as_str() == external_id
            {
                ui.set_detail_enrichment_summary(summary.into());
                ui.set_detail_enrichment_attribution_url(attribution_url.into());
            }
        }

        UiEvent::PlayerOpening(opening) => apply_player_opening(ui, opening),
        UiEvent::PlayerStateChanged(pending) => {
            if let Some(delta) = pending.take() {
                apply_player_delta(ui, delta);
            }
        }
        UiEvent::PlayerTitle(title) => ui.set_player_title(title.into()),
        UiEvent::PlayerResetForLoad {
            clear_error,
            loading,
            local_stream_label,
        } => {
            if clear_error {
                ui.set_player_error("".into());
            }
            ui.set_player_loading(loading);
            if let Some(label) = local_stream_label {
                ui.set_player_stream_name(label.into());
                ui.set_player_is_series(false);
            }
            ui.set_player_ab_loop_a(-1.0);
            ui.set_player_ab_loop_b(-1.0);
            ui.set_player_show_skip_button(false);
        }
        UiEvent::PlayerError(error) => {
            ui.set_player_loading(false);
            ui.set_player_error(error.into());
        }
        UiEvent::PlayerStatusMessage(msg) => ui.set_player_status_message(msg.into()),
        UiEvent::PlayerSleepTimerLabel(label) => ui.set_player_sleep_timer_label(label.into()),
        UiEvent::PlayerSkipSegment { visible, label } => {
            ui.set_player_show_skip_button(visible);
            ui.set_player_skip_button_label(label.into());
        }
        UiEvent::PlayerLastCapturePath(path) => ui.set_player_last_capture_path(path.into()),
        UiEvent::PlayerSubtitlePrefs {
            delay_seconds,
            size_percent,
            offset_percent,
            seek_step_seconds,
            short_seek_step_seconds,
        } => {
            if let Some(v) = delay_seconds {
                ui.set_player_subtitle_delay_seconds(v);
            }
            if let Some(v) = size_percent {
                ui.set_player_subtitle_size_percent(v);
            }
            if let Some(v) = offset_percent {
                ui.set_player_subtitle_offset_percent(v);
            }
            if let Some(v) = seek_step_seconds {
                ui.set_player_seek_step_seconds(v);
            }
            if let Some(v) = short_seek_step_seconds {
                ui.set_player_short_seek_step_seconds(v);
            }
        }
        UiEvent::PlayerShaderUpdated(proj) => {
            ui.set_player_active_shader_preset(proj.active_preset.index() as i32);
            ui.set_player_shader_status(proj.status.into());
            ui.set_player_shader_preset_available(ModelRc::new(VecModel::from(
                proj.availability.to_vec(),
            )));
        }
        UiEvent::PlayerEpisodeSelectorUpdated(selector) => match selector {
            Some(sel) => apply_player_episode_selector(ui, *sel),
            None => {
                ui.set_player_seasons(ModelRc::default());
                ui.set_player_episodes(ModelRc::default());
                ui.set_player_active_episode_idx(0);
                ui.set_player_has_next_episode(false);
            }
        },
        UiEvent::PlayerActiveEpisodeIdx(idx) => ui.set_player_active_episode_idx(idx),
        UiEvent::PlayerEpisodeFallbackToDetails {
            episode_idx,
            clear_episode_selector,
        } => {
            restore_player_window_mode(ui);
            ui.set_detail_active_episode_idx(episode_idx);
            ui.set_detail_in_stream_view(true);
            if clear_episode_selector {
                ui.set_player_seasons(ModelRc::default());
                ui.set_player_episodes(ModelRc::default());
                ui.set_player_active_episode_idx(0);
                ui.set_player_has_next_episode(false);
            }
        }
        UiEvent::PlayerHdrUpdated {
            mode,
            content_hdr,
            passthrough_available,
            status_message,
        } => {
            ui.set_player_hdr_mode(mode);
            ui.set_player_hdr_content(content_hdr);
            ui.set_player_hdr_passthrough_available(passthrough_available);
            if let Some(message) = status_message {
                ui.set_player_status_message(message.into());
            }
        }
        UiEvent::PlayerFocusAppShortcuts => ui.invoke_focus_app_shortcuts(),
        UiEvent::PlayerControlsVisible(visible) => {
            ui.set_player_controls_visible(visible);
            if visible {
                set_player_cursor_hidden(ui, false);
            }
        }
        UiEvent::PlayerAutoHideElapsed => {
            if !ui.get_player_paused() && !ui.get_player_menu_open() {
                ui.set_player_controls_visible(false);
                set_player_cursor_hidden(ui, true);
            }
        }
        UiEvent::PlayerExitPip => exit_pip(ui),
        UiEvent::PlayerExitedCleanup => {
            set_player_cursor_hidden(ui, false);
            exit_pip(ui);
            ui.invoke_close_player_menus();
            ui.set_player_loading(false);
            ui.set_player_buffering(false);
            ui.set_player_buffering_percent(0.0);
            ui.set_player_paused(true);
            ui.set_player_progress(0.0);
            ui.set_player_duration_seconds(0.0);
            ui.set_player_elapsed_time_str("00:00".into());
            ui.set_player_total_time_str("00:00".into());
            ui.set_player_video_frame(slint::Image::default());
            ui.set_player_has_video_frame(false);
            ui.set_player_error("".into());
            ui.set_player_status_message("".into());
            ui.set_player_ab_loop_a(-1.0);
            ui.set_player_ab_loop_b(-1.0);
            ui.set_player_sleep_timer_label("".into());
            ui.set_player_show_skip_button(false);
            ui.set_player_download_speed("".into());
            ui.set_player_upload_speed("".into());
            ui.set_player_peer_count(0);
            ui.set_player_stream_progress(0.0);
            ui.set_player_subtitles_tracks(ModelRc::default());
            ui.set_player_subtitle_track_languages(ModelRc::default());
            ui.set_player_subtitle_track_origins(ModelRc::default());
            ui.set_player_subtitle_languages(ModelRc::default());
            ui.set_player_subtitle_language_track_indices(ModelRc::default());
            ui.set_player_audio_tracks(ModelRc::default());
            ui.set_player_audio_track_languages(ModelRc::default());
            ui.set_player_audio_track_labels(ModelRc::default());
            ui.set_player_active_subtitle_idx(-1);
            ui.set_player_active_secondary_subtitle_idx(-1);
            ui.set_player_active_audio_idx(0);
            ui.set_player_thumbnail_visible(false);
            ui.set_player_thumbnail_has_frame(false);
            ui.set_player_thumbnail_loading(false);
        }
        UiEvent::PlayerCloseRequested {
            clear_details_stream_view,
        } => {
            if clear_details_stream_view {
                ui.set_detail_in_stream_view(false);
            }
            ui.invoke_player_close();
        }
        UiEvent::TaskbarMediaState(_)
        | UiEvent::TaskbarMediaProgress { .. }
        | UiEvent::PlayLocalFile { .. } => {}

        UiEvent::SettingsSynced(view) => apply_settings_sync(ui, view),
        UiEvent::DataExportSynced(view) => apply_data_export_sync(ui, view),
        UiEvent::SpatialAudioSettingsUpdated {
            mode_label,
            omniphony,
        } => {
            if !mode_label.is_empty() {
                ui.set_settings_spatial_audio_mode(mode_label.into());
            }
            ui.set_settings_omniphony_audio(to_omniphony_settings(omniphony));
        }
        UiEvent::SpatialAudioStatus(status) => ui.set_settings_spatial_audio_status(status.into()),
        UiEvent::StreamingServerConfigUpdated {
            cache_size,
            seeding,
            dht,
            pex,
            lsd,
            server_version,
            torrent_profile,
        } => {
            ui.set_torrent_cache_size(cache_size.into());
            ui.set_settings_streaming_seeding(seeding);
            ui.set_settings_streaming_dht(dht);
            ui.set_settings_streaming_pex(pex);
            ui.set_settings_streaming_lsd(lsd);
            ui.set_settings_server_version(server_version.into());
            ui.set_settings_torrent_profile(torrent_profile.into());
        }
        UiEvent::TorrentCacheSize(size) => ui.set_torrent_cache_size(size.into()),
        UiEvent::StreamingLogsText(text) => ui.set_settings_streaming_logs_text(text.into()),

        UiEvent::UpdateSettingsChanged(view) => apply_update_settings(ui, tray_view, view),
        UiEvent::UpdateDialogAvailable(view) => apply_update_available(ui, tray_view, view),
        UiEvent::UpdateDialogInstalling { version } => {
            ui.set_update_dialog_version(version.into());
            ui.set_update_dialog_status_state(UpdateDialogStatus::Downloading as i32);
            ui.set_update_installing(true);
            ui.set_update_dialog_open(true);
            if let Some(tray) = tray_view {
                tray.set_update_installing(true);
            }
        }
        UiEvent::UpdateDialogError(status) => {
            ui.set_update_installing(false);
            ui.set_update_dialog_status_state(status as i32);
            if let Some(tray) = tray_view {
                tray.set_update_installing(false);
            }
        }
        UiEvent::UpdateDialogClosed => {
            ui.set_update_dialog_open(false);
            ui.set_update_installing(false);
            if let Some(tray) = tray_view {
                tray.set_update_installing(false);
            }
        }

        UiEvent::DownloadsUpdated {
            profile_id,
            items,
            loading,
            error,
        } => {
            if profile_id != core_env::active_profile_scope() {
                return;
            }
            let mapped: Vec<DownloadItem> = items.into_iter().map(to_download_item).collect();
            ui.set_download_items(ModelRc::new(VecModel::from(mapped)));
            ui.set_downloads_loading(loading);
            ui.set_downloads_error(error.unwrap_or_default().into());
        }
        UiEvent::DownloadsError(error) => {
            ui.set_downloads_loading(false);
            ui.set_downloads_error(error.into());
        }
        UiEvent::LocalLibraryUpdated { items, status } => {
            let metrics = media_grid_metrics_for_width(ui_state.logical_width());
            let col_count = metrics.columns.max(1);
            ui.set_local_library_scan_status(status.into());
            let cards: Vec<MediaCardItem> = items.into_iter().map(to_media_card_item).collect();
            let rows: Vec<LibraryRow> = cards
                .chunks(col_count)
                .map(|chunk| LibraryRow {
                    cols: ModelRc::new(VecModel::from(chunk.to_vec())),
                })
                .collect();
            ui.set_local_library_rows(ModelRc::new(VecModel::from(rows)));
        }
        UiEvent::LocalLibraryScanStatus(status) => {
            ui.set_local_library_scan_status(status.into());
        }
        UiEvent::PluginActions(actions) => {
            let mapped: Vec<PluginAction> = actions
                .into_iter()
                .map(|a: PluginActionView| PluginAction {
                    id: a.id.into(),
                    label: a.label.into(),
                    icon: a.icon.into(),
                })
                .collect();
            ui.set_plugin_actions(ModelRc::new(VecModel::from(mapped)));
        }

        UiEvent::HoverPreviewMetadata(trailer) => apply_hover_preview_metadata(ui, *trailer),
        UiEvent::HoverPreviewUpdated {
            projection,
            frame,
            clear_frame,
        } => {
            if !client_core::preview_player::is_generation_current(projection.generation) {
                return;
            }
            ui.set_hover_preview_loading(projection.loading);
            ui.set_hover_preview_muted(projection.muted);
            ui.set_hover_preview_status(projection.status.into());
            ui.set_hover_preview_has_frame(projection.has_frame);
            if clear_frame {
                ui.set_hover_preview_frame(slint::Image::default());
            } else if let Some(img) = frame {
                ui.set_hover_preview_frame(rgba_image_to_slint_uncached(img));
            }
        }
        UiEvent::HoverPreviewClose => {
            ui.set_hover_preview_frame(slint::Image::default());
            ui.set_hover_preview_has_frame(false);
            ui.set_hover_preview_loading(false);
            ui.set_hover_preview_status("".into());
            ui.set_hover_preview_title("".into());
        }
        UiEvent::HoverPreviewInLibrary(in_library) => {
            ui.set_hover_preview_in_library(in_library);
        }
        UiEvent::ThumbnailPreviewUpdated { projection, frame } => {
            if !client_core::thumbnail_preview::is_token_current(projection.token) {
                return;
            }
            ui.set_player_thumbnail_visible(projection.visible);
            ui.set_player_thumbnail_hover_x(projection.hover_x);
            ui.set_player_thumbnail_loading(projection.loading);
            ui.set_player_thumbnail_has_frame(projection.has_frame);
            ui.set_player_thumbnail_aspect_ratio(projection.aspect_ratio);
            ui.set_player_thumbnail_time_label(projection.time_label.into());
            if projection.clear_image {
                ui.set_player_thumbnail_preview(slint::Image::default());
            } else if let Some(img) = frame {
                ui.set_player_thumbnail_preview(rgba_image_to_slint(img));
            }
        }

        UiEvent::LocalProfilesUpdated {
            profiles,
            selected_id,
        } => {
            let mapped: Vec<ProfileItem> = profiles.into_iter().map(to_profile_item).collect();
            ui.set_local_profiles(ModelRc::new(VecModel::from(mapped)));
            if let Some(id) = selected_id {
                ui.set_profile_picker_selected_id(id.into());
            }
        }
        UiEvent::ProfilePickerState { open, error } => {
            ui.set_show_profile_picker(open);
            ui.set_profile_picker_error(error.into());
        }
        UiEvent::ProfileManagerError(error) => ui.set_profile_manager_error(error.into()),
        UiEvent::ProfileSwitchedCleanup => {
            ui.set_show_profile_picker(false);
            ui.set_profile_picker_error("".into());
            ui.set_detail_in_stream_view(false);
            ui.set_show_details(false);
            ui.set_show_player(false);
            ui.set_addon_details_open(false);
            ui.set_addons_community_adult_unlocked(false);
            ui.set_addons_community_list(ModelRc::new(VecModel::default()));
            ui.set_addons_community_has_next_page(false);
            ui.set_addons_community_loading(false);
        }
        UiEvent::ConfiguredIntegrationsUpdated { names, status } => {
            let mapped: Vec<SharedString> = names.into_iter().map(SharedString::from).collect();
            ui.set_configured_integrations(ModelRc::new(VecModel::from(mapped)));
            ui.set_integrations_status(status.into());
        }
        UiEvent::IntegrationsStatus(status) => ui.set_integrations_status(status.into()),
        UiEvent::OperationsStatus {
            message,
            restore_ready,
        } => {
            ui.set_operations_status(message.into());
            ui.set_operations_restore_ready(restore_ready);
        }
        _ => {}
    }
}

fn apply_hover_preview_metadata(ui: &MainWindow, trailer: TrailerPreview) {
    ui.set_hover_preview_frame(slint::Image::default());
    ui.set_hover_preview_has_frame(false);
    ui.set_hover_preview_loading(trailer.stream_url.is_some());
    ui.set_hover_preview_muted(true);
    ui.set_hover_preview_status("".into());
    ui.set_hover_preview_title(trailer.title.into());
    ui.set_hover_preview_year(trailer.year.into());
    ui.set_hover_preview_runtime(trailer.runtime.into());
    ui.set_hover_preview_rating(trailer.rating.into());
    ui.set_hover_preview_description(trailer.description.into());
    ui.set_hover_preview_genres(ModelRc::new(VecModel::from(
        trailer
            .genres
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    )));
    ui.set_hover_preview_poster(
        trailer
            .poster
            .as_ref()
            .map(|u| cached_slint_image(u.as_str()))
            .unwrap_or_default(),
    );
    ui.set_hover_preview_in_library(trailer.in_library);
}

fn apply_startup_config(ui: &MainWindow, view: StartupConfigView) {
    ui.set_settings_hardware_acceleration(view.hardware_acceleration);
    ui.set_settings_thumbnail_previews(view.thumbnail_previews);
    ui.set_settings_tidb_api_key(if view.tidb_has_api_key {
        "••••••••••••".into()
    } else {
        "".into()
    });
    ui.set_settings_tidb_show_intro(view.tidb_show_intro);
    ui.set_settings_tidb_show_recap(view.tidb_show_recap);
    ui.set_settings_tidb_show_credits(view.tidb_show_credits);
    ui.set_settings_tidb_show_preview(view.tidb_show_preview);
    ui.set_operations_region(view.operations_region.into());
    ui.set_operations_bandwidth_mbps(view.operations_bandwidth_mbps.into());
    ui.set_operations_backup_path(view.operations_backup_path.into());
    ui.set_operations_diagnostic_path(view.operations_diagnostic_path.into());
}

fn apply_settings_bootstrap(ui: &MainWindow, view: SettingsBootstrapView) {
    ui.set_settings_interface_language_options(ModelRc::new(VecModel::from(
        view.interface_language_options
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    )));
    ui.set_settings_thumbnail_previews(view.thumbnail_previews_enabled);
    ui.set_settings_omniphony_audio_available(view.omniphony_audio_available);
    ui.set_settings_spatial_audio_mode(view.spatial_audio_mode_label.into());
    ui.set_settings_spatial_audio_status(view.spatial_audio_status.into());
    ui.set_settings_omniphony_audio(to_omniphony_settings(view.omniphony_audio));
}

fn board_section_fingerprint(section: &BoardSectionView) -> u64 {
    let mut hasher = DefaultHasher::new();
    section.title.hash(&mut hasher);
    section.r_type.hash(&mut hasher);
    section.catalog_id.hash(&mut hasher);
    section.addon_base.hash(&mut hasher);
    section.catalog_index.hash(&mut hasher);
    section.loading.hash(&mut hasher);
    section.error_message.hash(&mut hasher);
    section.is_continue_watching.hash(&mut hasher);
    section.poster_shape.hash(&mut hasher);
    section.items.len().hash(&mut hasher);
    for item in &section.items {
        item.id.hash(&mut hasher);
        item.media_type.hash(&mut hasher);
        item.video_id.hash(&mut hasher);
        item.title.hash(&mut hasher);
        item.poster_url.hash(&mut hasher);
        item.description.hash(&mut hasher);
        item.show_checkmark.hash(&mut hasher);
        item.show_progress.hash(&mut hasher);
        item.progress_value.to_bits().hash(&mut hasher);
        item.new_videos.hash(&mut hasher);
        item.can_play.hash(&mut hasher);
        if let Some(poster) = &item.poster {
            poster.width.hash(&mut hasher);
            poster.height.hash(&mut hasher);
            poster.pixels.len().hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn apply_board_sync(ui: &MainWindow, view: BoardSyncView) {
    thread_local! {
        static SECTION_FINGERPRINTS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    }

    let cw: Vec<MediaCardItem> = view
        .continue_watching
        .into_iter()
        .map(to_media_card_item)
        .collect();
    ui.set_board_continue_watching(ModelRc::new(VecModel::from(cw)));

    let new_fingerprints: Vec<u64> = view.sections.iter().map(board_section_fingerprint).collect();
    let existing = ui.get_board_sections();
    let reused = existing
        .as_any()
        .downcast_ref::<VecModel<BoardSection>>()
        .filter(|model| model.row_count() == view.sections.len());

    if let Some(model) = reused {
        SECTION_FINGERPRINTS.with(|prev| {
            let mut prev = prev.borrow_mut();
            for (idx, (section, &fp)) in view
                .sections
                .into_iter()
                .zip(new_fingerprints.iter())
                .enumerate()
            {
                if prev.get(idx).copied() != Some(fp) {
                    model.set_row_data(idx, to_board_section(section));
                }
            }
            *prev = new_fingerprints;
        });
    } else {
        let sections: Vec<BoardSection> = view.sections.into_iter().map(to_board_section).collect();
        ui.set_board_sections(ModelRc::new(VecModel::from(sections)));
        SECTION_FINGERPRINTS.with(|prev| {
            *prev.borrow_mut() = new_fingerprints;
        });
    }
    ui.set_board_show_server_warning(view.show_server_warning);
}

fn apply_discover_sync(ui: &MainWindow, view: DiscoverSyncView) {
    let col_count = view.column_count.max(1);
    ui.set_discover_column_count(col_count as i32);

    let cards: Vec<MediaCardItem> = view.items.into_iter().map(to_media_card_item).collect();
    let rows: Vec<DiscoverRow> = cards
        .chunks(col_count)
        .map(|chunk| DiscoverRow {
            cols: ModelRc::new(VecModel::from(chunk.to_vec())),
        })
        .collect();
    ui.set_discover_rows(ModelRc::new(VecModel::from(rows)));

    ui.set_discover_types(ModelRc::new(VecModel::from(
        view.types
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    )));
    ui.set_discover_active_type(view.active_type.into());
    ui.set_discover_catalogs(ModelRc::new(VecModel::from(
        view.catalogs
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    )));
    ui.set_discover_active_catalog(view.active_catalog.into());
    ui.set_discover_genres(ModelRc::new(VecModel::from(
        view.genres
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    )));
    ui.set_discover_active_genre(view.active_genre.into());
    ui.set_discover_extra_options(ModelRc::new(VecModel::from(
        view.extra_options
            .into_iter()
            .map(to_discover_filter_option)
            .collect::<Vec<_>>(),
    )));
    ui.set_discover_selected_addon_installed(view.selected_addon_installed);
    ui.set_discover_selected_addon_name(view.selected_addon_name.into());
    ui.set_discover_has_next_page(view.has_next_page);
}

fn apply_library_sync(ui: &MainWindow, ui_state: &AppUiState, view: LibrarySyncView) {
    let metrics = media_grid_metrics_for_width(ui_state.logical_width());
    let col_count = metrics.columns.max(1) as i32;
    ui.set_library_column_count(col_count);

    let cards: Vec<MediaCardItem> = view.items.into_iter().map(to_media_card_item).collect();
    let rows: Vec<LibraryRow> = cards
        .chunks(col_count as usize)
        .map(|chunk| LibraryRow {
            cols: ModelRc::new(VecModel::from(chunk.to_vec())),
        })
        .collect();
    ui.set_library_rows(ModelRc::new(VecModel::from(rows)));
    if let Some(active_type) = view.active_type {
        ui.set_library_active_type(active_type.into());
    }
    ui.set_library_active_sort(view.active_sort.into());
    ui.set_library_has_next_page(view.has_next_page);
    ui.set_library_authenticated(view.authenticated);
}

fn apply_calendar_sync(ui: &MainWindow, view: CalendarSyncView) {
    ui.set_calendar_selected_year(view.selected_year);
    ui.set_calendar_selected_month(view.selected_month.into());
    ui.set_calendar_previous_month(view.previous_month.into());
    ui.set_calendar_next_month(view.next_month.into());
    ui.set_calendar_rows(ModelRc::new(VecModel::from(
        view.rows
            .into_iter()
            .map(to_calendar_row)
            .collect::<Vec<_>>(),
    )));
    ui.set_calendar_loading(false);
}

fn apply_search_results_sync(ui: &MainWindow, view: SearchResultsSyncView) {
    ui.set_search_sections(ModelRc::new(VecModel::from(
        view.sections
            .into_iter()
            .map(to_board_section)
            .collect::<Vec<_>>(),
    )));
    ui.set_search_catalog_count(view.catalog_count);
    ui.set_search_loading(view.loading);
}

fn apply_addon_details_sync(ui: &MainWindow, view: AddonDetailsSyncView) {
    ui.set_addon_details_loading(view.loading);
    ui.set_addon_details_error(view.error.into());
    if let Some(addon) = view.addon {
        ui.set_addon_details_addon(to_addon_item(addon));
    }
    ui.set_addon_details_configurable(view.configurable);
    ui.set_addon_details_configuration_required(view.configuration_required);
}

fn apply_details_sync(
    ui: &MainWindow,
    navigation: &client_core::navigation::NavigationController,
    view: DetailsSyncView,
) {
    if view.filter_revision != client_core::models::details::current_filter_revision()
        || !navigation.snapshot().matches_details_view(
            view.route_revision,
            &view.media_id,
            view.presentation,
        )
    {
        return;
    }
    let poster_img = view
        .poster
        .map(rgba_image_to_slint)
        .unwrap_or_else(|| cached_slint_image(&view.poster_url));
    let logo_img = view
        .logo
        .map(rgba_image_to_slint)
        .unwrap_or_else(|| cached_slint_image(&view.logo_url));
    let bg_img = view
        .background
        .map(rgba_image_to_slint)
        .unwrap_or_else(|| cached_slint_image(&view.background_url));
    let genres: ModelRc<SharedString> = ModelRc::new(VecModel::from(
        view.genres
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    ));
    let cast: ModelRc<SharedString> = ModelRc::new(VecModel::from(
        view.cast
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    ));
    let directors: ModelRc<SharedString> = ModelRc::new(VecModel::from(
        view.directors
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    ));

    match view.presentation {
        DetailsPresentation::Preview => {
            ui.set_discover_preview_title(view.title.into());
            ui.set_discover_preview_description(view.description.into());
            ui.set_discover_preview_rating(view.rating.into());
            ui.set_discover_preview_year(view.year.into());
            ui.set_discover_preview_runtime(view.runtime.into());
            ui.set_discover_preview_genres(genres);
            ui.set_discover_preview_cast(cast);
            ui.set_discover_preview_directors(directors);
            ui.set_discover_preview_is_in_library(view.is_in_library);
            ui.set_discover_preview_is_watched(view.is_watched);
            ui.set_discover_preview_has_trailer(view.has_trailer);
            ui.set_discover_preview_poster_url(view.poster_url.into());
            ui.set_discover_preview_poster(poster_img);
            ui.set_discover_preview_logo_url(view.logo_url.into());
            ui.set_discover_preview_logo(logo_img);
            ui.set_discover_has_preview(true);
        }
        DetailsPresentation::Full => {
            ui.set_detail_title(view.title.into());
            ui.set_detail_description(view.description.into());
            ui.set_detail_rating(view.rating.into());
            ui.set_detail_year(view.year.into());
            ui.set_detail_runtime(view.runtime.into());
            ui.set_detail_genres(genres);
            ui.set_detail_cast(cast);
            ui.set_detail_directors(directors);
            ui.set_detail_is_in_library(view.is_in_library);
            ui.set_detail_notifications_enabled(view.notifications_enabled);
            ui.set_detail_is_watched(view.is_watched);
            ui.set_detail_has_trailer(view.has_trailer);
            ui.set_detail_is_series(view.is_series);
            ui.set_detail_share_url(view.share_url.into());
            ui.set_detail_poster_url(view.poster_url.into());
            ui.set_detail_poster(poster_img);
            ui.set_detail_background_url(view.background_url.into());
            ui.set_detail_background(bg_img);
            ui.set_detail_logo_url(view.logo_url.into());
            ui.set_detail_logo(logo_img);

            if view.route_reset {
                ui.set_detail_episode_search_query("".into());
                ui.set_detail_in_stream_view(false);
            }
            ui.set_detail_seasons(ModelRc::new(VecModel::from(view.seasons)));
            ui.set_detail_active_season(view.active_season);
            ui.set_detail_episode_names(ModelRc::new(VecModel::from(
                view.episode_names
                    .into_iter()
                    .map(SharedString::from)
                    .collect::<Vec<_>>(),
            )));
            if let Some(episodes) = view.episodes {
                ui.set_detail_episodes(ModelRc::new(VecModel::from(
                    episodes
                        .into_iter()
                        .map(to_episode_item)
                        .collect::<Vec<_>>(),
                )));
            }
            ui.set_detail_active_episode_idx(view.active_episode_idx);
        }
    }
}

fn apply_player_opening(ui: &MainWindow, opening: PlayerOpeningView) {
    ui.set_player_title(opening.title.into());
    ui.set_player_stream_name(opening.stream_name.into());
    if let Some(poster) = opening.poster {
        ui.set_player_poster_image(rgba_image_to_slint(poster));
    } else {
        ui.set_player_poster_image(ui.get_detail_poster());
    }
    ui.set_player_video_frame(slint::Image::default());
    ui.set_player_has_video_frame(false);
    ui.set_player_error("".into());
    ui.set_player_loading(true);
    ui.set_player_buffering(false);
    ui.set_player_buffering_percent(0.0);
    ui.set_player_controls_visible(true);
    ui.set_player_is_series(opening.is_series);
    ui.set_player_active_video_id(opening.active_video_id.into());
    ui.set_player_ab_loop_a(-1.0);
    ui.set_player_ab_loop_b(-1.0);
    if opening.is_series {
        ui.set_player_seasons(ui.get_detail_seasons());
        ui.set_player_active_season(ui.get_detail_active_season());
        ui.set_player_episodes(ui.get_detail_episodes());
        ui.set_player_active_episode_idx(ui.get_detail_active_episode_idx());
    } else {
        ui.set_player_seasons(ModelRc::default());
        ui.set_player_episodes(ModelRc::default());
        ui.set_player_active_episode_idx(0);
    }
    ui.set_player_has_next_episode(false);
    if opening.clear_menus {
        ui.invoke_close_player_menus();
    }
}

fn apply_player_delta(ui: &MainWindow, d: PlayerStateDelta) {
    if let Some(v) = d.loading {
        ui.set_player_loading(v);
    }
    if let Some(v) = d.buffering {
        ui.set_player_buffering(v);
    }
    if let Some(v) = d.buffering_percent {
        ui.set_player_buffering_percent(v);
    }
    if let Some(v) = d.paused {
        ui.set_player_paused(v);
    }
    if let Some(v) = d.volume {
        ui.set_player_volume(v);
    }
    if let Some(v) = d.muted {
        ui.set_player_muted(v);
    }
    if let Some(v) = d.playback_speed {
        ui.set_player_playback_speed(v);
    }
    if let Some(v) = d.progress {
        ui.set_player_progress(v);
    }
    if let Some(v) = d.elapsed_time_str {
        ui.set_player_elapsed_time_str(v.into());
    }
    if let Some(v) = d.total_time_str {
        ui.set_player_total_time_str(v.into());
    }
    if let Some(v) = d.duration_seconds {
        ui.set_player_duration_seconds(v);
    }
    if let Some(v) = d.audio_tracks {
        ui.set_player_audio_tracks(ModelRc::new(VecModel::from(
            v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
        )));
    }
    if let Some(v) = d.audio_track_languages {
        ui.set_player_audio_track_languages(ModelRc::new(VecModel::from(
            v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
        )));
    }
    if let Some(v) = d.audio_track_labels {
        ui.set_player_audio_track_labels(ModelRc::new(VecModel::from(
            v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
        )));
    }
    if let Some(v) = d.active_audio_idx {
        ui.set_player_active_audio_idx(v);
    }
    if let Some(v) = d.subtitles_tracks {
        ui.set_player_subtitles_tracks(ModelRc::new(VecModel::from(
            v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
        )));
    }
    if let Some(v) = d.subtitle_track_languages {
        ui.set_player_subtitle_track_languages(ModelRc::new(VecModel::from(
            v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
        )));
    }
    if let Some(v) = d.subtitle_track_origins {
        ui.set_player_subtitle_track_origins(ModelRc::new(VecModel::from(
            v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
        )));
    }
    if let Some(v) = d.subtitle_languages {
        ui.set_player_subtitle_languages(ModelRc::new(VecModel::from(
            v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
        )));
    }
    if let Some(v) = d.subtitle_language_track_indices {
        ui.set_player_subtitle_language_track_indices(ModelRc::new(VecModel::from(v)));
    }
    if let Some(v) = d.active_subtitle_idx {
        ui.set_player_active_subtitle_idx(v);
    }
    if let Some(v) = d.active_secondary_subtitle_idx {
        ui.set_player_active_secondary_subtitle_idx(v);
    }
    if let Some(v) = d.ab_loop_a {
        ui.set_player_ab_loop_a(v);
    }
    if let Some(v) = d.ab_loop_b {
        ui.set_player_ab_loop_b(v);
    }
    if let Some(v) = d.video_format {
        ui.set_player_video_format(v.into());
    }
    if let Some(v) = d.audio_format {
        ui.set_player_audio_format(v.into());
    }
    if let Some(v) = d.file_format {
        ui.set_player_file_format(v.into());
    }
    if let Some(v) = d.hwdec {
        ui.set_player_hwdec(v.into());
    }
    if let Some(v) = d.buffered_percent {
        ui.set_player_buffered_percent(v);
    }
    if let Some(v) = d.hdr_content {
        ui.set_player_hdr_content(v);
    }
    if let Some(v) = d.hdr_passthrough_available {
        ui.set_player_hdr_passthrough_available(v);
    }
    if let Some(v) = d.hdr_mode {
        ui.set_player_hdr_mode(v);
    }
}

fn apply_player_episode_selector(ui: &MainWindow, sel: PlayerEpisodeSelectorView) {
    ui.set_player_is_series(true);
    ui.set_player_seasons(ModelRc::new(VecModel::from(sel.seasons)));
    ui.set_player_active_season(sel.active_season);
    ui.set_player_episodes(ModelRc::new(VecModel::from(
        sel.episodes
            .into_iter()
            .map(to_episode_item)
            .collect::<Vec<_>>(),
    )));
    ui.set_player_active_video_id(sel.active_video_id.into());
    ui.set_player_active_episode_idx(sel.active_episode_idx);
    ui.set_player_has_next_episode(sel.has_next_episode);
    ui.set_player_next_episode_title(sel.next_episode_title.into());
    ui.set_player_series_name(sel.series_name.clone().into());
    ui.set_player_next_series_name(sel.series_name.into());
    ui.set_player_series_runtime(sel.series_runtime.into());
    ui.set_player_series_release_year(sel.series_release_year.into());
    ui.set_player_series_description(sel.series_description.into());
    let series_logo = sel
        .series_logo
        .map(rgba_image_to_slint)
        .unwrap_or_else(|| cached_slint_image(&sel.series_logo_url));
    ui.set_player_series_logo_url(sel.series_logo_url.into());
    ui.set_player_series_logo(series_logo);
    ui.set_player_active_season_watched(sel.active_season_watched);
    ui.set_player_next_episode_poster(
        sel.next_episode_poster
            .map(rgba_image_to_slint)
            .unwrap_or_default(),
    );
}

fn apply_settings_sync(ui: &MainWindow, view: SettingsSyncView) {
    if !view.locale.is_empty()
        && let Err(error) = slint::select_bundled_translation(&view.locale)
    {
        tracing::warn!(%error, locale = %view.locale, "failed to select bundled translation");
    }
    ui.set_settings_interface_language(view.interface_language.into());
    ui.set_settings_subtitles_language(view.subtitles_language.into());
    ui.set_settings_hardware_acceleration(view.hardware_acceleration);
    ui.set_settings_binge_watching(view.binge_watching);
    ui.set_settings_discord_rpc_enabled(view.discord_rpc_enabled);
    ui.set_settings_hide_spoilers(view.hide_spoilers);
    ui.set_settings_gamepad_support(view.gamepad_support);
    ui.set_settings_play_in_background(view.play_in_background);
    ui.set_settings_subtitles_auto_select(view.subtitles_auto_select);
    ui.set_settings_subtitles_font(view.subtitles_font.into());
    ui.set_settings_subtitles_size(view.subtitles_size.into());
    ui.set_settings_subtitles_bold(view.subtitles_bold);
    ui.set_settings_subtitles_offset(view.subtitles_offset.into());
    ui.set_settings_seek_duration(view.seek_duration.into());
    ui.set_settings_seek_short_duration(view.seek_short_duration.into());
    ui.set_settings_next_video_popup_duration(view.next_video_popup_duration.into());
    ui.set_settings_external_player(view.external_player.into());
    ui.set_settings_audio_language(view.audio_language.into());
    ui.set_settings_ass_subtitles_styling(view.ass_subtitles_styling);
    if let Some(color) = view.subtitles_text_color {
        ui.set_settings_subtitles_text_color(rgba_to_slint(color));
    }
    if let Some(color) = view.subtitles_background_color {
        ui.set_settings_subtitles_background_color(rgba_to_slint(color));
    }
    if let Some(color) = view.subtitles_outline_color {
        ui.set_settings_subtitles_outline_color(rgba_to_slint(color));
    }
    ui.set_settings_user_id(view.user_id.into());
    ui.set_settings_trakt_authenticated(view.trakt_authenticated);
    ui.set_settings_pause_on_minimize(view.pause_on_minimize);
    ui.set_settings_quit_on_close(view.quit_on_close);
    ui.set_settings_streaming_server_urls(ModelRc::new(VecModel::from(
        view.streaming_server_urls
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    )));
    if let Some(endpoint) = view.streaming_https_endpoint {
        ui.set_settings_streaming_https_endpoint(endpoint.into());
    }
    if let Some(profile) = view.streaming_transcode_profile {
        ui.set_settings_streaming_transcode_profile(profile.into());
    }
    ui.set_player_seek_step_seconds(view.player_seek_step_seconds);
    ui.set_player_subtitle_size_percent(view.player_subtitle_size_percent);
    ui.set_player_subtitle_offset_percent(view.player_subtitle_offset_percent);
}

fn apply_data_export_sync(ui: &MainWindow, view: DataExportSyncView) {
    ui.set_settings_export_loading(view.loading);
    if let Some(state) = view.state {
        ui.set_settings_export_state(state);
    }
    if let Some(detail) = view.detail {
        ui.set_settings_export_detail(detail.into());
    }
}

fn apply_update_settings(
    ui: &MainWindow,
    tray_view: Option<&tray::TrayView>,
    view: UpdateSettingsView,
) {
    let state_i32 = view.state as i32;
    let can_install = view.state == UpdateSettingsState::Available;
    ui.set_settings_update_state(state_i32);
    ui.set_settings_update_version(view.version.clone().into());
    ui.set_settings_update_action_kind(view.action as i32);
    ui.set_settings_update_action_enabled(view.enabled);
    if let Some(tray) = tray_view {
        tray.set_update_state(state_i32);
        tray.set_update_version(view.version.into());
        tray.set_update_can_install(can_install);
    }
}

fn apply_update_available(
    ui: &MainWindow,
    tray_view: Option<&tray::TrayView>,
    view: UpdateAvailableView,
) {
    ui.set_update_dialog_version(view.version.clone().into());
    ui.set_update_dialog_notes(to_styled_text(&view.notes_markdown));
    ui.set_update_dialog_can_install(view.can_install);
    ui.set_update_dialog_status_state(UpdateDialogStatus::None as i32);
    ui.set_update_installing(false);
    ui.set_update_dialog_open(true);
    if let Some(tray) = tray_view {
        tray.set_update_version(view.version.into());
        tray.set_update_can_install(view.can_install);
        tray.set_update_installing(false);
    }
}

fn to_styled_text(text: &str) -> slint::StyledText {
    slint::StyledText::from_markdown(text)
        .unwrap_or_else(|_| slint::StyledText::from_plain_text(text))
}

fn rgba_image_to_slint_uncached(img: RgbaImage) -> slint::Image {
    let buffer =
        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&img.pixels, img.width, img.height);
    slint::Image::from_rgba8(buffer)
}

fn rgba_image_to_slint(img: RgbaImage) -> slint::Image {
    const MAX_CACHED_IMAGES: usize = 256;
    thread_local! {
        static SLINT_IMAGE_CACHE: RefCell<(HashMap<u64, slint::Image>, VecDeque<u64>)> =
            RefCell::new((HashMap::new(), VecDeque::new()));
    }

    let mut hasher = DefaultHasher::new();
    img.width.hash(&mut hasher);
    img.height.hash(&mut hasher);
    img.pixels.hash(&mut hasher);
    let key = hasher.finish();

    SLINT_IMAGE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(existing) = cache.0.get(&key) {
            return existing.clone();
        }
        let image = rgba_image_to_slint_uncached(img);
        if cache.0.len() >= MAX_CACHED_IMAGES
            && let Some(evicted) = cache.1.pop_front()
        {
            cache.0.remove(&evicted);
        }
        cache.0.insert(key, image.clone());
        cache.1.push_back(key);
        image
    })
}

fn cached_slint_image(url: &str) -> slint::Image {
    image_cache::get_cached_image_url(url)
        .map(rgba_image_to_slint)
        .unwrap_or_default()
}

fn to_media_card_item(view: MediaCardView) -> MediaCardItem {
    let poster = view
        .poster
        .map(rgba_image_to_slint)
        .unwrap_or_else(|| cached_slint_image(&view.poster_url));
    MediaCardItem {
        id: view.id.into(),
        media_type: view.media_type.into(),
        video_id: view.video_id.into(),
        title: view.title.into(),
        poster,
        poster_url: view.poster_url.into(),
        description: view.description.into(),
        show_checkmark: view.show_checkmark,
        show_progress: view.show_progress,
        progress_value: view.progress_value,
        new_videos: view.new_videos,
        can_play: view.can_play,
    }
}

fn to_board_section(view: BoardSectionView) -> BoardSection {
    BoardSection {
        title: view.title.into(),
        r_type: view.r_type.into(),
        catalog_id: view.catalog_id.into(),
        addon_base: view.addon_base.into(),
        catalog_index: view.catalog_index,
        loading: view.loading,
        error_message: view.error_message.into(),
        items: ModelRc::new(VecModel::from(
            view.items
                .into_iter()
                .map(to_media_card_item)
                .collect::<Vec<_>>(),
        )),
        is_continue_watching: view.is_continue_watching,
        poster_shape: view.poster_shape.into(),
    }
}

fn to_episode_item(view: EpisodeItemView) -> EpisodeItem {
    let thumbnail = view
        .thumbnail
        .map(rgba_image_to_slint)
        .unwrap_or_else(|| cached_slint_image(&view.thumbnail_url));
    EpisodeItem {
        id: view.id.into(),
        title: view.title.into(),
        released: view.released.into(),
        thumbnail,
        thumbnail_url: view.thumbnail_url.into(),
        season: view.season,
        episode_num: view.episode_num,
        is_upcoming: view.is_upcoming,
        is_watched: view.is_watched,
        is_scheduled: view.is_scheduled,
        progress: view.progress,
        can_play: view.can_play,
    }
}

fn to_stream_link(view: StreamLinkView) -> StreamLink {
    let thumbnail = view
        .thumbnail
        .map(rgba_image_to_slint)
        .unwrap_or_else(|| cached_slint_image(&view.thumbnail_url));
    StreamLink {
        id: view.id.into(),
        name: view.name.into(),
        description: view.description.into(),
        provider: view.provider.into(),
        thumbnail,
        thumbnail_url: view.thumbnail_url.into(),
        progress: view.progress,
        score: view.score,
        score_reasons: ModelRc::new(VecModel::from(
            view.score_reasons
                .into_iter()
                .map(SharedString::from)
                .collect::<Vec<_>>(),
        )),
        score_summary: view.score_summary.into(),
        filtered: view.filtered,
    }
}

fn to_addon_item(view: AddonItemView) -> AddonItem {
    let logo = view
        .logo
        .map(rgba_image_to_slint)
        .unwrap_or_else(|| cached_slint_image(&view.logo_url));
    let background_image = view
        .background_image
        .map(rgba_image_to_slint)
        .unwrap_or_else(|| cached_slint_image(&view.background_url));
    AddonItem {
        id: view.id.into(),
        name: view.name.into(),
        version: view.version.into(),
        description: view.description.into(),
        logo,
        logo_url: view.logo_url.into(),
        is_installed: view.is_installed,
        transport_url: view.transport_url.into(),
        configuration_url: view.configuration_url.into(),
        types_label: view.types_label.into(),
        configurable: view.configurable,
        configuration_required: view.configuration_required,
        supports_movie: view.supports_movie,
        supports_series: view.supports_series,
        supports_anime: view.supports_anime,
        supports_tv: view.supports_tv,
        background_image,
        background_url: view.background_url.into(),
        adult: view.adult,
        p2p: view.p2p,
    }
}

fn to_calendar_row(view: CalendarRowView) -> CalendarRow {
    CalendarRow {
        cells: ModelRc::new(VecModel::from(
            view.cells
                .into_iter()
                .map(|cell: CalendarCellView| CalendarCell {
                    blank: cell.blank,
                    day: cell.day,
                    today: cell.today,
                    items: ModelRc::new(VecModel::from(
                        cell.items
                            .into_iter()
                            .map(|item: CalendarMediaItemView| CalendarMediaItem {
                                meta_id: item.meta_id.into(),
                                media_type: item.media_type.into(),
                                video_id: item.video_id.into(),
                                title: item.title.into(),
                                poster: item
                                    .poster
                                    .map(rgba_image_to_slint)
                                    .unwrap_or_else(|| cached_slint_image(&item.poster_url)),
                                poster_url: item.poster_url.into(),
                            })
                            .collect::<Vec<_>>(),
                    )),
                })
                .collect::<Vec<_>>(),
        )),
    }
}

fn to_search_suggestion(view: SearchSuggestionView) -> SearchSuggestion {
    let poster = view
        .poster
        .map(rgba_image_to_slint)
        .unwrap_or_else(|| cached_slint_image(&view.poster_url));
    SearchSuggestion {
        id: view.id.into(),
        media_type: view.media_type.into(),
        title: view.title.into(),
        release_info: view.release_info.into(),
        poster,
        poster_url: view.poster_url.into(),
    }
}

fn to_download_item(view: DownloadItemView) -> DownloadItem {
    DownloadItem {
        id: view.id.into(),
        title: view.title.into(),
        filename: view.filename.into(),
        destination: view.destination.into(),
        status: view.status.into(),
        progress: view.progress,
        can_pause: view.can_pause,
        can_resume: view.can_resume,
        can_play: view.can_play,
        can_cancel: view.can_cancel,
        can_delete: view.can_delete,
    }
}

fn to_profile_item(view: ProfileItemView) -> ProfileItem {
    ProfileItem {
        id: view.id.into(),
        name: view.name.into(),
        avatar: view.avatar.into(),
        role: view.role.into(),
        has_pin: view.has_pin,
    }
}

fn to_discover_filter_option(view: DiscoverFilterOptionView) -> DiscoverFilterOption {
    DiscoverFilterOption {
        extra_name: view.extra_name.into(),
        extra_label: view.extra_label.into(),
        value: view.value.into(),
        label: view.label.into(),
        selected: view.selected,
    }
}

fn to_omniphony_settings(view: OmniphonyAudioSettingsView) -> OmniphonyAudioSettings {
    OmniphonyAudioSettings {
        headphones: view.headphones,
        hrir_source: view.hrir_source.into(),
        sofa_path: view.sofa_path.into(),
        pinna_preset: view.pinna_preset.into(),
        pinna_d_scale_pct: view.pinna_d_scale_pct as f32,
        pinna_depth_pct: view.pinna_depth_pct as f32,
        prtf_frequency_scale_pct: view.prtf_frequency_scale_pct as f32,
        prtf_depth_pct: view.prtf_depth_pct as f32,
        unit_scale_m: view.unit_scale_m,
        head_radius_cm: view.head_radius_m * 100.0,
        reflections_enabled: view.reflections_enabled,
        reflection_level: view.reflection_level,
        room_width_m: view.room_width_m,
        room_depth_m: view.room_depth_m,
        room_height_m: view.room_height_m,
        reverb_enabled: view.reverb_enabled,
        reverb_level: view.reverb_level,
        reverb_rt60_s: view.reverb_rt60_s,
        reverb_predelay_ms: view.reverb_predelay_ms,
        air_absorption: view.air_absorption,
        tracking_address: view.tracking_address.into(),
        tracking_format: view.tracking_format.into(),
        tracking_smoothing: view.tracking_smoothing,
        tracking_invert: view.tracking_invert,
        osc_rx_port: view.osc_rx_port,
    }
}

fn refresh_cached_media_images(ui: &MainWindow, urls: &[String]) {
    if urls.is_empty() {
        return;
    }
    let url_set: HashSet<&str> = urls.iter().map(String::as_str).collect();

    if url_set.contains(ui.get_discover_preview_poster_url().as_str())
        && let Some(img) =
            image_cache::get_cached_image_url(ui.get_discover_preview_poster_url().as_str())
    {
        ui.set_discover_preview_poster(rgba_image_to_slint(img));
    }
    if url_set.contains(ui.get_discover_preview_logo_url().as_str())
        && let Some(img) =
            image_cache::get_cached_image_url(ui.get_discover_preview_logo_url().as_str())
    {
        ui.set_discover_preview_logo(rgba_image_to_slint(img));
    }
    if url_set.contains(ui.get_detail_poster_url().as_str())
        && let Some(img) = image_cache::get_cached_image_url(ui.get_detail_poster_url().as_str())
    {
        ui.set_detail_poster(rgba_image_to_slint(img));
    }
    if url_set.contains(ui.get_detail_background_url().as_str())
        && let Some(img) =
            image_cache::get_cached_image_url(ui.get_detail_background_url().as_str())
    {
        ui.set_detail_background(rgba_image_to_slint(img));
    }
    if url_set.contains(ui.get_detail_logo_url().as_str())
        && let Some(img) = image_cache::get_cached_image_url(ui.get_detail_logo_url().as_str())
    {
        ui.set_detail_logo(rgba_image_to_slint(img));
    }
    if url_set.contains(ui.get_player_series_logo_url().as_str())
        && let Some(img) =
            image_cache::get_cached_image_url(ui.get_player_series_logo_url().as_str())
    {
        ui.set_player_series_logo(rgba_image_to_slint(img));
    }

    patch_cards(&ui.get_board_continue_watching(), &url_set);
    patch_board_sections(&ui.get_board_sections(), &url_set);
    patch_board_sections(&ui.get_search_sections(), &url_set);
    for r in 0..ui.get_discover_rows().row_count() {
        if let Some(row) = ui.get_discover_rows().row_data(r) {
            patch_cards(&row.cols, &url_set);
        }
    }
    for r in 0..ui.get_library_rows().row_count() {
        if let Some(row) = ui.get_library_rows().row_data(r) {
            patch_cards(&row.cols, &url_set);
        }
    }
    for r in 0..ui.get_local_library_rows().row_count() {
        if let Some(row) = ui.get_local_library_rows().row_data(r) {
            patch_cards(&row.cols, &url_set);
        }
    }
    patch_episodes(&ui.get_detail_episodes(), &url_set);
    patch_episodes(&ui.get_player_episodes(), &url_set);
    patch_streams(&ui.get_stream_links(), &url_set);
    patch_addons(&ui.get_addons_list(), &url_set);
    patch_addons(&ui.get_addons_community_list(), &url_set);
    patch_suggestions(&ui.get_search_suggestions(), &url_set);
    patch_calendar(&ui.get_calendar_rows(), &url_set);

    if ui.get_addon_details_open() {
        let mut details_addon = ui.get_addon_details_addon();
        let mut changed = false;
        if url_set.contains(details_addon.logo_url.as_str())
            && let Some(img) = image_cache::get_cached_image_url(details_addon.logo_url.as_str())
        {
            details_addon.logo = rgba_image_to_slint(img);
            changed = true;
        }
        if url_set.contains(details_addon.background_url.as_str())
            && let Some(img) =
                image_cache::get_cached_image_url(details_addon.background_url.as_str())
        {
            details_addon.background_image = rgba_image_to_slint(img);
            changed = true;
        }
        if changed {
            ui.set_addon_details_addon(details_addon);
        }
    }
}

fn patch_cards(model: &ModelRc<MediaCardItem>, url_set: &HashSet<&str>) {
    for i in 0..model.row_count() {
        let Some(mut item) = model.row_data(i) else {
            continue;
        };
        if url_set.contains(item.poster_url.as_str())
            && let Some(img) = image_cache::get_cached_image_url(item.poster_url.as_str())
        {
            item.poster = rgba_image_to_slint(img);
            model.set_row_data(i, item);
        }
    }
}

fn patch_board_sections(model: &ModelRc<BoardSection>, url_set: &HashSet<&str>) {
    for i in 0..model.row_count() {
        if let Some(section) = model.row_data(i) {
            patch_cards(&section.items, url_set);
        }
    }
}

fn patch_episodes(model: &ModelRc<EpisodeItem>, url_set: &HashSet<&str>) {
    for i in 0..model.row_count() {
        let Some(mut ep) = model.row_data(i) else {
            continue;
        };
        if url_set.contains(ep.thumbnail_url.as_str())
            && let Some(img) = image_cache::get_cached_image_url(ep.thumbnail_url.as_str())
        {
            ep.thumbnail = rgba_image_to_slint(img);
            model.set_row_data(i, ep);
        }
    }
}

fn patch_streams(model: &ModelRc<StreamLink>, url_set: &HashSet<&str>) {
    for i in 0..model.row_count() {
        let Some(mut stream) = model.row_data(i) else {
            continue;
        };
        if url_set.contains(stream.thumbnail_url.as_str())
            && let Some(img) = image_cache::get_cached_image_url(stream.thumbnail_url.as_str())
        {
            stream.thumbnail = rgba_image_to_slint(img);
            model.set_row_data(i, stream);
        }
    }
}

fn patch_addons(model: &ModelRc<AddonItem>, url_set: &HashSet<&str>) {
    for i in 0..model.row_count() {
        let Some(mut addon) = model.row_data(i) else {
            continue;
        };
        let mut changed = false;
        if url_set.contains(addon.logo_url.as_str())
            && let Some(img) = image_cache::get_cached_image_url(addon.logo_url.as_str())
        {
            addon.logo = rgba_image_to_slint(img);
            changed = true;
        }
        if url_set.contains(addon.background_url.as_str())
            && let Some(img) = image_cache::get_cached_image_url(addon.background_url.as_str())
        {
            addon.background_image = rgba_image_to_slint(img);
            changed = true;
        }
        if changed {
            model.set_row_data(i, addon);
        }
    }
}

fn patch_suggestions(model: &ModelRc<SearchSuggestion>, url_set: &HashSet<&str>) {
    for i in 0..model.row_count() {
        let Some(mut item) = model.row_data(i) else {
            continue;
        };
        if url_set.contains(item.poster_url.as_str())
            && let Some(img) = image_cache::get_cached_image_url(item.poster_url.as_str())
        {
            item.poster = rgba_image_to_slint(img);
            model.set_row_data(i, item);
        }
    }
}

fn patch_calendar(model: &ModelRc<CalendarRow>, url_set: &HashSet<&str>) {
    for r in 0..model.row_count() {
        let Some(row) = model.row_data(r) else {
            continue;
        };
        for c in 0..row.cells.row_count() {
            let Some(cell) = row.cells.row_data(c) else {
                continue;
            };
            for i in 0..cell.items.row_count() {
                let Some(mut item) = cell.items.row_data(i) else {
                    continue;
                };
                if url_set.contains(item.poster_url.as_str())
                    && let Some(img) = image_cache::get_cached_image_url(item.poster_url.as_str())
                {
                    item.poster = rgba_image_to_slint(img);
                    cell.items.set_row_data(i, item);
                }
            }
        }
    }
}
