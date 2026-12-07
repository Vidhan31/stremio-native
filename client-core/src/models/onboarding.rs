use std::{fmt::Write as _, io::Cursor, sync::Mutex};

use rodio::{Decoder, MixerDeviceSink, Player, Source};

use crate::{
    config::AppConfig,
    ui::{UiEvent, UiHandle},
};

static ONBOARDING_AUDIO_BYTES: &[u8] = include_bytes!("../../assets/audio/onboarding.mp3");

struct OnboardingAudioPlayer {
    _stream: MixerDeviceSink,
    player: Player,
}

static AUDIO_PLAYER: Mutex<Option<OnboardingAudioPlayer>> = Mutex::new(None);

pub fn play_music() {
    std::thread::spawn(move || {
        let cursor = Cursor::new(ONBOARDING_AUDIO_BYTES);

        let stream = match rodio::DeviceSinkBuilder::open_default_sink() {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(error = ?e, "Could not initialize rodio audio output stream");
                return;
            }
        };

        let player = Player::connect_new(stream.mixer());

        let source = match Decoder::try_from(cursor) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(error = ?e, "Could not decode embedded onboarding mp3 audio");
                return;
            }
        };

        player.append(source.repeat_infinite());
        player.set_volume(0.3);
        player.play();

        let mut lock = AUDIO_PLAYER
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *lock = Some(OnboardingAudioPlayer {
            _stream: stream,
            player,
        });
        tracing::info!(
            "Onboarding background music playing via Rodio from embedded binary assets."
        );
    });
}

pub fn stop_music() {
    let mut lock = AUDIO_PLAYER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(audio_player) = lock.take() {
        audio_player.player.stop();
        tracing::info!("Onboarding background music stopped.");
    }
}

pub fn fetch_github_changelog(ui: UiHandle) {
    tokio::spawn(async move {
        let Ok(client) = reqwest::Client::builder()
            .user_agent("stremio-native")
            .build()
        else {
            return;
        };

        let mut raw_changelog = String::new();

        let releases_url = "https://api.github.com/repos/stremio-native/stremio-native/releases";
        if let Ok(res) = client
            .get(releases_url)
            .header("Accept", "application/vnd.github.v3+json")
            .send()
            .await
            && res.status().is_success()
            && let Ok(releases) = res.json::<Vec<serde_json::Value>>().await
        {
            for rel in releases.iter().take(5) {
                let tag = rel["tag_name"].as_str().unwrap_or("");
                let name = rel["name"].as_str().unwrap_or(tag);
                let body = rel["body"].as_str().unwrap_or("");
                if !name.is_empty() {
                    writeln!(&mut raw_changelog, "# {name}\n")
                        .expect("writing to a String cannot fail");
                }
                raw_changelog.push_str(body);
                raw_changelog.push_str("\n\n");
            }
        }

        if raw_changelog.trim().is_empty() {
            let commits_url =
                "https://api.github.com/repos/stremio-native/stremio-native/commits?per_page=12";
            if let Ok(res) = client
                .get(commits_url)
                .header("Accept", "application/vnd.github.v3+json")
                .send()
                .await
                && res.status().is_success()
                && let Ok(commits) = res.json::<Vec<serde_json::Value>>().await
            {
                write!(
                    &mut raw_changelog,
                    "### v{} - Recent GitHub Change History\n\n",
                    env!("CARGO_PKG_VERSION")
                )
                .expect("writing to a String cannot fail");
                for item in commits {
                    let sha = item["sha"].as_str().unwrap_or("").get(..7).unwrap_or("");
                    let msg = item["commit"]["message"].as_str().unwrap_or("");
                    let first_line = msg.lines().next().unwrap_or("").trim();
                    if !first_line.is_empty() {
                        writeln!(&mut raw_changelog, "* [`{sha}`] {first_line}")
                            .expect("writing to a String cannot fail");
                    }
                }
            }
        }

        let trimmed = raw_changelog.trim();
        if !trimmed.is_empty() {
            ui.emit(UiEvent::OnboardingChangelog(trimmed.to_owned()));
        }
    });
}

pub fn start_if_needed(ui: &UiHandle, config: &AppConfig) {
    fetch_github_changelog(ui.clone());

    let force_onboarding = std::env::args().any(|arg| {
        arg == "--force-onboarding" || arg == "--onboarding" || arg == "--test-onboarding"
    });

    if force_onboarding || !config.onboarding_completed {
        tracing::info!(
            force = force_onboarding,
            "Triggering onboarding wizard popup"
        );
        ui.emit(UiEvent::OnboardingOpen(true));
        play_music();
    }
}

pub fn complete_onboarding() {
    stop_music();
    let mut cfg = crate::config::load_config();
    cfg.onboarding_completed = true;
    crate::config::save_config(&cfg);
    tracing::info!("Onboarding completed and saved to configuration.");
}
