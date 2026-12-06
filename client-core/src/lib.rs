//! UI-agnostic application core for Stremio Native.
//!
//! This crate owns all non-UI state, domain logic, `stremio-core` runtime
//! orchestration, persistence, downloads, local media scanning, playback
//! coordination, and native OS integrations with zero UI-toolkit dependencies.

pub mod app_model;
pub mod app_session;
pub mod backup;
pub mod community_addons;
pub mod config;
pub mod crash_handler;
pub mod customization;
pub mod db;
pub mod deep_link;
pub mod diagnostics;
pub mod discord;
pub mod downloads;
pub mod event_loop;
pub mod gpu_prewarm;
pub mod image_cache;
pub mod integrations;
pub mod local_library;
pub mod localization;
pub mod lock_handler;
pub mod logger;
pub mod media_session;
pub mod metadata_enrichment;
pub mod models;
pub mod mpv_integration;
pub mod navigation;
pub mod network_tools;
pub mod paths;
pub mod performance;
pub mod playback;
pub mod player_features;
#[cfg(feature = "plugins")]
pub mod plugins;
pub mod preview_player;
pub mod profiles;
pub mod ratings;
pub mod runtime_host;
pub mod secure_settings;
pub mod shaders;
pub mod shortcuts;
pub mod single_instance;
pub mod theintrodb;
pub mod theme_studio;
pub mod thumbnail_preview;
pub mod ui;
pub mod ui_state;
pub mod updater;

pub use app_model::{AppModel, AppModelField, format_rate};
pub use discord::DiscordRpc;
pub use navigation::{DetailsPresentation, NavigationController, NavigationIntent, Tab};
