use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{Arc, RwLock},
    time::Duration,
};

use client_core::shortcuts::{
    HotkeyAction, HotkeyBehavior, HotkeyBinding, HotkeyConfig, HotkeyContext,
    HotkeyValidationError, KeyChord, action_from_id, action_id, action_label, config_path,
    format_chord, load_config, parse_chord, repeats_while_held, save_config, should_dispatch,
};
use slint::{
    ComponentHandle, Model, Timer, TimerMode,
    winit_030::{EventResult, WinitWindowAccessor, winit},
};

use crate::{MainWindow, media_session::MediaSession};

#[derive(Default)]
struct HotkeyDispatcher {
    modifiers: winit::keyboard::ModifiersState,
    ime_editing: bool,
    pressed: HashSet<HotkeyAction>,
    active_keys: HashMap<winit::keyboard::PhysicalKey, HotkeyAction>,
    hold_timer: Timer,
    hold_active: Rc<Cell<bool>>,
    double_speed_restore: Option<f32>,
    last_subtitle_index: i32,
}

impl HotkeyDispatcher {
    fn chord(&self, key: &winit::keyboard::Key) -> Option<KeyChord> {
        let key = normalized_key(key)?;
        Some(KeyChord {
            key,
            ctrl: self.modifiers.control_key(),
            alt: self.modifiers.alt_key(),
            shift: self.modifiers.shift_key(),
            meta: self.modifiers.super_key(),
        })
    }

    fn press(
        &mut self,
        ui: &MainWindow,
        binding: &HotkeyBinding,
        physical_key: winit::keyboard::PhysicalKey,
        repeat: bool,
    ) {
        if repeat {
            if binding.behavior == HotkeyBehavior::Press && repeats_while_held(binding.action) {
                invoke_action(ui, binding.action, &mut self.last_subtitle_index);
            }
            return;
        }
        if !self.pressed.insert(binding.action) {
            return;
        }
        self.active_keys.insert(physical_key, binding.action);

        if binding.behavior == HotkeyBehavior::Hold {
            self.double_speed_restore = Some(ui.get_player_playback_speed());
            self.hold_active.set(false);
            let action = binding.action;
            let hold_active = self.hold_active.clone();
            let weak = ui.as_weak();
            self.hold_timer.start(
                TimerMode::SingleShot,
                Duration::from_millis(400),
                move || {
                    let Some(ui) = weak.upgrade() else {
                        return;
                    };
                    if !ui.get_show_player() || ui.get_player_menu_open() {
                        return;
                    }
                    if begin_hold_action(&ui, action) {
                        hold_active.set(true);
                    }
                },
            );
            return;
        }
        invoke_action(ui, binding.action, &mut self.last_subtitle_index);
    }

    fn take_active_action(&mut self, key: &winit::keyboard::PhysicalKey) -> Option<HotkeyAction> {
        self.active_keys.remove(key)
    }

    fn release_key(&mut self, ui: &MainWindow, key: &winit::keyboard::PhysicalKey) -> bool {
        let Some(action) = self.take_active_action(key) else {
            return false;
        };
        self.release(ui, action, true);
        true
    }

    fn release(&mut self, ui: &MainWindow, action: HotkeyAction, allow_tap_action: bool) {
        if !self.pressed.remove(&action) {
            return;
        }
        if action == HotkeyAction::TemporaryDoubleSpeed {
            self.hold_timer.stop();
            if self.hold_active.replace(false) {
                let restore = self.double_speed_restore.take().unwrap_or(1.0);
                ui.set_player_playback_speed(restore);
                ui.invoke_player_change_speed(restore);
            } else if allow_tap_action && ui.get_show_player() && !ui.get_player_menu_open() {
                self.double_speed_restore = None;
                ui.invoke_player_toggle_pause();
            } else {
                self.double_speed_restore = None;
            }
        }
    }

    fn release_all(&mut self, ui: &MainWindow) {
        for action in std::mem::take(&mut self.active_keys).into_values() {
            self.release(ui, action, false);
        }
        self.pressed.clear();
    }
}

fn begin_hold_action(ui: &MainWindow, action: HotkeyAction) -> bool {
    match action {
        HotkeyAction::TemporaryDoubleSpeed => {
            ui.set_player_playback_speed(2.0);
            ui.invoke_player_change_speed(2.0);
            true
        }
        _ => false,
    }
}

fn normalized_key(key: &winit::keyboard::Key) -> Option<String> {
    use winit::keyboard::{Key, NamedKey};
    match key {
        Key::Character(character) if character.as_str() == " " => Some("space".to_owned()),
        Key::Character(character) => Some(character.to_lowercase()),
        Key::Named(named) => Some(
            match named {
                NamedKey::Space => "space",
                NamedKey::Escape => "escape",
                NamedKey::ArrowLeft => "arrow-left",
                NamedKey::ArrowRight => "arrow-right",
                NamedKey::ArrowUp => "arrow-up",
                NamedKey::ArrowDown => "arrow-down",
                NamedKey::F4 => "f4",
                NamedKey::Delete => "delete",
                NamedKey::MediaPlayPause => "media-play-pause",
                NamedKey::MediaPlay => "media-play",
                NamedKey::MediaPause => "media-pause",
                NamedKey::MediaTrackNext => "media-track-next",
                _ => return None,
            }
            .to_owned(),
        ),
        _ => None,
    }
}

fn invoke_action(ui: &MainWindow, action: HotkeyAction, last_subtitle_index: &mut i32) {
    match action {
        HotkeyAction::ToggleFullscreen => {
            if ui.get_show_player() {
                ui.invoke_player_toggle_fullscreen();
            } else {
                ui.invoke_toggle_fullscreen();
            }
        }
        HotkeyAction::TogglePause => ui.invoke_player_toggle_pause(),
        HotkeyAction::TemporaryDoubleSpeed => {}
        HotkeyAction::SeekBackward => {
            ui.invoke_player_seek_relative(-ui.get_player_seek_step_seconds())
        }
        HotkeyAction::SeekBackwardShort => {
            ui.invoke_player_seek_relative(-ui.get_player_short_seek_step_seconds())
        }
        HotkeyAction::SeekForward => {
            ui.invoke_player_seek_relative(ui.get_player_seek_step_seconds())
        }
        HotkeyAction::SeekForwardShort => {
            ui.invoke_player_seek_relative(ui.get_player_short_seek_step_seconds())
        }
        HotkeyAction::VolumeUp => {
            let volume = (ui.get_player_volume() + 0.05).min(2.0);
            ui.set_player_volume(volume);
            ui.invoke_player_change_volume(volume);
        }
        HotkeyAction::VolumeDown => {
            let volume = (ui.get_player_volume() - 0.05).max(0.0);
            ui.set_player_volume(volume);
            ui.invoke_player_change_volume(volume);
        }
        HotkeyAction::ToggleMute => ui.invoke_player_toggle_mute(),
        HotkeyAction::SubtitleSizeDown => adjust_subtitle_size(ui, -1),
        HotkeyAction::SubtitleSizeUp => adjust_subtitle_size(ui, 1),
        HotkeyAction::SubtitleDelayDown => {
            let delay = ui.get_player_subtitle_delay_seconds() - 0.25;
            ui.set_player_subtitle_delay_seconds(delay);
            ui.invoke_player_change_subtitle_delay(delay);
        }
        HotkeyAction::SubtitleDelayUp => {
            let delay = ui.get_player_subtitle_delay_seconds() + 0.25;
            ui.set_player_subtitle_delay_seconds(delay);
            ui.invoke_player_change_subtitle_delay(delay);
        }
        HotkeyAction::SpeedDown => {
            let speed = (ui.get_player_playback_speed() - 0.25).max(0.25);
            ui.set_player_playback_speed(speed);
            ui.invoke_player_change_speed(speed);
        }
        HotkeyAction::SpeedUp => {
            let speed = (ui.get_player_playback_speed() + 0.25).min(2.0);
            ui.set_player_playback_speed(speed);
            ui.invoke_player_change_speed(speed);
        }
        HotkeyAction::ToggleSubtitles => {
            let active = ui.get_player_active_subtitle_idx();
            if active >= 0 {
                *last_subtitle_index = active;
                ui.invoke_player_change_subtitle(-1);
            } else if ui.get_player_subtitles_tracks().row_count() > 0 {
                ui.invoke_player_change_subtitle(*last_subtitle_index);
            }
        }
        HotkeyAction::OpenSubtitles => toggle_menu(ui, MenuKind::Subtitles),
        HotkeyAction::OpenAudio => toggle_menu(ui, MenuKind::Audio),
        HotkeyAction::OpenEpisodes => toggle_menu(ui, MenuKind::Episodes),
        HotkeyAction::OpenSpeed => toggle_menu(ui, MenuKind::Speed),
        HotkeyAction::OpenStats => toggle_menu(ui, MenuKind::Stats),
        HotkeyAction::NextEpisode => {
            if ui.get_player_is_series() && ui.get_player_has_next_episode() {
                ui.invoke_close_player_menus();
                ui.invoke_player_next_episode();
            }
        }
        HotkeyAction::TogglePictureInPicture => ui.invoke_player_toggle_pip(),
        HotkeyAction::CaptureFrame => ui.invoke_player_capture_frame(),
        HotkeyAction::CloseOverlayOrPlayer => {
            if ui.get_player_menu_open() {
                ui.invoke_close_player_menus();
            } else {
                ui.invoke_player_close();
            }
        }
    }
    ui.invoke_player_activity();
}

fn adjust_subtitle_size(ui: &MainWindow, direction: i8) {
    let current = ui.get_player_subtitle_size_percent();
    let values = [50.0, 75.0, 100.0, 125.0, 150.0, 175.0, 200.0, 250.0];
    let next = if direction > 0 {
        values
            .into_iter()
            .find(|value| *value > current)
            .unwrap_or(250.0)
    } else {
        values
            .into_iter()
            .rev()
            .find(|value| *value < current)
            .unwrap_or(50.0)
    };
    ui.set_player_subtitle_size_percent(next);
    ui.invoke_player_change_subtitle_size(next);
}

#[derive(Clone, Copy)]
enum MenuKind {
    Subtitles,
    Audio,
    Episodes,
    Speed,
    Stats,
}

fn toggle_menu(ui: &MainWindow, menu: MenuKind) {
    let was_open = match menu {
        MenuKind::Subtitles => ui.get_player_show_subtitles_menu(),
        MenuKind::Audio => ui.get_player_show_audio_menu(),
        MenuKind::Episodes => ui.get_player_show_playlist_drawer(),
        MenuKind::Speed => ui.get_player_show_speed_menu(),
        MenuKind::Stats => ui.get_player_show_stats_menu(),
    };
    ui.invoke_close_player_menus();
    if was_open {
        return;
    }
    match menu {
        MenuKind::Subtitles if ui.get_player_subtitles_tracks().row_count() > 0 => {
            ui.set_player_show_subtitles_menu(true)
        }
        MenuKind::Audio if ui.get_player_audio_tracks().row_count() > 0 => {
            ui.set_player_show_audio_menu(true)
        }
        MenuKind::Episodes if ui.get_player_is_series() => ui.set_player_show_playlist_drawer(true),
        MenuKind::Speed => ui.set_player_show_speed_menu(true),
        MenuKind::Stats => ui.set_player_show_stats_menu(true),
        _ => {}
    }
}

/// Installs typed native shortcuts, media keys, and minimize behavior.
pub fn install_platform_shortcuts(ui: &MainWindow, media_session: Arc<MediaSession>) {
    let weak_ui = ui.as_weak();
    let config = Arc::new(RwLock::new(load_config()));
    project_hotkeys(ui, &config);
    ui.on_hotkey_rebind({
        let config = config.clone();
        let weak = ui.as_weak();
        move |action, chord| {
            let Some(action) = action_from_id(action.as_str()) else {
                return;
            };
            let result = parse_chord(chord.as_str(), action).and_then(|chord| {
                let mut next = config
                    .read()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clone();
                next.rebind(action, chord)?;
                save_config(&next).map_err(|_| HotkeyValidationError::EmptyKey(action))?;
                *config
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = next;
                Ok(())
            });
            if let Some(ui) = weak.upgrade() {
                match result {
                    Ok(()) => {
                        ui.set_hotkey_conflict("".into());
                        project_hotkeys(&ui, &config);
                    }
                    Err(error) => ui.set_hotkey_conflict(error.to_string().into()),
                }
            }
        }
    });
    ui.on_hotkey_reset({
        let config = config.clone();
        let weak = ui.as_weak();
        move || match HotkeyConfig::reset_to_defaults(&config_path()) {
            Ok(defaults) => {
                *config
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = defaults;
                if let Some(ui) = weak.upgrade() {
                    ui.set_hotkey_conflict("".into());
                    project_hotkeys(&ui, &config);
                }
            }
            Err(error) => {
                if let Some(ui) = weak.upgrade() {
                    ui.set_hotkey_conflict(error.to_string().into());
                }
            }
        }
    });
    let dispatch_config = config.clone();
    let mut dispatcher = HotkeyDispatcher::default();
    let mut native_window_style_applied = false;
    let mut media_controls_attached = false;

    crate::window_hooks::register(ui, move |window, event| {
        if !native_window_style_applied {
            native_window_style_applied = window
                .with_winit_window(crate::window_style::apply)
                .unwrap_or(false);
        }
        if !media_controls_attached
            && let Some(hwnd) = window.with_winit_window(crate::window_style::window_hwnd)
        {
            media_session.attach(hwnd);
            if let Some(raw_hwnd) = hwnd {
                crate::taskbar_media::init(raw_hwnd, weak_ui.clone());
            }
            media_controls_attached = true;
        }

        let Some(ui) = weak_ui.upgrade() else {
            return EventResult::Propagate;
        };

        match event {
            winit::event::WindowEvent::ModifiersChanged(modifiers) => {
                dispatcher.modifiers = modifiers.state();
                EventResult::Propagate
            }
            winit::event::WindowEvent::Ime(winit::event::Ime::Enabled) => {
                dispatcher.ime_editing = true;
                EventResult::Propagate
            }
            winit::event::WindowEvent::Ime(winit::event::Ime::Disabled) => {
                dispatcher.ime_editing = false;
                EventResult::Propagate
            }
            winit::event::WindowEvent::Focused(false) => {
                dispatcher.release_all(&ui);
                dispatcher.modifiers = winit::keyboard::ModifiersState::empty();
                dispatcher.ime_editing = false;
                EventResult::Propagate
            }
            winit::event::WindowEvent::KeyboardInput { event, .. } => {
                if handle_media_key(&ui, event) {
                    return EventResult::PreventDefault;
                }
                if event.state == winit::event::ElementState::Released
                    && dispatcher.release_key(&ui, &event.physical_key)
                {
                    return EventResult::PreventDefault;
                }
                // Text fields elsewhere in the shell need their keystrokes, so
                // an active IME session suppresses dispatch. The player hosts
                // no text input, so once it is showing an IME session can only
                // be one a field on another page left behind — honouring it
                // there would silence every player hotkey.
                if dispatcher.ime_editing && !ui.get_show_player() {
                    return EventResult::Propagate;
                }
                let Some(chord) = dispatcher.chord(&event.logical_key) else {
                    return EventResult::Propagate;
                };
                let binding = dispatch_config
                    .read()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .bindings
                    .iter()
                    .find(|binding| {
                        binding.chord == chord
                            && match binding.context {
                                HotkeyContext::Global => true,
                                HotkeyContext::Player => ui.get_show_player(),
                            }
                    })
                    .cloned();
                let Some(binding) = binding else {
                    return EventResult::Propagate;
                };
                if !should_dispatch(&binding, ui.get_player_menu_open()) {
                    return EventResult::Propagate;
                }
                match event.state {
                    winit::event::ElementState::Pressed => {
                        dispatcher.press(&ui, &binding, event.physical_key, event.repeat)
                    }
                    winit::event::ElementState::Released => {
                        dispatcher.release(&ui, binding.action, true)
                    }
                }
                EventResult::PreventDefault
            }
            winit::event::WindowEvent::Occluded(true)
                if ui.get_show_player()
                    && ui.get_settings_pause_on_minimize()
                    && !ui.get_player_paused() =>
            {
                ui.invoke_player_toggle_pause();
                EventResult::Propagate
            }
            _ => EventResult::Propagate,
        }
    });
}

fn project_hotkeys(ui: &MainWindow, config: &Arc<RwLock<HotkeyConfig>>) {
    let items = config
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .bindings
        .iter()
        .map(|binding| crate::HotkeyItem {
            id: action_id(binding.action).into(),
            label: action_label(binding.action).into(),
            context: match binding.context {
                HotkeyContext::Global => "Global",
                HotkeyContext::Player => "Player",
            }
            .into(),
            binding: format_chord(&binding.chord).into(),
        })
        .collect::<Vec<_>>();
    ui.set_hotkey_items(slint::ModelRc::new(slint::VecModel::from(items)));
}

fn handle_media_key(ui: &MainWindow, event: &winit::event::KeyEvent) -> bool {
    if event.state != winit::event::ElementState::Pressed || event.repeat || !ui.get_show_player() {
        return false;
    }
    use winit::keyboard::{Key, NamedKey};
    match &event.logical_key {
        Key::Named(NamedKey::MediaPlayPause) => ui.invoke_player_toggle_pause(),
        Key::Named(NamedKey::MediaPlay) if ui.get_player_paused() => {
            ui.invoke_player_toggle_pause()
        }
        Key::Named(NamedKey::MediaPause) if !ui.get_player_paused() => {
            ui.invoke_player_toggle_pause()
        }
        Key::Named(NamedKey::MediaTrackNext)
            if ui.get_player_is_series() && ui.get_player_has_next_episode() =>
        {
            ui.invoke_player_next_episode()
        }
        _ => return false,
    }
    ui.invoke_player_activity();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use client_core::shortcuts::is_reserved;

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
                    chord: chord.clone(),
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
    fn active_action_is_recovered_by_physical_key() {
        use winit::keyboard::{KeyCode, PhysicalKey};

        let mut dispatcher = HotkeyDispatcher::default();
        let key = PhysicalKey::Code(KeyCode::ArrowRight);
        dispatcher
            .active_keys
            .insert(key, HotkeyAction::SeekForwardShort);

        assert_eq!(
            dispatcher.take_active_action(&key),
            Some(HotkeyAction::SeekForwardShort)
        );
    }

    #[test]
    fn character_space_normalizes_to_the_default_hold_binding() {
        use winit::keyboard::Key;

        assert_eq!(
            normalized_key(&Key::Character(" ".into())),
            Some("space".to_owned())
        );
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

        assert!(!should_dispatch(&binding, true));
    }

    #[test]
    fn escape_hotkey_still_closes_an_open_player_menu() {
        let binding = HotkeyBinding {
            action: HotkeyAction::CloseOverlayOrPlayer,
            context: HotkeyContext::Player,
            chord: KeyChord::new("escape"),
            behavior: HotkeyBehavior::Press,
        };

        assert!(should_dispatch(&binding, true));
    }
}
