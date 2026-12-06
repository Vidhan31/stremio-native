//! Slint wiring for the Theme Studio page, delegating persistence to `client-core`.

use client_core::theme_studio;
use slint::ComponentHandle;

use crate::{MainWindow, Theme, slint_ui};

pub fn install(ui: &MainWindow) {
    ui.on_update_theme_color(|key, value| {
        theme_studio::update_theme_color(key.as_str(), slint_ui::slint_to_rgba(value));
    });

    let handle_preset = ui.as_weak();
    ui.on_apply_theme_preset(move |accent, background, secondary, card, border, text| {
        let Some(ui) = handle_preset.upgrade() else {
            return;
        };
        let active_preset_idx = ui.global::<Theme>().get_active_preset_idx();
        theme_studio::apply_theme_preset(
            active_preset_idx,
            slint_ui::slint_to_rgba(accent),
            slint_ui::slint_to_rgba(background),
            slint_ui::slint_to_rgba(secondary),
            slint_ui::slint_to_rgba(card),
            slint_ui::slint_to_rgba(border),
            slint_ui::slint_to_rgba(text),
        );
    });

    let handle = ui.as_weak();
    ui.on_reset_theme_defaults(move || {
        let Some(ui) = handle.upgrade() else { return };
        let config = theme_studio::reset_theme_defaults();
        slint_ui::apply_theme(&ui, &config);
    });
}
