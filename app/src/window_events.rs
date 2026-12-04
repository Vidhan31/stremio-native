//! Winit window event adapter delegating focus-sync, resize metrics, and `.torrent` drops to `client-core`.

use std::{
    cell::Cell,
    sync::Arc,
    time::{Duration, Instant},
};

use client_core::{app_session::WindowController, ui_state::AppUiState};
use slint::{
    ComponentHandle as _,
    winit_030::{EventResult, winit},
};

use crate::MainWindow;

const FOCUS_SYNC_DEBOUNCE: Duration = Duration::from_secs(2);

pub fn install(ui: &MainWindow, window_controller: WindowController, ui_state: Arc<AppUiState>) {
    let last_focus_sync = Cell::new(Instant::now());
    let ui_weak = ui.as_weak();
    crate::window_hooks::register(ui, move |_window, event| {
        match event {
            winit::event::WindowEvent::Focused(true)
                if last_focus_sync.get().elapsed() >= FOCUS_SYNC_DEBOUNCE =>
            {
                last_focus_sync.set(Instant::now());
                window_controller.dispatch_focus_sync();
            }
            winit::event::WindowEvent::Resized(_) => {
                if let Some(ui) = ui_weak.upgrade() {
                    let window = ui.window();
                    let logical_width = window.size().width as f32 / window.scale_factor().max(1.0);
                    ui_state.set_logical_width(logical_width);
                }
            }
            winit::event::WindowEvent::DroppedFile(path)
                if WindowController::is_torrent_file(path) =>
            {
                window_controller.import_dropped_torrent(path.clone());
            }
            _ => {}
        }
        EventResult::Propagate
    });
}
