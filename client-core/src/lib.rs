//! UI-agnostic application core for Stremio Native.
//!
//! This crate owns all non-UI state, domain logic, `stremio-core` runtime
//! orchestration, persistence, downloads, local media scanning, playback
//! coordination, and native OS integrations with zero UI-toolkit dependencies.

#![expect(
    missing_docs,
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    reason = "Internal application core crate consumed only by qt-bridge within the workspace"
)]

macro_rules! impl_opaque_debug {
    ($($type:ty),+ $(,)?) => {
        $(
            impl ::std::fmt::Debug for $type {
                fn fmt(
                    &self,
                    formatter: &mut ::std::fmt::Formatter<'_>,
                ) -> ::std::fmt::Result {
                    formatter
                        .debug_struct(stringify!($type))
                        .finish_non_exhaustive()
                }
            }
        )+
    };
}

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
pub mod navigation;
pub mod network_tools;
pub mod paths;
pub mod performance;
pub mod playback;
pub mod player_features;
#[cfg(feature = "plugins")]
pub mod plugins;
pub mod profile_scope;
pub mod profiles;
pub mod ratings;
pub mod runtime_host;
pub mod secure_settings;
pub mod shortcuts;
pub mod single_instance;
pub mod theintrodb;
pub mod theme_studio;
pub mod ui;
pub mod ui_state;
pub mod updater;

pub use app_model::{AppModel, AppModelField, format_rate};
pub use discord::DiscordRpc;
pub use navigation::{DetailsPresentation, NavigationController, NavigationIntent, Tab};
