//! UI-agnostic persistence for theme customization and preset application.

use crate::config::{self, RgbaColor, ThemeConfig};

fn hex(color: RgbaColor) -> String {
    format!(
        "#{:02X}{:02X}{:02X}{:02X}",
        color.r, color.g, color.b, color.a
    )
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the alpha factor is clamped, scaled, and rounded to the u8 channel range"
)]
const fn with_alpha_factor(color: RgbaColor, factor: f32) -> RgbaColor {
    let alpha = (factor.clamp(0.0, 1.0) * 255.0).round() as u8;
    RgbaColor {
        r: color.r,
        g: color.g,
        b: color.b,
        a: alpha,
    }
}

/// Updates a single named theme slot and persists the config if `key` is recognized.
pub fn update_theme_color(key: &str, value: RgbaColor) -> bool {
    let mut current = config::load_config();
    if !assign(&mut current.theme, key, value) {
        return false;
    }
    config::save_config(&current);
    true
}

/// Applies and persists a theme preset palette along with its derived surface tokens.
pub fn apply_theme_preset(
    active_preset_idx: i32,
    accent: RgbaColor,
    background: RgbaColor,
    secondary: RgbaColor,
    card: RgbaColor,
    border: RgbaColor,
    text: RgbaColor,
) {
    let mut current = config::load_config();
    current.theme.active_preset_idx = active_preset_idx;
    let theme = &mut current.theme;
    theme.accent = hex(accent);
    theme.background = hex(background);
    theme.secondary_background = hex(secondary);
    theme.card_background = hex(card);
    theme.card_border = hex(border);
    theme.text_primary = hex(text);
    theme.text_secondary = hex(with_alpha_factor(text, 0.7));
    theme.text_muted = hex(with_alpha_factor(text, 0.5));
    theme.modal_background = hex(card);
    theme.sidebar_background = hex(with_alpha_factor(card, 0.85));
    theme.control_background = hex(with_alpha_factor(text, 0.08));
    theme.overlay = hex(with_alpha_factor(text, 0.08));
    theme.overlay_hover = hex(with_alpha_factor(text, 0.14));
    theme.divider = hex(with_alpha_factor(text, 0.12));
    config::save_config(&current);
}

/// Resets theme colors to defaults while keeping saved palette swatches intact.
#[must_use]
pub fn reset_theme_defaults() -> config::AppConfig {
    let mut current = config::load_config();
    let defaults = ThemeConfig {
        saved_colors: current.theme.saved_colors.clone(),
        saved_gradients: current.theme.saved_gradients.clone(),
        ..ThemeConfig::default()
    };
    current.theme = defaults;
    config::save_config(&current);
    current
}

fn assign(theme: &mut ThemeConfig, key: &str, value: RgbaColor) -> bool {
    let encoded = hex(value);
    match key {
        "accent" => theme.accent = encoded,
        "accent_hover" => theme.accent_hover = encoded,
        "secondary_accent" => theme.success = encoded,
        "tertiary_accent" => theme.warning = encoded,
        "quaternary_accent" => theme.info = encoded,
        "background" => theme.background = encoded,
        "secondary_background" => theme.secondary_background = encoded,
        "card_background" => {
            encoded.clone_into(&mut theme.modal_background);
            theme.card_background = encoded;
        }
        "card_border" => theme.card_border = encoded,
        "modal_background" => theme.modal_background = encoded,
        "sidebar_background" => theme.sidebar_background = encoded,
        "title_bar" => theme.title_bar = encoded,
        "text_primary" => {
            theme.text_secondary = hex(with_alpha_factor(value, 0.7));
            theme.text_muted = hex(with_alpha_factor(value, 0.5));
            theme.text_primary = encoded;
        }
        "text_secondary" => theme.text_secondary = encoded,
        "text_muted" => theme.text_muted = encoded,
        "overlay" => {
            encoded.clone_into(&mut theme.overlay);
            theme.control_background = encoded;
        }
        "divider" => theme.divider = encoded,
        "danger" => theme.danger = encoded,
        _ => return false,
    }
    true
}
