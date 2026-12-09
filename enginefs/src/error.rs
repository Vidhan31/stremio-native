//! Error types for `EngineFS`.

use std::sync::Arc;
use thiserror::Error;

/// Core error type for `EngineFS` operations.
#[derive(Debug, Clone, Error)]
pub enum EngineError {
    /// Requested torrent info hash is not loaded in the engine.
    #[error("Torrent not found: {0}")]
    TorrentNotFound(String),

    /// Requested file path or name was not found in the torrent.
    #[error("File not found: {0}")]
    FileNotFound(String),

    /// Requested file index is out of bounds.
    #[error("File index {index} out of range (total files: {max})")]
    FileIndexOutOfRange {
        /// Requested zero-based file index.
        index: usize,
        /// Total number of files in the torrent.
        max: usize,
    },

    /// Native torrent session error.
    #[error("Session error: {0}")]
    Session(String),

    /// Internal alert channel error.
    #[error("Alert channel error: {0}")]
    Alert(String),

    /// Playback request was superseded by a newer request.
    #[error("Playback request was superseded: {0}")]
    Superseded(String),

    /// Operation exceeded its timeout.
    #[error("Operation timed out: {0}")]
    Timeout(String),

    /// Archive extraction failed.
    #[error("Extraction failed: {0}")]
    Extraction(String),

    /// Media probing failed.
    #[error("Media probe failed: {0}")]
    Probe(String),

    /// Embedded subtitle or audio track is invalid.
    #[error("Invalid embedded track: {0}")]
    InvalidTrack(String),

    /// Standard I/O error.
    #[error("I/O error: {0}")]
    Io(Arc<std::io::Error>),

    /// HTTP or network client error.
    #[error("Network error: {0}")]
    Network(Arc<reqwest::Error>),

    /// JSON serialization or deserialization error.
    #[error("JSON error: {0}")]
    Json(Arc<serde_json::Error>),

    /// Catch-all internal engine error.
    #[error("Internal engine error: {0}")]
    Other(String),
}

impl From<std::io::Error> for EngineError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(Arc::new(err))
    }
}

impl From<reqwest::Error> for EngineError {
    fn from(err: reqwest::Error) -> Self {
        Self::Network(Arc::new(err))
    }
}

impl From<serde_json::Error> for EngineError {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(Arc::new(err))
    }
}

impl From<anyhow::Error> for EngineError {
    fn from(err: anyhow::Error) -> Self {
        Self::Other(err.to_string())
    }
}

/// Result type alias for `EngineFS` operations.
pub type Result<T, E = EngineError> = std::result::Result<T, E>;
