//! Frontend-agnostic UI bridge types and event port.
//!
//! `client-core` emits [`UiEvent`] values through a [`UiHandle`] without
//! depending on any UI toolkit (Qt/QML, etc.). Frontends implement
//! [`UiSink`] to marshal events onto their own UI event loop.

use std::{path::PathBuf, sync::Arc};

use crate::{
    config::RgbaColor,
    navigation::{DetailsPresentation, NavigationSnapshot, Tab},
    playback::TrailerPreview,
    ratings::MediaRatings,
};

/// Decoded RGBA8 image buffer shared across caches and UI frontends.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<[u8]>,
}

impl RgbaImage {
    /// Creates an RGBA8 image from tightly packed `width * height * 4` pixel bytes.
    #[must_use]
    pub fn from_rgba8(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        Self {
            width,
            height,
            pixels: Arc::from(pixels),
        }
    }

    /// Returns the total byte length of the pixel buffer (`width * height * 4`).
    #[must_use]
    pub fn byte_len(&self) -> usize {
        usize::try_from(self.width)
            .unwrap_or(usize::MAX)
            .saturating_mul(usize::try_from(self.height).unwrap_or(usize::MAX))
            .saturating_mul(4)
    }
}

/// UI-agnostic media card view model shared across board, discover, library, and search.
#[derive(Clone, Debug)]
pub struct MediaCardView {
    pub id: String,
    pub media_type: String,
    pub video_id: String,
    pub title: String,
    pub poster_url: String,
    pub poster: Option<RgbaImage>,
    pub description: String,
    pub show_checkmark: bool,
    pub show_progress: bool,
    pub progress_value: f32,
    pub new_videos: i32,
    pub can_play: bool,
}

/// UI-agnostic catalog section view model for Board and Search.
#[derive(Clone, Debug)]
pub struct BoardSectionView {
    pub title: String,
    pub r_type: String,
    pub catalog_id: String,
    pub addon_base: String,
    pub catalog_index: i32,
    pub loading: bool,
    pub error_message: String,
    pub items: Vec<MediaCardView>,
    pub is_continue_watching: bool,
    pub poster_shape: String,
}

/// UI-agnostic Board page projection snapshot.
#[derive(Clone, Debug)]
pub struct BoardSyncView {
    pub first_sync_complete: bool,
    pub show_server_warning: bool,
    pub continue_watching: Vec<MediaCardView>,
    pub sections: Vec<BoardSectionView>,
}

/// UI-agnostic extra filter option on Discover.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscoverFilterOptionView {
    pub extra_name: String,
    pub extra_label: String,
    pub value: String,
    pub label: String,
    pub selected: bool,
}

/// UI-agnostic Discover page projection snapshot.
#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "these fields are independent frontend loading and capability flags"
)]
pub struct DiscoverSyncView {
    pub loading: bool,
    pub loading_next_page: bool,
    pub error_message: String,
    pub has_next_page: bool,
    pub supports_search: bool,
    pub active_search: String,
    pub types: Vec<String>,
    pub active_type: String,
    pub catalogs: Vec<String>,
    pub active_catalog: String,
    pub active_catalog_index: i32,
    pub genres: Vec<String>,
    pub active_genre: String,
    pub extra_options: Vec<DiscoverFilterOptionView>,
    pub selected_addon_installed: bool,
    pub selected_addon_name: String,
    pub poster_shape: String,
    pub column_count: usize,
    pub items: Vec<MediaCardView>,
}

/// UI-agnostic Library page projection snapshot.
#[derive(Clone, Debug)]
pub struct LibrarySyncView {
    pub has_next_page: bool,
    pub authenticated: bool,
    pub active_type: Option<String>,
    pub active_sort: String,
    pub column_count: usize,
    pub items: Vec<MediaCardView>,
}

/// UI-agnostic Calendar item view model.
#[derive(Clone, Debug)]
pub struct CalendarMediaItemView {
    pub meta_id: String,
    pub media_type: String,
    pub video_id: String,
    pub title: String,
    pub poster_url: String,
    pub poster: Option<RgbaImage>,
}

/// UI-agnostic Calendar day cell view model.
#[derive(Clone, Debug)]
pub struct CalendarCellView {
    pub blank: bool,
    pub day: i32,
    pub today: bool,
    pub items: Vec<CalendarMediaItemView>,
}

/// UI-agnostic Calendar week row view model.
#[derive(Clone, Debug)]
pub struct CalendarRowView {
    pub cells: Vec<CalendarCellView>,
}

/// UI-agnostic Calendar page projection snapshot.
#[derive(Clone, Debug)]
pub struct CalendarSyncView {
    pub selected_year: i32,
    pub selected_month: String,
    pub previous_month: String,
    pub next_month: String,
    pub rows: Vec<CalendarRowView>,
}

/// UI-agnostic Search autocomplete suggestion view model.
#[derive(Clone, Debug)]
pub struct SearchSuggestionView {
    pub id: String,
    pub media_type: String,
    pub title: String,
    pub release_info: String,
    pub poster_url: String,
    pub poster: Option<RgbaImage>,
    pub query: String,
    pub generation: u64,
}

/// UI-agnostic Search results projection snapshot.
#[derive(Clone, Debug)]
pub struct SearchResultsSyncView {
    pub catalog_count: i32,
    pub loading: bool,
    pub sections: Vec<BoardSectionView>,
}

/// UI-agnostic addon catalog/installed item view model.
#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "addon capabilities and statuses are independent frontend protocol flags"
)]
pub struct AddonItemView {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub logo_url: String,
    pub logo: Option<RgbaImage>,
    pub is_installed: bool,
    pub transport_url: String,
    pub configuration_url: String,
    pub types_label: String,
    pub configurable: bool,
    pub configuration_required: bool,
    pub supports_movie: bool,
    pub supports_series: bool,
    pub supports_anime: bool,
    pub supports_tv: bool,
    pub background_url: String,
    pub background_image: Option<RgbaImage>,
    pub adult: bool,
    pub p2p: bool,
    pub official: bool,
    pub protected: bool,
}

/// UI-agnostic Addon details drawer snapshot.
#[derive(Clone, Debug)]
pub struct AddonDetailsSyncView {
    pub loading: bool,
    pub error: String,
    pub addon: Option<AddonItemView>,
    pub configurable: bool,
    pub configuration_required: bool,
}

/// UI-agnostic series episode item view model.
#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "episode playback and library statuses are independent frontend protocol flags"
)]
pub struct EpisodeItemView {
    pub id: String,
    pub title: String,
    pub released: String,
    pub thumbnail_url: String,
    pub thumbnail: Option<RgbaImage>,
    pub season: i32,
    pub episode_num: i32,
    pub is_upcoming: bool,
    pub is_watched: bool,
    pub is_scheduled: bool,
    pub progress: f32,
    pub can_play: bool,
}

/// UI-agnostic details / preview metadata snapshot.
#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "details presentation properties are independent frontend protocol flags"
)]
pub struct DetailsSyncView {
    pub media_id: String,
    pub presentation: DetailsPresentation,
    pub share_url: String,
    pub title: String,
    pub description: String,
    pub year: String,
    pub runtime: String,
    pub rating: String,
    pub poster_url: String,
    pub poster: Option<RgbaImage>,
    pub logo_url: String,
    pub logo: Option<RgbaImage>,
    pub background_url: String,
    pub background: Option<RgbaImage>,
    pub has_trailer: bool,
    pub genres: Vec<String>,
    pub cast: Vec<String>,
    pub directors: Vec<String>,
    pub is_in_library: bool,
    pub is_watched: bool,
    pub notifications_enabled: bool,
    pub is_series: bool,
    pub route_reset: bool,
    pub seasons: Vec<i32>,
    pub active_season: i32,
    pub episode_names: Vec<String>,
    pub active_episode_idx: i32,
    pub active_episode_id: String,
    pub episodes: Option<Vec<EpisodeItemView>>,
    pub filter_revision: u64,
    pub route_revision: u64,
    /// Native Stremio user rating for the selected title. Also delivered
    /// live via [`UiEvent::DetailsUserRatingSynced`] so rating changes
    /// never rebuild the rest of this snapshot.
    pub user_rating: DetailsUserRatingView,
}

/// Native Stremio user rating (`MetaDetails::rating_info`) for one title.
///
/// `status` is the canonical lowercase wire value: `""` (unrated),
/// `"watched"`, `"liked"`, or `"loved"`. `supported` mirrors upstream's
/// `rating_info.is_some()` gate (authenticated + supported ID/type), so
/// it stays `true` while loading and after errors — the UI hides the
/// controls only when unsupported. `error` is a friendly message when the
/// last get/send failed; the raw upstream error is never projected (it
/// may embed the requests URL, including the auth token).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DetailsUserRatingView {
    /// Selected meta ID this rating belongs to; stale updates for other
    /// titles must be ignored by consumers.
    pub media_id: String,
    pub supported: bool,
    pub loading: bool,
    pub status: String,
    pub error: String,
}

/// UI-agnostic stream link view model.
#[derive(Clone, Debug)]
pub struct StreamLinkView {
    pub id: String,
    pub name: String,
    pub description: String,
    pub provider: String,
    pub thumbnail_url: String,
    pub thumbnail: Option<RgbaImage>,
    pub progress: f32,
    pub score: i32,
    pub score_reasons: Vec<String>,
    pub score_summary: String,
    pub filtered: bool,
}

/// UI-agnostic casting target descriptor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CastDeviceView {
    pub id: String,
    pub name: String,
}

/// UI-agnostic streaming server telemetry snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamingStatsView {
    pub download_speed: String,
    pub upload_speed: String,
    pub peer_count: i32,
    pub stream_progress: f32,
}

/// UI-agnostic profile + streaming server settings snapshot.
#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "these values mirror independent binary settings in the frontend protocol"
)]
pub struct SettingsSyncView {
    pub locale: String,
    pub interface_language: String,
    pub subtitles_language: String,
    pub hardware_acceleration: bool,
    pub binge_watching: bool,
    pub discord_rpc_enabled: bool,
    pub hide_spoilers: bool,
    pub gamepad_support: bool,
    pub play_in_background: bool,
    pub subtitles_auto_select: bool,
    pub subtitles_font: String,
    pub subtitles_size: String,
    pub subtitles_bold: bool,
    pub subtitles_offset: String,
    pub seek_duration: String,
    pub seek_short_duration: String,
    pub next_video_popup_duration: String,
    pub external_player: String,
    pub audio_language: String,
    pub ass_subtitles_styling: bool,
    pub subtitles_text_color: Option<RgbaColor>,
    pub subtitles_background_color: Option<RgbaColor>,
    pub subtitles_outline_color: Option<RgbaColor>,
    pub user_id: String,
    pub trakt_authenticated: bool,
    pub streaming_server_urls: Vec<String>,
    pub streaming_https_endpoint: Option<String>,
    pub streaming_transcode_profile: Option<String>,
    pub pause_on_minimize: bool,
    pub quit_on_close: bool,
    pub player_seek_step_seconds: f32,
    pub player_subtitle_size_percent: f32,
    pub player_subtitle_offset_percent: f32,
    /// Idle auto-lock timeout in milliseconds; `0` means disabled.
    pub profile_lock_timeout_ms: u32,
}

/// One user-customizable catalog or stream-addon entry, projected from the
/// active profile's content settings bucket.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContentSettingsItemView {
    /// Canonical opaque [`stremio_core::types::content_settings::ContentSettingsKey`]
    /// string; frontends treat it as an opaque identifier and never construct
    /// or parse it.
    pub key: String,
    /// Owning group: `"Board"`, `"Search"`, or `"Streams"`.
    pub group: String,
    /// Normalized 0-based position within its group.
    pub position: i32,
    /// Whether the entry is currently shown.
    pub visible: bool,
    /// User-assigned custom title, empty when unset (reset state).
    pub custom_title: String,
    /// Manifest-provided default title (catalog name, falling back to the
    /// catalog id for catalogs; the addon name for stream addons).
    pub default_title: String,
    /// Title to display: the custom title when set, otherwise the default.
    pub effective_title: String,
    /// Name of the addon providing this entry.
    pub addon_name: String,
    /// Catalog media type, empty for the Streams group.
    pub catalog_type: String,
    /// Catalog id, empty for the Streams group.
    pub catalog_id: String,
    /// Transport URL of the providing addon.
    pub transport_url: String,
}

/// UI-agnostic content-settings snapshot for the active profile.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContentSettingsSyncView {
    /// Whether the active profile may edit content settings (upstream
    /// `features.catalog_weights` entitlement, premium included).
    pub can_customize: bool,
    /// Whether a user is signed in.
    pub authenticated: bool,
    /// Sub-profile being edited on behalf of the master account, empty
    /// when the snapshot describes the active profile.
    pub target_profile_id: String,
    /// Display name of [`Self::target_profile_id`], empty for the active profile.
    pub target_profile_name: String,
    /// All resolvable entries, grouped Board, then Search, then Streams,
    /// each group ordered by normalized position.
    pub items: Vec<ContentSettingsItemView>,
    /// Total Board entries (visible plus hidden).
    pub board_total: i32,
    /// Visible Board entries.
    pub board_visible: i32,
    /// Total Search entries (visible plus hidden).
    pub search_total: i32,
    /// Visible Search entries.
    pub search_visible: i32,
    /// Total Streams entries (visible plus hidden).
    pub streams_total: i32,
    /// Visible Streams entries.
    pub streams_visible: i32,
}

/// UI-agnostic data export progress snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DataExportSyncView {
    pub loading: bool,
    pub state: Option<i32>,
    pub detail: Option<String>,
}

/// UI-agnostic system event modal snapshot.
#[derive(Clone, Debug)]
pub struct EventModalView {
    pub id: String,
    pub title: String,
    pub message: String,
    pub artwork: Option<RgbaImage>,
    pub addon_name: String,
    pub addon_manifest_url: String,
    pub external_url: String,
}

/// UI-agnostic player opening metadata for deep links and stream launches.
#[derive(Clone, Debug, Default)]
pub struct PlayerOpeningView {
    pub title: String,
    pub stream_name: String,
    pub is_series: bool,
    pub active_video_id: String,
    pub poster: Option<RgbaImage>,
    pub clear_menus: bool,
}

/// UI-agnostic upstream cloud profile view model.
///
/// Mirrors the quick-switch list derived upstream from
/// `ctx.profile.auth.user.premium_prefs.user_profiles`
/// (`derive_user_profiles_from_ctx` in stremio-core-web).
#[derive(Clone, Debug, Eq, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag mirrors an independent upstream cloud-profile attribute"
)]
pub struct CloudProfileView {
    pub id: String,
    pub name: String,
    pub has_pin: bool,
    pub can_manage_addons: bool,
    pub locked: bool,
    /// Avatar index selected for the profile (upstream `avatar`).
    pub avatar: i32,
    /// Gravatar URL/hash when the profile uses one.
    pub gravatar: String,
    pub is_master: bool,
    pub selected: bool,
}

/// Snapshot of upstream cloud-profile state for the active account.
///
/// Emitted whenever the `Ctx` or `ProfilesManager` model changes, so
/// the frontend can render the profile switcher/manager and gate
/// profile-management and add-on mutation affordances.
#[derive(Clone, Debug, Eq, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent upstream account capability"
)]
pub struct CloudProfilesSnapshot {
    pub profiles: Vec<CloudProfileView>,
    /// The signed-in user is the master account (no parent profile).
    pub is_master_account: bool,
    /// Master account with the profiles feature enabled for >1 profile.
    pub can_manage_profiles: bool,
    /// Total profiles the account's feature tier allows.
    pub max_profiles: u32,
    /// Currently active upstream user id, if authenticated.
    pub active_profile_id: Option<String>,
    /// Add-on mutations are locked for the active profile.
    pub addons_locked: bool,
    /// The active profile may manage its own add-ons.
    pub can_manage_addons: bool,
    /// Idle auto-lock timeout in milliseconds; `0` means disabled
    /// (upstream `None` or `Some(0)`).
    pub profile_lock_timeout_ms: u32,
    /// Only the master account may change the auto-lock timeout.
    pub can_edit_profile_lock_timeout: bool,
    /// Auto-lock can engage: authenticated, timeout set, and more than
    /// one profile or at least one PIN-protected profile exists.
    pub idle_lock_eligible: bool,
    /// Unix epoch ms of the last persisted profile activity; `0` if none.
    pub profile_lock_last_activity_ms: i64,
}

/// Theme / appearance payload emitted by `client-core` customization loaders.
#[derive(Clone, Debug)]
pub enum ThemeAppearanceUpdate {
    Config(Box<crate::config::AppConfig>),
    Manifest(Box<crate::customization::ThemeManifestV1>),
}

/// Profile-specific startup config & paths snapshot projected after DB activation.
#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "startup readiness properties are independent frontend protocol flags"
)]
pub struct StartupConfigView {
    pub hardware_acceleration: bool,
    pub thumbnail_previews: bool,
    pub tidb_has_api_key: bool,
    pub tidb_show_intro: bool,
    pub tidb_show_recap: bool,
    pub tidb_show_credits: bool,
    pub tidb_show_preview: bool,
    pub operations_region: String,
    pub operations_bandwidth_mbps: String,
    pub operations_backup_path: String,
    pub operations_diagnostic_path: String,
}

/// UI-agnostic player episode selector projection for series playback.
#[derive(Clone, Debug)]
pub struct PlayerEpisodeSelectorView {
    pub meta_id: String,
    pub seasons: Vec<i32>,
    pub active_season: i32,
    pub episodes: Vec<EpisodeItemView>,
    pub active_episode_idx: i32,
    pub active_video_id: String,
    pub has_next_episode: bool,
    pub next_episode_title: String,
    pub next_episode_poster: Option<RgbaImage>,
    pub series_name: String,
    pub series_runtime: String,
    pub series_release_year: String,
    pub series_description: String,
    pub series_logo_url: String,
    pub series_logo: Option<RgbaImage>,
    pub active_season_watched: bool,
}

/// Deferred, coalesced playback-state delta producer.
///
/// The frontend invokes [`PendingPlayerStateDelta::take`] on the UI thread when
/// ready to apply the update, keeping at most one outstanding UI callback while
/// always projecting the latest playback snapshot.
#[derive(Clone)]
pub struct PendingPlayerStateDelta(Arc<dyn Fn() -> Option<PlayerStateDelta> + Send + Sync>);

impl PendingPlayerStateDelta {
    /// Wraps a callback that computes the latest [`PlayerStateDelta`] on demand.
    #[must_use]
    pub fn new<F>(f: F) -> Self
    where
        F: Fn() -> Option<PlayerStateDelta> + Send + Sync + 'static,
    {
        Self(Arc::new(f))
    }

    /// Computes and returns the latest [`PlayerStateDelta`], if any.
    #[must_use]
    pub fn take(&self) -> Option<PlayerStateDelta> {
        (self.0)()
    }
}

impl std::fmt::Debug for PendingPlayerStateDelta {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("PendingPlayerStateDelta").finish()
    }
}

/// Diffed player playback state update projected from MPV.
#[derive(Clone, Debug, Default)]
pub struct PlayerStateDelta {
    pub loading: Option<bool>,
    pub buffering: Option<bool>,
    pub buffering_percent: Option<f32>,
    pub paused: Option<bool>,
    pub volume: Option<f32>,
    pub muted: Option<bool>,
    pub playback_speed: Option<f32>,
    pub progress: Option<f32>,
    pub elapsed_time_str: Option<String>,
    pub total_time_str: Option<String>,
    pub duration_seconds: Option<f32>,
    pub audio_tracks: Option<Vec<String>>,
    pub audio_track_languages: Option<Vec<String>>,
    pub audio_track_labels: Option<Vec<String>>,
    pub active_audio_idx: Option<i32>,
    pub subtitles_tracks: Option<Vec<String>>,
    pub subtitle_track_languages: Option<Vec<String>>,
    pub subtitle_track_origins: Option<Vec<String>>,
    pub subtitle_languages: Option<Vec<String>>,
    pub subtitle_language_track_indices: Option<Vec<i32>>,
    pub active_subtitle_idx: Option<i32>,
    pub active_secondary_subtitle_idx: Option<i32>,
    pub ab_loop_a: Option<f32>,
    pub ab_loop_b: Option<f32>,
    pub hdr_mode: Option<i32>,
    pub hdr_content: Option<bool>,
    pub hdr_passthrough_available: Option<bool>,
    pub video_format: Option<String>,
    pub audio_format: Option<String>,
    pub file_format: Option<String>,
    pub hwdec: Option<String>,
    pub buffered_percent: Option<f32>,
}

/// OS taskbar playback button state (used on Windows thumbnail toolbar).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskbarButtonState {
    Hidden,
    Playing,
    Paused,
}

/// UI-agnostic download row view model.
#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "download actions are independent capabilities in the frontend protocol"
)]
pub struct DownloadItemView {
    pub id: String,
    pub title: String,
    pub filename: String,
    pub destination: String,
    pub status: String,
    pub progress: f32,
    pub can_pause: bool,
    pub can_resume: bool,
    pub can_play: bool,
    pub can_cancel: bool,
    pub can_delete: bool,
}

/// UI-agnostic Lua plugin action descriptor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PluginActionView {
    pub id: String,
    pub label: String,
    pub icon: String,
}

/// UI-agnostic hotkey editor row view model.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HotkeyItemView {
    pub id: String,
    pub label: String,
    pub context: String,
    pub binding: String,
}

/// Update status reflected in settings and tray views.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(i32)]
pub enum UpdateSettingsState {
    Current = 0,
    Checking = 1,
    Available = 2,
    UpToDate = 3,
    Failed = 4,
}

/// Action button state for the updater settings control.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(i32)]
pub enum UpdateActionKind {
    CheckNow = 0,
    Checking = 1,
    ViewUpdate = 2,
    CheckAgain = 3,
}

/// Status indicator inside the update confirmation dialog.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(i32)]
pub enum UpdateDialogStatus {
    None = 0,
    Downloading = 1,
    OpenReleaseFailed = 2,
    InstallFailed = 3,
}

/// Updater settings and tray status snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateSettingsView {
    pub state: UpdateSettingsState,
    pub version: String,
    pub action: UpdateActionKind,
    pub enabled: bool,
}

/// Update release details presented in the update dialog.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateAvailableView {
    pub version: String,
    pub notes_markdown: String,
    pub can_install: bool,
}

/// Hover trailer preview state snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviewProjection {
    pub generation: u64,
    pub loading: bool,
    pub has_frame: bool,
    pub muted: bool,
    pub status: String,
}

/// Timeline thumbnail preview state snapshot.
#[derive(Clone, Debug, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "thumbnail visibility and loading states are independent frontend protocol flags"
)]
pub struct ThumbnailProjection {
    pub token: u64,
    pub visible: bool,
    pub loading: bool,
    pub has_frame: bool,
    pub aspect_ratio: f32,
    pub hover_x: f32,
    pub time_label: String,
    pub status: String,
    pub clear_image: bool,
}

/// Sink implemented by the active UI frontend (Qt QML).
pub trait UiSink: Send + Sync + 'static {
    /// Schedules delivery of a [`UiEvent`] onto the frontend's UI thread.
    fn send(&self, event: UiEvent);

    /// Requests the UI event loop to terminate cleanly.
    fn quit(&self);
}

/// Cheaply cloneable handle used by `client-core` services to notify the UI.
#[derive(Clone)]
pub struct UiHandle(Arc<dyn UiSink>);

impl_opaque_debug!(UiHandle);

impl UiHandle {
    /// Wraps a frontend [`UiSink`] implementation.
    #[must_use]
    pub fn new<S: UiSink>(sink: S) -> Self {
        Self(Arc::new(sink))
    }

    /// Returns a no-op handle suitable for headless tests and CLI contexts.
    #[must_use]
    pub fn noop() -> Self {
        struct NoopSink;
        impl UiSink for NoopSink {
            fn send(&self, _event: UiEvent) {}
            fn quit(&self) {}
        }
        Self::new(NoopSink)
    }

    /// Dispatches `event` to the attached frontend.
    pub fn emit(&self, event: UiEvent) {
        self.0.send(event);
    }

    /// Requests the frontend event loop to exit.
    pub fn quit(&self) {
        self.0.quit();
    }
}

/// Events emitted by `client-core` subsystems for presentation by the UI shell.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum UiEvent {
    /// Requests the main application window to be shown and focused.
    ShowWindow,
    /// Updates global loading spinner state.
    Loading(bool),
    /// Requests the main window to display a global error toast/banner.
    ErrorMessage(String),
    /// Core runtime error event (clears loading spinners and shows error message).
    CoreError(String),
    /// Requests switching the active UI translation locale.
    SetLocale(String),
    /// Notifies the UI that decoded images for these URLs are now in cache.
    ImagesRefreshed(Vec<String>),

    /// Navigation snapshot changed.
    NavigationChanged(NavigationSnapshot),
    /// Requests switching root tab via frontend tab handler.
    SelectTab(Tab),
    SelectLibraryContinueWatching,

    /// Auth / user avatar presentation changed.
    AuthUpdated {
        email: String,
        avatar_letter: String,
        avatar_image: Option<RgbaImage>,
        has_avatar_image: bool,
    },
    /// Auth loading indicator changed.
    AuthLoading(bool),
    /// Auth failure message (clears loading and sets error).
    AuthError(String),
    /// Guest mode activated.
    GuestLogin,
    /// User logged out.
    LoggedOut,

    /// System event modal opened or closed.
    EventModalUpdated(Option<EventModalView>),
    /// Onboarding dialog opened with optional changelog markdown.
    OnboardingOpen(bool),
    /// Onboarding changelog markdown fetched from GitHub.
    OnboardingChangelog(String),

    /// Board projection updated.
    BoardSynced(BoardSyncView),
    /// Discover projection updated.
    DiscoverSynced(DiscoverSyncView),
    /// Discover pagination flag changed without full grid reprojection.
    DiscoverHasNextPage(bool),
    /// Discover filters reset before catalog reload.
    DiscoverResetScroll,
    LibraryResetScroll,
    /// Library projection updated.
    LibrarySynced(LibrarySyncView),
    /// Library pagination/auth flags changed without full grid reprojection.
    LibraryMeta {
        has_next_page: bool,
        authenticated: bool,
    },
    /// Library continue-watching mode toggled.
    LibraryContinueWatchingMode(bool),

    /// Calendar loading state changed.
    CalendarLoading(bool),
    /// Calendar projection updated.
    CalendarSynced(CalendarSyncView),

    /// Search autocomplete suggestions updated.
    SearchLocalSynced(Vec<SearchSuggestionView>),
    /// Search submitted from deep link or query box.
    SearchSubmitted {
        query: String,
    },
    /// Search catalog results updated.
    SearchResultsSynced(SearchResultsSyncView),

    /// Installed + remote addons list updated.
    AddonsSynced {
        has_next_page: bool,
        items: Vec<AddonItemView>,
    },
    /// Addon details drawer updated.
    AddonDetailsSynced(AddonDetailsSyncView),
    /// Requests opening the addon details view for a transport URL.
    OpenAddonDetails(String),

    /// Details loading spinner changed.
    DetailsLoading(bool),
    /// Details metadata or preview panel updated.
    DetailsSynced(DetailsSyncView),
    /// Native user rating changed; targeted patch that never rebuilds
    /// episodes or streams.
    DetailsUserRatingSynced(DetailsUserRatingView),
    /// Details library/watched/notification flags updated.
    DetailsLibraryFlagsUpdated {
        is_in_library: bool,
        is_watched: bool,
        notifications_enabled: bool,
    },
    /// Details active season changed.
    DetailsActiveSeason(i32),
    /// Details trailer selection ID updated.
    DetailsTrailerSelectionId(String),
    /// Details stream list and providers updated.
    StreamSelectionsSynced {
        streams: Vec<StreamLinkView>,
        providers: Vec<String>,
    },
    /// Details stream loading addon count changed.
    DetailsStreamLoadingCount(i32),

    /// Streaming server stats updated.
    StreamingStatsUpdated(Option<StreamingStatsView>),
    /// Cast devices updated.
    CastDevicesUpdated {
        devices: Vec<CastDeviceView>,
        loading: bool,
    },
    /// Player opening state from deep link / saved stream.
    PlayerOpening(PlayerOpeningView),
    /// Diffed MPV playback property update, evaluated on the UI thread when consumed.
    PlayerStateChanged(PendingPlayerStateDelta),
    /// Player window/overlay title changed.
    PlayerTitle(String),
    /// Resets player surface state before loading a new stream or local file.
    PlayerResetForLoad {
        clear_error: bool,
        loading: bool,
        local_stream_label: Option<String>,
    },
    /// Player fatal/recoverable playback error shown in player overlay.
    PlayerError(String),
    /// Transient player status banner message.
    PlayerStatusMessage(String),
    /// Player sleep timer badge text changed.
    PlayerSleepTimerLabel(String),
    /// Skip intro/recap/credits/preview button visibility & label changed.
    PlayerSkipSegment {
        visible: bool,
        label: String,
    },
    /// Last captured frame file path updated.
    PlayerLastCapturePath(String),
    /// Player subtitle / seek preference values synchronized.
    PlayerSubtitlePrefs {
        delay_seconds: Option<f32>,
        size_percent: Option<f32>,
        offset_percent: Option<f32>,
        seek_step_seconds: Option<f32>,
        short_seek_step_seconds: Option<f32>,
    },
    /// Player series episode selector & next-episode metadata updated or cleared.
    PlayerEpisodeSelectorUpdated(Option<Box<PlayerEpisodeSelectorView>>),
    /// Player active episode index changed (including return-to-details switch).
    PlayerActiveEpisodeIdx(i32),
    /// Returning from player to details after selecting an episode without saved stream.
    PlayerEpisodeFallbackToDetails {
        episode_idx: i32,
        clear_episode_selector: bool,
    },
    /// HDR mode / capability updated.
    PlayerHdrUpdated {
        mode: i32,
        content_hdr: bool,
        passthrough_available: bool,
        status_message: Option<String>,
    },
    /// Requests reclaiming keyboard focus for app shortcuts after stream load.
    PlayerFocusAppShortcuts,
    /// Player controls overlay visibility changed.
    PlayerControlsVisible(bool),
    /// Autohide timer elapsed; frontend should hide controls & pointer if playing and no menus open.
    PlayerAutoHideElapsed,
    /// Requests exiting Picture-in-Picture if active (e.g., sleep timer / EOF).
    PlayerExitPip,
    /// Requests closing any open player menus and resetting fullscreen/PiP/cursor on exit.
    PlayerExitedCleanup,
    /// Requests closing the player screen (e.g., to stream list or details).
    PlayerCloseRequested {
        clear_details_stream_view: bool,
    },
    /// Updates the OS taskbar thumbnail button state.
    TaskbarMediaState(TaskbarButtonState),
    /// Updates the OS taskbar progress indicator.
    TaskbarMediaProgress {
        position_secs: i64,
        duration_secs: i64,
    },

    /// Settings state projected.
    SettingsSynced(SettingsSyncView),
    /// Content-settings (catalog/stream customization) snapshot updated.
    ContentSettingsSynced(ContentSettingsSyncView),
    /// Content-settings cloud/storage sync status; empty clears the error.
    ContentSettingsSyncError(String),
    /// Data export progress updated.
    DataExportSynced(DataExportSyncView),
    /// Spatial audio mode updated.
    SpatialAudioSettingsUpdated {
        mode_label: String,
    },
    /// Spatial audio status banner text updated.
    SpatialAudioStatus(String),
    /// Streaming server runtime settings (cache/seeding/DHT/PEX/LSD/profile) updated.
    StreamingServerConfigUpdated {
        cache_size: String,
        seeding: bool,
        dht: bool,
        pex: bool,
        lsd: bool,
        server_version: String,
        torrent_profile: String,
    },
    /// Streaming server cache size text updated.
    TorrentCacheSize(String),
    /// Combined application + streaming logs text updated.
    StreamingLogsText(String),

    /// Clears third-party rating badges on the details view.
    RatingsCleared,
    /// Updates third-party rating badges if `media_id` is still active.
    RatingsUpdated {
        media_id: String,
        ratings: MediaRatings,
    },

    /// Resets enrichment summary when starting enrichment for a new ID.
    EnrichmentStarted {
        external_id: String,
        token: u64,
    },
    /// Updates enrichment summary and attribution link if still current.
    EnrichmentUpdated {
        external_id: String,
        summary: String,
        attribution_url: String,
        token: u64,
    },

    /// Community addons request started.
    CommunityAddonsLoading,
    /// Community addons page loaded.
    CommunityAddonsLoaded {
        items: Vec<AddonItemView>,
        has_next_page: bool,
        append: bool,
        revision: u64,
    },
    /// Community addons directory failed.
    CommunityAddonsUnavailable {
        message: String,
        revision: u64,
    },
    /// Owner unlocked NSFW addons in community directory.
    CommunityAdultUnlocked,

    /// Downloads list and error/loading flags changed.
    DownloadsUpdated {
        profile_id: String,
        items: Vec<DownloadItemView>,
        error: Option<String>,
        loading: bool,
    },
    /// Downloads-specific error banner message.
    DownloadsError(String),
    /// Requests the frontend/playback host to play a completed local file.
    PlayLocalFile {
        path: PathBuf,
        title: String,
    },

    /// Local library items and scan status updated.
    LocalLibraryUpdated {
        items: Vec<MediaCardView>,
        status: String,
    },
    /// Local library scan status text changed.
    LocalLibraryScanStatus(String),

    /// Updater settings & tray state changed.
    UpdateSettingsChanged(UpdateSettingsView),
    /// Update release details are ready for display.
    UpdateDialogAvailable(UpdateAvailableView),
    /// Update installer download/launch started.
    UpdateDialogInstalling {
        version: String,
    },
    /// Update installation/open-release failed.
    UpdateDialogError(UpdateDialogStatus),
    /// Update dialog should close.
    UpdateDialogClosed,

    /// Registered Lua plugin actions changed.
    PluginActions(Vec<PluginActionView>),

    /// Hover trailer preview metadata changed.
    HoverPreviewMetadata(Box<TrailerPreview>),
    /// Hover trailer preview playback state/frame changed.
    HoverPreviewUpdated {
        projection: PreviewProjection,
        frame: Option<RgbaImage>,
        clear_frame: bool,
    },
    /// Hover preview requested for an item with no trailer metadata.
    HoverPreviewClose,
    /// Hover preview in-library flag toggled optimistically.
    HoverPreviewInLibrary(bool),

    /// Timeline thumbnail preview state/frame changed.
    ThumbnailPreviewUpdated {
        projection: ThumbnailProjection,
        frame: Option<RgbaImage>,
    },

    /// Profile-specific config values synchronized during startup.
    StartupConfigLoaded(StartupConfigView),
    /// Theme colors or manifest changed.
    ThemeAppearance(ThemeAppearanceUpdate),
    /// Home layout preset label changed.
    HomeLayoutPreset(String),
    /// Embedded streaming server URL and online status changed.
    ServerStatus {
        url: String,
        status: String,
    },
    /// Stream ranking mode / filtered visibility settings updated.
    RankingSettings {
        mode: String,
        show_filtered: bool,
    },
    /// Hover preview enablement and delay changed.
    HoverPreviewConfig {
        enabled: bool,
        delay_ms: i32,
    },
    /// Initial profile-scoped settings snapshot ready after startup.
    SettingsBootstrapped(crate::models::settings::SettingsBootstrapView),

    /// Upstream cloud profile directory + capability flags updated.
    CloudProfilesUpdated(CloudProfilesSnapshot),
    /// Add-on mutation permissions for the active profile changed.
    AddonPermissionsUpdated {
        addons_locked: bool,
        can_manage_addons: bool,
    },
    /// Cloud profile picker visibility and error message changed.
    /// `locked` is the idle/manual lock: while true the picker cannot be
    /// dismissed and profile management is unavailable.
    ProfilePickerState {
        open: bool,
        locked: bool,
        error: String,
    },
    /// Cloud profile manager error or status text changed.
    ProfileManagerError(String),
    /// A submitted profile create/update/delete operation completed
    /// successfully (terminal acknowledgment for its submitter).
    ProfileManagerCompleted,
    /// Clears transient UI dialogs and caches immediately on profile switch.
    ProfileSwitchedCleanup,

    /// Configured third-party integrations list and status changed.
    ConfiguredIntegrationsUpdated {
        names: Vec<String>,
        status: String,
    },
    /// Integration status message changed.
    IntegrationsStatus(String),
    /// Operations status banner and restore confirmation availability changed.
    OperationsStatus {
        message: String,
        restore_ready: bool,
    },
}
