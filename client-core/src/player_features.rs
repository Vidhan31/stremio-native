use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use tokio_util::sync::CancellationToken;

const RECOVERY_STABLE_WINDOW: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SleepMode {
    After(Duration),
    EndOfCurrent,
    EndOfNext,
}

impl SleepMode {
    #[must_use]
    pub fn from_ui_value(value: i32) -> Option<Self> {
        match value {
            -2 => Some(Self::EndOfNext),
            -1 => Some(Self::EndOfCurrent),
            15 | 30 | 45 | 60 | 120 | 180 | 240 | 360 => Some(Self::After(Duration::from_secs(
                u64::try_from(value).expect("matched sleep duration is non-negative") * 60,
            ))),
            _ => None,
        }
    }

    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::After(duration) => format!("{} min", duration.as_secs() / 60),
            Self::EndOfCurrent => "End of episode".to_owned(),
            Self::EndOfNext => "End of next episode".to_owned(),
        }
    }

    fn remaining_ends(self) -> u8 {
        match self {
            Self::After(_) => 0,
            Self::EndOfCurrent => 1,
            Self::EndOfNext => 2,
        }
    }
}

#[derive(Debug)]
pub struct SleepTimerState {
    pub mode: SleepMode,
    remaining_ends: u8,
    pub cancellation: CancellationToken,
}

impl SleepTimerState {
    #[must_use]
    pub fn new(mode: SleepMode) -> Self {
        Self {
            mode,
            remaining_ends: mode.remaining_ends(),
            cancellation: CancellationToken::new(),
        }
    }

    /// Returns `true` when an episode boundary should stop playback instead of
    /// advancing to the next episode.
    pub fn consume_episode_end(&mut self) -> bool {
        if self.remaining_ends == 0 {
            return false;
        }

        self.remaining_ends -= 1;
        self.remaining_ends == 0
    }
}

#[derive(Clone, Debug, Default)]
pub struct RecoveryState {
    automatic_retry_used: bool,
    stable_since: Option<Instant>,
}

#[derive(Clone, Copy, Debug)]
pub struct PlaybackObservation {
    pub loaded: bool,
    pub paused: bool,
    pub buffering: bool,
}

impl RecoveryState {
    pub fn reset_for_source(&mut self) {
        self.automatic_retry_used = false;
        self.stable_since = None;
    }

    pub fn claim_automatic_retry(&mut self) -> bool {
        if self.automatic_retry_used {
            return false;
        }

        self.automatic_retry_used = true;
        self.stable_since = None;
        true
    }

    pub fn observe_playback(&mut self, observation: PlaybackObservation, now: Instant) {
        if !observation.loaded || observation.paused || observation.buffering {
            self.stable_since = None;
            return;
        }

        let stable_since = self.stable_since.get_or_insert(now);
        if now.duration_since(*stable_since) >= RECOVERY_STABLE_WINDOW {
            self.automatic_retry_used = false;
            self.stable_since = Some(now);
        }
    }
}

pub fn prepare_capture_directory() -> std::io::Result<PathBuf> {
    let preferred =
        dirs::picture_dir().map(|pictures| pictures.join("Stremio Native").join("Captures"));
    let fallback = crate::paths::get().root().join("captures");

    if let Some(preferred) = preferred
        && fs::create_dir_all(&preferred).is_ok()
    {
        return Ok(preferred);
    }

    fs::create_dir_all(&fallback)?;
    Ok(fallback)
}

#[must_use]
pub fn capture_path(
    directory: &Path,
    title: &str,
    episode: Option<&str>,
    timestamp: DateTime<Utc>,
    request_id: u64,
) -> PathBuf {
    let mut stem = sanitize_filename_component(title);
    if let Some(episode) = episode.filter(|episode| !episode.trim().is_empty()) {
        stem.push('-');
        stem.push_str(&sanitize_filename_component(episode));
    }
    stem.push('-');
    stem.push_str(&timestamp.format("%Y%m%d-%H%M%S").to_string());
    stem.push('-');
    stem.push_str(&request_id.to_string());
    directory.join(format!("{stem}.png"))
}

fn sanitize_filename_component(value: &str) -> String {
    let mut sanitized = String::with_capacity(value.len().min(80));
    let mut previous_was_separator = false;

    for character in value.chars().take(80) {
        if character.is_alphanumeric() || matches!(character, '-' | '_') {
            sanitized.push(character);
            previous_was_separator = false;
        } else if !previous_was_separator && !sanitized.is_empty() {
            sanitized.push('_');
            previous_was_separator = true;
        }
    }

    let sanitized = sanitized.trim_matches('_');
    if sanitized.is_empty() {
        "capture".to_owned()
    } else {
        sanitized.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn end_of_next_timer_stops_on_second_boundary() {
        let mut timer = SleepTimerState::new(SleepMode::EndOfNext);

        assert!(!timer.consume_episode_end());
        assert!(timer.consume_episode_end());
    }

    #[test]
    fn recovery_claims_only_one_retry() {
        let mut state = RecoveryState::default();

        assert!(state.claim_automatic_retry());
        assert!(!state.claim_automatic_retry());
        state.reset_for_source();
        assert!(state.claim_automatic_retry());
    }

    #[test]
    fn stable_playback_restores_retry_budget() {
        let mut state = RecoveryState::default();
        assert!(state.claim_automatic_retry());
        let start = Instant::now();

        let playing = PlaybackObservation {
            loaded: true,
            paused: false,
            buffering: false,
        };
        state.observe_playback(playing, start);
        state.observe_playback(playing, start + RECOVERY_STABLE_WINDOW);

        assert!(state.claim_automatic_retry());
    }

    #[test]
    fn capture_filename_is_sanitized_and_unique() {
        let timestamp = DateTime::parse_from_rfc3339("2026-07-28T12:30:45Z")
            .expect("valid timestamp")
            .with_timezone(&Utc);

        assert_eq!(
            capture_path(Path::new("captures"), "Show: S01/E02?", None, timestamp, 7),
            Path::new("captures").join("Show_S01_E02-20260728-123045-7.png")
        );
    }
}
