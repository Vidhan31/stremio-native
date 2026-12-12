//! UI-agnostic application core for Stremio Native.
//!
//! This crate owns all non-UI state, domain logic, `stremio-core` runtime
//! orchestration, persistence, and playback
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
pub mod community_addons;
pub mod config;
pub mod crash_handler;
pub mod db;
pub mod deep_link;
pub mod discord;
pub mod event_loop;
pub mod gpu_prewarm;
pub mod image_cache;
pub mod lock_handler;
pub mod logger;
pub mod media_session;
pub mod models;
pub mod navigation;
pub mod paths;
pub mod performance;
pub mod playback;
pub mod player_features;
pub mod profile_scope;
pub mod ratings;
pub mod secure_settings;
pub mod single_instance;
pub mod theintrodb;
pub mod ui;
pub mod ui_state;

pub use app_model::{AppModel, AppModelField, format_rate};
pub use discord::DiscordRpc;
pub use navigation::{DetailsPresentation, NavigationController, NavigationIntent, Tab};
