use std::sync::Arc;

use core_env::DesktopEnv;
use percent_encoding::percent_decode_str;
use stremio_core::{
    models::{
        calendar::YearMonthDate,
        catalog_with_filters::Selected as CatalogSelected,
        catalogs_with_extra::Selected as SearchSelected,
        library_with_filters::{LibraryRequest, Selected as LibrarySelected, Sort as LibrarySort},
        player::Selected as PlayerSelected,
    },
    runtime::{
        Runtime, RuntimeAction,
        msg::{Action, ActionLoad},
    },
    types::{
        addon::{ExtraValue, ResourcePath, ResourceRequest},
        resource::{Stream, StreamBehaviorHints, StreamSource},
        streams::StreamsItem,
    },
};
use url::Url;

use crate::{
    app_model::{AppModel, AppModelField},
    models::details::{load_meta_details_for_video, open_details_route},
    navigation::{NavigationController, NavigationIntent, Tab},
    single_instance::AppCommand,
    ui::{PlayerOpeningView, UiEvent, UiHandle},
    ui_state::AppUiState,
};

enum DeepLink {
    Activate,
    Tab(Tab),
    Details {
        media_type: String,
        media_id: String,
        video_id: Option<String>,
    },
    Search(String),
    Discover(ResourceRequest),
    Library(LibraryRequest, LibraryMode),
    Calendar(YearMonthDate),
    AddonDetails(Url),
    Player(Box<PlayerDeepLink>),
    Error(String),
}

struct PlayerDeepLink {
    selected: PlayerSelected,
    media_type: Option<String>,
    media_id: Option<String>,
    video_id: Option<String>,
}

/// Spawns a background task receiving single-instance / OS deep-link commands.
pub fn start_command_receiver(
    mut commands: tokio::sync::mpsc::UnboundedReceiver<AppCommand>,
    ui: UiHandle,
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: NavigationController,
    ui_state: Arc<AppUiState>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(command) = commands.recv().await {
            handle_command(command, &ui, &runtime, &navigation, &ui_state);
        }
    })
}

/// Parses and executes an incoming [`AppCommand`] (activation, `stremio://`, or `magnet:`).
pub fn handle_command(
    command: AppCommand,
    ui: &UiHandle,
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: &NavigationController,
    ui_state: &AppUiState,
) {
    let deep_link = match parse_command(command) {
        Ok(deep_link) => deep_link,
        Err(error) => {
            tracing::warn!(%error, "unsupported or malformed deep link");
            ui.emit(UiEvent::ErrorMessage(format!(
                "Could not open link: {error}"
            )));
            ui.emit(UiEvent::ShowWindow);
            return;
        }
    };

    match deep_link {
        DeepLink::Activate => ui.emit(UiEvent::ShowWindow),
        DeepLink::Tab(tab) => handle_tab_link(tab, ui, navigation, ui_state),
        DeepLink::Details {
            media_type,
            media_id,
            video_id,
        } => {
            open_details(ui, runtime, navigation, media_type, media_id, video_id);
            ui.emit(UiEvent::ShowWindow);
        }
        DeepLink::Search(query) => handle_search_link(&query, ui, runtime, navigation),
        DeepLink::Discover(request) => {
            ui.emit(UiEvent::SelectTab(Tab::Discover));
            let transition = navigation.dispatch(NavigationIntent::SelectTab(Tab::Discover));
            if transition.changed {
                ui.emit(UiEvent::NavigationChanged(transition.after));
            }
            let preview_transition = navigation.dispatch(NavigationIntent::ClearDiscoverPreview);
            if preview_transition.changed {
                ui.emit(UiEvent::NavigationChanged(preview_transition.after));
            }
            crate::models::discover::clear_sync_state();
            ui.emit(UiEvent::DiscoverResetScroll);
            runtime.dispatch(RuntimeAction {
                field: None,
                action: Action::Load(ActionLoad::CatalogWithFilters(Some(CatalogSelected {
                    request,
                }))),
            });
            ui.emit(UiEvent::ShowWindow);
        }
        DeepLink::Library(request, mode) => {
            handle_library_link(request, mode, ui, runtime, navigation, ui_state);
        }
        DeepLink::Calendar(selected) => {
            ui.emit(UiEvent::SelectTab(Tab::Calendar));
            let transition = navigation.dispatch(NavigationIntent::SelectTab(Tab::Calendar));
            if transition.changed {
                ui.emit(UiEvent::NavigationChanged(transition.after));
            }
            ui.emit(UiEvent::CalendarLoading(true));
            runtime.dispatch(RuntimeAction {
                field: None,
                action: Action::Load(ActionLoad::Calendar(Some(selected))),
            });
            ui.emit(UiEvent::ShowWindow);
        }
        DeepLink::AddonDetails(transport_url) => {
            ui.emit(UiEvent::SelectTab(Tab::Addons));
            let transition = navigation.dispatch(NavigationIntent::SelectTab(Tab::Addons));
            if transition.changed {
                ui.emit(UiEvent::NavigationChanged(transition.after));
            }
            ui.emit(UiEvent::OpenAddonDetails(transport_url.to_string()));
            ui.emit(UiEvent::ShowWindow);
        }
        DeepLink::Player(player) => {
            open_player(ui, runtime, navigation, *player);
            ui.emit(UiEvent::ShowWindow);
        }
        DeepLink::Error(message) => {
            ui.emit(UiEvent::ErrorMessage(message));
            ui.emit(UiEvent::ShowWindow);
        }
    }
}

fn handle_tab_link(
    tab: Tab,
    ui: &UiHandle,
    navigation: &NavigationController,
    ui_state: &AppUiState,
) {
    if tab == Tab::Library {
        ui_state.set_continue_watching_mode(false);
        ui.emit(UiEvent::LibraryContinueWatchingMode(false));
    }
    ui.emit(UiEvent::SelectTab(tab));
    let transition = navigation.dispatch(NavigationIntent::SelectTab(tab));
    if transition.changed {
        ui.emit(UiEvent::NavigationChanged(transition.after));
    }
    ui.emit(UiEvent::ShowWindow);
}

fn handle_search_link(
    query: &str,
    ui: &UiHandle,
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: &NavigationController,
) {
    let trimmed = query.trim().to_owned();
    if !trimmed.is_empty() {
        crate::models::search::invalidate_results_sync();
        ui.emit(UiEvent::SearchSubmitted {
            query: trimmed.clone(),
        });
        let transition = navigation.dispatch(NavigationIntent::OpenSearch {
            query: trimmed.clone(),
        });
        ui.emit(UiEvent::NavigationChanged(transition.after));
        runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::Search),
            action: Action::Load(ActionLoad::CatalogsWithExtra(SearchSelected {
                r#type: None,
                extra: vec![ExtraValue {
                    name: "search".to_owned(),
                    value: trimmed,
                }],
            })),
        });
    }
    ui.emit(UiEvent::ShowWindow);
}

fn handle_library_link(
    request: LibraryRequest,
    mode: LibraryMode,
    ui: &UiHandle,
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: &NavigationController,
    ui_state: &AppUiState,
) {
    let continue_watching = mode == LibraryMode::ContinueWatching;
    ui_state.set_continue_watching_mode(continue_watching);
    ui.emit(UiEvent::LibraryContinueWatchingMode(continue_watching));
    if continue_watching {
        ui_state.mark_continue_watching_tab_entry();
        ui.emit(UiEvent::SelectLibraryContinueWatching);
    } else {
        ui.emit(UiEvent::SelectTab(Tab::Library));
    }
    let transition = navigation.dispatch(NavigationIntent::SelectTab(Tab::Library));
    if transition.changed {
        ui.emit(UiEvent::NavigationChanged(transition.after));
    }
    crate::models::library::clear_sync_state();
    runtime.dispatch(RuntimeAction {
        field: Some(if continue_watching {
            AppModelField::ContinueWatching
        } else {
            AppModelField::Library
        }),
        action: Action::Load(ActionLoad::LibraryWithFilters(LibrarySelected { request })),
    });
    ui.emit(UiEvent::ShowWindow);
}

fn parse_command(command: AppCommand) -> anyhow::Result<DeepLink> {
    let AppCommand::Open(value) = command else {
        return Ok(DeepLink::Activate);
    };
    let url = Url::parse(&value)?;
    match url.scheme() {
        "magnet" => parse_magnet(&url),
        "stremio" => parse_stremio(&url),
        scheme => Err(anyhow::anyhow!("unsupported URL scheme {scheme:?}")),
    }
}

fn parse_stremio(url: &Url) -> anyhow::Result<DeepLink> {
    if let Some(host) = url.host_str()
        && !is_navigation_root(host)
    {
        let transport_url = Url::parse(&url.as_str().replacen("stremio://", "https://", 1))?;
        return Ok(DeepLink::AddonDetails(transport_url));
    }

    let mut segments = url
        .path_segments()
        .ok_or_else(|| anyhow::anyhow!("deep link has no route"))?
        .map(decode_segment)
        .collect::<anyhow::Result<Vec<_>>>()?;
    if let Some(host) = url.host_str().filter(|host| is_navigation_root(host)) {
        segments.insert(0, host.to_owned());
    }
    let route = segments.first().map(String::as_str).unwrap_or_default();

    match route {
        "" | "board" => Ok(DeepLink::Tab(Tab::Board)),
        "settings" => Ok(DeepLink::Tab(Tab::Settings)),
        "detail" => parse_details(&segments),
        "player" => parse_player(&segments),
        "search" => {
            let query = query_value(url, "query")
                .or_else(|| query_value(url, "search"))
                .unwrap_or_default();
            if query.trim().is_empty() {
                Err(anyhow::anyhow!("search link has no query"))
            } else {
                Ok(DeepLink::Search(query))
            }
        }
        "discover" => parse_discover(url, &segments),
        "library" => Ok(parse_library(url, &segments, LibraryMode::Standard)),
        "continuewatching" => Ok(parse_library(url, &segments, LibraryMode::ContinueWatching)),
        "calendar" => parse_calendar(&segments),
        "addons" => parse_addons(&segments),
        "error" => Ok(DeepLink::Error(
            query_value(url, "message").unwrap_or_else(|| "The link reported an error".to_owned()),
        )),
        unknown => Err(anyhow::anyhow!("unsupported Stremio route {unknown:?}")),
    }
}

fn parse_details(segments: &[String]) -> anyhow::Result<DeepLink> {
    let media_type = required_segment(segments, 1, "media type")?.to_owned();
    let media_id = required_segment(segments, 2, "media id")?.to_owned();
    let video_id = segments.get(3).filter(|value| !value.is_empty()).cloned();
    Ok(DeepLink::Details {
        media_type,
        media_id,
        video_id,
    })
}

fn parse_player(segments: &[String]) -> anyhow::Result<DeepLink> {
    let encoded_stream = required_segment(segments, 1, "encoded stream")?;
    let stream = Stream::decode(encoded_stream)
        .map_err(|error| anyhow::anyhow!("invalid player stream: {error}"))?;

    let request_parts = match (
        segments.get(2),
        segments.get(3),
        segments.get(4),
        segments.get(5),
        segments.get(6),
    ) {
        (Some(stream_base), Some(meta_base), Some(media_type), Some(media_id), Some(video_id)) => {
            Some((
                Url::parse(stream_base)?,
                Url::parse(meta_base)?,
                media_type.clone(),
                media_id.clone(),
                video_id.clone(),
            ))
        }
        _ => None,
    };

    let (stream_request, meta_request, subtitles_path, media_type, media_id, video_id) =
        if let Some((stream_base, meta_base, media_type, media_id, video_id)) = request_parts {
            (
                Some(ResourceRequest::new(
                    stream_base,
                    ResourcePath::without_extra("stream", &media_type, &video_id),
                )),
                Some(ResourceRequest::new(
                    meta_base,
                    ResourcePath::without_extra("meta", &media_type, &media_id),
                )),
                Some(ResourcePath::without_extra(
                    "subtitles",
                    &media_type,
                    &video_id,
                )),
                Some(media_type),
                Some(media_id),
                Some(video_id),
            )
        } else {
            (None, None, None, None, None, None)
        };

    Ok(DeepLink::Player(Box::new(PlayerDeepLink {
        selected: PlayerSelected {
            stream,
            stream_request,
            meta_request,
            subtitles_path,
        },
        media_type,
        media_id,
        video_id,
    })))
}

fn base32_decode(s: &str) -> Option<Vec<u8>> {
    let mut bits = 0u64;
    let mut bit_count = 0;
    let mut out = Vec::new();
    for byte in s.bytes() {
        let val = match byte {
            b'a'..=b'z' => byte - b'a',
            b'A'..=b'Z' => byte - b'A',
            b'2'..=b'7' => byte - b'2' + 26,
            _ => return None,
        };
        bits = (bits << 5) | u64::from(val);
        bit_count += 5;
        if bit_count >= 8 {
            bit_count -= 8;
            out.push(u8::try_from((bits >> bit_count) & 0xff).unwrap_or(0));
        }
    }
    Some(out)
}

fn parse_info_hash(xt: &str) -> Option<[u8; 20]> {
    let hash_str = xt
        .strip_prefix("urn:btih:")
        .or_else(|| xt.strip_prefix("urn:btmh:"))?;
    let hash_str = hash_str.split('&').next()?;
    if hash_str.len() == 40 {
        let bytes = hex::decode(hash_str).ok()?;
        bytes.try_into().ok()
    } else if hash_str.len() == 32 {
        let bytes = base32_decode(hash_str)?;
        bytes.try_into().ok()
    } else {
        None
    }
}

fn parse_magnet(url: &Url) -> anyhow::Result<DeepLink> {
    let info_hash = url
        .query_pairs()
        .find_map(|(name, value)| (name == "xt").then(|| parse_info_hash(&value)).flatten())
        .or_else(|| parse_info_hash(url.path()))
        .ok_or_else(|| anyhow::anyhow!("invalid magnet URI: missing or invalid info hash (xt)"))?;

    let name = url
        .query_pairs()
        .find_map(|(name, value)| (name == "dn").then(|| value.into_owned()));

    let announce = url
        .query_pairs()
        .filter(|(name, _)| name == "tr")
        .map(|(_, value)| value.into_owned())
        .collect();

    let file_idx = url.query_pairs().find_map(|(name, value)| {
        (name == "so" || name == "ix" || name == "file_idx")
            .then(|| value.parse::<u16>().ok())
            .flatten()
    });

    Ok(DeepLink::Player(Box::new(PlayerDeepLink {
        selected: PlayerSelected {
            stream: Stream {
                source: StreamSource::Torrent {
                    info_hash,
                    file_idx,
                    announce,
                    file_must_include: Vec::new(),
                },
                name,
                description: None,
                thumbnail: None,
                subtitles: Vec::new(),
                behavior_hints: StreamBehaviorHints::default(),
            },
            stream_request: None,
            meta_request: None,
            subtitles_path: None,
        },
        media_type: None,
        media_id: None,
        video_id: None,
    })))
}

fn parse_discover(url: &Url, segments: &[String]) -> anyhow::Result<DeepLink> {
    if segments.len() == 1 {
        return Ok(DeepLink::Tab(Tab::Discover));
    }
    let base = Url::parse(required_segment(segments, 1, "catalog transport URL")?)?;
    let media_type = required_segment(segments, 2, "catalog media type")?;
    let catalog_id = required_segment(segments, 3, "catalog id")?;
    let extra = url
        .query_pairs()
        .map(|(name, value)| ExtraValue {
            name: name.into_owned(),
            value: value.into_owned(),
        })
        .collect();
    Ok(DeepLink::Discover(ResourceRequest::new(
        base,
        ResourcePath {
            resource: "catalog".to_owned(),
            r#type: media_type.to_owned(),
            id: catalog_id.to_owned(),
            extra,
        },
    )))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LibraryMode {
    Standard,
    ContinueWatching,
}

fn parse_library(url: &Url, segments: &[String], mode: LibraryMode) -> DeepLink {
    let media_type = segments
        .get(1)
        .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("all"))
        .cloned();
    let sort = query_value(url, "sort")
        .as_deref()
        .map(parse_library_sort)
        .unwrap_or_default();
    DeepLink::Library(
        LibraryRequest {
            r#type: media_type,
            sort,
            page: stremio_core::models::library_with_filters::LibraryRequestPage::default(),
        },
        mode,
    )
}

fn parse_calendar(segments: &[String]) -> anyhow::Result<DeepLink> {
    if segments.len() == 1 {
        return Ok(DeepLink::Tab(Tab::Calendar));
    }
    let year = required_segment(segments, 1, "calendar year")?.parse::<i32>()?;
    let month = required_segment(segments, 2, "calendar month")?.parse::<u32>()?;
    if !(1..=12).contains(&month) {
        return Err(anyhow::anyhow!("calendar month must be between 1 and 12"));
    }
    Ok(DeepLink::Calendar(YearMonthDate { month, year }))
}

fn parse_addons(segments: &[String]) -> anyhow::Result<DeepLink> {
    match segments.get(2).filter(|value| !value.is_empty()) {
        Some(transport_url) => Ok(DeepLink::AddonDetails(Url::parse(transport_url)?)),
        None => Ok(DeepLink::Tab(Tab::Addons)),
    }
}

fn open_details(
    ui: &UiHandle,
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: &NavigationController,
    media_type: String,
    media_id: String,
    video_id: Option<String>,
) {
    open_details_route(ui, runtime, navigation, &media_id);
    load_meta_details_for_video(runtime, media_id, Some(media_type), video_id);
}

#[cfg_attr(feature = "profiling", hotpath::measure)]
fn open_player(
    ui: &UiHandle,
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: &NavigationController,
    player: PlayerDeepLink,
) {
    if let (Some(media_type), Some(media_id)) = (&player.media_type, &player.media_id) {
        open_details(
            ui,
            runtime,
            navigation,
            media_type.clone(),
            media_id.clone(),
            player.video_id.clone(),
        );
    }

    let initial_library_title = runtime.model().ok().and_then(|model| {
        let media_id = player.media_id.as_deref()?;
        let lib_item = model.ctx.library.items.get(media_id)?;
        Some(lib_item.name.clone())
    });
    let title = initial_library_title
        .as_deref()
        .or(player.selected.stream.name.as_deref())
        .or(player.media_id.as_deref())
        .unwrap_or("Stremio stream");
    let stream_name = player
        .selected
        .stream
        .description
        .as_deref()
        .unwrap_or(title);
    ui.emit(UiEvent::PlayerOpening(PlayerOpeningView {
        title: title.to_owned(),
        stream_name: stream_name.to_owned(),
        is_series: player.media_type.as_deref() == Some("series"),
        active_video_id: player.video_id.unwrap_or_default(),
        ..Default::default()
    }));
    let transition = navigation.dispatch(NavigationIntent::OpenPlayer);
    if transition.changed {
        ui.emit(UiEvent::NavigationChanged(transition.after));
    }
    runtime.dispatch(RuntimeAction {
        field: None,
        action: Action::Load(ActionLoad::Player(Box::new(player.selected))),
    });
}

/// Opens the exact stream persisted for a library / Continue Watching item.
/// This is the native equivalent of following `LibraryItemDeepLinks.player`
/// in the web client, without encoding and reparsing a Stremio URL.
#[cfg_attr(feature = "profiling", hotpath::measure)]
pub fn open_saved_stream(
    ui: &UiHandle,
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: &NavigationController,
    item: StreamsItem,
) {
    let media_type = item.r#type;
    let media_id = item.meta_id;
    let video_id = item.video_id;
    let stream_request = ResourceRequest::new(
        item.stream_transport_url,
        ResourcePath::without_extra("stream", &media_type, &video_id),
    );
    let meta_request = ResourceRequest::new(
        item.meta_transport_url,
        ResourcePath::without_extra("meta", &media_type, &media_id),
    );
    let subtitles_path = ResourcePath::without_extra("subtitles", &media_type, &video_id);

    open_player(
        ui,
        runtime,
        navigation,
        PlayerDeepLink {
            selected: PlayerSelected {
                stream: item.stream,
                stream_request: Some(stream_request),
                meta_request: Some(meta_request),
                subtitles_path: Some(subtitles_path),
            },
            media_type: Some(media_type),
            media_id: Some(media_id),
            video_id: Some(video_id),
        },
    );
}

fn required_segment<'a>(
    segments: &'a [String],
    index: usize,
    description: &str,
) -> anyhow::Result<&'a str> {
    segments
        .get(index)
        .filter(|value| !value.is_empty())
        .map(String::as_str)
        .ok_or_else(|| anyhow::anyhow!("deep link has no {description}"))
}

fn decode_segment(value: &str) -> anyhow::Result<String> {
    percent_decode_str(value)
        .decode_utf8()
        .map(std::borrow::Cow::into_owned)
        .map_err(|error| anyhow::anyhow!("deep-link path is not UTF-8: {error}"))
}

fn query_value(url: &Url, expected: &str) -> Option<String> {
    url.query_pairs()
        .find_map(|(name, value)| (name == expected).then(|| value.into_owned()))
}

fn parse_library_sort(value: &str) -> LibrarySort {
    match value.to_ascii_lowercase().as_str() {
        "name" => LibrarySort::Name,
        "namereverse" => LibrarySort::NameReverse,
        "timeswatched" => LibrarySort::TimesWatched,
        "watched" => LibrarySort::Watched,
        "notwatched" => LibrarySort::NotWatched,
        _ => LibrarySort::LastWatched,
    }
}

fn is_navigation_root(value: &str) -> bool {
    matches!(
        value,
        "board"
            | "settings"
            | "detail"
            | "player"
            | "search"
            | "discover"
            | "library"
            | "continuewatching"
            | "calendar"
            | "addons"
            | "error"
    )
}

#[cfg(test)]
mod tests {
    use super::{DeepLink, LibraryMode, parse_command};
    use crate::single_instance::AppCommand;

    #[test]
    fn parses_official_details_link() {
        let link = parse_command(AppCommand::Open(
            "stremio:///detail/series/tt13622776/tt13622776%3A1%3A5".to_owned(),
        ))
        .expect("parse official details link");
        assert!(matches!(
            link,
            DeepLink::Details {
                media_type,
                media_id,
                video_id: Some(video_id),
            } if media_type == "series"
                && media_id == "tt13622776"
                && video_id == "tt13622776:1:5"
        ));
    }

    #[test]
    fn parses_official_search_link() {
        let link = parse_command(AppCommand::Open(
            "stremio:///search?query=better%20call%20saul".to_owned(),
        ))
        .expect("parse official search link");
        assert!(matches!(link, DeepLink::Search(query) if query == "better call saul"));
    }

    #[test]
    fn continue_watching_link_selects_filtered_library_model() {
        let link = parse_command(AppCommand::Open(
            "stremio:///continuewatching?sort=lastwatched".to_owned(),
        ))
        .expect("parse continuewatching link");
        assert!(matches!(
            link,
            DeepLink::Library(_, LibraryMode::ContinueWatching)
        ));
    }

    #[test]
    fn regular_library_link_keeps_regular_library_model() {
        let link = parse_command(AppCommand::Open("stremio:///library/series".to_owned()))
            .expect("parse library link");
        assert!(matches!(link, DeepLink::Library(_, LibraryMode::Standard)));
    }
}
