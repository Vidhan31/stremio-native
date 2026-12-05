use std::sync::{Arc, Mutex};

use core_env::DesktopEnv;
use playback_mpv::{OmniphonyAudioSettings as PlaybackOmniphonyAudioSettings, SpatialAudioMode};
use serde::{Deserialize, Serialize};
use server_connector::{AppServerConnector, ServerConnector};
use stremio_core::{
    models::{common::Loadable, data_export::DataExport},
    runtime::{
        Runtime, RuntimeAction,
        msg::{Action, ActionCtx, ActionLoad, ActionStreamingServer},
    },
    types::{
        profile::Settings as ProfileSettings, server_urls::ServerUrlsBucket,
        streaming_server::Settings as StreamingServerSettings,
    },
};

use crate::{
    app_model::{AppModel, AppModelField},
    config::{AppConfig, RgbaColor, parse_rgba_hex},
    ui::{DataExportSyncView, OmniphonyAudioSettingsView, SettingsSyncView, UiEvent, UiHandle},
};

const SPATIAL_AUDIO_MODE_SETTING: &str = "spatial_audio_mode";
const OMNIPHONY_AUDIO_SETTING: &str = "omniphony_audio_settings";

/// Port through which `SettingsController` controls spatial audio and preview
/// settings on the active playback engine without depending on a UI toolkit.
pub trait PlaybackSettingsPort: Send + Sync + 'static {
    fn omniphony_decoder_available(&self) -> bool;
    fn configure_omniphony_audio(&self, settings: PlaybackOmniphonyAudioSettings);
    fn set_spatial_audio_mode(&self, mode: SpatialAudioMode);
    fn recenter_omniphony_head(&self);
    fn set_thumbnail_previews_enabled(&self, enabled: bool);
}

/// Initial settings state returned during startup before async DB/server sync completes.
#[derive(Clone, Debug)]
pub struct SettingsBootstrapView {
    pub interface_language_options: Vec<String>,
    pub thumbnail_previews_enabled: bool,
    pub omniphony_audio_available: bool,
    pub spatial_audio_mode_label: String,
    pub spatial_audio_status: String,
    pub omniphony_audio: OmniphonyAudioSettingsView,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
struct StoredOmniphonyAudioSettings {
    headphones: bool,
    hrir_source: String,
    sofa_path: String,
    pinna_preset: String,
    pinna_d_scale_pct: u16,
    pinna_depth_pct: u16,
    prtf_frequency_scale_pct: u16,
    prtf_depth_pct: u16,
    unit_scale_m: f32,
    head_radius_m: f32,
    reflections_enabled: bool,
    reflection_level: f32,
    room_width_m: f32,
    room_depth_m: f32,
    room_height_m: f32,
    reverb_enabled: bool,
    reverb_level: f32,
    reverb_rt60_s: f32,
    reverb_predelay_ms: f32,
    air_absorption: bool,
    tracking_address: String,
    tracking_format: String,
    tracking_smoothing: f32,
    tracking_invert: bool,
    osc_rx_port: u16,
}

impl Default for StoredOmniphonyAudioSettings {
    fn default() -> Self {
        let defaults = PlaybackOmniphonyAudioSettings::default();
        Self {
            headphones: defaults.headphones,
            hrir_source: defaults.hrir_source,
            sofa_path: defaults.sofa_path,
            pinna_preset: defaults.pinna_preset,
            pinna_d_scale_pct: defaults.pinna_d_scale_pct,
            pinna_depth_pct: defaults.pinna_depth_pct,
            prtf_frequency_scale_pct: defaults.prtf_frequency_scale_pct,
            prtf_depth_pct: defaults.prtf_depth_pct,
            unit_scale_m: defaults.unit_scale_m,
            head_radius_m: defaults.head_radius_m,
            reflections_enabled: defaults.reflections_enabled,
            reflection_level: defaults.reflection_level,
            room_width_m: defaults.room_width_m,
            room_depth_m: defaults.room_depth_m,
            room_height_m: defaults.room_height_m,
            reverb_enabled: defaults.reverb_enabled,
            reverb_level: defaults.reverb_level,
            reverb_rt60_s: defaults.reverb_rt60_s,
            reverb_predelay_ms: defaults.reverb_predelay_ms,
            air_absorption: defaults.air_absorption,
            tracking_address: defaults.tracking_address,
            tracking_format: defaults.tracking_format,
            tracking_smoothing: defaults.tracking_smoothing,
            tracking_invert: defaults.tracking_invert,
            osc_rx_port: defaults.osc_rx_port,
        }
    }
}

impl StoredOmniphonyAudioSettings {
    fn sanitize(self) -> Self {
        let playback: PlaybackOmniphonyAudioSettings = self.into();
        playback.sanitized().into()
    }
}

impl From<StoredOmniphonyAudioSettings> for PlaybackOmniphonyAudioSettings {
    fn from(value: StoredOmniphonyAudioSettings) -> Self {
        Self {
            headphones: value.headphones,
            hrir_source: value.hrir_source,
            sofa_path: value.sofa_path,
            pinna_preset: value.pinna_preset,
            pinna_d_scale_pct: value.pinna_d_scale_pct,
            pinna_depth_pct: value.pinna_depth_pct,
            prtf_frequency_scale_pct: value.prtf_frequency_scale_pct,
            prtf_depth_pct: value.prtf_depth_pct,
            unit_scale_m: value.unit_scale_m,
            head_radius_m: value.head_radius_m,
            reflections_enabled: value.reflections_enabled,
            reflection_level: value.reflection_level,
            room_width_m: value.room_width_m,
            room_depth_m: value.room_depth_m,
            room_height_m: value.room_height_m,
            reverb_enabled: value.reverb_enabled,
            reverb_level: value.reverb_level,
            reverb_rt60_s: value.reverb_rt60_s,
            reverb_predelay_ms: value.reverb_predelay_ms,
            air_absorption: value.air_absorption,
            tracking_address: value.tracking_address,
            tracking_format: value.tracking_format,
            tracking_smoothing: value.tracking_smoothing,
            tracking_invert: value.tracking_invert,
            osc_rx_port: value.osc_rx_port,
        }
    }
}

impl From<PlaybackOmniphonyAudioSettings> for StoredOmniphonyAudioSettings {
    fn from(value: PlaybackOmniphonyAudioSettings) -> Self {
        Self {
            headphones: value.headphones,
            hrir_source: value.hrir_source,
            sofa_path: value.sofa_path,
            pinna_preset: value.pinna_preset,
            pinna_d_scale_pct: value.pinna_d_scale_pct,
            pinna_depth_pct: value.pinna_depth_pct,
            prtf_frequency_scale_pct: value.prtf_frequency_scale_pct,
            prtf_depth_pct: value.prtf_depth_pct,
            unit_scale_m: value.unit_scale_m,
            head_radius_m: value.head_radius_m,
            reflections_enabled: value.reflections_enabled,
            reflection_level: value.reflection_level,
            room_width_m: value.room_width_m,
            room_depth_m: value.room_depth_m,
            room_height_m: value.room_height_m,
            reverb_enabled: value.reverb_enabled,
            reverb_level: value.reverb_level,
            reverb_rt60_s: value.reverb_rt60_s,
            reverb_predelay_ms: value.reverb_predelay_ms,
            air_absorption: value.air_absorption,
            tracking_address: value.tracking_address,
            tracking_format: value.tracking_format,
            tracking_smoothing: value.tracking_smoothing,
            tracking_invert: value.tracking_invert,
            osc_rx_port: value.osc_rx_port,
        }
    }
}

impl From<&StoredOmniphonyAudioSettings> for OmniphonyAudioSettingsView {
    fn from(value: &StoredOmniphonyAudioSettings) -> Self {
        Self {
            headphones: value.headphones,
            hrir_source: value.hrir_source.clone(),
            sofa_path: value.sofa_path.clone(),
            pinna_preset: value.pinna_preset.clone(),
            pinna_d_scale_pct: i32::from(value.pinna_d_scale_pct),
            pinna_depth_pct: i32::from(value.pinna_depth_pct),
            prtf_frequency_scale_pct: i32::from(value.prtf_frequency_scale_pct),
            prtf_depth_pct: i32::from(value.prtf_depth_pct),
            unit_scale_m: value.unit_scale_m,
            head_radius_m: value.head_radius_m,
            reflections_enabled: value.reflections_enabled,
            reflection_level: value.reflection_level,
            room_width_m: value.room_width_m,
            room_depth_m: value.room_depth_m,
            room_height_m: value.room_height_m,
            reverb_enabled: value.reverb_enabled,
            reverb_level: value.reverb_level,
            reverb_rt60_s: value.reverb_rt60_s,
            reverb_predelay_ms: value.reverb_predelay_ms,
            air_absorption: value.air_absorption,
            tracking_address: value.tracking_address.clone(),
            tracking_format: value.tracking_format.clone(),
            tracking_smoothing: value.tracking_smoothing,
            tracking_invert: value.tracking_invert,
            osc_rx_port: i32::from(value.osc_rx_port),
        }
    }
}

fn spatial_audio_mode_from_value(value: &str) -> Option<SpatialAudioMode> {
    match value.trim().to_ascii_lowercase().as_str() {
        "disabled" => Some(SpatialAudioMode::Disabled),
        "omniphony" | "omniphony 3d" | "omniphony-spatial" => {
            Some(SpatialAudioMode::OmniphonySpatial)
        }
        "binaural-hrtf" | "binaural hrtf" => Some(SpatialAudioMode::BinauralHrtf),
        "surround-matrix" | "7.1 virtual surround" => Some(SpatialAudioMode::SurroundMatrix),
        _ => None,
    }
}

fn spatial_audio_mode_id(mode: SpatialAudioMode) -> &'static str {
    match mode {
        SpatialAudioMode::Disabled => "disabled",
        SpatialAudioMode::OmniphonySpatial => "omniphony",
        SpatialAudioMode::BinauralHrtf => "binaural-hrtf",
        SpatialAudioMode::SurroundMatrix => "surround-matrix",
    }
}

fn spatial_audio_mode_label(mode: SpatialAudioMode) -> &'static str {
    match mode {
        SpatialAudioMode::Disabled => "Disabled",
        SpatialAudioMode::OmniphonySpatial => "Omniphony 3D",
        SpatialAudioMode::BinauralHrtf => "Binaural HRTF",
        SpatialAudioMode::SurroundMatrix => "7.1 Virtual Surround",
    }
}

fn mutate_omniphony_settings(
    state: &Arc<Mutex<StoredOmniphonyAudioSettings>>,
    update: impl FnOnce(&mut StoredOmniphonyAudioSettings),
) -> StoredOmniphonyAudioSettings {
    let mut settings = state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    update(&mut settings);
    *settings = settings.clone().sanitize();
    settings.clone()
}

fn change_omniphony_string(settings: &mut StoredOmniphonyAudioSettings, key: &str, value: &str) {
    match key {
        "hrir_source" => settings.hrir_source = value.to_owned(),
        "sofa_path" => settings.sofa_path = value.trim().to_owned(),
        "pinna_preset" => settings.pinna_preset = value.to_owned(),
        "tracking_address" => settings.tracking_address = value.trim().to_owned(),
        "tracking_format" => settings.tracking_format = value.to_owned(),
        _ => tracing::warn!(key, "ignored unknown Omniphony string setting"),
    }
}

fn change_omniphony_number(settings: &mut StoredOmniphonyAudioSettings, key: &str, value: f32) {
    match key {
        "pinna_d_scale_pct" => settings.pinna_d_scale_pct = value.round() as u16,
        "pinna_depth_pct" => settings.pinna_depth_pct = value.round() as u16,
        "prtf_frequency_scale_pct" => settings.prtf_frequency_scale_pct = value.round() as u16,
        "prtf_depth_pct" => settings.prtf_depth_pct = value.round() as u16,
        "unit_scale_m" => settings.unit_scale_m = value,
        "head_radius_cm" => settings.head_radius_m = value / 100.0,
        "head_radius_m" => settings.head_radius_m = value,
        "reflection_level" => settings.reflection_level = value,
        "room_width_m" => settings.room_width_m = value,
        "room_depth_m" => settings.room_depth_m = value,
        "room_height_m" => settings.room_height_m = value,
        "reverb_level" => settings.reverb_level = value,
        "reverb_rt60_s" => settings.reverb_rt60_s = value,
        "reverb_predelay_ms" => settings.reverb_predelay_ms = value,
        "tracking_smoothing" => settings.tracking_smoothing = value,
        "osc_rx_port" => settings.osc_rx_port = value.round().clamp(1.0, 65_535.0) as u16,
        _ => tracing::warn!(key, "ignored unknown Omniphony numeric setting"),
    }
}

fn change_omniphony_bool(settings: &mut StoredOmniphonyAudioSettings, key: &str, value: bool) {
    match key {
        "headphones" => settings.headphones = value,
        "reflections_enabled" => settings.reflections_enabled = value,
        "reverb_enabled" => settings.reverb_enabled = value,
        "air_absorption" => settings.air_absorption = value,
        "tracking_invert" => settings.tracking_invert = value,
        _ => tracing::warn!(key, "ignored unknown Omniphony boolean setting"),
    }
}

pub fn update_profile_settings(
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    update: impl FnOnce(&mut ProfileSettings),
) {
    let Ok(model) = runtime.model() else {
        return;
    };
    let mut settings = model.ctx.profile.settings.clone();
    drop(model);
    update(&mut settings);
    runtime.dispatch(RuntimeAction {
        field: Some(AppModelField::Ctx),
        action: Action::Ctx(ActionCtx::UpdateSettings(settings)),
    });
}

struct InterfaceLanguage {
    name: &'static str,
    locale: &'static str,
    code: &'static str,
}

const INTERFACE_LANGUAGES: &[InterfaceLanguage] = &[
    InterfaceLanguage {
        name: "العربية",
        locale: "ar-AR",
        code: "ara",
    },
    InterfaceLanguage {
        name: "Беларуская",
        locale: "be-BY",
        code: "bel",
    },
    InterfaceLanguage {
        name: "български език",
        locale: "bg-BG",
        code: "bul",
    },
    InterfaceLanguage {
        name: "বাংলা",
        locale: "bn-BD",
        code: "ben",
    },
    InterfaceLanguage {
        name: "català",
        locale: "ca-ES",
        code: "cat",
    },
    InterfaceLanguage {
        name: "čeština",
        locale: "cs-CZ",
        code: "ces",
    },
    InterfaceLanguage {
        name: "dansk",
        locale: "da-DK",
        code: "dan",
    },
    InterfaceLanguage {
        name: "Deutsch",
        locale: "de-DE",
        code: "deu",
    },
    InterfaceLanguage {
        name: "ελληνικά",
        locale: "el-GR",
        code: "ell",
    },
    InterfaceLanguage {
        name: "English",
        locale: "en-US",
        code: "eng",
    },
    InterfaceLanguage {
        name: "Esperanto",
        locale: "eo-EO",
        code: "epo",
    },
    InterfaceLanguage {
        name: "español",
        locale: "es-ES",
        code: "spa",
    },
    InterfaceLanguage {
        name: "Eesti",
        locale: "et-EE",
        code: "est",
    },
    InterfaceLanguage {
        name: "euskara",
        locale: "eu-ES",
        code: "eus",
    },
    InterfaceLanguage {
        name: "فارسی",
        locale: "fa-IR",
        code: "fas",
    },
    InterfaceLanguage {
        name: "Suomi",
        locale: "fi-FI",
        code: "fin",
    },
    InterfaceLanguage {
        name: "Français",
        locale: "fr-FR",
        code: "fra",
    },
    InterfaceLanguage {
        name: "עברית",
        locale: "he-IL",
        code: "heb",
    },
    InterfaceLanguage {
        name: "हिन्दी",
        locale: "hi-IN",
        code: "hin",
    },
    InterfaceLanguage {
        name: "hrvatski jezik",
        locale: "hr-HR",
        code: "hrv",
    },
    InterfaceLanguage {
        name: "magyar",
        locale: "hu-HU",
        code: "hun",
    },
    InterfaceLanguage {
        name: "Bahasa Indonesia",
        locale: "id-ID",
        code: "ind",
    },
    InterfaceLanguage {
        name: "italiano",
        locale: "it-IT",
        code: "ita",
    },
    InterfaceLanguage {
        name: "日本語 (にほんご)",
        locale: "ja-JP",
        code: "jpn",
    },
    InterfaceLanguage {
        name: "한국어",
        locale: "ko-KR",
        code: "kor",
    },
    InterfaceLanguage {
        name: "Lietuvių",
        locale: "lt-LT",
        code: "lit",
    },
    InterfaceLanguage {
        name: "македонски јазик",
        locale: "mk-MK",
        code: "mkd",
    },
    InterfaceLanguage {
        name: "ဗမာစာ",
        locale: "my-BM",
        code: "mya",
    },
    InterfaceLanguage {
        name: "नेपाली",
        locale: "ne-NP",
        code: "nep",
    },
    InterfaceLanguage {
        name: "Norsk bokmål",
        locale: "nb-NO",
        code: "nob",
    },
    InterfaceLanguage {
        name: "Nederlands",
        locale: "nl-NL",
        code: "nld",
    },
    InterfaceLanguage {
        name: "Norsk nynorsk",
        locale: "nn-NO",
        code: "nno",
    },
    InterfaceLanguage {
        name: "ਪੰਜਾਬੀ",
        locale: "pa-IN",
        code: "pan",
    },
    InterfaceLanguage {
        name: "język polski",
        locale: "pl-PL",
        code: "pol",
    },
    InterfaceLanguage {
        name: "português Brazil",
        locale: "pt-BR",
        code: "por",
    },
    InterfaceLanguage {
        name: "português",
        locale: "pt-PT",
        code: "por",
    },
    InterfaceLanguage {
        name: "Română",
        locale: "ro-RO",
        code: "ron",
    },
    InterfaceLanguage {
        name: "русский язык",
        locale: "ru-RU",
        code: "rus",
    },
    InterfaceLanguage {
        name: "Slovenčina",
        locale: "sk-SK",
        code: "slk",
    },
    InterfaceLanguage {
        name: "slovenski jezik",
        locale: "sl-SL",
        code: "slv",
    },
    InterfaceLanguage {
        name: "српски језик",
        locale: "sr-RS",
        code: "srp",
    },
    InterfaceLanguage {
        name: "Svenska",
        locale: "sv-SE",
        code: "swe",
    },
    InterfaceLanguage {
        name: "தமிழ்",
        locale: "ta-IN",
        code: "tam",
    },
    InterfaceLanguage {
        name: "తెలుగు",
        locale: "te-IN",
        code: "tel",
    },
    InterfaceLanguage {
        name: "Türkçe",
        locale: "tr-TR",
        code: "tur",
    },
    InterfaceLanguage {
        name: "українська мова",
        locale: "uk-UA",
        code: "ukr",
    },
    InterfaceLanguage {
        name: "اُرْدُو",
        locale: "ur-PK",
        code: "urd",
    },
    InterfaceLanguage {
        name: "Tiếng Việt",
        locale: "vi-VN",
        code: "vie",
    },
    InterfaceLanguage {
        name: "中文(中华人民共和国)",
        locale: "zh-CN",
        code: "zho",
    },
    InterfaceLanguage {
        name: "中文(香港特别行政區)",
        locale: "zh-HK",
        code: "zho",
    },
    InterfaceLanguage {
        name: "中文(台灣)",
        locale: "zh-TW",
        code: "zho",
    },
];

fn legacy_language_code(value: &str) -> &str {
    match value {
        "ar" => "ara",
        "be" => "bel",
        "bg" => "bul",
        "bn" => "ben",
        "ca" => "cat",
        "cs" | "cze" => "ces",
        "da" => "dan",
        "de" | "ger" => "deu",
        "el" | "gre" => "ell",
        "en" => "eng",
        "eo" => "epo",
        "es" => "spa",
        "et" => "est",
        "eu" | "baq" => "eus",
        "fa" | "per" => "fas",
        "fi" => "fin",
        "fr" | "fre" => "fra",
        "he" => "heb",
        "hi" => "hin",
        "hr" | "scr" => "hrv",
        "hu" => "hun",
        "id" => "ind",
        "it" => "ita",
        "ja" => "jpn",
        "ko" => "kor",
        "lt" => "lit",
        "mk" | "mac" => "mkd",
        "my" | "bur" => "mya",
        "nb" => "nob",
        "ne" => "nep",
        "nl" | "dut" => "nld",
        "nn" => "nno",
        "pa" => "pan",
        "pl" => "pol",
        "pt" => "por",
        "ro" | "rum" => "ron",
        "ru" => "rus",
        "sk" | "slo" => "slk",
        "sl" => "slv",
        "sr" | "scc" => "srp",
        "sv" => "swe",
        "ta" => "tam",
        "te" => "tel",
        "tr" => "tur",
        "uk" => "ukr",
        "ur" => "urd",
        "vi" => "vie",
        "zh" | "chi" => "zho",
        _ => value,
    }
}

fn find_interface_language(value: &str) -> Option<&'static InterfaceLanguage> {
    let value = value.trim();
    INTERFACE_LANGUAGES
        .iter()
        .find(|language| {
            language.name == value
                || language.locale.eq_ignore_ascii_case(value)
                || language.code.eq_ignore_ascii_case(value)
        })
        .or_else(|| {
            let normalized = value.to_ascii_lowercase();
            let code = legacy_language_code(&normalized);
            INTERFACE_LANGUAGES
                .iter()
                .find(|language| language.code == code)
        })
}

fn interface_language_code(value: &str) -> String {
    find_interface_language(value)
        .map(|language| language.locale)
        .unwrap_or_else(|| value.trim())
        .to_owned()
}

fn language_code(value: &str) -> String {
    find_interface_language(value)
        .map(|language| language.code)
        .unwrap_or_else(|| value.trim())
        .to_owned()
}

fn language_display(value: &str) -> String {
    find_interface_language(value)
        .map(|language| language.name)
        .unwrap_or(value)
        .to_owned()
}

#[must_use]
pub fn map_interface_language_to_locale(value: &str) -> &'static str {
    find_interface_language(value)
        .map(|language| language.locale)
        .unwrap_or("en-US")
}

/// Returns ordered interface language display names with the host locale promoted first.
#[must_use]
pub fn interface_language_options() -> Vec<String> {
    let preferred_locale = sys_locale::get_locale()
        .map(|locale| locale.replace('_', "-"))
        .and_then(|locale| {
            INTERFACE_LANGUAGES
                .iter()
                .find(|language| language.locale.eq_ignore_ascii_case(&locale))
                .or_else(|| {
                    let language_code = locale.get(..2)?;
                    INTERFACE_LANGUAGES.iter().find(|language| {
                        language
                            .locale
                            .get(..2)
                            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(language_code))
                    })
                })
        })
        .map(|language| language.locale)
        .unwrap_or("en-US");

    let mut languages = INTERFACE_LANGUAGES.iter().collect::<Vec<_>>();
    languages.sort_by_key(|language| language.name.to_lowercase());
    if let Some(index) = languages
        .iter()
        .position(|language| language.locale == preferred_locale)
    {
        let preferred = languages.remove(index);
        languages.insert(0, preferred);
    }

    languages
        .into_iter()
        .map(|language| language.name.to_owned())
        .collect()
}

#[must_use]
pub fn format_cache_size(bytes: f64) -> String {
    if bytes <= 0.0 {
        "No Caching".to_owned()
    } else if bytes >= 1024.0 * 1024.0 * 1024.0 * 1024.0 {
        "Infinite".to_owned()
    } else {
        let gb = bytes / 1024.0 / 1024.0 / 1024.0;
        format!("{gb:.1} GB")
    }
}

/// Formats an [`RgbaColor`] as `#RRGGBBAA`.
#[must_use]
pub fn color_to_hex(color: RgbaColor) -> String {
    format!(
        "#{:02X}{:02X}{:02X}{:02X}",
        color.r, color.g, color.b, color.a
    )
}

fn update_streaming_server_settings(
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    update: impl FnOnce(&mut StreamingServerSettings),
) {
    let Ok(model) = runtime.model() else {
        return;
    };
    let Loadable::Ready(mut settings) = model.streaming_server.settings.clone() else {
        return;
    };
    drop(model);
    update(&mut settings);
    runtime.dispatch(RuntimeAction {
        field: Some(AppModelField::StreamingServer),
        action: Action::StreamingServer(ActionStreamingServer::UpdateSettings(settings)),
    });
}

/// Controller managing user profile settings, streaming server settings, and Omniphony configuration.
#[derive(Clone)]
pub struct SettingsController {
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    ui: UiHandle,
    config: AppConfig,
    connector: Arc<AppServerConnector>,
    playback: Option<Arc<dyn PlaybackSettingsPort>>,
    omniphony_settings: Arc<Mutex<StoredOmniphonyAudioSettings>>,
    omniphony_decoder_available: bool,
}

impl SettingsController {
    /// Creates a new [`SettingsController`] and spawns initial async settings synchronization.
    #[must_use]
    pub fn new(
        runtime: Arc<Runtime<DesktopEnv, AppModel>>,
        config: AppConfig,
        ui: UiHandle,
        playback: Option<Arc<dyn PlaybackSettingsPort>>,
    ) -> (Self, SettingsBootstrapView) {
        let omniphony_decoder_available = playback
            .as_ref()
            .is_some_and(|bridge| bridge.omniphony_decoder_available());
        let default_omniphony_settings = StoredOmniphonyAudioSettings::default();
        let omniphony_settings = Arc::new(Mutex::new(default_omniphony_settings.clone()));
        if let Some(bridge) = playback.as_ref() {
            bridge.configure_omniphony_audio(default_omniphony_settings.clone().into());
        }

        let initial_spatial_audio_mode = runtime
            .model()
            .ok()
            .filter(|model| model.ctx.profile.settings.surround_sound)
            .map_or(SpatialAudioMode::Disabled, |_| {
                SpatialAudioMode::SurroundMatrix
            });
        if let Some(bridge) = playback.as_ref() {
            bridge.set_spatial_audio_mode(initial_spatial_audio_mode);
        }

        let server_url = runtime
            .model()
            .ok()
            .map(|model| model.ctx.profile.settings.streaming_server_url.to_string())
            .unwrap_or_else(|| config.server_url.clone());
        let connector = Arc::new(AppServerConnector::new(server_url));

        let bootstrap = SettingsBootstrapView {
            interface_language_options: interface_language_options(),
            thumbnail_previews_enabled: config.thumbnail_previews_enabled,
            omniphony_audio_available: omniphony_decoder_available,
            spatial_audio_mode_label: spatial_audio_mode_label(initial_spatial_audio_mode)
                .to_owned(),
            spatial_audio_status: "Checking spatial audio support…".to_owned(),
            omniphony_audio: (&default_omniphony_settings).into(),
        };

        let controller = Self {
            runtime,
            ui,
            config,
            connector,
            playback,
            omniphony_settings,
            omniphony_decoder_available,
        };
        controller
            .ui
            .emit(UiEvent::SettingsBootstrapped(bootstrap.clone()));
        controller.spawn_initial_sync(initial_spatial_audio_mode);

        (controller, bootstrap)
    }

    fn spawn_initial_sync(&self, initial_spatial_audio_mode: SpatialAudioMode) {
        {
            let ui = self.ui.clone();
            let playback = self.playback.clone();
            let omniphony_settings = Arc::clone(&self.omniphony_settings);
            tokio::spawn(async move {
                let stored = match crate::db::get_setting(SPATIAL_AUDIO_MODE_SETTING).await {
                    Ok(value) => value,
                    Err(error) => {
                        tracing::warn!(%error, "could not load spatial audio preference");
                        None
                    }
                };
                let mode = stored
                    .as_deref()
                    .and_then(spatial_audio_mode_from_value)
                    .unwrap_or(initial_spatial_audio_mode);
                if stored.is_none()
                    && let Err(error) = crate::db::set_setting(
                        SPATIAL_AUDIO_MODE_SETTING,
                        spatial_audio_mode_id(mode),
                    )
                    .await
                {
                    tracing::warn!(%error, "could not initialize spatial audio preference");
                }
                let stored_omniphony = match crate::db::get_setting(OMNIPHONY_AUDIO_SETTING).await {
                    Ok(Some(value)) => {
                        match serde_json::from_str::<StoredOmniphonyAudioSettings>(&value) {
                            Ok(settings) => settings.sanitize(),
                            Err(error) => {
                                tracing::warn!(%error, "could not parse Omniphony audio settings");
                                StoredOmniphonyAudioSettings::default()
                            }
                        }
                    }
                    Ok(None) => StoredOmniphonyAudioSettings::default(),
                    Err(error) => {
                        tracing::warn!(%error, "could not load Omniphony audio settings");
                        StoredOmniphonyAudioSettings::default()
                    }
                };
                *omniphony_settings
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = stored_omniphony.clone();
                if let Some(bridge) = playback.as_ref() {
                    bridge.configure_omniphony_audio(stored_omniphony.clone().into());
                    bridge.set_spatial_audio_mode(mode);
                }
                ui.emit(UiEvent::SpatialAudioSettingsUpdated {
                    mode_label: spatial_audio_mode_label(mode).to_owned(),
                    omniphony: (&stored_omniphony).into(),
                });
            });
        }

        {
            let conn = Arc::clone(&self.connector);
            let ui = self.ui.clone();
            tokio::spawn(async move {
                let db_settings = crate::db::get_settings(&[
                    "seeding_enabled",
                    "bt_enable_dht",
                    "bt_enable_pex",
                    "bt_enable_lsd",
                ])
                .await
                .unwrap_or_default();
                let db_seeding = db_settings
                    .get("seeding_enabled")
                    .map(|value| value == "true");
                let db_dht = db_settings
                    .get("bt_enable_dht")
                    .map(|value| value == "true");
                let db_pex = db_settings
                    .get("bt_enable_pex")
                    .map(|value| value == "true");
                let db_lsd = db_settings
                    .get("bt_enable_lsd")
                    .map(|value| value == "true");

                if let Ok(snapshot) = conn.get_settings_snapshot().await {
                    let mut settings = snapshot.settings;
                    let server_version = snapshot.server_version;
                    let mut dirty = false;
                    let seeding_value = settings.seeding_enabled.to_string();
                    let dht_value = settings.bt_enable_dht.to_string();
                    let pex_value = settings.bt_enable_pex.to_string();
                    let lsd_value = settings.bt_enable_lsd.to_string();
                    let mut missing_settings = Vec::with_capacity(4);
                    if let Some(seeding) = db_seeding {
                        if settings.seeding_enabled != seeding {
                            settings.seeding_enabled = seeding;
                            dirty = true;
                        }
                    } else {
                        missing_settings.push(("seeding_enabled", seeding_value.as_str()));
                    }

                    if let Some(dht) = db_dht {
                        if settings.bt_enable_dht != dht {
                            settings.bt_enable_dht = dht;
                            dirty = true;
                        }
                    } else {
                        missing_settings.push(("bt_enable_dht", dht_value.as_str()));
                    }

                    if let Some(pex) = db_pex {
                        if settings.bt_enable_pex != pex {
                            settings.bt_enable_pex = pex;
                            dirty = true;
                        }
                    } else {
                        missing_settings.push(("bt_enable_pex", pex_value.as_str()));
                    }

                    if let Some(lsd) = db_lsd {
                        if settings.bt_enable_lsd != lsd {
                            settings.bt_enable_lsd = lsd;
                            dirty = true;
                        }
                    } else {
                        missing_settings.push(("bt_enable_lsd", lsd_value.as_str()));
                    }

                    if !missing_settings.is_empty() {
                        let _ = crate::db::set_settings(&missing_settings).await;
                    }

                    if dirty {
                        let _ = conn.apply_settings(settings.clone()).await;
                        let _ = crate::db::insert_log(
                            "INFO",
                            "Streaming settings synchronized from Turso DB.",
                        )
                        .await;
                    }

                    let torrent_profile = if settings.bt_max_connections >= 200 {
                        "Ultra Fast"
                    } else if settings.bt_max_connections >= 100 {
                        "Fast"
                    } else {
                        "Default"
                    };

                    ui.emit(UiEvent::StreamingServerConfigUpdated {
                        cache_size: format_cache_size(settings.cache_size),
                        seeding: settings.seeding_enabled,
                        dht: settings.bt_enable_dht,
                        pex: settings.bt_enable_pex,
                        lsd: settings.bt_enable_lsd,
                        server_version,
                        torrent_profile: torrent_profile.to_owned(),
                    });
                }
            });
        }
    }

    fn apply_omniphony_settings(&self, settings: StoredOmniphonyAudioSettings) {
        self.ui.emit(UiEvent::SpatialAudioSettingsUpdated {
            mode_label: String::new(),
            omniphony: (&settings).into(),
        });
        self.ui.emit(UiEvent::SpatialAudioStatus(
            "Applying Omniphony settings…".to_owned(),
        ));
        if let Some(bridge) = self.playback.as_ref() {
            bridge.configure_omniphony_audio(settings.clone().into());
        }
        tokio::spawn(async move {
            let serialized = match serde_json::to_string(&settings) {
                Ok(serialized) => serialized,
                Err(error) => {
                    tracing::warn!(%error, "could not serialize Omniphony audio settings");
                    return;
                }
            };
            if let Err(error) = crate::db::set_setting(OMNIPHONY_AUDIO_SETTING, &serialized).await {
                tracing::warn!(%error, "could not persist Omniphony audio settings");
            }
        });
    }

    pub fn apply_cache_settings(&self, val_gb: f32) {
        let conn = Arc::clone(&self.connector);
        let ui = self.ui.clone();
        tokio::spawn(async move {
            if let Ok(mut settings) = conn.get_settings().await {
                let bytes = if val_gb >= 50.0 {
                    10.0 * 1024.0 * 1024.0 * 1024.0 * 1024.0
                } else if val_gb <= 0.0 {
                    0.0
                } else {
                    f64::from(val_gb) * 1024.0 * 1024.0 * 1024.0
                };
                settings.cache_size = bytes;
                if conn.apply_settings(settings).await.is_ok() {
                    let cache_size_str = format_cache_size(bytes);
                    let _ = crate::db::insert_log(
                        "INFO",
                        &format!("Cache size adjusted to: {cache_size_str}"),
                    )
                    .await;
                    ui.emit(UiEvent::TorrentCacheSize(cache_size_str));
                }
            }
        });
    }

    pub fn change_interface_language(&self, lang: &str) {
        let rt = Arc::clone(&self.runtime);
        let lang = interface_language_code(lang);
        let locale = map_interface_language_to_locale(&lang);
        self.ui.emit(UiEvent::SetLocale(locale.to_owned()));
        tokio::spawn(async move {
            let _ = crate::db::set_setting("interface_language", &lang).await;
            let _ =
                crate::db::insert_log("INFO", &format!("Interface language changed to: {lang}"))
                    .await;
            if let Ok(model) = rt.model() {
                let mut settings = model.ctx.profile.settings.clone();
                settings.interface_language = lang;
                drop(model);
                rt.dispatch(RuntimeAction {
                    field: None,
                    action: Action::Ctx(ActionCtx::UpdateSettings(settings)),
                });
            }
        });
    }

    pub fn change_subtitles_language(&self, lang: &str) {
        let rt = Arc::clone(&self.runtime);
        let lang = language_code(lang);
        tokio::spawn(async move {
            let _ = crate::db::set_setting("subtitles_language", &lang).await;
            let _ =
                crate::db::insert_log("INFO", &format!("Subtitles language changed to: {lang}"))
                    .await;
            if let Ok(model) = rt.model() {
                let mut settings = model.ctx.profile.settings.clone();
                settings.subtitles_language = Some(lang);
                drop(model);
                rt.dispatch(RuntimeAction {
                    field: None,
                    action: Action::Ctx(ActionCtx::UpdateSettings(settings)),
                });
            }
        });
    }

    pub fn change_torrent_profile(&self, profile: &str) {
        let conn = Arc::clone(&self.connector);
        let profile = profile.to_owned();
        tokio::spawn(async move {
            if let Ok(mut settings) = conn.get_settings().await {
                if profile == "default" {
                    settings.bt_max_connections = 35;
                } else if profile == "fast" {
                    settings.bt_max_connections = 100;
                } else if profile == "ultrafast" {
                    settings.bt_max_connections = 200;
                }
                let _ = crate::db::set_setting("torrent_profile", &profile).await;
                let _ = crate::db::insert_log(
                    "INFO",
                    &format!("Torrent connections profile set to: {profile}"),
                )
                .await;
                let _ = conn.apply_settings(settings).await;
            }
        });
    }

    pub fn clear_search_history(&self) {
        let rt = Arc::clone(&self.runtime);
        tokio::spawn(async move {
            let _ = crate::db::insert_log("INFO", "Search history cleared.").await;
            rt.dispatch(RuntimeAction {
                field: None,
                action: Action::Ctx(ActionCtx::ClearSearchHistory),
            });
        });
    }

    pub fn shutdown_server(&self) {
        tracing::info!("Closing the app and streaming server...");
        self.ui.quit();
    }

    pub fn change_hardware_acceleration(&self, enabled: bool) {
        let mut cfg = self.config.clone();
        cfg.hardware_acceleration = enabled;
        crate::config::save_config(&cfg);
        let rt = Arc::clone(&self.runtime);
        tokio::spawn(async move {
            let _ = crate::db::set_setting("hardware_acceleration", &enabled.to_string()).await;
            let _ =
                crate::db::insert_log("INFO", &format!("Hardware acceleration toggle: {enabled}"))
                    .await;
            if let Ok(model) = rt.model() {
                let mut settings = model.ctx.profile.settings.clone();
                settings.hardware_decoding = enabled;
                drop(model);
                rt.dispatch(RuntimeAction {
                    field: None,
                    action: Action::Ctx(ActionCtx::UpdateSettings(settings)),
                });
            }
        });
        tracing::info!(
            "Hardware acceleration toggled to: {}. Restart required.",
            enabled
        );
    }

    pub fn change_thumbnail_previews(&self, enabled: bool) {
        let mut config = crate::config::load_config();
        config.thumbnail_previews_enabled = enabled;
        crate::config::save_config(&config);
        if let Some(bridge) = self.playback.as_ref() {
            bridge.set_thumbnail_previews_enabled(enabled);
        }
        tracing::info!(enabled, "timeline thumbnail preview preference changed");
    }

    pub fn export_data(&self) {
        let authenticated = self
            .runtime
            .model()
            .ok()
            .is_some_and(|model| model.ctx.profile.auth.is_some());
        if !authenticated {
            self.ui.emit(UiEvent::DataExportSynced(DataExportSyncView {
                loading: false,
                state: Some(1),
                detail: Some(String::new()),
            }));
            return;
        }
        self.ui.emit(UiEvent::DataExportSynced(DataExportSyncView {
            loading: true,
            state: Some(2),
            detail: Some(String::new()),
        }));
        self.runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::DataExport),
            action: Action::Load(ActionLoad::DataExport),
        });
    }

    pub fn change_binge_watching(&self, value: bool) {
        update_profile_settings(&self.runtime, |settings| settings.binge_watching = value);
    }

    pub fn change_discord_rpc_enabled(&self, value: bool) {
        update_profile_settings(&self.runtime, |settings| {
            settings.discord_rpc_enabled = value;
        });
    }

    pub fn change_tidb_api_key(&self, value: &str) {
        if value == "••••••••••••" {
            return;
        }
        let value = value.to_owned();
        let ui = self.ui.clone();
        tokio::spawn(async move {
            if let Err(error) = crate::secure_settings::set_tidb_api_key(&value).await {
                ui.emit(UiEvent::ErrorMessage(error.to_string()));
            }
        });
    }

    pub fn change_tidb_show_intro(&self, value: bool) {
        let mut cfg = crate::config::load_config();
        cfg.tidb_show_intro = value;
        crate::config::save_config(&cfg);
    }

    pub fn change_tidb_show_recap(&self, value: bool) {
        let mut cfg = crate::config::load_config();
        cfg.tidb_show_recap = value;
        crate::config::save_config(&cfg);
    }

    pub fn change_tidb_show_credits(&self, value: bool) {
        let mut cfg = crate::config::load_config();
        cfg.tidb_show_credits = value;
        crate::config::save_config(&cfg);
    }

    pub fn change_tidb_show_preview(&self, value: bool) {
        let mut cfg = crate::config::load_config();
        cfg.tidb_show_preview = value;
        crate::config::save_config(&cfg);
    }

    pub fn change_hide_spoilers(&self, value: bool) {
        update_profile_settings(&self.runtime, |settings| settings.hide_spoilers = value);
    }

    pub fn change_gamepad_support(&self, value: bool) {
        update_profile_settings(&self.runtime, |settings| settings.gamepad_support = value);
    }

    pub fn change_play_in_background(&self, value: bool) {
        update_profile_settings(&self.runtime, |settings| {
            settings.play_in_background = value
        });
    }

    pub fn change_subtitles_auto_select(&self, value: bool) {
        update_profile_settings(&self.runtime, |settings| {
            settings.subtitles_auto_select = value;
        });
    }

    pub fn change_subtitles_font(&self, value: &str) {
        let value = value.trim().to_owned();
        if !value.is_empty() {
            update_profile_settings(&self.runtime, |settings| settings.subtitles_font = value);
        }
    }

    pub fn change_subtitles_size(&self, value: &str) {
        if let Ok(value) = value.trim().parse::<u8>() {
            let value = value.clamp(50, 200);
            update_profile_settings(&self.runtime, |settings| settings.subtitles_size = value);
        }
    }

    pub fn change_subtitles_bold(&self, value: bool) {
        update_profile_settings(&self.runtime, |settings| settings.subtitles_bold = value);
    }

    pub fn change_subtitles_offset(&self, value: &str) {
        if let Ok(value) = value.trim().parse::<u8>() {
            let value = value.min(100);
            update_profile_settings(&self.runtime, |settings| settings.subtitles_offset = value);
        }
    }

    pub fn change_seek_duration(&self, value: &str) {
        if let Ok(seconds) = value.trim().parse::<u32>() {
            let milliseconds = seconds.clamp(1, 120).saturating_mul(1_000);
            update_profile_settings(&self.runtime, |settings| {
                settings.seek_time_duration = milliseconds;
            });
        }
    }

    pub fn change_seek_short_duration(&self, value: &str) {
        if let Ok(seconds) = value.trim().parse::<u32>() {
            let milliseconds = seconds.clamp(1, 120).saturating_mul(1_000);
            update_profile_settings(&self.runtime, |settings| {
                settings.seek_short_time_duration = milliseconds;
            });
        }
    }

    pub fn change_next_video_popup_duration(&self, value: &str) {
        if let Ok(seconds) = value.trim().parse::<u32>() {
            let milliseconds = seconds.min(300).saturating_mul(1_000);
            update_profile_settings(&self.runtime, |settings| {
                settings.next_video_notification_duration = milliseconds;
            });
        }
    }

    pub fn change_external_player(&self, value: &str) {
        let value = value.trim().to_owned();
        update_profile_settings(&self.runtime, |settings| {
            settings.player_type = (!value.is_empty()
                && !value.eq_ignore_ascii_case("built-in player"))
            .then_some(value);
        });
    }

    pub fn change_audio_language(&self, value: &str) {
        let value = value.trim().to_owned();
        update_profile_settings(&self.runtime, |settings| {
            settings.audio_language = (!value.is_empty()).then(|| language_code(&value));
        });
    }

    pub fn change_spatial_audio_mode(&self, value: &str) {
        let Some(mode) = spatial_audio_mode_from_value(value) else {
            return;
        };
        if mode == SpatialAudioMode::OmniphonySpatial && !self.omniphony_decoder_available {
            self.ui.emit(UiEvent::SpatialAudioStatus(
                "Omniphony 3D requires the patched libmpv runtime".to_owned(),
            ));
            return;
        }
        update_profile_settings(&self.runtime, |settings| {
            settings.surround_sound = mode == SpatialAudioMode::SurroundMatrix;
        });
        if let Some(bridge) = self.playback.as_ref() {
            bridge.set_spatial_audio_mode(mode);
        }
        self.ui.emit(UiEvent::SpatialAudioStatus(
            "Applying spatial audio mode…".to_owned(),
        ));
        tokio::spawn(async move {
            if let Err(error) =
                crate::db::set_setting(SPATIAL_AUDIO_MODE_SETTING, spatial_audio_mode_id(mode))
                    .await
            {
                tracing::warn!(%error, "could not persist spatial audio preference");
            }
        });
    }

    pub fn change_omniphony_string(&self, key: &str, value: &str) {
        let settings = mutate_omniphony_settings(&self.omniphony_settings, |settings| {
            change_omniphony_string(settings, key, value);
        });
        self.apply_omniphony_settings(settings);
    }

    pub fn change_omniphony_number(&self, key: &str, value: f32) {
        let settings = mutate_omniphony_settings(&self.omniphony_settings, |settings| {
            change_omniphony_number(settings, key, value);
        });
        self.apply_omniphony_settings(settings);
    }

    pub fn change_omniphony_bool(&self, key: &str, value: bool) {
        let settings = mutate_omniphony_settings(&self.omniphony_settings, |settings| {
            change_omniphony_bool(settings, key, value);
        });
        self.apply_omniphony_settings(settings);
    }

    pub fn recenter_omniphony_head(&self) {
        if let Some(bridge) = self.playback.as_ref() {
            bridge.recenter_omniphony_head();
        }
    }

    pub fn change_ass_subtitles_styling(&self, value: bool) {
        update_profile_settings(&self.runtime, |settings| {
            settings.ass_subtitles_styling = value;
        });
    }

    pub fn change_subtitles_text_color(&self, color: RgbaColor) {
        update_profile_settings(&self.runtime, |settings| {
            settings.subtitles_text_color = color_to_hex(color);
        });
    }

    pub fn change_subtitles_background_color(&self, color: RgbaColor) {
        update_profile_settings(&self.runtime, |settings| {
            settings.subtitles_background_color = color_to_hex(color);
        });
    }

    pub fn change_subtitles_outline_color(&self, color: RgbaColor) {
        update_profile_settings(&self.runtime, |settings| {
            settings.subtitles_outline_color = color_to_hex(color);
        });
    }

    pub fn toggle_trakt(&self) {
        let trakt_state = self.runtime.model().ok().and_then(|model| {
            let user_id = model.ctx.profile.auth.as_ref()?.user.id.0.clone();
            Some((model.ctx.profile.has_trakt::<DesktopEnv>(), user_id))
        });
        let Some((has_trakt, user_id)) = trakt_state else {
            return;
        };
        if has_trakt {
            self.runtime.dispatch(RuntimeAction {
                field: Some(AppModelField::Ctx),
                action: Action::Ctx(ActionCtx::LogoutTrakt),
            });
        } else if let Err(error) = open::that(format!("https://www.strem.io/trakt/auth/{user_id}"))
        {
            tracing::warn!(%error, "failed to open Trakt authentication");
        }
    }

    pub fn add_streaming_server_url(&self, value: &str) {
        if let Ok(url) = url::Url::parse(value.trim()) {
            self.runtime.dispatch(RuntimeAction {
                field: Some(AppModelField::Ctx),
                action: Action::Ctx(ActionCtx::AddServerUrl(url)),
            });
        }
    }

    pub fn delete_streaming_server_url(&self, value: &str) {
        if let Ok(url) = url::Url::parse(value.trim()) {
            self.runtime.dispatch(RuntimeAction {
                field: Some(AppModelField::Ctx),
                action: Action::Ctx(ActionCtx::DeleteServerUrl(url)),
            });
        }
    }

    pub fn copy_remote_url(&self, value: &str) {
        if let Err(error) =
            arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(value.to_owned()))
        {
            tracing::warn!(%error, "failed to copy remote access URL");
        }
    }

    pub fn change_streaming_https_endpoint(&self, value: &str) {
        let value = value.trim().to_owned();
        update_streaming_server_settings(&self.runtime, |settings| {
            settings.remote_https =
                (!value.is_empty() && !value.eq_ignore_ascii_case("disabled")).then_some(value);
        });
    }

    pub fn change_streaming_transcode_profile(&self, value: &str) {
        let value = value.trim().to_owned();
        update_streaming_server_settings(&self.runtime, |settings| {
            settings.transcode_profile =
                (!value.is_empty() && !value.eq_ignore_ascii_case("disabled")).then_some(value);
        });
    }

    pub fn change_pause_on_minimize(&self, value: bool) {
        update_profile_settings(&self.runtime, |settings| settings.pause_on_minimize = value);
    }

    pub fn change_quit_on_close(&self, value: bool) {
        update_profile_settings(&self.runtime, |settings| settings.quit_on_close = value);
    }

    pub fn change_seeding_enabled(&self, enabled: bool) {
        let conn = Arc::clone(&self.connector);
        tokio::spawn(async move {
            let _ = crate::db::set_setting("seeding_enabled", &enabled.to_string()).await;
            let _ =
                crate::db::insert_log("INFO", &format!("Torrent seeding changed to: {enabled}"))
                    .await;
            if let Ok(mut settings) = conn.get_settings().await {
                settings.seeding_enabled = enabled;
                let _ = conn.apply_settings(settings).await;
            }
        });
    }

    pub fn change_dht_enabled(&self, enabled: bool) {
        let conn = Arc::clone(&self.connector);
        tokio::spawn(async move {
            let _ = crate::db::set_setting("bt_enable_dht", &enabled.to_string()).await;
            let _ =
                crate::db::insert_log("INFO", &format!("DHT network changed to: {enabled}")).await;
            if let Ok(mut settings) = conn.get_settings().await {
                settings.bt_enable_dht = enabled;
                let _ = conn.apply_settings(settings).await;
            }
        });
    }

    pub fn change_pex_enabled(&self, enabled: bool) {
        let conn = Arc::clone(&self.connector);
        tokio::spawn(async move {
            let _ = crate::db::set_setting("bt_enable_pex", &enabled.to_string()).await;
            let _ =
                crate::db::insert_log("INFO", &format!("PEX network changed to: {enabled}")).await;
            if let Ok(mut settings) = conn.get_settings().await {
                settings.bt_enable_pex = enabled;
                let _ = conn.apply_settings(settings).await;
            }
        });
    }

    pub fn change_lsd_enabled(&self, enabled: bool) {
        let conn = Arc::clone(&self.connector);
        tokio::spawn(async move {
            let _ = crate::db::set_setting("bt_enable_lsd", &enabled.to_string()).await;
            let _ =
                crate::db::insert_log("INFO", &format!("LSD network changed to: {enabled}")).await;
            if let Ok(mut settings) = conn.get_settings().await {
                settings.bt_enable_lsd = enabled;
                let _ = conn.apply_settings(settings).await;
            }
        });
    }

    pub fn refresh_logs(&self) {
        let conn = Arc::clone(&self.connector);
        let ui = self.ui.clone();
        tokio::spawn(async move {
            let mut logs_combined = String::new();

            if let Ok(db_logs) = crate::db::get_logs(100).await {
                logs_combined.push_str("--- Local Application Logs (Turso DB) ---\n");
                for line in db_logs.iter().rev() {
                    logs_combined.push_str(line);
                    logs_combined.push('\n');
                }
                logs_combined.push('\n');
            }

            if let Ok(logs) = conn.get_logs().await {
                let content = logs
                    .current_human_log
                    .unwrap_or_else(|| "No engine logs available.".to_owned());
                logs_combined.push_str("--- Streaming Server Engine Logs ---\n");
                logs_combined.push_str(&content);
            } else {
                logs_combined.push_str(
                    "--- Streaming Server Engine Logs ---\nFailed to retrieve engine logs.",
                );
            }

            ui.emit(UiEvent::StreamingLogsText(logs_combined));
        });
    }

    pub fn open_logs_folder(&self) {
        let conn = Arc::clone(&self.connector);
        tokio::spawn(async move {
            if let Ok(logs) = conn.get_logs().await {
                let path = logs.log_dir;
                #[cfg(target_os = "windows")]
                {
                    let _ = std::process::Command::new("explorer").arg(&path).spawn();
                }
                #[cfg(not(target_os = "windows"))]
                {
                    let _ = std::process::Command::new("xdg-open").arg(&path).spawn();
                }
            }
        });
    }
}

/// Projects profile + streaming server settings into a UI-agnostic [`SettingsSyncView`].
#[must_use]
pub fn build_sync(
    settings: &ProfileSettings,
    user_id: &str,
    trakt_authenticated: bool,
    server_urls: &ServerUrlsBucket,
    streaming_settings: Option<&StreamingServerSettings>,
) -> SettingsSyncView {
    let locale = map_interface_language_to_locale(&settings.interface_language).to_owned();
    let mut urls = server_urls
        .items
        .keys()
        .map(url::Url::to_string)
        .collect::<Vec<_>>();
    urls.sort_unstable();

    SettingsSyncView {
        locale,
        interface_language: language_display(&settings.interface_language),
        subtitles_language: settings
            .subtitles_language
            .as_deref()
            .map(language_display)
            .unwrap_or_else(|| "English".to_owned()),
        hardware_acceleration: settings.hardware_decoding,
        binge_watching: settings.binge_watching,
        discord_rpc_enabled: settings.discord_rpc_enabled,
        hide_spoilers: settings.hide_spoilers,
        gamepad_support: settings.gamepad_support,
        play_in_background: settings.play_in_background,
        subtitles_auto_select: settings.subtitles_auto_select,
        subtitles_font: settings.subtitles_font.clone(),
        subtitles_size: settings.subtitles_size.to_string(),
        subtitles_bold: settings.subtitles_bold,
        subtitles_offset: settings.subtitles_offset.to_string(),
        seek_duration: (settings.seek_time_duration / 1_000).to_string(),
        seek_short_duration: (settings.seek_short_time_duration / 1_000).to_string(),
        next_video_popup_duration: (settings.next_video_notification_duration / 1_000).to_string(),
        external_player: settings.player_type.clone().unwrap_or_default(),
        audio_language: settings
            .audio_language
            .as_deref()
            .map(language_display)
            .unwrap_or_else(|| "English".to_owned()),
        ass_subtitles_styling: settings.ass_subtitles_styling,
        subtitles_text_color: parse_rgba_hex(&settings.subtitles_text_color),
        subtitles_background_color: parse_rgba_hex(&settings.subtitles_background_color),
        subtitles_outline_color: parse_rgba_hex(&settings.subtitles_outline_color),
        user_id: user_id.to_owned(),
        trakt_authenticated,
        streaming_server_urls: urls,
        streaming_https_endpoint: streaming_settings
            .map(|ss| ss.remote_https.as_deref().unwrap_or("Disabled").to_owned()),
        streaming_transcode_profile: streaming_settings.map(|ss| {
            ss.transcode_profile
                .as_deref()
                .unwrap_or("Disabled")
                .to_owned()
        }),
        pause_on_minimize: settings.pause_on_minimize,
        quit_on_close: settings.quit_on_close,
        player_seek_step_seconds: settings.seek_time_duration as f32 / 1_000.0,
        player_subtitle_size_percent: f32::from(settings.subtitles_size),
        player_subtitle_offset_percent: f32::from(settings.subtitles_offset),
    }
}

/// Emits [`UiEvent::SettingsSynced`] via `ui`.
#[tracing::instrument(skip_all)]
pub fn sync(
    ui: &UiHandle,
    settings: &ProfileSettings,
    user_id: &str,
    trakt_authenticated: bool,
    server_urls: &ServerUrlsBucket,
    streaming_settings: Option<&StreamingServerSettings>,
) {
    let _span = tracing::info_span!("apply_ui_settings").entered();
    let view = build_sync(
        settings,
        user_id,
        trakt_authenticated,
        server_urls,
        streaming_settings,
    );
    ui.emit(UiEvent::SettingsSynced(view));
}

/// Builds a [`DataExportSyncView`] and triggers browser export + unload when ready.
#[tracing::instrument(skip_all)]
pub fn build_data_export_sync(
    data_export: &DataExport,
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
) -> DataExportSyncView {
    let _span = tracing::info_span!("apply_data_export_state").entered();
    match data_export.export_url.as_ref().map(|(_, value)| value) {
        None => DataExportSyncView {
            loading: false,
            state: None,
            detail: None,
        },
        Some(Loadable::Loading) => DataExportSyncView {
            loading: true,
            state: Some(2),
            detail: Some(String::new()),
        },
        Some(Loadable::Ready(url)) => {
            let view = match open::that(url.as_str()) {
                Ok(()) => DataExportSyncView {
                    loading: false,
                    state: Some(3),
                    detail: Some(String::new()),
                },
                Err(error) => {
                    tracing::error!(%error, %url, "failed to open data export");
                    DataExportSyncView {
                        loading: false,
                        state: Some(4),
                        detail: Some(url.as_str().to_owned()),
                    }
                }
            };
            runtime.dispatch(RuntimeAction {
                field: Some(AppModelField::DataExport),
                action: Action::Unload,
            });
            view
        }
        Some(Loadable::Err(error)) => DataExportSyncView {
            loading: false,
            state: Some(5),
            detail: Some(format!("{error:?}")),
        },
    }
}

/// Emits [`UiEvent::DataExportSynced`] via `ui`.
pub fn sync_data_export(
    ui: &UiHandle,
    data_export: &DataExport,
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
) {
    ui.emit(UiEvent::DataExportSynced(build_data_export_sync(
        data_export,
        runtime,
    )));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_to_hex_formats_upper_rgba() {
        assert_eq!(
            color_to_hex(RgbaColor {
                r: 0x12,
                g: 0xab,
                b: 0x05,
                a: 0xff,
            }),
            "#12AB05FF"
        );
    }

    #[test]
    fn cache_size_formats_bounds_and_gigabytes() {
        assert_eq!(format_cache_size(0.0), "No Caching");
        assert_eq!(format_cache_size(1024.0_f64.powi(4)), "Infinite");
        assert_eq!(format_cache_size(2.0 * 1024.0_f64.powi(3)), "2.0 GB");
    }

    #[test]
    fn language_lookup_maps_legacy_and_locale_codes() {
        assert_eq!(map_interface_language_to_locale("eng"), "en-US");
        assert_eq!(map_interface_language_to_locale("fr"), "fr-FR");
        assert_eq!(language_display("deu"), "Deutsch");
    }

    #[test]
    fn spatial_audio_mode_parses_known_values() {
        assert_eq!(
            spatial_audio_mode_from_value("Omniphony 3D"),
            Some(SpatialAudioMode::OmniphonySpatial)
        );
        assert_eq!(
            spatial_audio_mode_from_value("binaural-hrtf"),
            Some(SpatialAudioMode::BinauralHrtf)
        );
        assert_eq!(spatial_audio_mode_from_value("unknown"), None);
    }
}
