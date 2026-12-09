//! UI-agnostic keyboard shortcut configuration, parsing, and dispatch rules.

use std::{fs, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::ui::HotkeyItemView;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HotkeyAction {
    ToggleFullscreen,
    TogglePause,
    TemporaryDoubleSpeed,
    SeekBackward,
    SeekBackwardShort,
    SeekForward,
    SeekForwardShort,
    VolumeUp,
    VolumeDown,
    ToggleMute,
    SubtitleSizeDown,
    SubtitleSizeUp,
    SubtitleDelayDown,
    SubtitleDelayUp,
    SpeedDown,
    SpeedUp,
    ToggleSubtitles,
    OpenSubtitles,
    OpenAudio,
    OpenEpisodes,
    OpenSpeed,
    OpenStats,
    NextEpisode,
    TogglePictureInPicture,
    CaptureFrame,
    CloseOverlayOrPlayer,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HotkeyContext {
    Global,
    Player,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HotkeyBehavior {
    Press,
    Hold,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "keyboard modifiers are independent flags in the shortcut serialization format"
)]
pub struct KeyChord {
    pub key: String,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub alt: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default, rename = "meta")]
    pub meta: bool,
}

impl KeyChord {
    #[must_use]
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            ctrl: false,
            alt: false,
            shift: false,
            meta: false,
        }
    }

    #[must_use]
    pub fn shift(key: impl Into<String>) -> Self {
        Self {
            shift: true,
            ..Self::new(key)
        }
    }

    #[must_use]
    pub fn ctrl_shift(key: impl Into<String>) -> Self {
        Self {
            ctrl: true,
            shift: true,
            ..Self::new(key)
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct HotkeyBinding {
    pub action: HotkeyAction,
    pub context: HotkeyContext,
    pub chord: KeyChord,
    pub behavior: HotkeyBehavior,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct HotkeyConfig {
    pub version: u32,
    pub bindings: Vec<HotkeyBinding>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HotkeyValidationError {
    Reserved(KeyChord),
    Conflict {
        context: HotkeyContext,
        chord: KeyChord,
        first: HotkeyAction,
        second: HotkeyAction,
    },
    EmptyKey(HotkeyAction),
}

impl HotkeyConfig {
    pub const VERSION: u32 = 1;

    #[must_use]
    pub fn defaults() -> Self {
        let player = |action, chord| HotkeyBinding {
            action,
            context: HotkeyContext::Player,
            chord,
            behavior: HotkeyBehavior::Press,
        };
        let mut bindings = vec![
            HotkeyBinding {
                action: HotkeyAction::ToggleFullscreen,
                context: HotkeyContext::Global,
                chord: KeyChord::new("f"),
                behavior: HotkeyBehavior::Press,
            },
            player(HotkeyAction::TogglePause, KeyChord::new("k")),
            HotkeyBinding {
                action: HotkeyAction::TemporaryDoubleSpeed,
                context: HotkeyContext::Player,
                chord: KeyChord::new("space"),
                behavior: HotkeyBehavior::Hold,
            },
            player(HotkeyAction::SeekBackward, KeyChord::new("arrow-left")),
            player(
                HotkeyAction::SeekBackwardShort,
                KeyChord::shift("arrow-left"),
            ),
            player(HotkeyAction::SeekForward, KeyChord::new("arrow-right")),
            player(
                HotkeyAction::SeekForwardShort,
                KeyChord::shift("arrow-right"),
            ),
            player(HotkeyAction::VolumeUp, KeyChord::new("arrow-up")),
            player(HotkeyAction::VolumeDown, KeyChord::new("arrow-down")),
            player(HotkeyAction::ToggleMute, KeyChord::new("m")),
            player(HotkeyAction::SubtitleSizeDown, KeyChord::new("-")),
            player(HotkeyAction::SubtitleSizeUp, KeyChord::new("=")),
            player(HotkeyAction::SubtitleDelayDown, KeyChord::new("g")),
            player(HotkeyAction::SubtitleDelayUp, KeyChord::new("h")),
            player(HotkeyAction::SpeedDown, KeyChord::new("[")),
            player(HotkeyAction::SpeedUp, KeyChord::new("]")),
            player(HotkeyAction::ToggleSubtitles, KeyChord::new("c")),
            player(HotkeyAction::OpenSubtitles, KeyChord::new("s")),
            player(HotkeyAction::OpenAudio, KeyChord::new("a")),
            player(HotkeyAction::OpenEpisodes, KeyChord::new("i")),
            player(HotkeyAction::OpenSpeed, KeyChord::new("r")),
            player(HotkeyAction::OpenStats, KeyChord::new("d")),
            player(HotkeyAction::NextEpisode, KeyChord::shift("n")),
            player(HotkeyAction::TogglePictureInPicture, KeyChord::new("p")),
            player(HotkeyAction::CaptureFrame, KeyChord::ctrl_shift("s")),
            player(HotkeyAction::CloseOverlayOrPlayer, KeyChord::new("escape")),
        ];
        bindings.shrink_to_fit();
        Self {
            version: Self::VERSION,
            bindings,
        }
    }

    pub fn validate(&self) -> Result<(), HotkeyValidationError> {
        let mut seen = std::collections::HashMap::new();
        for binding in &self.bindings {
            if binding.chord.key.trim().is_empty() {
                return Err(HotkeyValidationError::EmptyKey(binding.action));
            }
            if is_reserved(&binding.chord) {
                return Err(HotkeyValidationError::Reserved(binding.chord.clone()));
            }
            let key = (binding.context, binding.chord.clone());
            if let Some(first) = seen.insert(key, binding.action) {
                return Err(HotkeyValidationError::Conflict {
                    context: binding.context,
                    chord: binding.chord.clone(),
                    first,
                    second: binding.action,
                });
            }
        }
        Ok(())
    }

    pub fn reset_to_defaults(path: &std::path::Path) -> std::io::Result<Self> {
        let defaults = Self::defaults();
        let encoded = serde_json::to_vec_pretty(&defaults)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        fs::write(path, encoded)?;
        Ok(defaults)
    }

    pub fn rebind(
        &mut self,
        action: HotkeyAction,
        mut chord: KeyChord,
    ) -> Result<(), HotkeyValidationError> {
        chord.key = normalize_config_key(&chord.key);
        let idx = self
            .bindings
            .iter()
            .position(|binding| binding.action == action)
            .ok_or(HotkeyValidationError::EmptyKey(action))?;
        let previous = self.bindings[idx].chord.clone();
        self.bindings[idx].chord = chord;
        if let Err(error) = self.validate() {
            self.bindings[idx].chord = previous;
            return Err(error);
        }
        Ok(())
    }

    #[must_use]
    pub fn to_view_items(&self) -> Vec<HotkeyItemView> {
        self.bindings
            .iter()
            .map(|binding| HotkeyItemView {
                id: action_id(binding.action).to_owned(),
                label: action_label(binding.action).to_owned(),
                context: match binding.context {
                    HotkeyContext::Global => "Global",
                    HotkeyContext::Player => "Player",
                }
                .to_owned(),
                binding: format_chord(&binding.chord),
            })
            .collect()
    }
}

impl std::fmt::Display for HotkeyValidationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Reserved(chord) => write!(
                formatter,
                "{} is reserved by the operating system",
                format_chord(chord)
            ),
            Self::Conflict {
                chord,
                first,
                second,
                ..
            } => write!(
                formatter,
                "{} conflicts between {} and {}",
                format_chord(chord),
                action_label(*first),
                action_label(*second)
            ),
            Self::EmptyKey(action) => {
                write!(formatter, "{} requires a key", action_label(*action))
            }
        }
    }
}

#[must_use]
pub fn is_reserved(chord: &KeyChord) -> bool {
    (chord.alt && chord.key.eq_ignore_ascii_case("f4"))
        || (chord.meta && chord.key.eq_ignore_ascii_case("q"))
        || (chord.ctrl && chord.alt && chord.key.eq_ignore_ascii_case("delete"))
}

#[must_use]
pub fn config_path() -> PathBuf {
    crate::paths::get().root().join("hotkeys.json")
}

#[must_use]
pub fn load_config() -> HotkeyConfig {
    let path = config_path();
    let config = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<HotkeyConfig>(&bytes).ok());
    match config {
        Some(mut config) if config.version == HotkeyConfig::VERSION => {
            for binding in &mut config.bindings {
                binding.chord.key = normalize_config_key(&binding.chord.key);
            }
            if config.validate().is_ok() {
                config
            } else {
                tracing::warn!(path = %path.display(), "invalid hotkey configuration; using defaults");
                HotkeyConfig::defaults()
            }
        }
        Some(_) => {
            tracing::warn!(path = %path.display(), "invalid hotkey configuration; using defaults");
            HotkeyConfig::defaults()
        }
        None => HotkeyConfig::defaults(),
    }
}

pub fn save_config(config: &HotkeyConfig) -> std::io::Result<()> {
    let encoded = serde_json::to_vec_pretty(config)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    fs::write(config_path(), encoded)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlayerMenuState {
    Open,
    Closed,
}

#[must_use]
pub fn should_dispatch(binding: &HotkeyBinding, player_menu_state: PlayerMenuState) -> bool {
    player_menu_state == PlayerMenuState::Closed
        || binding.context != HotkeyContext::Player
        || binding.action == HotkeyAction::CloseOverlayOrPlayer
}

#[must_use]
pub fn repeats_while_held(action: HotkeyAction) -> bool {
    matches!(
        action,
        HotkeyAction::SeekBackward
            | HotkeyAction::SeekBackwardShort
            | HotkeyAction::SeekForward
            | HotkeyAction::SeekForwardShort
            | HotkeyAction::VolumeUp
            | HotkeyAction::VolumeDown
            | HotkeyAction::SubtitleSizeDown
            | HotkeyAction::SubtitleSizeUp
            | HotkeyAction::SubtitleDelayDown
            | HotkeyAction::SubtitleDelayUp
            | HotkeyAction::SpeedDown
            | HotkeyAction::SpeedUp
    )
}

pub fn parse_chord(value: &str, action: HotkeyAction) -> Result<KeyChord, HotkeyValidationError> {
    let mut chord = KeyChord::new("");
    for part in value
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => chord.ctrl = true,
            "alt" | "option" => chord.alt = true,
            "shift" => chord.shift = true,
            "meta" | "cmd" | "command" | "super" | "win" => chord.meta = true,
            key if chord.key.is_empty() => chord.key = normalize_config_key(key),
            _ => return Err(HotkeyValidationError::EmptyKey(action)),
        }
    }
    if chord.key.is_empty() {
        return Err(HotkeyValidationError::EmptyKey(action));
    }
    if is_reserved(&chord) {
        return Err(HotkeyValidationError::Reserved(chord));
    }
    Ok(chord)
}

#[must_use]
pub fn normalize_config_key(value: &str) -> String {
    match value {
        "left" => "arrow-left",
        "right" => "arrow-right",
        "up" => "arrow-up",
        "down" => "arrow-down",
        "esc" => "escape",
        other => other,
    }
    .to_owned()
}

#[must_use]
pub fn format_chord(chord: &KeyChord) -> String {
    let mut parts = Vec::new();
    if chord.ctrl {
        parts.push("Ctrl".to_owned());
    }
    if chord.alt {
        parts.push("Alt".to_owned());
    }
    if chord.shift {
        parts.push("Shift".to_owned());
    }
    if chord.meta {
        parts.push("Meta".to_owned());
    }
    parts.push(match chord.key.as_str() {
        "arrow-left" => "Left".to_owned(),
        "arrow-right" => "Right".to_owned(),
        "arrow-up" => "Up".to_owned(),
        "arrow-down" => "Down".to_owned(),
        key => key.to_ascii_uppercase(),
    });
    parts.join("+")
}

#[must_use]
pub fn action_id(action: HotkeyAction) -> &'static str {
    match action {
        HotkeyAction::ToggleFullscreen => "toggle-fullscreen",
        HotkeyAction::TogglePause => "toggle-pause",
        HotkeyAction::TemporaryDoubleSpeed => "temporary-double-speed",
        HotkeyAction::SeekBackward => "seek-backward",
        HotkeyAction::SeekBackwardShort => "seek-backward-short",
        HotkeyAction::SeekForward => "seek-forward",
        HotkeyAction::SeekForwardShort => "seek-forward-short",
        HotkeyAction::VolumeUp => "volume-up",
        HotkeyAction::VolumeDown => "volume-down",
        HotkeyAction::ToggleMute => "toggle-mute",
        HotkeyAction::SubtitleSizeDown => "subtitle-size-down",
        HotkeyAction::SubtitleSizeUp => "subtitle-size-up",
        HotkeyAction::SubtitleDelayDown => "subtitle-delay-down",
        HotkeyAction::SubtitleDelayUp => "subtitle-delay-up",
        HotkeyAction::SpeedDown => "speed-down",
        HotkeyAction::SpeedUp => "speed-up",
        HotkeyAction::ToggleSubtitles => "toggle-subtitles",
        HotkeyAction::OpenSubtitles => "open-subtitles",
        HotkeyAction::OpenAudio => "open-audio",
        HotkeyAction::OpenEpisodes => "open-episodes",
        HotkeyAction::OpenSpeed => "open-speed",
        HotkeyAction::OpenStats => "open-stats",
        HotkeyAction::NextEpisode => "next-episode",
        HotkeyAction::TogglePictureInPicture => "toggle-picture-in-picture",
        HotkeyAction::CaptureFrame => "capture-frame",
        HotkeyAction::CloseOverlayOrPlayer => "close-overlay-or-player",
    }
}

#[must_use]
pub fn action_from_id(value: &str) -> Option<HotkeyAction> {
    HotkeyConfig::defaults()
        .bindings
        .into_iter()
        .find(|binding| action_id(binding.action) == value)
        .map(|binding| binding.action)
}

#[must_use]
pub fn action_label(action: HotkeyAction) -> &'static str {
    match action {
        HotkeyAction::ToggleFullscreen => "Toggle fullscreen",
        HotkeyAction::TogglePause => "Play / pause",
        HotkeyAction::TemporaryDoubleSpeed => "Temporary 2× speed",
        HotkeyAction::SeekBackward => "Seek backward",
        HotkeyAction::SeekBackwardShort => "Short seek backward",
        HotkeyAction::SeekForward => "Seek forward",
        HotkeyAction::SeekForwardShort => "Short seek forward",
        HotkeyAction::VolumeUp => "Volume up",
        HotkeyAction::VolumeDown => "Volume down",
        HotkeyAction::ToggleMute => "Mute",
        HotkeyAction::SubtitleSizeDown => "Subtitle size down",
        HotkeyAction::SubtitleSizeUp => "Subtitle size up",
        HotkeyAction::SubtitleDelayDown => "Subtitle delay down",
        HotkeyAction::SubtitleDelayUp => "Subtitle delay up",
        HotkeyAction::SpeedDown => "Playback speed down",
        HotkeyAction::SpeedUp => "Playback speed up",
        HotkeyAction::ToggleSubtitles => "Toggle subtitles",
        HotkeyAction::OpenSubtitles => "Subtitle menu",
        HotkeyAction::OpenAudio => "Audio menu",
        HotkeyAction::OpenEpisodes => "Episode menu",
        HotkeyAction::OpenSpeed => "Speed menu",
        HotkeyAction::OpenStats => "Playback statistics",
        HotkeyAction::NextEpisode => "Next episode",
        HotkeyAction::TogglePictureInPicture => "Picture in picture",
        HotkeyAction::CaptureFrame => "Capture frame",
        HotkeyAction::CloseOverlayOrPlayer => "Close overlay or player",
    }
}

#[must_use]
pub fn project_items(config: &HotkeyConfig) -> Vec<HotkeyItemView> {
    config
        .bindings
        .iter()
        .map(|binding| HotkeyItemView {
            id: action_id(binding.action).to_owned(),
            label: action_label(binding.action).to_owned(),
            context: match binding.context {
                HotkeyContext::Global => "Global",
                HotkeyContext::Player => "Player",
            }
            .to_owned(),
            binding: format_chord(&binding.chord),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_have_no_conflicts_or_reserved_chords() {
        assert_eq!(HotkeyConfig::defaults().validate(), Ok(()));
    }

    #[test]
    fn conflict_is_scoped_to_context() {
        let chord = KeyChord::new("k");
        let config = HotkeyConfig {
            version: 1,
            bindings: vec![
                HotkeyBinding {
                    action: HotkeyAction::TogglePause,
                    context: HotkeyContext::Player,
                    chord: chord.clone(),
                    behavior: HotkeyBehavior::Press,
                },
                HotkeyBinding {
                    action: HotkeyAction::ToggleMute,
                    context: HotkeyContext::Player,
                    chord,
                    behavior: HotkeyBehavior::Press,
                },
            ],
        };

        assert!(matches!(
            config.validate(),
            Err(HotkeyValidationError::Conflict { .. })
        ));
    }

    #[test]
    fn alt_f4_is_reserved() {
        assert!(is_reserved(&KeyChord {
            key: "f4".to_owned(),
            ctrl: false,
            alt: true,
            shift: false,
            meta: false,
        }));
    }

    #[test]
    fn continuous_adjustments_repeat_while_held() {
        assert!(repeats_while_held(HotkeyAction::SeekForward));
        assert!(repeats_while_held(HotkeyAction::VolumeDown));
        assert!(repeats_while_held(HotkeyAction::SubtitleDelayUp));
        assert!(repeats_while_held(HotkeyAction::SpeedDown));
    }

    #[test]
    fn one_shot_actions_do_not_repeat_while_held() {
        assert!(!repeats_while_held(HotkeyAction::TogglePause));
        assert!(!repeats_while_held(HotkeyAction::OpenSubtitles));
        assert!(!repeats_while_held(HotkeyAction::NextEpisode));
    }

    #[test]
    fn player_navigation_hotkey_propagates_while_menu_is_open() {
        let binding = HotkeyBinding {
            action: HotkeyAction::SeekForward,
            context: HotkeyContext::Player,
            chord: KeyChord::new("arrow-right"),
            behavior: HotkeyBehavior::Press,
        };

        assert!(!should_dispatch(&binding, PlayerMenuState::Open));
    }

    #[test]
    fn escape_hotkey_still_closes_an_open_player_menu() {
        let binding = HotkeyBinding {
            action: HotkeyAction::CloseOverlayOrPlayer,
            context: HotkeyContext::Player,
            chord: KeyChord::new("escape"),
            behavior: HotkeyBehavior::Press,
        };

        assert!(should_dispatch(&binding, PlayerMenuState::Open));
    }
}
