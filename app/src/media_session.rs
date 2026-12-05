//! Slint callback bridge from `client-core`'s OS media controls into `MainWindow`.

use slint::ComponentHandle as _;

use crate::MainWindow;
pub use client_core::media_session::{MediaControlEvent, MediaPosition, MediaSession, signed_seek};

/// Spawns an OS media-session worker whose control events drive `ui`'s player callbacks.
pub fn for_window(ui: &MainWindow) -> MediaSession {
    let ui_weak = ui.as_weak();
    MediaSession::new(Box::new(move |event| {
        let ui_weak = ui_weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = ui_weak.upgrade() {
                apply_event(&ui, event);
            }
        });
    }))
}

fn apply_event(ui: &MainWindow, event: MediaControlEvent) {
    if !ui.get_show_player() {
        return;
    }
    match event {
        MediaControlEvent::Play => {
            if ui.get_player_paused() {
                ui.invoke_player_toggle_pause();
            }
        }
        MediaControlEvent::Pause => {
            if !ui.get_player_paused() {
                ui.invoke_player_toggle_pause();
            }
        }
        MediaControlEvent::Toggle => ui.invoke_player_toggle_pause(),
        MediaControlEvent::Stop | MediaControlEvent::Quit => ui.invoke_player_close(),
        MediaControlEvent::Next => {
            if ui.get_player_is_series() && ui.get_player_has_next_episode() {
                ui.invoke_player_next_episode();
            }
        }
        MediaControlEvent::Seek(direction) => {
            ui.invoke_player_seek_relative(signed_seek(
                ui.get_player_seek_step_seconds(),
                direction,
            ));
        }
        MediaControlEvent::SeekBy(direction, amount) => {
            ui.invoke_player_seek_relative(signed_seek(amount.as_secs_f32(), direction));
        }
        MediaControlEvent::SetPosition(MediaPosition(position)) => {
            let duration = ui.get_player_duration_seconds();
            if duration > 0.0 {
                let fraction = (position.as_secs_f32() / duration).clamp(0.0, 1.0);
                ui.invoke_player_seek(fraction);
            }
        }
        _ => return,
    }
    ui.invoke_player_activity();
}
