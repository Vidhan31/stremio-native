use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, anyhow};
use core_env::DesktopEnv;
use playback_mpv::{
    EndReason, HdrMode, OmniphonyAudioSettings, PlaybackCommand, PlaybackController, PlaybackEvent,
    PlaybackRuntime, PlaybackState, PlayerConfig, PreviewConfig, PreviewRuntime, RenderSource,
    SpatialAudioMode, ThumbnailConfig, ThumbnailRuntime, ThumbnailSource,
};
use stremio_core::{
    models::{
        common::Loadable,
        player::{Player, Selected, VideoParams},
    },
    runtime::{
        Runtime, RuntimeAction,
        msg::{Action, ActionLoad, ActionPlayer, ActionStreamingServer, PlayOnDeviceArgs},
    },
    types::{
        addon::ResourcePath,
        library::LibraryBucket,
        resource::{Stream, StreamSource, Subtitles},
        streaming_server::StatisticsRequest,
        streams::{
            AudioTrack, ConvertedStreamSource, StreamItemState, StreamsBucket, StreamsItemKey,
            SubtitleTrack,
        },
    },
};
use tokio_util::sync::CancellationToken;

use crate::{
    app_model::{AppModel, AppModelField},
    discord::DiscordRpc,
    media_session::MediaSession,
    models::{
        Fingerprint, SyncFingerprint,
        details::{
            DetailsController, adjacent_series_season, ordered_series_seasons, series_videos,
        },
        settings::PlaybackSettingsPort,
    },
    navigation::{NavigationController, NavigationIntent},
    player_features::{RecoveryState, SleepMode, SleepTimerState, capture_path},
    preview_player::PreviewPlayer,
    shaders::{
        SHADER_PRESET_COUNT, ShaderContextCapability, ShaderCoordinator, ShaderPreset,
        ShaderUpdate, anime4k_presets_ready, download_shaders_if_needed, ensure_anime4k_shaders,
        preset_from_config, preset_from_ui, preset_readiness,
    },
    theintrodb::TidbSegment,
    thumbnail_preview::{ThumbnailPreview, disable_legacy_script},
    ui::{
        EpisodeItemView, PendingPlayerStateDelta, PlayerEpisodeSelectorView, PlayerStateDelta,
        TaskbarButtonState, UiEvent, UiHandle,
    },
};

const PLAYER_DEVICE: &str = "libmpv";

pub type SharedPlaybackState = Arc<RwLock<Arc<PlaybackState>>>;
pub type SharedShaderCoordinator = Arc<Mutex<ShaderCoordinator>>;

fn dispatch_shader_update(controller: &PlaybackController, ui: &UiHandle, update: ShaderUpdate) {
    if let Some(command) = update.command {
        tracing::info!(
            request_id = command.request_id,
            shader_count = command.paths.len(),
            "configuring MPV video shaders"
        );
        log_command(controller.send(PlaybackCommand::ConfigureVideoShaders {
            request_id: command.request_id,
            paths: command.paths,
        }));
    }

    ui.emit(UiEvent::PlayerShaderUpdated(update.projection));
}

fn lock_shader_coordinator(
    coordinator: &SharedShaderCoordinator,
) -> std::sync::MutexGuard<'_, ShaderCoordinator> {
    coordinator
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Default)]
struct PlaybackEventInbox {
    queue: Mutex<VecDeque<PlaybackEvent>>,
    notify: tokio::sync::Notify,
    closed: AtomicBool,
}

impl PlaybackEventInbox {
    fn push(&self, event: PlaybackEvent) {
        let closes_inbox = matches!(&event, PlaybackEvent::Shutdown);
        let mut queue = self
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if matches!(&event, PlaybackEvent::State(_))
            && matches!(queue.back(), Some(PlaybackEvent::State(_)))
        {
            if let Some(latest) = queue.back_mut() {
                *latest = event;
            }
        } else {
            queue.push_back(event);
        }
        drop(queue);

        if closes_inbox {
            self.closed.store(true, Ordering::Release);
            self.notify.notify_waiters();
        } else {
            self.notify.notify_one();
        }
    }

    async fn recv(&self) -> Option<PlaybackEvent> {
        loop {
            let notified = self.notify.notified();
            if let Some(event) = self
                .queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .pop_front()
            {
                return Some(event);
            }
            if self.closed.load(Ordering::Acquire) {
                return None;
            }
            notified.await;
        }
    }
}

#[derive(Default)]
struct PlayerUiProjectionCache {
    previous: Option<Arc<PlaybackState>>,
}

#[derive(Default)]
struct UiStateScheduler {
    pending: AtomicBool,
    generation: AtomicU64,
    projection: Mutex<PlayerUiProjectionCache>,
}

#[derive(Clone, PartialEq)]
struct DiscordActivity {
    state: String,
    details: String,
    image: Option<String>,
    start_timestamp: Option<i64>,
    end_timestamp: Option<i64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ExternalSubtitle {
    url: String,
    title: Option<String>,
    language: Option<String>,
    /// Name of the add-on that supplied this track, shown as the menu's second line.
    origin: String,
}

impl ExternalSubtitle {
    fn from_resource(subtitle: &Subtitles, origin: &str) -> Self {
        let url = subtitle.url.to_string();
        let title = subtitle
            .label
            .as_deref()
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| Some(url.clone()));
        let language = Some(subtitle.lang.trim())
            .filter(|language| !language.is_empty())
            .map(ToOwned::to_owned);
        Self {
            url,
            title,
            language,
            origin: origin.to_owned(),
        }
    }
}

/// URL to add-on name for every external subtitle handed to MPV.
static SUBTITLE_ORIGINS: OnceLock<RwLock<HashMap<String, String>>> = OnceLock::new();

fn subtitle_origins() -> &'static RwLock<HashMap<String, String>> {
    SUBTITLE_ORIGINS.get_or_init(Default::default)
}

fn record_subtitle_origins(subtitles: &[ExternalSubtitle]) {
    let mut origins = subtitle_origins()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for subtitle in subtitles {
        origins.insert(subtitle.url.clone(), subtitle.origin.clone());
    }
}

const STREAM_SUBTITLE_ORIGIN: &str = "Stream";
const UNKNOWN_SUBTITLE_ORIGIN: &str = "Addon";

fn addon_origin(base: &str, addon_names: &[(String, String)]) -> String {
    addon_names
        .iter()
        .find(|(transport_url, _)| transport_url == base)
        .map_or_else(
            || UNKNOWN_SUBTITLE_ORIGIN.to_owned(),
            |(_, name)| name.clone(),
        )
}

fn subtitle_origin(source_url: Option<&str>) -> Option<String> {
    let source_url = source_url?;
    subtitle_origins()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(source_url)
        .cloned()
}

#[derive(Default)]
struct SessionState {
    url: Option<String>,
    subtitle_catalog: Vec<ExternalSubtitle>,
    loaded_subtitle_urls: HashSet<String>,
    media_loaded: bool,
    last_time: u64,
    last_time_dispatch: Option<Instant>,
    last_paused: Option<bool>,
    last_video_params: Option<VideoParams>,
    load_requested_at: Option<Instant>,
    last_discord_enabled: Option<bool>,
    last_discord_activity: Option<DiscordActivity>,
    last_discord_projection_at: Option<Instant>,
    last_discord_paused: Option<bool>,
    last_media_meta_key: Option<(u64, i64, String, Option<String>)>,
    last_media_playing: Option<bool>,
    last_media_push_at: Option<Instant>,
    tidb_segments: Vec<TidbSegment>,
    tidb_fetched_id: Option<String>,
    tidb_task: Option<tokio::task::JoinHandle<()>>,
    playback_generation: u64,
    last_skip_button_state: Option<SkipButtonState>,
    video_hash_resolved: bool,
    cached_video_hash: Option<String>,
    episode_selector_meta_id: Option<String>,
    episode_selector_video_id: Option<String>,
    episode_selector_season: Option<i32>,
    episode_selector_fingerprint: Option<SyncFingerprint>,
    recovery: RecoveryState,
    recovery_task: Option<tokio::task::JoinHandle<()>>,
    sleep_timer: Option<SleepTimerState>,
    sleep_task: Option<tokio::task::JoinHandle<()>>,
    preserve_end_timer_for_next_load: bool,
    last_capture_path: Option<PathBuf>,
    stream_switch_position: Option<f64>,
    pending_pause_restore: Option<bool>,
}

impl SessionState {
    fn begin_subtitle_source(&mut self) {
        self.subtitle_catalog.clear();
        self.begin_subtitle_reload();
    }

    fn begin_subtitle_reload(&mut self) {
        self.loaded_subtitle_urls.clear();
        self.media_loaded = false;
        subtitle_origins()
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    fn register_subtitles(&mut self, subtitles: impl IntoIterator<Item = ExternalSubtitle>) {
        for subtitle in subtitles {
            if !self
                .subtitle_catalog
                .iter()
                .any(|known| known.url == subtitle.url)
            {
                self.subtitle_catalog.push(subtitle);
            }
        }
    }

    fn on_file_loaded(&mut self) -> Vec<ExternalSubtitle> {
        self.media_loaded = true;
        self.take_pending_subtitles()
    }

    fn take_pending_subtitles(&mut self) -> Vec<ExternalSubtitle> {
        if !self.media_loaded {
            return Vec::new();
        }
        let mut pending = Vec::new();
        for subtitle in &self.subtitle_catalog {
            if self.loaded_subtitle_urls.insert(subtitle.url.clone()) {
                pending.push(subtitle.clone());
            }
        }
        pending
    }
}

fn collect_player_subtitles(
    player: &Player,
    addon_names: &[(String, String)],
) -> Vec<ExternalSubtitle> {
    let mut subtitles = Vec::new();
    if let Some(selected) = player.selected.as_ref() {
        subtitles.extend(
            selected
                .stream
                .subtitles
                .iter()
                .map(|subtitle| ExternalSubtitle::from_resource(subtitle, STREAM_SUBTITLE_ORIGIN)),
        );
    }
    for resource in &player.subtitles {
        let Some(Loadable::Ready(addon_subtitles)) = resource.content.as_ref() else {
            continue;
        };
        let origin = addon_origin(resource.request.base.as_str(), addon_names);
        subtitles.extend(
            addon_subtitles
                .iter()
                .map(|subtitle| ExternalSubtitle::from_resource(subtitle, &origin)),
        );
    }
    subtitles
}

fn send_external_subtitles(
    controller: &PlaybackController,
    subtitles: Vec<ExternalSubtitle>,
    ui: &UiHandle,
) {
    record_subtitle_origins(&subtitles);
    for subtitle in subtitles {
        send_or_show(
            controller,
            PlaybackCommand::AddSubtitle {
                url: subtitle.url,
                title: subtitle.title,
                language: subtitle.language,
            },
            ui,
        );
    }
}

#[derive(Clone)]
struct PlayerEpisodeProjection {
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

struct PlayerEpisodeSelectorProjection {
    fingerprint: SyncFingerprint,
    meta_id: String,
    seasons: Vec<i32>,
    active_season: i32,
    active_episode_idx: i32,
    active_video_id: String,
    has_next_episode: bool,
    next_episode_title: String,
    next_episode_thumbnail_url: String,
    series_name: String,
    series_runtime: String,
    series_release_year: String,
    series_description: String,
    series_logo_url: String,
    active_season_watched: bool,
    episodes: Vec<PlayerEpisodeProjection>,
}

/// Formats the window/player title from player metadata or library fallback.
#[cfg_attr(feature = "profiling", hotpath::measure)]
#[must_use]
pub fn format_player_title(player: &Player, library: Option<&LibraryBucket>) -> Option<String> {
    let selected = player.selected.as_ref()?;
    let stream_request = selected.stream_request.as_ref()?;
    let video_id = &stream_request.path.id;

    if let Some(Loadable::Ready(meta_item)) =
        player.meta_item.as_ref().and_then(|m| m.content.as_ref())
    {
        let meta_name = &meta_item.preview.name;
        if meta_item.preview.behavior_hints.default_video_id.is_some() {
            return Some(meta_name.clone());
        }
        if let Some(video) = meta_item.videos.iter().find(|v| v.id == *video_id) {
            if let Some(series_info) = &video.series_info {
                if !video.title.is_empty() && video.title != *meta_name {
                    return Some(format!(
                        "{meta_name} - {} ({}x{})",
                        video.title, series_info.season, series_info.episode
                    ));
                }
                return Some(format!(
                    "{meta_name} ({}x{})",
                    series_info.season, series_info.episode
                ));
            } else if !video.title.is_empty() && video.title != *meta_name {
                return Some(format!("{meta_name} - {}", video.title));
            }
            return Some(meta_name.clone());
        }
        return Some(meta_name.clone());
    }

    if let Some(library) = library {
        let meta_id = stream_request
            .path
            .id
            .split(':')
            .next()
            .unwrap_or(&stream_request.path.id);
        if let Some(lib_item) = library
            .items
            .get(&stream_request.path.id)
            .or_else(|| library.items.get(meta_id))
        {
            return Some(lib_item.name.clone());
        }
    }

    None
}

fn selected_player_video_id(player: &Player) -> String {
    player
        .selected
        .as_ref()
        .and_then(|selected| selected.stream_request.as_ref())
        .map(|request| request.path.id.clone())
        .unwrap_or_default()
}

fn player_episode_selector_projection(
    player: &Player,
    streams: &StreamsBucket,
    requested_season: Option<i32>,
) -> Option<PlayerEpisodeSelectorProjection> {
    let meta_item = player
        .meta_item
        .as_ref()?
        .content
        .as_ref()
        .and_then(Loadable::ready)?;
    let seasons = ordered_series_seasons(meta_item);
    if seasons.is_empty() {
        return None;
    }

    let active_video_id = selected_player_video_id(player);
    let selected_season = player
        .series_info
        .as_ref()
        .map(|info| info.season as i32)
        .or_else(|| {
            meta_item
                .videos
                .iter()
                .find(|video| video.id == active_video_id)
                .and_then(|video| video.series_info.as_ref())
                .map(|info| info.season as i32)
        });
    let active_season = requested_season
        .filter(|season| seasons.contains(season))
        .or_else(|| selected_season.filter(|season| seasons.contains(season)))
        .unwrap_or(seasons[0]);
    let videos = series_videos(meta_item, active_season);
    let is_scheduled = meta_item.preview.behavior_hints.has_scheduled_videos;
    let now = chrono::Utc::now();
    let mut fingerprint = Fingerprint::new();
    fingerprint.str(&meta_item.preview.id);
    fingerprint.usize(seasons.len());
    for season in &seasons {
        fingerprint.u64(*season as u64);
    }
    fingerprint.u64(active_season as u64);
    fingerprint.str(&active_video_id);
    fingerprint.bool(player.next_video.is_some());
    let next_episode_title = player
        .next_video
        .as_ref()
        .map(|video| {
            let base_title = if video.title.is_empty() {
                format!(
                    "Episode {}",
                    video.series_info.as_ref().map(|i| i.episode).unwrap_or(1)
                )
            } else {
                video.title.clone()
            };
            if let Some(info) = &video.series_info {
                format!("{base_title} (S{}E{})", info.season, info.episode)
            } else {
                base_title
            }
        })
        .unwrap_or_default();
    let next_episode_thumbnail_url = player
        .next_video
        .as_ref()
        .and_then(|video| video.thumbnail.clone())
        .or_else(|| meta_item.preview.poster.as_ref().map(ToString::to_string))
        .unwrap_or_default();
    let series_name = meta_item.preview.name.clone();
    let series_runtime = meta_item.preview.runtime.clone().unwrap_or_default();
    let series_release_year = meta_item
        .preview
        .released
        .map(|released| released.format("%Y").to_string())
        .unwrap_or_default();
    let series_description = meta_item.preview.description.clone().unwrap_or_default();
    let series_logo_url = meta_item
        .preview
        .logo
        .as_ref()
        .map(ToString::to_string)
        .unwrap_or_default();
    fingerprint.str(&next_episode_title);
    fingerprint.str(&next_episode_thumbnail_url);
    fingerprint.str(&series_name);
    fingerprint.str(&series_runtime);
    fingerprint.str(&series_release_year);
    fingerprint.str(&series_description);
    fingerprint.str(&series_logo_url);

    let episodes = videos
        .into_iter()
        .map(|video| {
            let episode_num = video
                .series_info
                .as_ref()
                .map(|info| info.episode as i32)
                .unwrap_or_default();
            let released = video
                .released
                .map(|date| date.format("%b %d, %Y").to_string())
                .unwrap_or_default();
            let thumbnail_url = video
                .thumbnail
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default();
            let is_upcoming = is_scheduled && video.released.is_some_and(|released| released > now);
            let is_watched = player
                .watched
                .as_ref()
                .is_some_and(|watched| watched.get_video(&video.id));
            let progress = player
                .library_item
                .as_ref()
                .filter(|item| item.state.video_id.as_deref() == Some(video.id.as_str()))
                .map(|item| item.progress() as f32)
                .unwrap_or_default();
            let can_play = streams.items.contains_key(&StreamsItemKey {
                meta_id: meta_item.preview.id.clone(),
                video_id: video.id.clone(),
            });

            fingerprint.str(&video.id);
            fingerprint.str(&video.title);
            fingerprint.str(&released);
            fingerprint.str(&thumbnail_url);
            fingerprint.u64(episode_num as u64);
            fingerprint.bool(is_upcoming);
            fingerprint.bool(is_watched);
            fingerprint.bool(is_scheduled);
            fingerprint.bool(can_play);

            PlayerEpisodeProjection {
                id: video.id.clone(),
                title: video.title.clone(),
                released,
                thumbnail_url,
                season: active_season,
                episode_num,
                is_upcoming,
                is_watched,
                is_scheduled,
                progress,
                can_play,
            }
        })
        .collect::<Vec<_>>();
    let active_episode_idx = episodes
        .iter()
        .position(|episode| episode.id == active_video_id)
        .unwrap_or_default() as i32;
    let active_season_watched =
        !episodes.is_empty() && episodes.iter().all(|episode| episode.is_watched);

    Some(PlayerEpisodeSelectorProjection {
        fingerprint: fingerprint.finish(),
        meta_id: meta_item.preview.id.clone(),
        seasons,
        active_season,
        active_episode_idx,
        active_video_id,
        has_next_episode: player.next_video.is_some(),
        next_episode_title,
        next_episode_thumbnail_url,
        series_name,
        series_runtime,
        series_release_year,
        series_description,
        series_logo_url,
        active_season_watched,
        episodes,
    })
}

fn build_episode_selector_view(
    projection: PlayerEpisodeSelectorProjection,
) -> PlayerEpisodeSelectorView {
    let next_episode_thumbnail_url = url::Url::parse(&projection.next_episode_thumbnail_url).ok();
    let next_episode_poster =
        crate::image_cache::get_poster_image(next_episode_thumbnail_url.as_ref());
    let series_logo_url = url::Url::parse(&projection.series_logo_url).ok();
    let series_logo = crate::image_cache::get_poster_image(series_logo_url.as_ref());
    let episodes = projection
        .episodes
        .into_iter()
        .map(|episode| {
            let thumbnail_url = url::Url::parse(&episode.thumbnail_url).ok();
            let thumbnail = crate::image_cache::get_poster_image(thumbnail_url.as_ref());
            EpisodeItemView {
                id: episode.id,
                title: episode.title,
                released: episode.released,
                thumbnail_url: thumbnail_url
                    .as_ref()
                    .map(url::Url::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                thumbnail,
                season: episode.season,
                episode_num: episode.episode_num,
                is_upcoming: episode.is_upcoming,
                is_watched: episode.is_watched,
                is_scheduled: episode.is_scheduled,
                progress: episode.progress,
                can_play: episode.can_play,
            }
        })
        .collect();

    PlayerEpisodeSelectorView {
        meta_id: projection.meta_id,
        seasons: projection.seasons,
        active_season: projection.active_season,
        episodes,
        active_episode_idx: projection.active_episode_idx,
        active_video_id: projection.active_video_id,
        has_next_episode: projection.has_next_episode,
        next_episode_title: projection.next_episode_title,
        next_episode_poster,
        series_name: projection.series_name,
        series_runtime: projection.series_runtime,
        series_release_year: projection.series_release_year,
        series_description: projection.series_description,
        series_logo_url: projection.series_logo_url,
        series_logo,
        active_season_watched: projection.active_season_watched,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SkipButtonState {
    Hidden,
    Intro,
    Recap,
    Credits,
    Outro,
    Preview,
}

impl SkipButtonState {
    fn label(self) -> &'static str {
        match self {
            Self::Hidden => "",
            Self::Intro => "Skip Intro",
            Self::Recap => "Skip Recap",
            Self::Credits => "Skip Credits",
            Self::Outro => "Skip Outro",
            Self::Preview => "Skip Preview",
        }
    }

    fn is_visible(self) -> bool {
        self != Self::Hidden
    }
}

fn embedded_chapter_skip(state: &PlaybackState) -> Option<(SkipButtonState, f64)> {
    state
        .chapters
        .iter()
        .find(|chapter| state.time >= chapter.start && state.time < chapter.end)
        .and_then(|chapter| {
            let title = chapter.title.to_ascii_lowercase();
            let kind = crate::config::with_config(|config| {
                if config.tidb_show_recap
                    && (title.contains("recap") || title.contains("previously"))
                {
                    SkipButtonState::Recap
                } else if config.tidb_show_intro
                    && (title.contains("intro") || title.contains("opening"))
                {
                    SkipButtonState::Intro
                } else if config.tidb_show_credits && title.contains("outro") {
                    SkipButtonState::Outro
                } else if config.tidb_show_credits
                    && (title.contains("credit") || title.contains("ending"))
                {
                    SkipButtonState::Credits
                } else if config.tidb_show_preview && title.contains("preview") {
                    SkipButtonState::Preview
                } else {
                    SkipButtonState::Hidden
                }
            });
            kind.is_visible().then_some((kind, chapter.end))
        })
}

struct StatisticsPoll {
    key: (String, Option<u16>),
    cancellation: CancellationToken,
}

pub struct PreparedPlaybackFiles {
    config_dir: PathBuf,
    capture_directory: PathBuf,
    shader_readiness: [bool; SHADER_PRESET_COUNT],
}

pub async fn prepare_playback_files() -> anyhow::Result<PreparedPlaybackFiles> {
    tokio::task::spawn_blocking(|| {
        let config_dir = resolve_config_dir();
        std::fs::create_dir_all(&config_dir).with_context(|| {
            format!(
                "could not create MPV config directory {}",
                config_dir.display()
            )
        })?;
        if let Err(error) = ensure_anime4k_shaders(&config_dir) {
            tracing::warn!(%error, "could not prepare the bundled video shaders");
        }
        if let Err(error) = disable_legacy_script(&config_dir) {
            tracing::warn!(%error, "could not disable the obsolete generated ThumbFast script");
        }
        let shader_readiness = preset_readiness(&config_dir.join("shaders"));
        let capture_directory = crate::player_features::prepare_capture_directory()
            .context("could not prepare the frame capture directory")?;
        Ok(PreparedPlaybackFiles {
            config_dir,
            capture_directory,
            shader_readiness,
        })
    })
    .await
    .context("MPV file preparation task stopped")?
}

/// UI-agnostic controller & state handle for native MPV playback, thumbnails,
/// hover trailer previews, shaders, Discord Rich Presence, and OS media controls.
#[derive(Clone)]
pub struct NativePlaybackBridge {
    controller: PlaybackController,
    omniphony_decoder_available: bool,
    core: Arc<Runtime<DesktopEnv, AppModel>>,
    ui: UiHandle,
    state: SharedPlaybackState,
    session: Arc<Mutex<SessionState>>,
    statistics_poll: Arc<Mutex<Option<StatisticsPoll>>>,
    discord_rpc: Arc<DiscordRpc>,
    media_session: Arc<MediaSession>,
    autohide_task: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    runtime_handle: tokio::runtime::Handle,
    shaders: SharedShaderCoordinator,
    thumbnails: ThumbnailPreview,
    previews: PreviewPlayer,
    capture_directory: Arc<PathBuf>,
    capture_sequence: Arc<AtomicU64>,
}

/// Owns the live MPV actor runtimes and event pump task alongside a clonable [`NativePlaybackBridge`].
pub struct NativePlayback {
    runtime: PlaybackRuntime,
    thumbnail_runtime: Option<ThumbnailRuntime>,
    preview_runtime: Option<PreviewRuntime>,
    bridge: NativePlaybackBridge,
    event_task: tokio::task::JoinHandle<()>,
}

impl NativePlayback {
    pub fn start(
        ui: UiHandle,
        core: &Arc<Runtime<DesktopEnv, AppModel>>,
        hardware_decoding: bool,
        discord_rpc: Arc<DiscordRpc>,
        media_session: Arc<MediaSession>,
        runtime_handle: tokio::runtime::Handle,
        prepared_files: PreparedPlaybackFiles,
    ) -> anyhow::Result<Self> {
        let state = Arc::new(RwLock::new(Arc::new(PlaybackState::default())));
        let session = Arc::new(Mutex::new(SessionState::default()));
        let statistics_poll = Arc::new(Mutex::new(None));
        let controller_slot = Arc::new(OnceLock::<PlaybackController>::new());
        let ui_state_scheduler = Arc::new(UiStateScheduler::default());
        let autohide_task = Arc::new(Mutex::new(None));

        let PreparedPlaybackFiles {
            config_dir,
            capture_directory,
            shader_readiness,
        } = prepared_files;
        tracing::info!(
            hardware_decoding,
            config_dir = %config_dir.display(),
            "initializing native MPV playback"
        );
        let app_config = crate::config::load_config();
        let thumbnails = ThumbnailPreview::new(app_config.thumbnail_previews_enabled, ui.clone());
        let thumbnail_events = thumbnails.clone();
        let thumbnail_runtime = match ThumbnailRuntime::start(
            ThumbnailConfig {
                hardware_decoding,
                ..ThumbnailConfig::default()
            },
            move |event| {
                thumbnail_events.handle_event(event);
            },
        ) {
            Ok(runtime) => {
                thumbnails.attach_controller(runtime.controller());
                Some(runtime)
            }
            Err(error) => {
                tracing::warn!(%error, "timeline thumbnail decoder could not be initialized");
                thumbnails.worker_failed(error.to_string());
                None
            }
        };
        let previews = PreviewPlayer::new(app_config.hover_trailer_previews_enabled, ui.clone());
        let preview_events = previews.clone();
        let preview_runtime = match PreviewRuntime::start(
            PreviewConfig {
                hardware_decoding,
                ytdl_path: resolve_ytdl_path(),
                ..PreviewConfig::default()
            },
            move |event| {
                preview_events.handle_event(event);
            },
        ) {
            Ok(runtime) => {
                previews.attach_controller(runtime.controller());
                Some(runtime)
            }
            Err(error) => {
                tracing::warn!(%error, "hover trailer preview decoder could not be initialized");
                previews.worker_failed(error.to_string());
                None
            }
        };
        let desired_shader_preset = preset_from_config(app_config.active_shader_preset);
        let shader_coordinator = Arc::new(Mutex::new(ShaderCoordinator::with_readiness(
            desired_shader_preset,
            shader_readiness,
        )));
        tracing::info!(
            desired_preset = ?desired_shader_preset,
            shaders_enabled = app_config.shaders_enabled,
            "loaded video shader preference"
        );
        let download_config_dir = config_dir.clone();
        let spatial_audio_sofa_path = resolve_spatial_audio_sofa_path(&config_dir);
        let omniphony_config_path = config_dir.join("omniphony").join("config.yaml");
        let event_inbox = Arc::new(PlaybackEventInbox::default());
        let runtime_event_inbox = Arc::clone(&event_inbox);
        let runtime = PlaybackRuntime::start(
            PlayerConfig {
                config_dir: Some(config_dir),
                hardware_decoding,
                spatial_audio_sofa_path,
                omniphony_config_path: Some(omniphony_config_path),
                ytdl_path: resolve_ytdl_path(),
            },
            move |event| {
                runtime_event_inbox.push(event);
            },
        )
        .context("could not initialize the MPV playback engine")?;
        let omniphony_decoder_available = runtime.omniphony_decoder_available();
        let controller = runtime.controller();
        controller_slot
            .set(controller.clone())
            .map_err(|_| anyhow!("MPV controller was initialized twice"))?;

        if let Ok(model) = core.model() {
            let settings = &model.ctx.profile.settings;
            log_command(controller.send(PlaybackCommand::SetSubtitleScale(
                f64::from(settings.subtitles_size) / 100.0,
            )));
            log_command(
                controller.send(PlaybackCommand::SetSubtitlePosition(f64::from(
                    100_u8.saturating_sub(settings.subtitles_offset),
                ))),
            );
            ui.emit(UiEvent::PlayerSubtitlePrefs {
                delay_seconds: None,
                size_percent: Some(f32::from(settings.subtitles_size)),
                offset_percent: Some(f32::from(settings.subtitles_offset)),
                seek_step_seconds: Some(settings.seek_time_duration as f32 / 1_000.0),
                short_seek_step_seconds: Some(settings.seek_short_time_duration as f32 / 1_000.0),
            });
        }

        let initial_shader_update = {
            let mut coordinator = lock_shader_coordinator(&shader_coordinator);
            coordinator.initial_update()
        };
        dispatch_shader_update(&controller, &ui, initial_shader_update);

        if !anime4k_presets_ready(&shader_readiness) {
            let download_started = {
                let mut coordinator = lock_shader_coordinator(&shader_coordinator);
                coordinator.set_download_state(true, None)
            };
            dispatch_shader_update(&controller, &ui, download_started);

            let download_controller = controller.clone();
            let download_coordinator = Arc::clone(&shader_coordinator);
            let download_ui = ui.clone();
            runtime_handle.spawn(async move {
                let error = download_shaders_if_needed(&download_config_dir)
                    .await
                    .err()
                    .map(|error| error.to_string());
                let update = {
                    let mut coordinator = lock_shader_coordinator(&download_coordinator);
                    coordinator
                        .complete_download(&download_config_dir.join("shaders"), error.clone())
                };
                if let Some(error) = error {
                    tracing::warn!(%error, "Anime4K shader download failed");
                }
                dispatch_shader_update(&download_controller, &download_ui, update);
            });
        }

        let event_state = Arc::clone(&state);
        let event_session = Arc::clone(&session);
        let event_core = Arc::clone(core);
        let event_ui = ui.clone();
        let event_controller = Arc::clone(&controller_slot);
        let event_scheduler = Arc::clone(&ui_state_scheduler);
        let event_discord_rpc = Arc::clone(&discord_rpc);
        let event_media_session = Arc::clone(&media_session);
        let event_autohide_task = Arc::clone(&autohide_task);
        let event_runtime_handle = runtime_handle.clone();
        let event_shader_coordinator = Arc::clone(&shader_coordinator);
        let event_thumbnails = thumbnails.clone();
        let event_task = runtime_handle.spawn(async move {
            while let Some(event) = event_inbox.recv().await {
                handle_event(
                    event,
                    &event_state,
                    &event_session,
                    &event_core,
                    &event_controller,
                    &event_ui,
                    &event_scheduler,
                    &event_discord_rpc,
                    &event_media_session,
                    &event_autohide_task,
                    &event_runtime_handle,
                    &event_shader_coordinator,
                    &event_thumbnails,
                );
            }
            tracing::debug!("MPV application event pump stopped");
        });
        tracing::info!("native MPV playback initialized");

        let bridge = NativePlaybackBridge {
            controller,
            omniphony_decoder_available,
            core: Arc::clone(core),
            ui,
            state,
            session,
            statistics_poll,
            discord_rpc,
            media_session,
            autohide_task,
            runtime_handle,
            shaders: shader_coordinator,
            thumbnails,
            previews,
            capture_directory: Arc::new(capture_directory),
            capture_sequence: Arc::new(AtomicU64::new(1)),
        };

        Ok(Self {
            runtime,
            thumbnail_runtime,
            preview_runtime,
            bridge,
            event_task,
        })
    }

    /// Returns the OpenGL `RenderSource` for frontend surface attachment (Slint / Qt Quick).
    #[must_use]
    pub fn render_source(&self) -> RenderSource {
        self.runtime.render_source()
    }

    #[must_use]
    pub fn bridge(&self) -> NativePlaybackBridge {
        self.bridge.clone()
    }

    pub fn shutdown(self) -> anyhow::Result<()> {
        self.bridge.cancel_statistics_poll();
        self.bridge.cancel_background_tasks();
        let _ = self.bridge.discord_rpc.disconnect();
        let thumbnail_result = self
            .thumbnail_runtime
            .map(ThumbnailRuntime::shutdown)
            .transpose();
        let preview_result = self
            .preview_runtime
            .map(PreviewRuntime::shutdown)
            .transpose();
        let result = self.runtime.shutdown().map_err(Into::into);
        self.event_task.abort();
        thumbnail_result.context("thumbnail worker did not shut down cleanly")?;
        preview_result.context("hover preview worker did not shut down cleanly")?;
        result
    }
}

impl PlaybackSettingsPort for NativePlaybackBridge {
    fn omniphony_decoder_available(&self) -> bool {
        self.omniphony_decoder_available
    }

    fn configure_omniphony_audio(&self, settings: OmniphonyAudioSettings) {
        NativePlaybackBridge::configure_omniphony_audio(self, settings);
    }

    fn set_spatial_audio_mode(&self, mode: SpatialAudioMode) {
        NativePlaybackBridge::set_spatial_audio_mode(self, mode);
    }

    fn recenter_omniphony_head(&self) {
        NativePlaybackBridge::recenter_omniphony_head(self);
    }

    fn set_thumbnail_previews_enabled(&self, enabled: bool) {
        NativePlaybackBridge::set_thumbnail_previews_enabled(self, enabled);
    }
}

impl NativePlaybackBridge {
    #[must_use]
    pub fn omniphony_decoder_available(&self) -> bool {
        self.omniphony_decoder_available
    }

    #[must_use]
    pub fn controller(&self) -> &PlaybackController {
        &self.controller
    }

    #[must_use]
    pub fn playback_state(&self) -> &SharedPlaybackState {
        &self.state
    }

    #[must_use]
    pub fn previews(&self) -> PreviewPlayer {
        self.previews.clone()
    }

    #[must_use]
    pub fn is_paused(&self) -> bool {
        read_state(&self.state).paused
    }

    #[must_use]
    pub fn is_loaded(&self) -> bool {
        read_state(&self.state).loaded
    }

    #[must_use]
    pub fn load_requested_at(&self) -> Option<Instant> {
        lock_session(&self.session).load_requested_at
    }

    #[must_use]
    pub fn shader_desired_preset(&self) -> ShaderPreset {
        lock_shader_coordinator(&self.shaders).desired_preset()
    }

    /// Notifies the shared shader coordinator that an OpenGL context became available.
    pub fn on_gl_context_ready(&self, capability: ShaderContextCapability) -> ShaderUpdate {
        let update = {
            let mut coordinator = lock_shader_coordinator(&self.shaders);
            coordinator.set_context_capability(capability)
        };
        dispatch_shader_update(&self.controller, &self.ui, update.clone());
        update
    }

    /// Notifies the shared shader coordinator that the OpenGL context was torn down.
    pub fn on_gl_context_teardown(&self) -> ShaderUpdate {
        let update = {
            let mut coordinator = lock_shader_coordinator(&self.shaders);
            coordinator.context_torn_down()
        };
        dispatch_shader_update(&self.controller, &self.ui, update.clone());
        update
    }

    pub fn set_spatial_audio_mode(&self, mode: SpatialAudioMode) {
        log_command(
            self.controller
                .send(PlaybackCommand::SetSpatialAudioMode(mode)),
        );
    }

    pub fn configure_omniphony_audio(&self, settings: OmniphonyAudioSettings) {
        log_command(
            self.controller
                .send(PlaybackCommand::ConfigureOmniphonyAudio(settings)),
        );
    }

    pub fn recenter_omniphony_head(&self) {
        log_command(self.controller.send(PlaybackCommand::RecenterOmniphonyHead));
    }

    pub fn stop_for_profile_switch(&self) {
        self.cancel_statistics_poll();
        let canceled_sleep_timer = self.cancel_background_tasks();
        {
            let mut session = lock_session(&self.session);
            *session = SessionState::default();
        }
        if canceled_sleep_timer {
            self.ui.emit(UiEvent::PlayerSleepTimerLabel(String::new()));
        }
        log_command(self.controller.send(PlaybackCommand::Stop));
        self.thumbnails.leave();
    }

    #[must_use]
    pub fn current_source(&self) -> Option<String> {
        lock_session(&self.session).url.clone()
    }

    #[must_use]
    pub fn current_external_subtitle(&self) -> Option<String> {
        lock_session(&self.session)
            .loaded_subtitle_urls
            .iter()
            .next()
            .cloned()
    }

    pub fn play_local_file(&self, navigation: &NavigationController, path: &Path, title: &str) {
        let Some(url) = path.to_str().map(ToOwned::to_owned) else {
            self.ui.emit(UiEvent::ErrorMessage(
                "The local media path is not valid Unicode.".to_owned(),
            ));
            return;
        };
        if !path.is_file() {
            self.ui.emit(UiEvent::ErrorMessage(
                "The downloaded media file is no longer available.".to_owned(),
            ));
            return;
        }
        let canceled_sleep_timer = {
            let mut session = lock_session(&self.session);
            if let Some(task) = session.recovery_task.take() {
                task.abort();
            }
            if let Some(task) = session.tidb_task.take() {
                task.abort();
            }
            let canceled = cancel_sleep_timer(&mut session);
            session.playback_generation = session.playback_generation.wrapping_add(1);
            session.url = Some(url.clone());
            session.begin_subtitle_source();
            session.last_time = 0;
            session.last_paused = None;
            session.load_requested_at = Some(Instant::now());
            session.recovery.reset_for_source();
            session.episode_selector_meta_id = None;
            session.episode_selector_video_id = None;
            session.episode_selector_fingerprint = None;
            canceled
        };
        if canceled_sleep_timer {
            self.ui.emit(UiEvent::PlayerSleepTimerLabel(String::new()));
        }
        let transition = navigation.dispatch(NavigationIntent::OpenPlayer);
        self.ui.emit(UiEvent::NavigationChanged(transition.after));
        self.ui.emit(UiEvent::PlayerTitle(title.to_owned()));
        self.ui.emit(UiEvent::PlayerResetForLoad {
            clear_error: true,
            loading: true,
            local_stream_label: Some("Local media".to_owned()),
        });
        log_command(
            self.controller
                .send(PlaybackCommand::SetAbLoop { a: None, b: None }),
        );
        log_command(self.controller.send(PlaybackCommand::Load {
            url,
            start_at: None,
        }));
    }

    #[cfg_attr(feature = "profiling", hotpath::measure)]
    fn sync_episode_selector(&self, player: &Player, streams: &StreamsBucket) {
        let meta_id = player
            .meta_item
            .as_ref()
            .and_then(|resource| resource.content.as_ref().and_then(Loadable::ready))
            .map(|meta_item| meta_item.preview.id.clone());
        let Some(meta_id) = meta_id else {
            return;
        };
        let active_video_id = selected_player_video_id(player);

        let requested_season = {
            let mut session = lock_session(&self.session);
            if session.episode_selector_meta_id.as_deref() != Some(meta_id.as_str())
                || session.episode_selector_video_id.as_deref() != Some(active_video_id.as_str())
            {
                session.episode_selector_meta_id = Some(meta_id.clone());
                session.episode_selector_video_id = Some(active_video_id);
                session.episode_selector_season =
                    player.series_info.as_ref().map(|info| info.season as i32);
                session.episode_selector_fingerprint = None;
            }
            session.episode_selector_season
        };
        let Some(projection) =
            player_episode_selector_projection(player, streams, requested_season)
        else {
            let mut fingerprint = Fingerprint::new();
            fingerprint.str(&meta_id);
            fingerprint.bool(false);
            let fingerprint = fingerprint.finish();
            {
                let mut session = lock_session(&self.session);
                session.episode_selector_season = None;
                if session.episode_selector_fingerprint == Some(fingerprint) {
                    return;
                }
                session.episode_selector_fingerprint = Some(fingerprint);
            }
            self.ui.emit(UiEvent::PlayerEpisodeSelectorUpdated(None));
            return;
        };

        {
            let mut session = lock_session(&self.session);
            session.episode_selector_season = Some(projection.active_season);
            if session.episode_selector_fingerprint == Some(projection.fingerprint) {
                return;
            }
            session.episode_selector_fingerprint = Some(projection.fingerprint);
        }

        let view = build_episode_selector_view(projection);
        self.ui
            .emit(UiEvent::PlayerEpisodeSelectorUpdated(Some(Box::new(view))));
    }

    fn select_episode_season(&self, player: &Player, streams: &StreamsBucket, season: i32) {
        let Some(projection) = player_episode_selector_projection(player, streams, Some(season))
        else {
            return;
        };
        {
            let mut session = lock_session(&self.session);
            session.episode_selector_meta_id = Some(projection.meta_id);
            session.episode_selector_video_id = Some(projection.active_video_id.clone());
            session.episode_selector_season = Some(projection.active_season);
            session.episode_selector_fingerprint = None;
        }
        self.sync_episode_selector(player, streams);
    }

    fn step_episode_season(&self, player: &Player, streams: &StreamsBucket, direction: i32) {
        let requested_season = lock_session(&self.session).episode_selector_season;
        let Some(projection) =
            player_episode_selector_projection(player, streams, requested_season)
        else {
            return;
        };
        let season =
            adjacent_series_season(&projection.seasons, projection.active_season, direction);
        self.select_episode_season(player, streams, season);
    }

    #[tracing::instrument(skip_all)]
    #[cfg_attr(feature = "profiling", hotpath::measure)]
    pub fn sync_player(
        &self,
        player: &Player,
        streams: &StreamsBucket,
        addon_names: &[(String, String)],
        navigation: &NavigationController,
    ) {
        let _span = tracing::debug_span!("sync_player").entered();
        if !navigation.is_player_visible() {
            return;
        }
        let route_revision = navigation.snapshot().revision;
        self.sync_statistics_poll(player);

        if let Ok(model_guard) = self.core.model() {
            let library = &model_guard.ctx.library;
            if let Some(formatted_title) = format_player_title(player, Some(library)) {
                self.ui.emit(UiEvent::PlayerTitle(formatted_title));
            }
        }

        let Some(Loadable::Ready((stream_urls, converted))) = player.stream.as_ref() else {
            self.sync_episode_selector(player, streams);
            if let Some(Loadable::Err(error)) = player.stream.as_ref() {
                show_player_error(&self.ui, format!("Could not resolve this stream: {error}"));
            }
            return;
        };
        let Some(url) = youtube_watch_url(converted)
            .or_else(|| stream_urls.streaming_url.as_ref().map(ToString::to_string))
        else {
            show_player_error(
                &self.ui,
                "This stream does not provide a playable URL.".to_owned(),
            );
            return;
        };

        let resume_at = resume_time(player);
        let pending_load = {
            let mut session = lock_session(&self.session);
            if navigation.snapshot().revision != route_revision || !navigation.is_player_visible() {
                return;
            }
            if session.url.as_deref() == Some(url.as_str()) {
                None
            } else {
                if let Some(task) = session.tidb_task.take() {
                    task.abort();
                }
                if let Some(task) = session.recovery_task.take() {
                    task.abort();
                }
                session.recovery.reset_for_source();
                let preserve_end_timer = session.preserve_end_timer_for_next_load;
                session.preserve_end_timer_for_next_load = false;
                let mut canceled_sleep_timer = false;
                if !preserve_end_timer
                    && session.sleep_timer.as_ref().is_some_and(|timer| {
                        matches!(timer.mode, SleepMode::EndOfCurrent | SleepMode::EndOfNext)
                    })
                {
                    canceled_sleep_timer = cancel_sleep_timer(&mut session);
                }
                session.playback_generation = session.playback_generation.wrapping_add(1);
                session.url = Some(url.clone());
                session.begin_subtitle_source();
                let start_at = session.stream_switch_position.take().or(resume_at);
                session.last_time = start_at.unwrap_or_default().round().max(0.0) as u64;
                session.last_time_dispatch = None;
                session.last_paused = None;
                session.last_video_params = None;
                session.video_hash_resolved = false;
                session.cached_video_hash = None;
                session.load_requested_at = Some(Instant::now());
                session.last_discord_activity = None;
                session.last_discord_projection_at = None;
                session.last_discord_paused = None;
                session.tidb_fetched_id = None;
                session.tidb_segments.clear();
                Some((
                    session.playback_generation,
                    url,
                    start_at,
                    canceled_sleep_timer,
                ))
            }
        };
        if let Some((generation, url, start_at, canceled_sleep_timer)) = pending_load {
            if canceled_sleep_timer {
                self.ui.emit(UiEvent::PlayerSleepTimerLabel(String::new()));
            }
            log_command(
                self.controller
                    .send(PlaybackCommand::SetAbLoop { a: None, b: None }),
            );
            self.thumbnails.begin_load(generation);
            send_or_show(
                &self.controller,
                PlaybackCommand::Load { url, start_at },
                &self.ui,
            );
            self.ui.emit(UiEvent::PlayerResetForLoad {
                clear_error: true,
                loading: true,
                local_stream_label: None,
            });
        }
        self.sync_episode_selector(player, streams);
        if !navigation.is_player_visible() {
            return;
        }
        let pending_subtitles = {
            let mut session = lock_session(&self.session);
            session.register_subtitles(collect_player_subtitles(player, addon_names));
            session.take_pending_subtitles()
        };
        send_external_subtitles(&self.controller, pending_subtitles, &self.ui);
    }

    pub fn activity(&self) {
        reset_autohide_timer(
            &self.ui,
            self.is_paused(),
            &self.autohide_task,
            &self.runtime_handle,
        );
    }

    pub fn toggle_pause(&self) {
        log_command(self.controller.send(PlaybackCommand::TogglePaused));
    }

    pub fn seek(&self, progress: f32) {
        let state = read_state(&self.state).clone();
        let time = state.duration * f64::from(progress.clamp(0.0, 1.0));
        log_command(self.controller.send(PlaybackCommand::SeekAbsolute(time)));
        lock_session(&self.session).last_time = time.round().max(0.0) as u64;
        dispatch_player(
            &self.core,
            ActionPlayer::Seek {
                time: time.round().max(0.0) as u64,
                duration: state.duration.round().max(0.0) as u64,
                device: PLAYER_DEVICE.to_owned(),
            },
        );
    }

    pub fn seek_relative(&self, seconds: f32) {
        let state = read_state(&self.state).clone();
        let time = (state.time + f64::from(seconds)).clamp(0.0, state.duration.max(0.0));
        log_command(
            self.controller
                .send(PlaybackCommand::SeekRelative(f64::from(seconds))),
        );
        lock_session(&self.session).last_time = time.round().max(0.0) as u64;
        dispatch_player(
            &self.core,
            ActionPlayer::Seek {
                time: time.round().max(0.0) as u64,
                duration: state.duration.round().max(0.0) as u64,
                device: PLAYER_DEVICE.to_owned(),
            },
        );
    }

    pub fn change_volume(&self, volume: f32) {
        log_command(
            self.controller
                .send(PlaybackCommand::SetVolume(f64::from(volume))),
        );
    }

    pub fn toggle_mute(&self) {
        let muted = !read_state(&self.state).muted;
        log_command(self.controller.send(PlaybackCommand::SetMuted(muted)));
    }

    pub fn change_audio(&self, index: i32) {
        let track = usize::try_from(index)
            .ok()
            .and_then(|index| read_state(&self.state).audio_tracks.get(index).cloned());
        let track_id = track.as_ref().map(|track| track.id.clone());
        log_command(
            self.controller
                .send(PlaybackCommand::SetAudioTrack(track_id)),
        );
        update_stream_state(&self.core, |stream_state| {
            stream_state.audio_track = track.map(|track| AudioTrack {
                id: track.id,
                language: track.language,
            });
        });
    }

    pub fn change_subtitle(&self, index: i32) {
        let track = usize::try_from(index)
            .ok()
            .and_then(|index| read_state(&self.state).subtitle_tracks.get(index).cloned());
        let track_id = track.as_ref().map(|track| track.id.clone());
        log_command(
            self.controller
                .send(PlaybackCommand::SetSubtitleTrack(track_id)),
        );
        update_stream_state(&self.core, |stream_state| {
            stream_state.subtitle_track = track.map(|track| SubtitleTrack {
                id: track.id,
                embedded: !track.external,
                language: track.language,
            });
        });
    }

    pub fn change_secondary_subtitle(&self, index: i32) {
        let snapshot = read_state(&self.state).clone();
        let track_id = usize::try_from(index)
            .ok()
            .and_then(|index| snapshot.subtitle_tracks.get(index))
            .map(|track| track.id.clone());
        if track_id.is_some() && track_id == snapshot.active_subtitle_track {
            self.ui.emit(UiEvent::PlayerStatusMessage(
                "Primary and secondary subtitles must be different".to_owned(),
            ));
            return;
        }
        log_command(
            self.controller
                .send(PlaybackCommand::SetSecondarySubtitleTrack(track_id)),
        );
    }

    pub fn change_subtitle_delay(&self, seconds: f32) {
        let milliseconds = (f64::from(seconds) * 1_000.0).round() as i64;
        log_command(
            self.controller
                .send(PlaybackCommand::SetSubtitleDelay(milliseconds)),
        );
        update_stream_state(&self.core, |stream_state| {
            stream_state.subtitle_delay = Some(milliseconds);
        });
    }

    pub fn change_subtitle_size(&self, percent: f32) {
        let percent = percent.clamp(50.0, 250.0);
        log_command(self.controller.send(PlaybackCommand::SetSubtitleScale(
            f64::from(percent) / 100.0,
        )));
        update_stream_state(&self.core, |stream_state| {
            stream_state.subtitle_size = Some(percent);
        });
    }

    pub fn change_subtitle_offset(&self, percent: f32) {
        let percent = percent.clamp(0.0, 100.0);
        log_command(
            self.controller
                .send(PlaybackCommand::SetSubtitlePosition(f64::from(
                    100.0 - percent,
                ))),
        );
        update_stream_state(&self.core, |stream_state| {
            stream_state.subtitle_offset = Some(percent);
        });
    }

    pub fn change_secondary_subtitle_size(&self, percent: f32) {
        let percent = percent.clamp(50.0, 200.0);
        log_command(
            self.controller
                .send(PlaybackCommand::SetSecondarySubtitleScale(
                    f64::from(percent) / 100.0,
                )),
        );
    }

    pub fn change_secondary_subtitle_offset(&self, percent: f32) {
        let percent = percent.clamp(0.0, 100.0);
        log_command(
            self.controller
                .send(PlaybackCommand::SetSecondarySubtitlePosition(f64::from(
                    100.0 - percent,
                ))),
        );
    }

    pub fn change_audio_delay(&self, seconds: f32) {
        let milliseconds = (f64::from(seconds) * 1_000.0).round() as i64;
        log_command(
            self.controller
                .send(PlaybackCommand::SetAudioDelay(milliseconds)),
        );
        update_stream_state(&self.core, |stream_state| {
            stream_state.audio_delay = Some(milliseconds);
        });
    }

    pub fn change_speed(&self, speed: f32) {
        log_command(
            self.controller
                .send(PlaybackCommand::SetSpeed(f64::from(speed))),
        );
        update_stream_state(&self.core, |stream_state| {
            stream_state.playback_speed = Some(speed);
        });
    }

    pub fn change_video_scale(&self, mode: i32) {
        let mode = u8::try_from(mode).unwrap_or_default() % 3;
        log_command(self.controller.send(PlaybackCommand::SetVideoScale(mode)));
    }

    pub fn change_shader_preset(&self, preset_idx: i32) {
        let preset = preset_from_ui(preset_idx);
        let update = {
            let mut coordinator = lock_shader_coordinator(&self.shaders);
            coordinator.select(preset)
        };
        let Some(update) = update else {
            return;
        };
        dispatch_shader_update(&self.controller, &self.ui, update);

        let mut cfg = crate::config::load_config();
        cfg.active_shader_preset = preset as u8;
        cfg.shaders_enabled = preset != ShaderPreset::Off;
        crate::config::save_config(&cfg);
    }

    pub fn set_ab_loop_point(&self, action: i32) {
        let snapshot = read_state(&self.state).clone();
        let time = snapshot.time.max(0.0);
        let (a, b) = match action {
            0 => {
                let b = snapshot.ab_loop_b.filter(|b| *b - time >= 0.25);
                (Some(time), b)
            }
            1 => {
                let Some(a) = snapshot.ab_loop_a else {
                    self.ui.emit(UiEvent::PlayerStatusMessage(
                        "Set point A before point B".to_owned(),
                    ));
                    return;
                };
                if time - a < 0.25 {
                    self.ui.emit(UiEvent::PlayerStatusMessage(
                        "Point B must be at least 0.25 seconds after A".to_owned(),
                    ));
                    return;
                }
                (Some(a), Some(time))
            }
            2 => (None, None),
            _ => return,
        };
        log_command(self.controller.send(PlaybackCommand::SetAbLoop { a, b }));
    }

    pub fn set_sleep_timer(&self, value: i32) {
        let mode = SleepMode::from_ui_value(value);
        {
            let mut current = lock_session(&self.session);
            cancel_sleep_timer(&mut current);
        }
        let Some(mode) = mode else {
            self.ui.emit(UiEvent::PlayerSleepTimerLabel(String::new()));
            self.ui.emit(UiEvent::PlayerStatusMessage(
                "Sleep timer cancelled".to_owned(),
            ));
            return;
        };

        let timer = SleepTimerState::new(mode);
        let cancellation = timer.cancellation.clone();
        let label = timer.mode.label();
        lock_session(&self.session).sleep_timer = Some(timer);
        self.ui.emit(UiEvent::PlayerSleepTimerLabel(label));
        self.ui
            .emit(UiEvent::PlayerStatusMessage("Sleep timer set".to_owned()));

        let SleepMode::After(duration) = mode else {
            return;
        };
        let controller = self.controller.clone();
        let session_for_task = Arc::clone(&self.session);
        let ui_for_task = self.ui.clone();
        let task = self.runtime_handle.spawn(async move {
            tokio::select! {
                _ = cancellation.cancelled() => return,
                _ = tokio::time::sleep(duration) => {}
            }
            log_command(controller.send(PlaybackCommand::SetPaused(true)));
            {
                let mut current = lock_session(&session_for_task);
                current.sleep_timer = None;
                current.sleep_task = None;
            }
            ui_for_task.emit(UiEvent::PlayerSleepTimerLabel(String::new()));
            ui_for_task.emit(UiEvent::PlayerStatusMessage(
                "Sleep timer finished".to_owned(),
            ));
        });
        lock_session(&self.session).sleep_task = Some(task);
    }

    pub fn capture_frame(&self, title: &str, active_video_id: &str) {
        let request_id = self.capture_sequence.fetch_add(1, Ordering::Relaxed);
        let path = capture_path(
            self.capture_directory.as_path(),
            title,
            (!active_video_id.is_empty()).then_some(active_video_id),
            chrono::Utc::now(),
            request_id,
        );
        log_command(self.controller.send(PlaybackCommand::CaptureFrame {
            request_id,
            path,
            include_subtitles: true,
        }));
    }

    pub fn reveal_last_capture(&self) {
        let path = lock_session(&self.session).last_capture_path.clone();
        let Some(path) = path else {
            return;
        };
        let reveal_target = path.parent().unwrap_or(path.as_path());
        if let Err(error) = open::that(reveal_target) {
            tracing::error!(
                %error,
                path = %reveal_target.display(),
                "failed to reveal frame capture"
            );
        }
    }

    pub fn cycle_hdr_mode(&self, current_hdr_mode: i32) {
        let (mode, index) = match current_hdr_mode {
            0 => (HdrMode::Passthrough, 1),
            1 => (HdrMode::ToneMap, 2),
            2 => (HdrMode::Disabled, 3),
            _ => (HdrMode::Auto, 0),
        };
        let snapshot = read_state(&self.state).clone();
        self.ui.emit(UiEvent::PlayerHdrUpdated {
            mode: index,
            content_hdr: snapshot.hdr_content,
            passthrough_available: snapshot.hdr_passthrough_available,
            status_message: None,
        });
        log_command(self.controller.send(PlaybackCommand::SetHdrMode(mode)));
    }

    pub fn retry_playback(&self) {
        let snapshot = read_state(&self.state).clone();
        let (url, last_time) = {
            let current = lock_session(&self.session);
            (current.url.clone(), current.last_time)
        };
        let Some(url) = url else {
            return;
        };
        let start_at = (snapshot.duration > 0.0).then_some(last_time.saturating_sub(3) as f64);
        self.ui.emit(UiEvent::PlayerResetForLoad {
            clear_error: true,
            loading: true,
            local_stream_label: None,
        });
        self.ui.emit(UiEvent::PlayerStatusMessage(
            "Retrying the same source…".to_owned(),
        ));
        log_command(
            self.controller
                .send(PlaybackCommand::Load { url, start_at }),
        );
    }

    pub fn choose_another_stream(&self, navigation: &NavigationController) {
        self.close(navigation);
    }

    pub fn return_to_details(&self, navigation: &NavigationController) {
        self.ui.emit(UiEvent::PlayerCloseRequested {
            clear_details_stream_view: true,
        });
        self.close(navigation);
    }

    pub fn seek_hover(&self, progress: f32) {
        let duration = read_state(&self.state).duration;
        self.thumbnails.hover(progress, duration);
    }

    pub fn seek_leave(&self) {
        self.thumbnails.leave();
    }

    pub fn copy_stream_link(&self) {
        let url = lock_session(&self.session).url.clone();
        let Some(url) = url else {
            tracing::warn!("cannot copy stream link before a stream is loaded");
            return;
        };
        match arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(url)) {
            Ok(()) => tracing::info!("stream link copied to clipboard"),
            Err(error) => tracing::error!(%error, "failed to copy stream link"),
        }
    }

    pub fn copy_magnet_link(&self) {
        let link = self.core.model().ok().and_then(|model| {
            let selected = model.player.selected.as_ref()?;
            let deep_links = stremio_core::deep_links::StreamDeepLinks::from((
                &selected.stream,
                model.streaming_server.base_url.as_ref(),
                &model.ctx.profile.settings,
            ));
            deep_links.external_player.magnet.clone().or_else(|| {
                if let StreamSource::Torrent { info_hash, .. } = &selected.stream.source {
                    Some(format!("magnet:?xt=urn:btih:{}", hex::encode(info_hash)))
                } else {
                    None
                }
            })
        });
        let Some(link) = link else {
            tracing::warn!("no magnet link is available for the current stream");
            return;
        };
        match arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(link)) {
            Ok(()) => tracing::info!("magnet link copied to clipboard"),
            Err(error) => tracing::error!(%error, "failed to copy magnet link"),
        }
    }

    pub fn download_subs(&self) {
        let subtitle_url = lock_session(&self.session)
            .loaded_subtitle_urls
            .iter()
            .next()
            .cloned();
        let Some(subtitle_url) = subtitle_url else {
            tracing::warn!("no downloadable external subtitle is loaded");
            return;
        };
        if let Err(error) = open::that(&subtitle_url) {
            tracing::error!(%error, %subtitle_url, "failed to open subtitle URL");
        }
    }

    pub fn open_external_player(&self) {
        let url = lock_session(&self.session).url.clone();
        let Some(url) = url else {
            tracing::warn!("cannot open an external player before a stream is loaded");
            return;
        };
        if let Err(error) = open::that(&url) {
            tracing::error!(%error, %url, "failed to open stream in an external player");
        }
    }

    pub fn refresh_cast_devices(&self) {
        self.core.dispatch(RuntimeAction {
            field: Some(AppModelField::StreamingServer),
            action: Action::StreamingServer(ActionStreamingServer::RefreshPlaybackDevices),
        });
    }

    pub fn cast_device(&self, device: &str) {
        let session = lock_session(&self.session);
        let Some(source) = session.url.clone() else {
            tracing::warn!("cannot cast before a stream is loaded");
            return;
        };
        let time = Some(session.last_time);
        drop(session);
        self.core.dispatch(RuntimeAction {
            field: Some(AppModelField::StreamingServer),
            action: Action::StreamingServer(ActionStreamingServer::PlayOnDevice(
                PlayOnDeviceArgs {
                    device: device.to_owned(),
                    source,
                    time,
                    subtitles: None,
                },
            )),
        });
    }

    pub fn download_video(&self) {
        let url = lock_session(&self.session).url.clone();
        let Some(url) = url else {
            tracing::warn!("cannot download video before a stream is loaded");
            return;
        };
        if let Err(error) = open::that(&url) {
            tracing::error!(%error, %url, "failed to open video download URL");
        }
    }

    pub fn season_changed(&self, season: i32) {
        let snapshot = self
            .core
            .model()
            .ok()
            .map(|model| (model.player.clone(), model.ctx.streams.clone()));
        if let Some((player, streams)) = snapshot {
            self.select_episode_season(&player, &streams, season);
        }
    }

    pub fn season_step(&self, direction: i32) {
        let snapshot = self
            .core
            .model()
            .ok()
            .map(|model| (model.player.clone(), model.ctx.streams.clone()));
        if let Some((player, streams)) = snapshot {
            self.step_episode_season(&player, &streams, direction);
        }
    }

    pub fn toggle_episode_watched(&self, video_id: &str) {
        let selection = self.core.model().ok().and_then(|model| {
            let player = &model.player;
            let meta_item = player
                .meta_item
                .as_ref()?
                .content
                .as_ref()
                .and_then(Loadable::ready)?;
            let video = meta_item
                .videos
                .iter()
                .find(|video| video.id == video_id)?
                .clone();
            let watched = player
                .watched
                .as_ref()
                .is_some_and(|watched| watched.get_video(&video.id));
            Some((video, !watched))
        });
        if let Some((video, watched)) = selection {
            dispatch_player(&self.core, ActionPlayer::MarkVideoAsWatched(video, watched));
        }
    }

    pub fn mark_season_watched(&self, season: i32) {
        if season <= 0 {
            return;
        }
        let season_u32 = season as u32;
        let selection = self.core.model().ok().and_then(|model| {
            let player = &model.player;
            let meta_item = player
                .meta_item
                .as_ref()?
                .content
                .as_ref()
                .and_then(Loadable::ready)?;
            let season_videos: Vec<_> = meta_item
                .videos
                .iter()
                .filter(|v| {
                    v.series_info
                        .as_ref()
                        .is_some_and(|info| info.season == season_u32)
                })
                .cloned()
                .collect();
            if season_videos.is_empty() {
                return None;
            }
            let all_watched = season_videos
                .iter()
                .all(|v| player.watched.as_ref().is_some_and(|w| w.get_video(&v.id)));
            Some((season_videos, !all_watched))
        });
        if let Some((videos, target_watched)) = selection {
            for video in videos {
                dispatch_player(
                    &self.core,
                    ActionPlayer::MarkVideoAsWatched(video, target_watched),
                );
            }
        }
    }

    pub fn next_episode(&self, navigation: &NavigationController) {
        if play_next(&self.core) {
            return;
        }
        let selection = self.core.model().ok().and_then(|model| {
            let player = &model.player;
            let next_video = player.next_video.as_ref()?;
            let video_id = next_video.id.clone();
            let meta_id = player
                .meta_item
                .as_ref()?
                .content
                .as_ref()
                .and_then(Loadable::ready)?
                .preview
                .id
                .clone();
            let saved_stream = model
                .ctx
                .streams
                .items
                .get(&StreamsItemKey {
                    meta_id: meta_id.clone(),
                    video_id: video_id.clone(),
                })
                .cloned();
            let (season, index) = player
                .meta_item
                .as_ref()
                .and_then(|resource| resource.content.as_ref().and_then(Loadable::ready))
                .and_then(|meta_item| {
                    meta_item
                        .videos
                        .iter()
                        .enumerate()
                        .find(|(_, video)| video.id == video_id)
                })
                .map(|(idx, video)| {
                    let s = video.series_info.as_ref().map(|info| info.season as i32);
                    (s, idx as i32)
                })
                .unwrap_or((None, 0));
            Some((meta_id, video_id, saved_stream, season, index))
        });
        let Some((meta_id, video_id, saved_stream, season, index)) = selection else {
            return;
        };
        if let Some(saved_stream) = saved_stream {
            crate::deep_link::open_saved_stream(&self.ui, &self.core, navigation, saved_stream);
            return;
        }

        unload_player(
            &self.controller,
            &self.core,
            &self.statistics_poll,
            &self.session,
            &self.discord_rpc,
            &self.thumbnails,
        );
        if !navigation.is_player_visible() {
            return;
        }
        self.fallback_episode_to_details(navigation, Some(meta_id), season, index, video_id, false);
    }

    pub fn play_saved_episode(&self, navigation: &NavigationController, video_id: &str) {
        let video_id = video_id.to_owned();
        let selection = self.core.model().ok().and_then(|model| {
            let player = &model.player;
            let is_current = selected_player_video_id(player) == video_id;
            let is_next = player
                .next_video
                .as_ref()
                .is_some_and(|video| video.id == video_id);
            let meta_id = player
                .meta_item
                .as_ref()?
                .content
                .as_ref()
                .and_then(Loadable::ready)?
                .preview
                .id
                .clone();
            let saved_stream = model
                .ctx
                .streams
                .items
                .get(&StreamsItemKey {
                    meta_id: meta_id.clone(),
                    video_id: video_id.clone(),
                })
                .cloned();
            let (season, index) = player
                .meta_item
                .as_ref()
                .and_then(|resource| resource.content.as_ref().and_then(Loadable::ready))
                .and_then(|meta_item| {
                    meta_item
                        .videos
                        .iter()
                        .enumerate()
                        .find(|(_, video)| video.id == video_id)
                })
                .map(|(idx, video)| {
                    let s = video.series_info.as_ref().map(|info| info.season as i32);
                    (s, idx as i32)
                })
                .unwrap_or((None, 0));
            Some((is_current, is_next, meta_id, saved_stream, season, index))
        });
        let Some((is_current, is_next, meta_id, saved_stream, season, index)) = selection else {
            return;
        };
        if is_current {
            return;
        }
        if is_next && play_next(&self.core) {
            return;
        }
        if let Some(saved_stream) = saved_stream {
            crate::deep_link::open_saved_stream(&self.ui, &self.core, navigation, saved_stream);
            return;
        }

        unload_player(
            &self.controller,
            &self.core,
            &self.statistics_poll,
            &self.session,
            &self.discord_rpc,
            &self.thumbnails,
        );
        if !navigation.is_player_visible() {
            return;
        }
        self.fallback_episode_to_details(navigation, Some(meta_id), season, index, video_id, true);
    }

    pub fn play_episode(&self, navigation: &NavigationController, index: i32, video_id: &str) {
        let video_id = video_id.to_owned();
        let selection = self.core.model().ok().map(|model| {
            let player = &model.player;
            let is_current = selected_player_video_id(player) == video_id;
            let is_next = player
                .next_video
                .as_ref()
                .is_some_and(|video| video.id == video_id);
            let meta_id = player
                .meta_item
                .as_ref()
                .and_then(|resource| resource.content.as_ref().and_then(Loadable::ready))
                .map(|meta_item| meta_item.preview.id.clone());
            let season = player
                .meta_item
                .as_ref()
                .and_then(|resource| resource.content.as_ref().and_then(Loadable::ready))
                .and_then(|meta_item| meta_item.videos.iter().find(|video| video.id == video_id))
                .and_then(|video| video.series_info.as_ref())
                .map(|info| info.season as i32);
            (is_current, is_next, meta_id, season)
        });
        let (is_current, is_next, meta_id, season) = selection.unwrap_or_default();
        if is_current {
            return;
        }
        if is_next && play_next(&self.core) {
            return;
        }

        unload_player(
            &self.controller,
            &self.core,
            &self.statistics_poll,
            &self.session,
            &self.discord_rpc,
            &self.thumbnails,
        );
        if !navigation.is_player_visible() {
            return;
        }
        self.fallback_episode_to_details(navigation, meta_id, season, index, video_id, true);
    }

    fn fallback_episode_to_details(
        &self,
        navigation: &NavigationController,
        meta_id: Option<String>,
        season: Option<i32>,
        index: i32,
        video_id: String,
        clear_episode_selector: bool,
    ) {
        let details =
            DetailsController::new(Arc::clone(&self.core), navigation.clone(), self.ui.clone());
        if let Some(season) = season {
            self.ui.emit(UiEvent::DetailsActiveSeason(season));
            details.season_changed(season);
        }
        if let Some(meta_id) = meta_id {
            let transition =
                navigation.dispatch(NavigationIntent::OpenDetails { media_id: meta_id });
            self.ui.emit(UiEvent::NavigationChanged(transition.after));
        } else {
            let transition = navigation.dispatch(NavigationIntent::Back);
            self.ui.emit(UiEvent::NavigationChanged(transition.after));
        }
        details.episode_changed(index, video_id);
        self.ui.emit(UiEvent::PlayerEpisodeFallbackToDetails {
            episode_idx: index,
            clear_episode_selector,
        });
        if clear_episode_selector {
            self.ui.emit(UiEvent::PlayerEpisodeSelectorUpdated(None));
        }
    }

    pub fn close(&self, navigation: &NavigationController) {
        self.media_session.clear();
        self.ui
            .emit(UiEvent::TaskbarMediaState(TaskbarButtonState::Hidden));
        if !navigation.is_player_visible() {
            return;
        }
        let transition = navigation.dispatch(NavigationIntent::Back);
        self.ui.emit(UiEvent::NavigationChanged(transition.after));
        self.ui.emit(UiEvent::PlayerExitedCleanup);
        self.ui.emit(UiEvent::PlayerEpisodeSelectorUpdated(None));
        if let Some(handle) = lock_autohide_task(&self.autohide_task).take() {
            handle.abort();
        }
        unload_player(
            &self.controller,
            &self.core,
            &self.statistics_poll,
            &self.session,
            &self.discord_rpc,
            &self.thumbnails,
        );
    }

    pub fn skip_segment(&self) {
        let state_val = read_state(&self.state).clone();
        let mut session_lock = lock_session(&self.session);
        let active_segment =
            crate::theintrodb::check_active_segment(state_val.time, &session_lock.tidb_segments)
                .map(|segment| (segment.segment_type.as_str(), segment.end_secs));

        if let Some((segment_type, end_secs)) = active_segment {
            tracing::info!(%segment_type, end_secs, "skipping TheIntroDB segment");
            log_command(
                self.controller
                    .send(PlaybackCommand::SeekAbsolute(end_secs)),
            );
            session_lock.last_time = end_secs.round().max(0.0) as u64;
            dispatch_player(
                &self.core,
                ActionPlayer::Seek {
                    time: end_secs.round().max(0.0) as u64,
                    duration: state_val.duration.round().max(0.0) as u64,
                    device: PLAYER_DEVICE.to_owned(),
                },
            );
        } else if let Some((chapter_kind, end_secs)) = embedded_chapter_skip(&state_val) {
            tracing::info!(?chapter_kind, end_secs, "skipping embedded chapter");
            log_command(
                self.controller
                    .send(PlaybackCommand::SeekAbsolute(end_secs)),
            );
            session_lock.last_time = end_secs.round().max(0.0) as u64;
            dispatch_player(
                &self.core,
                ActionPlayer::Seek {
                    time: end_secs.round().max(0.0) as u64,
                    duration: state_val.duration.round().max(0.0) as u64,
                    device: PLAYER_DEVICE.to_owned(),
                },
            );
        }
    }

    fn sync_statistics_poll(&self, player: &Player) {
        let request = player.selected.as_ref().and_then(|selected| {
            let StreamSource::Torrent {
                info_hash,
                file_idx,
                ..
            } = &selected.stream.source
            else {
                return None;
            };
            Some(StatisticsRequest {
                info_hash: info_hash.iter().map(|byte| format!("{byte:02x}")).collect(),
                file_idx: *file_idx,
            })
        });
        let Some(request) = request else {
            self.cancel_statistics_poll();
            return;
        };
        let key = (request.info_hash.clone(), request.file_idx);
        {
            let current = lock_statistics_poll(&self.statistics_poll);
            if current.as_ref().is_some_and(|poll| poll.key == key) {
                return;
            }
        }
        self.cancel_statistics_poll();
        let cancellation = CancellationToken::new();
        *lock_statistics_poll(&self.statistics_poll) = Some(StatisticsPoll {
            key,
            cancellation: cancellation.clone(),
        });
        let core_request = request;
        let core = Arc::clone(&self.core);
        self.runtime_handle.spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(2));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = cancellation.cancelled() => break,
                    _ = interval.tick() => core.dispatch(RuntimeAction {
                        field: None,
                        action: Action::StreamingServer(
                            ActionStreamingServer::GetStatistics(core_request.clone())
                        ),
                    }),
                }
            }
        });
    }

    fn cancel_statistics_poll(&self) {
        cancel_statistics_poll(&self.statistics_poll);
    }

    pub fn set_thumbnail_previews_enabled(&self, enabled: bool) {
        let current_source = if enabled && read_state(&self.state).loaded {
            let session = lock_session(&self.session);
            session.url.as_ref().map(|url| ThumbnailSource {
                generation: session.playback_generation,
                url: url.clone(),
                initial_position: session.last_time as f64,
            })
        } else {
            None
        };
        self.thumbnails.set_enabled(enabled, current_source);
    }

    /// Preserves same-media playback state across an explicit in-player source change.
    pub fn prepare_stream_switch(&self) {
        let state = read_state(&self.state).clone();
        let mut session = lock_session(&self.session);
        session.stream_switch_position = Some(state.time.max(0.0));
        session.pending_pause_restore = Some(state.paused);
        session.last_time = state.time.round().max(0.0) as u64;
        session.recovery.reset_for_source();
    }

    /// Clears any pending stream-switch state saved by [`Self::prepare_stream_switch`].
    pub fn clear_pending_stream_switch(&self) {
        let mut session = lock_session(&self.session);
        session.stream_switch_position = None;
        session.pending_pause_restore = None;
    }

    fn cancel_background_tasks(&self) -> bool {
        let mut session = lock_session(&self.session);
        if let Some(task) = session.tidb_task.take() {
            task.abort();
        }
        if let Some(task) = session.recovery_task.take() {
            task.abort();
        }
        let canceled_sleep_timer = cancel_sleep_timer(&mut session);
        drop(session);
        if let Some(task) = lock_autohide_task(&self.autohide_task).take() {
            task.abort();
        }
        canceled_sleep_timer
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RecoveryDisposition {
    Scheduled,
    InFlight,
    Exhausted,
    Unavailable,
}

fn schedule_automatic_recovery(
    state: &PlaybackState,
    session: &Arc<Mutex<SessionState>>,
    controller: &Arc<OnceLock<PlaybackController>>,
    ui: &UiHandle,
    runtime_handle: &tokio::runtime::Handle,
) -> RecoveryDisposition {
    let Some(controller) = controller.get().cloned() else {
        return RecoveryDisposition::Unavailable;
    };
    let (generation, url, start_at) = {
        let mut current = lock_session(session);
        if current
            .recovery_task
            .as_ref()
            .is_some_and(|task| !task.is_finished())
        {
            return RecoveryDisposition::InFlight;
        }
        current.recovery_task = None;
        if !current.recovery.claim_automatic_retry() {
            return RecoveryDisposition::Exhausted;
        }
        let Some(url) = current.url.clone() else {
            return RecoveryDisposition::Unavailable;
        };
        let start_at = (state.duration > 0.0).then_some(current.last_time.saturating_sub(3) as f64);
        (current.playback_generation, url, start_at)
    };

    let task_session = Arc::clone(session);
    let task_ui = ui.clone();
    let task = runtime_handle.spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let current_source = {
            let mut current = lock_session(&task_session);
            let current_source = current.playback_generation == generation
                && current.url.as_deref() == Some(url.as_str());
            if current_source {
                current.load_requested_at = Some(Instant::now());
                current.begin_subtitle_reload();
            }
            current.recovery_task = None;
            current_source
        };
        if !current_source {
            tracing::debug!(generation, "discarded stale playback recovery callback");
            return;
        }
        task_ui.emit(UiEvent::PlayerResetForLoad {
            clear_error: true,
            loading: true,
            local_stream_label: None,
        });
        task_ui.emit(UiEvent::PlayerStatusMessage(
            "Retrying the same source (1/1)…".to_owned(),
        ));
        log_command(controller.send(PlaybackCommand::Load { url, start_at }));
    });
    lock_session(session).recovery_task = Some(task);
    RecoveryDisposition::Scheduled
}

fn consume_end_sleep_timer(session: &Arc<Mutex<SessionState>>) -> bool {
    let mut current = lock_session(session);
    let should_stop = current
        .sleep_timer
        .as_mut()
        .is_some_and(SleepTimerState::consume_episode_end);
    if should_stop {
        cancel_sleep_timer(&mut current);
    } else if current
        .sleep_timer
        .as_ref()
        .is_some_and(|timer| matches!(timer.mode, SleepMode::EndOfCurrent | SleepMode::EndOfNext))
    {
        current.preserve_end_timer_for_next_load = true;
    }
    should_stop
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal event dispatcher wiring independent subsystem handles; grouping them into a struct would add indirection without reuse"
)]
fn handle_event(
    event: PlaybackEvent,
    state_slot: &SharedPlaybackState,
    session: &Arc<Mutex<SessionState>>,
    core: &Arc<Runtime<DesktopEnv, AppModel>>,
    controller: &Arc<OnceLock<PlaybackController>>,
    ui: &UiHandle,
    ui_state_scheduler: &Arc<UiStateScheduler>,
    discord_rpc: &Arc<DiscordRpc>,
    media_session: &Arc<MediaSession>,
    autohide_task: &Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    runtime_handle: &tokio::runtime::Handle,
    shader_coordinator: &SharedShaderCoordinator,
    thumbnails: &ThumbnailPreview,
) {
    match event {
        PlaybackEvent::State(state) => {
            let previous = read_state(state_slot).clone();
            if previous.loading != state.loading
                || previous.loaded != state.loaded
                || previous.paused != state.paused
                || previous.buffering != state.buffering
                || previous.seeking != state.seeking
            {
                tracing::info!(
                    loading = state.loading,
                    loaded = state.loaded,
                    paused = state.paused,
                    buffering = state.buffering,
                    seeking = state.seeking,
                    duration_seconds = state.duration,
                    "MPV playback state changed"
                );
            }
            match state_slot.write() {
                Ok(mut current) => *current = Arc::clone(&state),
                Err(poisoned) => *poisoned.into_inner() = Arc::clone(&state),
            }
            lock_session(session).recovery.observe_playback(
                state.loaded,
                state.paused,
                state.buffering,
                Instant::now(),
            );
            dispatch_state_to_core(
                &state,
                session,
                core,
                discord_rpc,
                media_session,
                ui,
                runtime_handle,
            );
            schedule_ui_state(
                ui,
                state_slot,
                ui_state_scheduler,
                autohide_task,
                runtime_handle,
            );
        }
        PlaybackEvent::FileLoaded => {
            let (load_elapsed_ms, thumbnail_source, pause_restore, pending_subtitles) = {
                let mut session = lock_session(session);
                (
                    session
                        .load_requested_at
                        .map(|started_at| started_at.elapsed().as_millis()),
                    session.url.as_ref().map(|url| ThumbnailSource {
                        generation: session.playback_generation,
                        url: url.clone(),
                        initial_position: session.last_time as f64,
                    }),
                    session.pending_pause_restore.take(),
                    session.on_file_loaded(),
                )
            };
            tracing::info!(?load_elapsed_ms, "MPV file loaded");
            if let Some(source) = thumbnail_source {
                thumbnails.prewarm(source);
            }
            restore_stream_state(core, controller, ui);
            if let Some(controller) = controller.get() {
                send_external_subtitles(controller, pending_subtitles, ui);
            }
            if let (Some(controller), Some(paused)) = (controller.get(), pause_restore) {
                log_command(controller.send(PlaybackCommand::SetPaused(paused)));
            }
            ui.emit(UiEvent::PlayerFocusAppShortcuts);
        }
        PlaybackEvent::Ended { reason, error } => {
            tracing::info!(?reason, error = error.as_deref(), "MPV playback ended");
            if reason == EndReason::Eof {
                dispatch_player(core, ActionPlayer::Ended);
                if consume_end_sleep_timer(session) {
                    if let Some(controller) = controller.get() {
                        log_command(controller.send(PlaybackCommand::SetPaused(true)));
                    }
                    ui.emit(UiEvent::PlayerStatusMessage(
                        "Sleep timer finished at the episode boundary".to_owned(),
                    ));
                    ui.emit(UiEvent::PlayerSleepTimerLabel(String::new()));
                    ui.emit(UiEvent::PlayerExitPip);
                    return;
                }
                let binge = core
                    .model()
                    .ok()
                    .is_some_and(|model| model.ctx.profile.settings.binge_watching);
                let advanced = binge && play_next(core);
                if advanced {
                    let next_idx = core
                        .model()
                        .ok()
                        .and_then(|model| {
                            let next_id = model.player.next_video.as_ref()?.id.as_str();
                            let meta_item =
                                model.player.meta_item.as_ref()?.content.as_ref()?.ready()?;
                            let season = model.player.series_info.as_ref()?.season as i32;
                            let videos = series_videos(meta_item, season);
                            videos
                                .iter()
                                .position(|video| video.id == next_id)
                                .and_then(|idx| i32::try_from(idx).ok())
                        })
                        .unwrap_or(0);
                    ui.emit(UiEvent::PlayerActiveEpisodeIdx(next_idx));
                } else {
                    ui.emit(UiEvent::PlayerExitPip);
                }
            } else {
                match schedule_automatic_recovery(
                    &read_state(state_slot),
                    session,
                    controller,
                    ui,
                    runtime_handle,
                ) {
                    RecoveryDisposition::Scheduled | RecoveryDisposition::InFlight => {}
                    RecoveryDisposition::Exhausted | RecoveryDisposition::Unavailable => {
                        show_player_error(
                            ui,
                            error.unwrap_or_else(|| {
                                "Playback failed after retrying this source".to_owned()
                            }),
                        );
                    }
                }
            }
        }
        PlaybackEvent::FrameCaptured { request_id, path } => {
            tracing::info!(request_id, path = %path.display(), "frame captured");
            lock_session(session).last_capture_path = Some(path.clone());
            ui.emit(UiEvent::PlayerLastCapturePath(
                path.to_string_lossy().into_owned(),
            ));
            ui.emit(UiEvent::PlayerStatusMessage("Frame captured".to_owned()));
        }
        PlaybackEvent::FrameCaptureFailed {
            request_id,
            path,
            message,
        } => {
            tracing::error!(request_id, path = %path.display(), %message, "frame capture failed");
            ui.emit(UiEvent::PlayerStatusMessage(format!(
                "Frame capture failed: {message}"
            )));
        }
        PlaybackEvent::ChaptersUpdated(chapters) => {
            tracing::debug!(chapter_count = chapters.len(), "embedded chapters updated");
        }
        PlaybackEvent::HdrStateChanged {
            requested,
            applied,
            content_hdr,
            passthrough_available,
        } => {
            tracing::info!(
                ?requested,
                ?applied,
                content_hdr,
                passthrough_available,
                "HDR state changed"
            );
            ui.emit(UiEvent::PlayerHdrUpdated {
                mode: hdr_mode_index(applied),
                content_hdr,
                passthrough_available,
                status_message: (requested == HdrMode::Passthrough && applied != requested)
                    .then(|| "HDR passthrough is unavailable; tone mapping is active".to_owned()),
            });
        }
        PlaybackEvent::SpatialAudioChanged {
            requested,
            applied,
            message,
        } => {
            tracing::info!(?requested, ?applied, %message, "spatial audio state changed");
            let fallback = requested != applied;
            ui.emit(UiEvent::SpatialAudioStatus(message.clone()));
            if fallback {
                ui.emit(UiEvent::PlayerStatusMessage(message));
            }
        }
        PlaybackEvent::ClientMessage(args) => {
            tracing::debug!(argument_count = args.len(), "MPV client message received");
        }
        PlaybackEvent::VideoShadersConfigured { request_id } => {
            let update = {
                let mut coordinator = lock_shader_coordinator(shader_coordinator);
                coordinator.configured(request_id)
            };
            if let (Some(controller), Some(update)) = (controller.get(), update) {
                tracing::info!(
                    request_id,
                    effective_preset = ?update.projection.active_preset,
                    "MPV video shaders configured"
                );
                dispatch_shader_update(controller, ui, update);
            } else {
                tracing::debug!(request_id, "ignored stale video shader acknowledgement");
            }
        }
        PlaybackEvent::VideoShadersRejected {
            request_id,
            message,
        } => {
            let update = {
                let mut coordinator = lock_shader_coordinator(shader_coordinator);
                coordinator.rejected(request_id, message.clone())
            };
            if let (Some(controller), Some(update)) = (controller.get(), update) {
                tracing::warn!(request_id, %message, "MPV rejected video shader configuration");
                dispatch_shader_update(controller, ui, update);
            } else {
                tracing::debug!(request_id, "ignored stale video shader rejection");
            }
        }
        PlaybackEvent::Warning(error) => tracing::warn!(%error, "MPV command failed"),
        PlaybackEvent::Error(error) => {
            tracing::error!(%error, "MPV playback error");
            match schedule_automatic_recovery(
                &read_state(state_slot),
                session,
                controller,
                ui,
                runtime_handle,
            ) {
                RecoveryDisposition::Scheduled | RecoveryDisposition::InFlight => {}
                RecoveryDisposition::Exhausted | RecoveryDisposition::Unavailable => {
                    show_player_error(ui, error);
                }
            }
        }
        PlaybackEvent::Shutdown => tracing::info!("MPV playback shutdown event received"),
    }
}

fn hdr_mode_index(mode: HdrMode) -> i32 {
    match mode {
        HdrMode::Auto => 0,
        HdrMode::Passthrough => 1,
        HdrMode::ToneMap => 2,
        HdrMode::Disabled => 3,
    }
}

fn format_discord_time(seconds: i64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds / 60) % 60;
    let remaining_seconds = seconds % 60;
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{remaining_seconds:02}")
    } else {
        format!("{minutes:02}:{remaining_seconds:02}")
    }
}

struct TidbRequest {
    video_key: String,
    id_type: &'static str,
    media_id: String,
    season: Option<u32>,
    episode: Option<u32>,
    duration_secs: i64,
}

struct DiscordMedia {
    title: String,
    image: Option<String>,
    image_fallback: Option<String>,
}

struct CorePlaybackProjection {
    discord_enabled: bool,
    media: Option<DiscordMedia>,
    tidb_request: Option<TidbRequest>,
    resolved_video_hash: Option<Option<String>>,
}

#[cfg_attr(feature = "profiling", hotpath::measure)]
fn project_core_playback_state(
    model: &AppModel,
    duration_secs: i64,
    needs_media_meta: bool,
    needs_discord_media: bool,
    needs_tidb_request: bool,
    needs_video_hash: bool,
) -> CorePlaybackProjection {
    let discord_enabled = model.ctx.profile.settings.discord_rpc_enabled;
    let meta_item = model
        .player
        .meta_item
        .as_ref()
        .and_then(|meta_item| meta_item.content.as_ref().and_then(Loadable::ready));

    let tidb_request = if needs_tidb_request {
        meta_item.map(|meta_item| {
            let season = model
                .player
                .series_info
                .as_ref()
                .map(|series| series.season);
            let episode = model
                .player
                .series_info
                .as_ref()
                .map(|series| series.episode);
            let source_id = meta_item.preview.id.as_str();
            let (id_type, media_id) = if source_id.starts_with("tt") {
                ("imdb_id", source_id.to_owned())
            } else if let Some(stripped) = source_id.strip_prefix("tmdb:") {
                ("tmdb_id", stripped.to_owned())
            } else {
                ("tmdb_id", source_id.to_owned())
            };
            TidbRequest {
                video_key: format!(
                    "{}:{}:{}:{duration_secs}",
                    source_id,
                    season.unwrap_or_default(),
                    episode.unwrap_or_default()
                ),
                id_type,
                media_id,
                season,
                episode,
                duration_secs,
            }
        })
    } else {
        None
    };

    let media = (needs_media_meta || (needs_discord_media && discord_enabled)).then(|| {
        let title = model
            .player
            .selected
            .as_ref()
            .and_then(|selected| {
                meta_item
                    .zip(selected.stream_request.as_ref())
                    .map(|(meta_item, stream_request)| {
                        match meta_item
                            .videos
                            .iter()
                            .find(|video| video.id == stream_request.path.id)
                        {
                            Some(video)
                                if meta_item.preview.behavior_hints.default_video_id.is_none() =>
                            {
                                match &video.series_info {
                                    Some(series_info) => format!(
                                        "{} - {} ({}x{})",
                                        meta_item.preview.name,
                                        video.title,
                                        series_info.season,
                                        series_info.episode
                                    ),
                                    None => format!("{} - {}", meta_item.preview.name, video.title),
                                }
                            }
                            _ => meta_item.preview.name.to_owned(),
                        }
                    })
                    .or_else(|| selected.stream.name.clone())
            })
            .unwrap_or_else(|| "Unknown".to_owned());

        let library_poster = model
            .player
            .selected
            .as_ref()
            .and_then(|selected| selected.stream_request.as_ref())
            .and_then(|req| model.ctx.library.items.get(&req.path.id))
            .and_then(|lib_item| lib_item.poster.as_ref().map(ToString::to_string));
        let mut candidates: Vec<String> = Vec::new();
        for candidate in [
            meta_item
                .and_then(|meta_item| meta_item.preview.poster.as_ref().map(ToString::to_string)),
            meta_item.and_then(|meta_item| {
                meta_item
                    .preview
                    .background
                    .as_ref()
                    .map(ToString::to_string)
            }),
            library_poster,
        ]
        .into_iter()
        .flatten()
        {
            if !candidate.is_empty() && !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
        DiscordMedia {
            title,
            image: candidates.first().cloned(),
            image_fallback: candidates.get(1).cloned(),
        }
    });

    let resolved_video_hash = needs_video_hash
        .then(|| {
            model
                .player
                .stream
                .as_ref()
                .and_then(Loadable::ready)
                .map(|(_, stream)| stream.behavior_hints.video_hash.clone())
        })
        .flatten();

    CorePlaybackProjection {
        discord_enabled,
        media,
        tidb_request,
        resolved_video_hash,
    }
}

fn dispatch_state_to_core(
    state: &PlaybackState,
    session: &Arc<Mutex<SessionState>>,
    core: &Arc<Runtime<DesktopEnv, AppModel>>,
    discord_rpc: &Arc<DiscordRpc>,
    media_session: &Arc<MediaSession>,
    ui: &UiHandle,
    runtime_handle: &tokio::runtime::Handle,
) {
    let now = Instant::now();
    let current_time_secs = state.time.round().max(0.0) as i64;
    let duration_secs = state.duration.round().max(0.0) as i64;
    let (needs_tidb_request, needs_discord_media, needs_media_meta, needs_video_hash) = {
        let current = lock_session(session);
        (
            state.loaded && duration_secs > 0 && current.tidb_fetched_id.is_none(),
            state.loaded
                && (current
                    .last_discord_projection_at
                    .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(5))
                    || current.last_discord_paused != Some(state.paused)),
            state.loaded,
            !current.video_hash_resolved,
        )
    };

    let core_projection = core.model().ok().map(|model| {
        project_core_playback_state(
            &model,
            duration_secs,
            needs_media_meta,
            needs_discord_media,
            needs_tidb_request,
            needs_video_hash,
        )
    });

    if let Some(request) = core_projection
        .as_ref()
        .and_then(|projection| projection.tidb_request.as_ref())
    {
        let fetch_generation = {
            let mut current = lock_session(session);
            if current.tidb_fetched_id.is_some() {
                None
            } else {
                if let Some(task) = current.tidb_task.take() {
                    task.abort();
                }
                current.tidb_fetched_id = Some(request.video_key.clone());
                current.tidb_segments.clear();
                Some(current.playback_generation)
            }
        };
        if let Some(fetch_generation) = fetch_generation {
            let expected_id = request.video_key.clone();
            let session_clone = Arc::clone(session);
            let fetch_task = crate::theintrodb::fetch_segments(
                runtime_handle,
                crate::secure_settings::tidb_api_key(),
                request.id_type,
                request.media_id.clone(),
                request.season,
                request.episode,
                request.duration_secs,
                move |segments| {
                    let mut current = lock_session(&session_clone);
                    if current.playback_generation != fetch_generation
                        || current.tidb_fetched_id.as_deref() != Some(expected_id.as_str())
                    {
                        tracing::debug!("ignored stale TheIntroDB response");
                        return;
                    }
                    current.tidb_segments = segments;
                    current.tidb_task = None;
                },
            );
            let mut current = lock_session(session);
            if current.playback_generation == fetch_generation
                && current.tidb_fetched_id.as_deref() == Some(request.video_key.as_str())
            {
                current.tidb_task = Some(fetch_task);
            } else {
                fetch_task.abort();
            }
        }
    }

    let discord_enabled = core_projection
        .as_ref()
        .map(|projection| projection.discord_enabled)
        .unwrap_or_else(|| lock_session(session).last_discord_enabled.unwrap_or(false));
    let discord_connection_change = {
        let mut current = lock_session(session);
        if current.last_discord_enabled == Some(discord_enabled) {
            None
        } else {
            current.last_discord_enabled = Some(discord_enabled);
            if !discord_enabled {
                current.last_discord_activity = None;
                current.last_discord_projection_at = None;
                current.last_discord_paused = None;
            }
            Some(discord_enabled)
        }
    };
    match discord_connection_change {
        Some(true) => {
            let _ = discord_rpc.connect();
        }
        Some(false) => {
            let _ = discord_rpc.disconnect();
        }
        None => {}
    }

    if discord_enabled && state.loaded {
        if let Some(media) = core_projection
            .as_ref()
            .and_then(|projection| projection.media.as_ref())
        {
            let discord_state = if state.paused {
                if duration_secs > 0 {
                    format!(
                        "Paused at {} / {}",
                        format_discord_time(current_time_secs),
                        format_discord_time(duration_secs)
                    )
                } else {
                    "Paused".to_owned()
                }
            } else {
                "Watching".to_owned()
            };
            let (start_timestamp, end_timestamp) = if state.paused {
                (None, None)
            } else {
                let now_unix = chrono::Utc::now().timestamp();
                (
                    Some(now_unix - current_time_secs),
                    (duration_secs > 0).then_some(now_unix + (duration_secs - current_time_secs)),
                )
            };
            let activity = DiscordActivity {
                state: discord_state,
                details: media.title.clone(),
                image: media.image.clone(),
                start_timestamp,
                end_timestamp,
            };
            let activity_changed = {
                let mut current = lock_session(session);
                current.last_discord_projection_at = Some(now);
                current.last_discord_paused = Some(state.paused);
                let changed = current.last_discord_activity.as_ref() != Some(&activity);
                if changed {
                    current.last_discord_activity = Some(activity.clone());
                }
                changed
            };
            if activity_changed {
                let _ = discord_rpc.set_activity(
                    &activity.state,
                    &activity.details,
                    activity.image.as_deref(),
                    activity.start_timestamp,
                    activity.end_timestamp,
                );
            }
        }
    } else if !state.loaded {
        let should_clear = {
            let mut current = lock_session(session);
            let changed = current.last_discord_activity.take().is_some();
            current.last_discord_projection_at = None;
            current.last_discord_paused = None;
            changed
        };
        if should_clear {
            let _ = discord_rpc.clear_activity();
        }
    }

    if state.loaded {
        if let Some(media) = core_projection
            .as_ref()
            .and_then(|projection| projection.media.as_ref())
        {
            let should_update = {
                let mut current = lock_session(session);
                let key = (
                    current.playback_generation,
                    duration_secs,
                    media.title.clone(),
                    media.image.clone(),
                );
                if current.last_media_meta_key.as_ref() != Some(&key) {
                    current.last_media_meta_key = Some(key);
                    true
                } else {
                    false
                }
            };
            if should_update {
                media_session.set_metadata(
                    &media.title,
                    media.image.as_deref(),
                    media.image_fallback.as_deref(),
                    duration_secs,
                );
            }
        }

        let playing = !state.paused;
        let push_playback = {
            let mut current = lock_session(session);
            let changed = current.last_media_playing != Some(playing)
                || current
                    .last_media_push_at
                    .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(1));
            if changed {
                current.last_media_playing = Some(playing);
                current.last_media_push_at = Some(now);
            }
            changed
        };
        if push_playback {
            media_session.set_playback(playing, current_time_secs);
            ui.emit(UiEvent::TaskbarMediaState(if playing {
                TaskbarButtonState::Playing
            } else {
                TaskbarButtonState::Paused
            }));
            ui.emit(UiEvent::TaskbarMediaProgress {
                position_secs: current_time_secs,
                duration_secs,
            });
        }
    } else {
        let should_clear = {
            let mut current = lock_session(session);
            let changed = current.last_media_meta_key.take().is_some()
                || current.last_media_playing.take().is_some();
            current.last_media_push_at = None;
            changed
        };
        if should_clear {
            media_session.clear();
            ui.emit(UiEvent::TaskbarMediaState(TaskbarButtonState::Hidden));
        }
    }

    let mut paused_action = None;
    let mut time_action = None;
    let mut video_params_action = None;
    let skip_button_state;
    {
        let mut current = lock_session(session);
        if let Some(resolved_hash) = core_projection
            .as_ref()
            .and_then(|projection| projection.resolved_video_hash.as_ref())
        {
            current.video_hash_resolved = true;
            current.cached_video_hash = resolved_hash.clone();
        }

        if current.last_paused != Some(state.paused) {
            current.last_paused = Some(state.paused);
            paused_action = Some(ActionPlayer::PausedChanged {
                paused: state.paused,
            });
        }

        let time = current_time_secs.max(0) as u64;
        if state.loaded
            && !state.seeking
            && time >= current.last_time
            && current
                .last_time_dispatch
                .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(1))
        {
            current.last_time = time;
            current.last_time_dispatch = Some(now);
            time_action = Some(ActionPlayer::TimeChanged {
                time,
                duration: duration_secs.max(0) as u64,
                device: PLAYER_DEVICE.to_owned(),
            });
        }

        let params_changed = current.last_video_params.as_ref().is_none_or(|previous| {
            previous.hash.as_deref() != current.cached_video_hash.as_deref()
                || previous.size != state.file_size
                || previous.filename.as_deref() != state.filename.as_deref()
        });
        if params_changed
            && (current.cached_video_hash.is_some()
                || state.file_size.is_some()
                || state.filename.is_some())
        {
            let params = VideoParams {
                hash: current.cached_video_hash.clone(),
                size: state.file_size,
                filename: state.filename.clone(),
            };
            current.last_video_params = Some(params.clone());
            video_params_action = Some(ActionPlayer::VideoParamsChanged {
                video_params: Some(params),
            });
        }

        let next_skip_button_state = if state.loaded {
            crate::theintrodb::check_active_segment(state.time, &current.tidb_segments)
                .map(|segment| {
                    crate::config::with_config(|config| match segment.segment_type.as_str() {
                        "intro" if config.tidb_show_intro => SkipButtonState::Intro,
                        "recap" if config.tidb_show_recap => SkipButtonState::Recap,
                        "credits" if config.tidb_show_credits => SkipButtonState::Credits,
                        "preview" if config.tidb_show_preview => SkipButtonState::Preview,
                        _ => SkipButtonState::Hidden,
                    })
                })
                .unwrap_or_else(|| {
                    embedded_chapter_skip(state)
                        .map(|(kind, _)| kind)
                        .unwrap_or(SkipButtonState::Hidden)
                })
        } else {
            SkipButtonState::Hidden
        };
        skip_button_state = (current.last_skip_button_state != Some(next_skip_button_state))
            .then_some(next_skip_button_state);
        if skip_button_state.is_some() {
            current.last_skip_button_state = Some(next_skip_button_state);
        }
    }

    if let Some(action) = paused_action {
        dispatch_player(core, action);
    }
    if let Some(action) = time_action {
        dispatch_player(core, action);
    }
    if let Some(action) = video_params_action {
        dispatch_player(core, action);
    }
    if let Some(skip_button_state) = skip_button_state {
        ui.emit(UiEvent::PlayerSkipSegment {
            visible: skip_button_state.is_visible(),
            label: skip_button_state.label().to_owned(),
        });
    }
}

fn expand_language_code(code: &str) -> String {
    let code_lower = code.to_lowercase();
    match code_lower.as_str() {
        "eng" | "en" | "english" => "eng,en,english".to_owned(),
        "fre" | "fra" | "fr" | "french" => "fre,fra,fr,french".to_owned(),
        "ger" | "deu" | "de" | "german" => "ger,deu,de,german".to_owned(),
        "spa" | "es" | "spanish" => "spa,es,spanish".to_owned(),
        "ita" | "it" | "italian" => "ita,it,italian".to_owned(),
        "por" | "pt" | "portuguese" => "por,pt,portuguese".to_owned(),
        "rus" | "ru" | "russian" => "rus,ru,russian".to_owned(),
        "zho" | "chi" | "zh" | "chinese" => "zho,chi,zh,chinese".to_owned(),
        "hin" | "hi" | "hindi" => "hin,hi,hindi".to_owned(),
        "mal" | "ml" | "malayalam" => "mal,ml,malayalam".to_owned(),
        "tam" | "ta" | "tamil" => "tam,ta,tamil".to_owned(),
        "tel" | "te" | "telugu" => "tel,te,telugu".to_owned(),
        "jpn" | "ja" | "japanese" => "jpn,ja,japanese".to_owned(),
        "kor" | "ko" | "korean" => "kor,ko,korean".to_owned(),
        other => {
            if other.len() == 3 {
                format!("{other},{}", &other[..2])
            } else {
                other.to_owned()
            }
        }
    }
}

fn restore_stream_state(
    core: &Arc<Runtime<DesktopEnv, AppModel>>,
    controller: &Arc<OnceLock<PlaybackController>>,
    ui: &UiHandle,
) {
    let Some(controller) = controller.get() else {
        return;
    };
    let model = core.model().ok();
    let settings = model.as_ref().map(|m| m.ctx.profile.settings.clone());
    let stream_state = model.and_then(|m| m.player.stream_state.clone());

    if let Some(ref settings) = settings {
        if let Some(ref audio_lang) = settings.audio_language {
            let alang_expanded = expand_language_code(audio_lang);
            log_command(controller.send(PlaybackCommand::SetAudioLanguage(alang_expanded)));
        }
        if let Some(ref sub_lang) = settings.subtitles_language
            && sub_lang != "none"
            && !sub_lang.is_empty()
        {
            let slang_expanded = expand_language_code(sub_lang);
            log_command(controller.send(PlaybackCommand::SetSubtitleLanguage(slang_expanded)));
        }
    }

    if let Some(ref stream_state) = stream_state {
        if let Some(speed) = stream_state.playback_speed {
            log_command(controller.send(PlaybackCommand::SetSpeed(f64::from(speed))));
        }
        if let Some(ref audio) = stream_state.audio_track {
            log_command(controller.send(PlaybackCommand::SetAudioTrack(Some(audio.id.clone()))));
        } else {
            log_command(controller.send(PlaybackCommand::SetAudioTrack(Some("auto".to_owned()))));
        }
        if let Some(ref subtitle) = stream_state.subtitle_track {
            log_command(
                controller.send(PlaybackCommand::SetSubtitleTrack(Some(subtitle.id.clone()))),
            );
        } else if let Some(ref settings) = settings {
            if !settings.subtitles_auto_select
                || settings.subtitles_language.as_deref() == Some("none")
            {
                log_command(controller.send(PlaybackCommand::SetSubtitleTrack(None)));
            } else {
                log_command(
                    controller.send(PlaybackCommand::SetSubtitleTrack(Some("auto".to_owned()))),
                );
            }
        }
        if let Some(delay) = stream_state.subtitle_delay {
            log_command(controller.send(PlaybackCommand::SetSubtitleDelay(delay)));
        }
        if let Some(scale) = stream_state.subtitle_size {
            log_command(
                controller.send(PlaybackCommand::SetSubtitleScale(f64::from(scale) / 100.0)),
            );
        }
        if let Some(offset) = stream_state.subtitle_offset {
            log_command(
                controller.send(PlaybackCommand::SetSubtitlePosition(f64::from(
                    100.0 - offset.clamp(0.0, 100.0),
                ))),
            );
        }
        if let Some(delay) = stream_state.audio_delay {
            log_command(controller.send(PlaybackCommand::SetAudioDelay(delay)));
        }
    } else {
        log_command(controller.send(PlaybackCommand::SetAudioTrack(Some("auto".to_owned()))));
        if let Some(ref settings) = settings {
            if !settings.subtitles_auto_select
                || settings.subtitles_language.as_deref() == Some("none")
            {
                log_command(controller.send(PlaybackCommand::SetSubtitleTrack(None)));
            } else {
                log_command(
                    controller.send(PlaybackCommand::SetSubtitleTrack(Some("auto".to_owned()))),
                );
            }
        }
    }

    let subtitle_delay = stream_state
        .as_ref()
        .and_then(|s| s.subtitle_delay)
        .unwrap_or_default() as f32
        / 1_000.0;
    let subtitle_size = stream_state
        .as_ref()
        .and_then(|s| s.subtitle_size)
        .unwrap_or(100.0);
    let subtitle_offset = stream_state
        .as_ref()
        .and_then(|s| s.subtitle_offset)
        .unwrap_or(100.0);
    ui.emit(UiEvent::PlayerSubtitlePrefs {
        delay_seconds: Some(subtitle_delay),
        size_percent: Some(subtitle_size),
        offset_percent: Some(subtitle_offset),
        seek_step_seconds: None,
        short_seek_step_seconds: None,
    });
}

struct PendingCallbackGuard {
    scheduler: Arc<UiStateScheduler>,
    taken: AtomicBool,
}

impl Drop for PendingCallbackGuard {
    fn drop(&mut self) {
        if !self.taken.load(Ordering::Acquire) {
            self.scheduler.pending.store(false, Ordering::Release);
        }
    }
}

fn schedule_ui_state(
    ui: &UiHandle,
    state: &SharedPlaybackState,
    scheduler: &Arc<UiStateScheduler>,
    autohide_task: &Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    runtime_handle: &tokio::runtime::Handle,
) {
    scheduler.generation.fetch_add(1, Ordering::AcqRel);
    enqueue_ui_state(ui, state, scheduler, autohide_task, runtime_handle);
}

fn enqueue_ui_state(
    ui: &UiHandle,
    state: &SharedPlaybackState,
    scheduler: &Arc<UiStateScheduler>,
    autohide_task: &Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    runtime_handle: &tokio::runtime::Handle,
) {
    if scheduler.pending.swap(true, Ordering::AcqRel) {
        return;
    }

    let ui_clone = ui.clone();
    let state_clone = Arc::clone(state);
    let scheduler_clone = Arc::clone(scheduler);
    let autohide_clone = Arc::clone(autohide_task);
    let runtime_clone = runtime_handle.clone();
    let guard = PendingCallbackGuard {
        scheduler: Arc::clone(scheduler),
        taken: AtomicBool::new(false),
    };

    let pending = PendingPlayerStateDelta::new(move || {
        guard.taken.store(true, Ordering::Release);
        let applied_generation = scheduler_clone.generation.load(Ordering::Acquire);
        let snapshot = read_state(&state_clone).clone();
        let (delta, resumed_playing) = {
            let mut projection = scheduler_clone
                .projection
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let previous = projection.previous.as_deref();
            let was_paused = previous.is_some_and(|p| p.paused);
            let resumed_playing = was_paused && !snapshot.paused;
            let delta = compute_state_delta(previous, &snapshot);
            projection.previous = Some(snapshot);
            (delta, resumed_playing)
        };
        if resumed_playing {
            reset_autohide_timer(&ui_clone, false, &autohide_clone, &runtime_clone);
        }

        scheduler_clone.pending.store(false, Ordering::Release);
        if scheduler_clone.generation.load(Ordering::Acquire) != applied_generation {
            enqueue_ui_state(
                &ui_clone,
                &state_clone,
                &scheduler_clone,
                &autohide_clone,
                &runtime_clone,
            );
        }
        Some(delta)
    });

    ui.emit(UiEvent::PlayerStateChanged(pending));
}

/// Computes a sparse delta between `previous` and `state` for UI presentation.
#[must_use]
pub fn compute_state_delta(
    previous: Option<&PlaybackState>,
    state: &PlaybackState,
) -> PlayerStateDelta {
    let mut delta = PlayerStateDelta::default();

    if previous.is_none_or(|p| p.loading != state.loading) {
        delta.loading = Some(state.loading);
    }
    if previous.is_none_or(|p| p.buffering != state.buffering) {
        delta.buffering = Some(state.buffering);
    }
    if previous.is_none_or(|p| p.cache_buffering_percent != state.cache_buffering_percent) {
        delta.buffering_percent = Some(state.cache_buffering_percent as f32);
    }
    if previous.is_none_or(|p| p.paused != state.paused) {
        delta.paused = Some(state.paused);
    }
    if previous.is_none_or(|p| p.volume != state.volume) {
        delta.volume = Some(state.volume as f32);
    }
    if previous.is_none_or(|p| p.muted != state.muted) {
        delta.muted = Some(state.muted);
    }
    if previous.is_none_or(|p| p.speed != state.speed) {
        delta.playback_speed = Some(state.speed as f32);
    }

    let progress = if state.duration > 0.0 {
        (state.time / state.duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let previous_progress = previous.map(|p| {
        if p.duration > 0.0 {
            (p.time / p.duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    });
    if previous_progress != Some(progress) {
        delta.progress = Some(progress);
    }

    let elapsed_second = state.time.round().max(0.0) as u64;
    if previous.is_none_or(|p| p.time.round().max(0.0) as u64 != elapsed_second) {
        delta.elapsed_time_str = Some(format_time(state.time));
    }
    let duration_second = state.duration.round().max(0.0) as u64;
    if previous.is_none_or(|p| p.duration.round().max(0.0) as u64 != duration_second) {
        delta.total_time_str = Some(format_time(state.duration));
        delta.duration_seconds = Some(state.duration.max(0.0) as f32);
    }

    let audio_tracks_changed = previous.is_none_or(|p| p.audio_tracks != state.audio_tracks);
    if audio_tracks_changed {
        delta.audio_tracks = Some(
            state
                .audio_tracks
                .iter()
                .map(|track| track_label(&track.title, &track.language, &track.codec).to_owned())
                .collect(),
        );
        delta.audio_track_languages = Some(
            state
                .audio_tracks
                .iter()
                .map(|track| language_label(track.language.as_deref()))
                .collect(),
        );
        delta.audio_track_labels = Some(
            state
                .audio_tracks
                .iter()
                .map(|track| {
                    track
                        .title
                        .as_deref()
                        .or(track.codec.as_deref())
                        .unwrap_or("Audio track")
                        .to_owned()
                })
                .collect(),
        );
    }
    if audio_tracks_changed
        || previous.is_none_or(|p| p.active_audio_track != state.active_audio_track)
    {
        delta.active_audio_idx = Some(
            state
                .active_audio_track
                .as_ref()
                .and_then(|active| {
                    state
                        .audio_tracks
                        .iter()
                        .position(|track| &track.id == active)
                })
                .and_then(|index| i32::try_from(index).ok())
                .unwrap_or(-1),
        );
    }

    let subtitle_tracks_changed =
        previous.is_none_or(|p| p.subtitle_tracks != state.subtitle_tracks);
    if subtitle_tracks_changed {
        delta.subtitles_tracks = Some(
            state
                .subtitle_tracks
                .iter()
                .map(subtitle_track_label)
                .collect(),
        );
        let subtitle_track_languages = state
            .subtitle_tracks
            .iter()
            .map(|track| language_label(track.language.as_deref()))
            .collect::<Vec<_>>();
        delta.subtitle_track_origins = Some(
            state
                .subtitle_tracks
                .iter()
                .map(|track| {
                    if !track.external {
                        return "Embedded".to_owned();
                    }
                    subtitle_origin(track.source_url.as_deref())
                        .unwrap_or_else(|| "External".to_owned())
                })
                .collect(),
        );
        let mut subtitle_languages = Vec::<String>::new();
        let mut subtitle_language_track_indices = Vec::<i32>::new();
        for (index, language) in subtitle_track_languages.iter().enumerate() {
            if subtitle_languages
                .iter()
                .any(|existing| existing == language)
            {
                continue;
            }
            subtitle_languages.push(language.clone());
            if let Ok(index) = i32::try_from(index) {
                subtitle_language_track_indices.push(index);
            }
        }
        delta.subtitle_track_languages = Some(subtitle_track_languages);
        delta.subtitle_languages = Some(subtitle_languages);
        delta.subtitle_language_track_indices = Some(subtitle_language_track_indices);
    }
    if subtitle_tracks_changed
        || previous.is_none_or(|p| p.active_subtitle_track != state.active_subtitle_track)
    {
        delta.active_subtitle_idx = Some(
            state
                .active_subtitle_track
                .as_ref()
                .and_then(|active| {
                    state
                        .subtitle_tracks
                        .iter()
                        .position(|track| &track.id == active)
                })
                .and_then(|index| i32::try_from(index).ok())
                .unwrap_or(-1),
        );
    }
    if subtitle_tracks_changed
        || previous.is_none_or(|p| {
            p.active_secondary_subtitle_track != state.active_secondary_subtitle_track
        })
    {
        delta.active_secondary_subtitle_idx = Some(
            state
                .active_secondary_subtitle_track
                .as_ref()
                .and_then(|active| {
                    state
                        .subtitle_tracks
                        .iter()
                        .position(|track| &track.id == active)
                })
                .and_then(|index| i32::try_from(index).ok())
                .unwrap_or(-1),
        );
    }

    if previous.is_none_or(|p| p.ab_loop_a != state.ab_loop_a) {
        delta.ab_loop_a = Some(state.ab_loop_a.unwrap_or(-1.0) as f32);
    }
    if previous.is_none_or(|p| p.ab_loop_b != state.ab_loop_b) {
        delta.ab_loop_b = Some(state.ab_loop_b.unwrap_or(-1.0) as f32);
    }
    if previous.is_none_or(|p| p.hdr_mode != state.hdr_mode) {
        delta.hdr_mode = Some(hdr_mode_index(state.hdr_mode));
    }
    if previous.is_none_or(|p| p.hdr_content != state.hdr_content) {
        delta.hdr_content = Some(state.hdr_content);
    }
    if previous.is_none_or(|p| p.hdr_passthrough_available != state.hdr_passthrough_available) {
        delta.hdr_passthrough_available = Some(state.hdr_passthrough_available);
    }

    if previous.is_none_or(|p| p.video_format != state.video_format) {
        delta.video_format = Some(state.video_format.clone().unwrap_or_default());
    }
    if previous.is_none_or(|p| p.audio_format != state.audio_format) {
        delta.audio_format = Some(state.audio_format.clone().unwrap_or_default());
    }
    if previous.is_none_or(|p| p.file_format != state.file_format) {
        delta.file_format = Some(state.file_format.clone().unwrap_or_default());
    }
    if previous.is_none_or(|p| p.hardware_decoder != state.hardware_decoder) {
        delta.hwdec = Some(state.hardware_decoder.clone().unwrap_or_default());
    }

    let buffered_percent = if state.duration > 0.0 {
        ((state.buffered_until / state.duration) * 100.0).clamp(0.0, 100.0) as f32
    } else {
        0.0
    };
    let previous_buffered_percent = previous.map(|p| {
        if p.duration > 0.0 {
            ((p.buffered_until / p.duration) * 100.0).clamp(0.0, 100.0) as f32
        } else {
            0.0
        }
    });
    if previous_buffered_percent != Some(buffered_percent) {
        delta.buffered_percent = Some(buffered_percent);
    }

    delta
}

fn resume_time(player: &Player) -> Option<f64> {
    let selected_video = player
        .selected
        .as_ref()?
        .stream_request
        .as_ref()?
        .path
        .id
        .as_str();
    let item = player.library_item.as_ref()?;
    (item.state.video_id.as_deref() == Some(selected_video))
        .then_some(item.state.time_offset as f64)
}

fn play_next(core: &Arc<Runtime<DesktopEnv, AppModel>>) -> bool {
    let selected = core.model().ok().and_then(|model| {
        let current = model.player.selected.as_ref()?;
        let next_video = model.player.next_video.as_ref()?;
        let next_stream = model.player.next_stream.clone()?;
        let mut stream_request = current.stream_request.clone();
        if let Some(request) = stream_request.as_mut() {
            request.path.id = next_video.id.clone();
        }
        let subtitles_path = current.subtitles_path.as_ref().map(|path| ResourcePath {
            id: next_video.id.clone(),
            ..path.clone()
        });
        Some(Selected {
            stream: next_stream,
            stream_request,
            meta_request: current.meta_request.clone(),
            subtitles_path,
        })
    });
    let Some(selected) = selected else {
        return false;
    };
    dispatch_player(core, ActionPlayer::NextVideo);
    core.dispatch(RuntimeAction {
        field: None,
        action: Action::Load(ActionLoad::Player(Box::new(selected))),
    });
    true
}

fn update_stream_state(
    core: &Arc<Runtime<DesktopEnv, AppModel>>,
    update: impl FnOnce(&mut StreamItemState),
) {
    let mut state = core
        .model()
        .ok()
        .and_then(|model| model.player.stream_state.clone())
        .unwrap_or_default();
    update(&mut state);
    dispatch_player(core, ActionPlayer::StreamStateChanged { state });
}

fn dispatch_player(core: &Arc<Runtime<DesktopEnv, AppModel>>, action: ActionPlayer) {
    core.dispatch(RuntimeAction {
        field: None,
        action: Action::Player(action),
    });
}

fn resolve_config_dir() -> PathBuf {
    crate::paths::get().mpv().to_path_buf()
}

fn youtube_watch_url(stream: &Stream<ConvertedStreamSource>) -> Option<String> {
    match &stream.source {
        ConvertedStreamSource::YouTube { yt_id, .. } => {
            Some(format!("https://www.youtube.com/watch?v={yt_id}"))
        }
        _ => None,
    }
}

fn resolve_ytdl_path() -> Option<PathBuf> {
    stream_server::ytdlp::player_path(crate::paths::get().streaming_server())
}

fn resolve_spatial_audio_sofa_path(config_dir: &Path) -> Option<PathBuf> {
    std::env::var_os("STREMIO_SOFA_PATH")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(config_dir.join("hrtf").join("default.sofa")))
}

fn format_time(seconds: f64) -> String {
    let total = seconds.round().max(0.0) as u64;
    let hours = total / 3_600;
    let minutes = (total % 3_600) / 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

fn track_label<'a>(
    title: &'a Option<String>,
    language: &'a Option<String>,
    codec: &'a Option<String>,
) -> &'a str {
    title
        .as_deref()
        .or(language.as_deref())
        .or(codec.as_deref())
        .unwrap_or("Unknown track")
}

fn subtitle_track_label(track: &playback_mpv::SubtitleTrack) -> String {
    track
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty() && !title.starts_with("http"))
        .map_or_else(
            || language_label(track.language.as_deref()),
            ToOwned::to_owned,
        )
}

fn language_label(language: Option<&str>) -> String {
    let raw = language.map(str::trim).filter(|value| !value.is_empty());
    let Some(raw) = raw else {
        return "Unknown".to_owned();
    };
    let normalized = raw
        .split(['-', '_'])
        .next()
        .unwrap_or(raw)
        .to_ascii_lowercase();
    match normalized.as_str() {
        "ar" | "ara" => "Arabic",
        "bg" | "bul" => "Bulgarian",
        "cs" | "ces" | "cze" => "Czech",
        "da" | "dan" => "Danish",
        "de" | "deu" | "ger" => "German",
        "el" | "ell" | "gre" => "Greek",
        "en" | "eng" => "English",
        "es" | "spa" => "Spanish",
        "et" | "est" => "Estonian",
        "fa" | "fas" | "per" => "Persian",
        "fi" | "fin" => "Finnish",
        "fr" | "fra" | "fre" => "French",
        "he" | "heb" => "Hebrew",
        "hi" | "hin" => "Hindi",
        "hr" | "hrv" => "Croatian",
        "hu" | "hun" => "Hungarian",
        "id" | "ind" => "Indonesian",
        "it" | "ita" => "Italian",
        "ja" | "jpn" => "Japanese",
        "ko" | "kor" => "Korean",
        "lt" | "lit" => "Lithuanian",
        "lv" | "lav" => "Latvian",
        "nl" | "nld" | "dut" => "Dutch",
        "no" | "nor" => "Norwegian",
        "pl" | "pol" => "Polish",
        "pt" | "por" => "Portuguese",
        "ro" | "ron" | "rum" => "Romanian",
        "ru" | "rus" => "Russian",
        "sk" | "slk" | "slo" => "Slovak",
        "sl" | "slv" => "Slovenian",
        "sr" | "srp" => "Serbian",
        "sv" | "swe" => "Swedish",
        "th" | "tha" => "Thai",
        "tr" | "tur" => "Turkish",
        "uk" | "ukr" => "Ukrainian",
        "vi" | "vie" => "Vietnamese",
        "zh" | "zho" | "chi" => "Chinese",
        "und" | "unknown" => "Unknown",
        _ if raw.chars().count() > 3 => raw,
        _ => return raw.to_ascii_uppercase(),
    }
    .to_owned()
}

fn send_or_show(controller: &PlaybackController, command: PlaybackCommand, ui: &UiHandle) {
    if let Err(error) = controller.send(command) {
        show_player_error(ui, error.to_string());
    }
}

fn log_command(result: Result<(), playback_mpv::MpvError>) {
    if let Err(error) = result {
        tracing::error!(%error, "MPV command failed");
    }
}

fn show_player_error(ui: &UiHandle, message: String) {
    tracing::error!(error = %message, "player error shown in UI");
    ui.emit(UiEvent::PlayerError(message));
}

fn lock_session(session: &Mutex<SessionState>) -> std::sync::MutexGuard<'_, SessionState> {
    session
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn cancel_sleep_timer(session: &mut SessionState) -> bool {
    let had_timer = session.sleep_timer.is_some();
    if let Some(timer) = session.sleep_timer.take() {
        timer.cancellation.cancel();
    }
    if let Some(task) = session.sleep_task.take() {
        task.abort();
    }
    session.preserve_end_timer_for_next_load = false;
    had_timer
}

fn read_state(
    state: &RwLock<Arc<PlaybackState>>,
) -> std::sync::RwLockReadGuard<'_, Arc<PlaybackState>> {
    state
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn lock_statistics_poll(
    poll: &Mutex<Option<StatisticsPoll>>,
) -> std::sync::MutexGuard<'_, Option<StatisticsPoll>> {
    poll.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn cancel_statistics_poll(poll: &Mutex<Option<StatisticsPoll>>) {
    if let Some(poll) = lock_statistics_poll(poll).take() {
        poll.cancellation.cancel();
    }
}

fn unload_player(
    controller: &PlaybackController,
    core: &Arc<Runtime<DesktopEnv, AppModel>>,
    statistics_poll: &Mutex<Option<StatisticsPoll>>,
    session: &Mutex<SessionState>,
    discord_rpc: &Arc<DiscordRpc>,
    thumbnails: &ThumbnailPreview,
) {
    cancel_statistics_poll(statistics_poll);
    let mut current = lock_session(session);
    if let Some(task) = current.tidb_task.take() {
        task.abort();
    }
    if let Some(task) = current.recovery_task.take() {
        task.abort();
    }
    cancel_sleep_timer(&mut current);
    let next_generation = current.playback_generation.wrapping_add(1);
    *current = SessionState {
        playback_generation: next_generation,
        ..SessionState::default()
    };
    drop(current);
    thumbnails.unload(next_generation);
    let _ = discord_rpc.clear_activity();
    log_command(controller.send(PlaybackCommand::Stop));
    core.dispatch(RuntimeAction {
        field: Some(AppModelField::Player),
        action: Action::Unload,
    });
}

fn lock_autohide_task(
    task: &Mutex<Option<tokio::task::JoinHandle<()>>>,
) -> std::sync::MutexGuard<'_, Option<tokio::task::JoinHandle<()>>> {
    task.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn reset_autohide_timer(
    ui: &UiHandle,
    is_paused: bool,
    autohide_task: &Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    runtime_handle: &tokio::runtime::Handle,
) {
    ui.emit(UiEvent::PlayerControlsVisible(true));

    if let Some(handle) = lock_autohide_task(autohide_task).take() {
        handle.abort();
    }

    if !is_paused {
        let ui = ui.clone();
        *lock_autohide_task(autohide_task) = Some(runtime_handle.spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            ui.emit(UiEvent::PlayerAutoHideElapsed);
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ExternalSubtitle, PlaybackEvent, PlaybackEventInbox, PlaybackState, SessionState,
        UNKNOWN_SUBTITLE_ORIGIN, addon_origin, compute_state_delta, subtitle_track_label,
    };
    use std::sync::Arc;

    fn state_at(time: f64) -> PlaybackEvent {
        PlaybackEvent::State(Arc::new(PlaybackState {
            time,
            ..PlaybackState::default()
        }))
    }

    #[tokio::test]
    async fn inbox_coalesces_adjacent_states_without_reordering_control_events() {
        let inbox = PlaybackEventInbox::default();
        inbox.push(state_at(1.0));
        inbox.push(state_at(2.0));
        inbox.push(PlaybackEvent::FileLoaded);
        inbox.push(state_at(3.0));

        match inbox.recv().await {
            Some(PlaybackEvent::State(state)) => assert_eq!(state.time, 2.0),
            event => panic!("expected latest coalesced state, got {event:?}"),
        }
        assert!(matches!(
            inbox.recv().await,
            Some(PlaybackEvent::FileLoaded)
        ));
        match inbox.recv().await {
            Some(PlaybackEvent::State(state)) => assert_eq!(state.time, 3.0),
            event => panic!("expected state after control event, got {event:?}"),
        }
    }

    #[tokio::test]
    async fn shutdown_drains_then_closes_the_inbox() {
        let inbox = PlaybackEventInbox::default();
        inbox.push(PlaybackEvent::Warning("before shutdown".to_owned()));
        inbox.push(PlaybackEvent::Shutdown);

        assert!(matches!(
            inbox.recv().await,
            Some(PlaybackEvent::Warning(_))
        ));
        assert!(matches!(inbox.recv().await, Some(PlaybackEvent::Shutdown)));
        assert!(inbox.recv().await.is_none());
    }

    fn external_subtitle(url: &str) -> ExternalSubtitle {
        ExternalSubtitle {
            url: url.to_owned(),
            title: Some(url.to_owned()),
            language: Some("eng".to_owned()),
            origin: "OpenSubtitles v3".to_owned(),
        }
    }

    fn subtitle_track(title: Option<&str>, language: Option<&str>) -> playback_mpv::SubtitleTrack {
        playback_mpv::SubtitleTrack {
            id: "1".to_owned(),
            title: title.map(ToOwned::to_owned),
            language: language.map(ToOwned::to_owned),
            codec: None,
            selected: false,
            external: true,
            source_url: None,
        }
    }

    #[test]
    fn a_url_label_falls_back_to_the_language_name() {
        assert_eq!(
            subtitle_track_label(&subtitle_track(
                Some("https://opensubtitles.example/abc.srt"),
                Some("eng"),
            )),
            "English"
        );
    }

    #[test]
    fn a_real_label_is_kept_verbatim() {
        assert_eq!(
            subtitle_track_label(&subtitle_track(Some("English (SDH)"), Some("eng"))),
            "English (SDH)"
        );
    }

    #[test]
    fn a_blank_label_falls_back_to_the_language_name() {
        assert_eq!(
            subtitle_track_label(&subtitle_track(Some("   "), Some("spa"))),
            "Spanish"
        );
    }

    #[test]
    fn an_unknown_addon_transport_gets_a_neutral_origin() {
        let addons = [(
            "https://opensubtitles.example/manifest.json".to_owned(),
            "OpenSubtitles v3".to_owned(),
        )];

        assert_eq!(
            addon_origin("https://opensubtitles.example/manifest.json", &addons),
            "OpenSubtitles v3"
        );
        assert_eq!(
            addon_origin("https://removed.example/manifest.json", &addons),
            UNKNOWN_SUBTITLE_ORIGIN
        );
    }

    #[test]
    fn subtitles_wait_for_the_media_and_are_only_added_once_per_load() {
        let mut session = SessionState::default();
        session.register_subtitles([
            external_subtitle("https://example.com/english.srt"),
            external_subtitle("https://example.com/english.srt"),
        ]);

        assert!(session.take_pending_subtitles().is_empty());
        assert_eq!(session.on_file_loaded().len(), 1);
        assert!(session.take_pending_subtitles().is_empty());
    }

    #[test]
    fn subtitles_are_added_again_after_a_same_source_recovery() {
        let mut session = SessionState::default();
        session.register_subtitles([external_subtitle("https://example.com/addon-subtitle.srt")]);

        assert_eq!(session.on_file_loaded().len(), 1);
        session.begin_subtitle_reload();
        assert!(session.take_pending_subtitles().is_empty());
        assert_eq!(session.on_file_loaded().len(), 1);
    }

    #[test]
    fn state_delta_emits_only_changed_fields() {
        let prev = PlaybackState {
            time: 10.0,
            duration: 100.0,
            paused: false,
            ..PlaybackState::default()
        };
        let next = PlaybackState {
            time: 12.0,
            duration: 100.0,
            paused: false,
            ..PlaybackState::default()
        };
        let delta = compute_state_delta(Some(&prev), &next);
        assert_eq!(delta.elapsed_time_str.as_deref(), Some("00:12"));
        assert!(delta.paused.is_none());
        assert!(delta.total_time_str.is_none());
    }
}

#[cfg(test)]
mod player_title_tests {
    use super::format_player_title;
    use stremio_core::{
        models::{
            common::{Loadable, ResourceLoadable},
            player::{Player, Selected},
        },
        types::{
            addon::{ResourcePath, ResourceRequest},
            library::{LibraryBucket, LibraryItem, LibraryItemState},
            resource::{
                MetaItem, MetaItemBehaviorHints, MetaItemPreview, SeriesInfo, Stream, StreamSource,
                Video,
            },
        },
    };
    use url::Url;

    fn mock_stream() -> Stream {
        Stream {
            source: StreamSource::Url {
                url: Url::parse("https://example.com/video.mp4").expect("valid stream URL"),
            },
            name: None,
            description: None,
            thumbnail: None,
            subtitles: vec![],
            behavior_hints: Default::default(),
        }
    }

    fn mock_request(resource: &str, r#type: &str, id: &str) -> ResourceRequest {
        ResourceRequest::new(
            Url::parse("https://example.com/manifest.json").expect("valid manifest URL"),
            ResourcePath::without_extra(resource, r#type, id),
        )
    }

    fn mock_player_with_meta(
        meta_name: &str,
        is_movie: bool,
        videos: Vec<Video>,
        video_id: &str,
    ) -> Player {
        let default_video_id = is_movie.then(|| video_id.to_owned());

        let meta_item = MetaItem {
            preview: MetaItemPreview {
                id: "tt12345".to_owned(),
                r#type: if is_movie { "movie" } else { "series" }.to_owned(),
                name: meta_name.to_owned(),
                poster: None,
                background: None,
                logo: None,
                description: None,
                release_info: None,
                runtime: None,
                released: None,
                poster_shape: Default::default(),
                links: vec![],
                trailer_streams: vec![],
                behavior_hints: MetaItemBehaviorHints {
                    default_video_id,
                    ..Default::default()
                },
            },
            videos,
        };

        let media_type = if is_movie { "movie" } else { "series" };
        let stream_request = mock_request("stream", media_type, video_id);
        let meta_request = mock_request("meta", media_type, "tt12345");

        let selected = Selected {
            stream: mock_stream(),
            stream_request: Some(stream_request),
            meta_request: Some(meta_request.clone()),
            subtitles_path: None,
        };

        Player {
            selected: Some(selected),
            meta_item: Some(ResourceLoadable {
                request: meta_request,
                content: Some(Loadable::Ready(meta_item)),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn movie_title_returns_meta_name() {
        let player = mock_player_with_meta("Tenet", true, vec![], "tt6723592");
        let title = format_player_title(&player, None);
        assert_eq!(title, Some("Tenet".to_owned()));
    }

    #[test]
    fn series_episode_formats_with_title_and_season_episode() {
        let video = Video {
            id: "tt12345:1:1".to_owned(),
            title: "Pilot".to_owned(),
            released: None,
            overview: None,
            thumbnail: None,
            streams: vec![],
            series_info: Some(SeriesInfo {
                season: 1,
                episode: 1,
            }),
            trailer_streams: vec![],
            epg_info: None,
        };
        let player = mock_player_with_meta("Breaking Bad", false, vec![video], "tt12345:1:1");
        let title = format_player_title(&player, None);
        assert_eq!(title, Some("Breaking Bad - Pilot (1x1)".to_owned()));
    }

    #[test]
    fn series_episode_without_unique_title_formats_season_episode() {
        let video = Video {
            id: "tt12345:1:2".to_owned(),
            title: "Breaking Bad".to_owned(),
            released: None,
            overview: None,
            thumbnail: None,
            streams: vec![],
            series_info: Some(SeriesInfo {
                season: 1,
                episode: 2,
            }),
            trailer_streams: vec![],
            epg_info: None,
        };
        let player = mock_player_with_meta("Breaking Bad", false, vec![video], "tt12345:1:2");
        let title = format_player_title(&player, None);
        assert_eq!(title, Some("Breaking Bad (1x2)".to_owned()));
    }

    #[test]
    fn fallback_to_library_item_name_when_meta_not_ready() {
        let stream_request = mock_request("stream", "series", "tt999:1:1");
        let selected = Selected {
            stream: mock_stream(),
            stream_request: Some(stream_request),
            meta_request: None,
            subtitles_path: None,
        };
        let player = Player {
            selected: Some(selected),
            ..Default::default()
        };
        let mut library = LibraryBucket::new(None, vec![]);
        library.items.insert(
            "tt999".to_owned(),
            LibraryItem {
                id: "tt999".to_owned(),
                r#type: "series".to_owned(),
                name: "The Mandalorian".to_owned(),
                poster: None,
                poster_shape: Default::default(),
                removed: false,
                temp: false,
                ctime: None,
                mtime: chrono::Utc::now(),
                state: LibraryItemState::default(),
                behavior_hints: Default::default(),
            },
        );

        let title = format_player_title(&player, Some(&library));
        assert_eq!(title, Some("The Mandalorian".to_owned()));
    }
}

#[cfg(test)]
mod ui_state_scheduler_tests {
    use super::{PlaybackState, UiStateScheduler, schedule_ui_state};
    use crate::ui::{PendingPlayerStateDelta, UiEvent, UiHandle, UiSink};
    use std::sync::{Arc, Mutex};

    #[tokio::test]
    async fn schedule_ui_state_coalesces_until_ui_consumes_callback() {
        struct RecordingSink(Mutex<Vec<PendingPlayerStateDelta>>);
        impl UiSink for RecordingSink {
            fn send(&self, event: UiEvent) {
                if let UiEvent::PlayerStateChanged(pending) = event {
                    self.0.lock().unwrap().push(pending);
                }
            }
            fn quit(&self) {}
        }

        struct ArcSink(Arc<RecordingSink>);
        impl UiSink for ArcSink {
            fn send(&self, event: UiEvent) {
                self.0.send(event);
            }
            fn quit(&self) {
                self.0.quit();
            }
        }

        let sink = Arc::new(RecordingSink(Mutex::new(Vec::new())));
        let ui = UiHandle::new(ArcSink(Arc::clone(&sink)));

        let state = Arc::new(std::sync::RwLock::new(Arc::new(PlaybackState::default())));
        let scheduler = Arc::new(UiStateScheduler::default());
        let autohide_task = Arc::new(Mutex::new(None));
        let rt_handle = tokio::runtime::Handle::current();

        // Simulate 3 rapid MPV state updates while the UI thread is stalled.
        for volume in [10.0, 20.0, 35.0] {
            *state.write().unwrap() = Arc::new(PlaybackState {
                volume,
                ..PlaybackState::default()
            });
            schedule_ui_state(&ui, &state, &scheduler, &autohide_task, &rt_handle);
        }

        // Only one callback should be queued.
        let pending_list = std::mem::take(&mut *sink.0.lock().unwrap());
        assert_eq!(pending_list.len(), 1);

        // When the UI consumes it, it sees the latest snapshot (volume 35.0).
        let delta = pending_list[0].take().expect("delta should be produced");
        assert_eq!(delta.volume, Some(35.0));

        // Now another update should queue a new callback with delta from 35.0 -> 50.0.
        *state.write().unwrap() = Arc::new(PlaybackState {
            volume: 50.0,
            muted: true,
            ..PlaybackState::default()
        });
        schedule_ui_state(&ui, &state, &scheduler, &autohide_task, &rt_handle);
        let pending_list = std::mem::take(&mut *sink.0.lock().unwrap());
        assert_eq!(pending_list.len(), 1);
        let delta2 = pending_list[0].take().expect("delta2 should be produced");
        assert_eq!(delta2.volume, Some(50.0));
        assert_eq!(delta2.muted, Some(true));

        // Dropping an unconsumed callback must reset pending so future updates are not stuck.
        *state.write().unwrap() = Arc::new(PlaybackState {
            volume: 60.0,
            ..PlaybackState::default()
        });
        schedule_ui_state(&ui, &state, &scheduler, &autohide_task, &rt_handle);
        {
            let dropped = std::mem::take(&mut *sink.0.lock().unwrap());
            assert_eq!(dropped.len(), 1);
            drop(dropped);
        }
        *state.write().unwrap() = Arc::new(PlaybackState {
            volume: 70.0,
            ..PlaybackState::default()
        });
        schedule_ui_state(&ui, &state, &scheduler, &autohide_task, &rt_handle);
        let pending_list = std::mem::take(&mut *sink.0.lock().unwrap());
        assert_eq!(pending_list.len(), 1);
        let delta3 = pending_list[0].take().expect("delta3 should be produced");
        assert_eq!(delta3.volume, Some(70.0));
    }
}
