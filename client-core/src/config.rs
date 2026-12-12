use serde::{Deserialize, Serialize};
use std::sync::{OnceLock, RwLock};

static APP_CONFIG: OnceLock<RwLock<AppConfig>> = OnceLock::new();

/// How long the pointer must rest on a card before its trailer opens.
///
/// Shared with the migration below so the shipped default and the value an
/// existing profile is moved to cannot drift apart.
pub const DEFAULT_HOVER_PREVIEW_DELAY_MS: u32 = 1200;

/// The threshold this shipped with originally. It fires while the pointer is
/// still crossing a grid, so profiles still holding it are moved forward.
const LEGACY_HOVER_PREVIEW_DELAY_MS: u32 = 500;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "configuration persists independent user-facing binary preferences"
)]
pub struct AppConfig {
    pub config_version: u32,
    pub server_url: String,
    pub active_tab: i32,
    pub auto_launch_player: bool,
    pub torrent_port: u16,
    pub hardware_acceleration: bool,
    pub tidb_api_key: String,
    pub tidb_show_intro: bool,
    pub tidb_show_recap: bool,
    pub tidb_show_credits: bool,
    pub tidb_show_preview: bool,
    pub shaders_enabled: bool,
    pub active_shader_preset: u8,
    #[serde(alias = "thumbfast_enabled")]
    pub thumbnail_previews_enabled: bool,
    pub hover_trailer_previews_enabled: bool,
    /// How long the pointer must rest on a card before its trailer opens.
    pub hover_trailer_preview_delay_ms: u32,
    pub home_row_order: Vec<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            config_version: 3,
            server_url: "http://127.0.0.1:11470".to_string(),
            active_tab: 0,
            auto_launch_player: true,
            torrent_port: 11470,
            hardware_acceleration: true,
            tidb_api_key: String::new(),
            tidb_show_intro: true,
            tidb_show_recap: true,
            tidb_show_credits: true,
            tidb_show_preview: true,
            shaders_enabled: true,
            active_shader_preset: 0,
            thumbnail_previews_enabled: true,
            hover_trailer_previews_enabled: true,
            hover_trailer_preview_delay_ms: DEFAULT_HOVER_PREVIEW_DELAY_MS,
            home_row_order: Vec::new(),
        }
    }
}

impl AppConfig {
    fn migrate(&mut self) -> bool {
        let original_version = self.config_version;

        if self.config_version < 1 {
            self.config_version = 1;
        }
        if self.config_version < 2 {
            self.config_version = 2;
        }
        if self.config_version < 3 {
            // The delay is persisted, so raising the shipped default alone
            // leaves every existing profile on the old threshold. Only the
            // value this used to ship with is moved, which keeps a delay the
            // user picked deliberately.
            if self.hover_trailer_preview_delay_ms == LEGACY_HOVER_PREVIEW_DELAY_MS {
                self.hover_trailer_preview_delay_ms = DEFAULT_HOVER_PREVIEW_DELAY_MS;
            }
            self.config_version = 3;
        }
        self.config_version != original_version
    }
}

pub async fn init_config() {
    let mut config = AppConfig::default();

    // 1. Try to load from database settings table
    let mut loaded_from_db = false;
    if let Ok(conn) = crate::db::get_conn().await
        && let Ok(mut rows) = conn
            .query("SELECT value FROM settings WHERE key = 'app_config'", ())
            .await
        && let Ok(Some(row)) = rows.next().await
        && let Ok(val_str) = row.get::<String>(0)
        && let Ok(parsed) = serde_json::from_str::<AppConfig>(&val_str)
    {
        config = parsed;
        loaded_from_db = true;
    }

    // A clean install starts from database-backed defaults. Legacy working-
    // directory files are intentionally left untouched for manual recovery.
    if !loaded_from_db
        && let Ok(conn) = crate::db::get_conn().await
        && let Ok(serialized) = serde_json::to_string(&config)
    {
        let _ = conn
            .execute(
                "INSERT OR REPLACE INTO settings (key, value) VALUES ('app_config', ?)",
                [serialized],
            )
            .await;
    }

    let migrated = config.migrate();
    if migrated
        && loaded_from_db
        && let Ok(conn) = crate::db::get_conn().await
        && let Ok(serialized) = serde_json::to_string(&config)
    {
        let _ = conn
            .execute(
                "INSERT OR REPLACE INTO settings (key, value) VALUES ('app_config', ?)",
                [serialized],
            )
            .await;
    }

    let _ = APP_CONFIG.set(RwLock::new(config));
}

pub fn load_config() -> AppConfig {
    if let Some(lock) = APP_CONFIG.get()
        && let Ok(guard) = lock.read()
    {
        return guard.clone();
    }
    AppConfig::default()
}

pub fn with_config<R>(read: impl FnOnce(&AppConfig) -> R) -> R {
    if let Some(lock) = APP_CONFIG.get()
        && let Ok(config) = lock.read()
    {
        return read(&config);
    }
    read(&AppConfig::default())
}

pub fn save_config(config: &AppConfig) {
    if let Some(lock) = APP_CONFIG.get()
        && let Ok(mut guard) = lock.write()
    {
        *guard = config.clone();
    }

    let config_cloned = config.clone();
    tokio::spawn(async move {
        if let Ok(conn) = crate::db::get_conn().await
            && let Ok(serialized) = serde_json::to_string(&config_cloned)
        {
            let _ = conn
                .execute(
                    "INSERT OR REPLACE INTO settings (key, value) VALUES ('app_config', ?)",
                    [serialized],
                )
                .await;
        }
    });
}

pub async fn save_config_async(config: &AppConfig) -> anyhow::Result<()> {
    if let Some(lock) = APP_CONFIG.get()
        && let Ok(mut guard) = lock.write()
    {
        *guard = config.clone();
    }
    let serialized = serde_json::to_string(config)?;
    let conn = crate::db::get_conn().await?;
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES ('app_config', ?)",
        [serialized],
    )
    .await?;
    Ok(())
}

/// UI-agnostic 8-bit sRGBA color parsed from a hex string.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RgbaColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

/// Parses `#RRGGBB` or `#RRGGBBAA` into an [`RgbaColor`].
#[must_use]
pub fn parse_rgba_hex(hex: &str) -> Option<RgbaColor> {
    let hex = hex.trim_start_matches('#');
    if hex.len() == 6 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        Some(RgbaColor { r, g, b, a: 255 })
    } else if hex.len() == 8 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
        Some(RgbaColor { r, g, b, a })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_moves_the_shipped_hover_delay_forward() {
        // A stored value shadows the default, so without this the threshold
        // stays at 500ms however the default is edited.
        let mut config = AppConfig {
            config_version: 2,
            hover_trailer_preview_delay_ms: LEGACY_HOVER_PREVIEW_DELAY_MS,
            ..Default::default()
        };

        assert!(config.migrate());
        assert_eq!(config.config_version, 3);
        assert_eq!(
            config.hover_trailer_preview_delay_ms,
            DEFAULT_HOVER_PREVIEW_DELAY_MS
        );
    }

    #[test]
    fn migration_keeps_a_deliberately_chosen_hover_delay() {
        let mut config = AppConfig {
            config_version: 2,
            hover_trailer_preview_delay_ms: 250,
            ..Default::default()
        };

        assert!(config.migrate());
        assert_eq!(config.hover_trailer_preview_delay_ms, 250);
    }

    #[test]
    fn old_thumbfast_setting_deserializes_under_the_new_name() {
        let config: AppConfig = serde_json::from_str(r#"{"thumbfast_enabled":false}"#)
            .expect("legacy thumbnail setting should deserialize");
        assert!(!config.thumbnail_previews_enabled);
    }

    #[test]
    fn thumbnail_setting_serializes_only_the_new_name() {
        let serialized = serde_json::to_string(&AppConfig::default()).expect("serialize config");
        assert!(serialized.contains("thumbnail_previews_enabled"));
        assert!(!serialized.contains("thumbfast_enabled"));
    }
}
