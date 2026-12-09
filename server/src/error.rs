//! HTTP error types and Axum response conversion for `server`.

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use std::borrow::Cow;

/// JSON error wrapper returned by HTTP API endpoints.
#[derive(Debug, serde::Serialize)]
pub struct ErrorEnvelope {
    /// Error payload.
    pub error: ErrorDetail,
}

/// Inner error message payload.
#[derive(Debug, serde::Serialize)]
pub struct ErrorDetail {
    /// Human-readable error description.
    pub message: String,
}

/// Application error type mapped to HTTP status codes.
#[derive(Debug)]
pub enum AppError {
    /// Resource was not found (`404`).
    NotFound(String),
    /// Request parameters or body were invalid (`400`).
    BadRequest(String),
    /// Byte range header was invalid or out of bounds (`416`).
    RangeNotSatisfiable(String),
    /// Upstream or torrent operation timed out (`504`).
    Timeout(String),
    /// Feature or endpoint is unsupported (`501`).
    Unsupported(Cow<'static, str>),
    /// Unexpected internal server error (`500`).
    Internal(anyhow::Error),
}

impl AppError {
    /// Creates a `404 Not Found` error.
    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::NotFound(msg.into())
    }

    /// Creates a `400 Bad Request` error.
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self::BadRequest(msg.into())
    }

    /// Creates a `416 Range Not Satisfiable` error.
    pub fn range_not_satisfiable(msg: impl Into<String>) -> Self {
        Self::RangeNotSatisfiable(msg.into())
    }

    /// Creates a `504 Gateway Timeout` error.
    pub fn timeout(msg: impl Into<String>) -> Self {
        Self::Timeout(msg.into())
    }

    /// Creates a `501 Not Implemented` error.
    pub fn unsupported(feature: impl Into<Cow<'static, str>>) -> Self {
        Self::Unsupported(feature.into())
    }

    /// Creates a `500 Internal Server Error`.
    pub fn internal(err: impl Into<anyhow::Error>) -> Self {
        Self::Internal(err.into())
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(msg) => write!(f, "Not found: {msg}"),
            Self::BadRequest(msg) => write!(f, "Bad request: {msg}"),
            Self::RangeNotSatisfiable(msg) => write!(f, "Range not satisfiable: {msg}"),
            Self::Timeout(msg) => write!(f, "Gateway timeout: {msg}"),
            Self::Unsupported(feature) => write!(f, "Unsupported feature: {feature}"),
            Self::Internal(err) => write!(f, "Internal error: {err}"),
        }
    }
}

impl std::error::Error for AppError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Internal(err) => Some(err.as_ref()),
            _ => None,
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::NotFound(msg) => (StatusCode::NOT_FOUND, msg),
            Self::BadRequest(msg) => (StatusCode::BAD_REQUEST, msg),
            Self::RangeNotSatisfiable(msg) => (StatusCode::RANGE_NOT_SATISFIABLE, msg),
            Self::Timeout(msg) => (StatusCode::GATEWAY_TIMEOUT, msg),
            Self::Unsupported(feature) => {
                tracing::warn!(%feature, "Stremio feature is not implemented");
                (
                    StatusCode::NOT_IMPLEMENTED,
                    format!("{feature} is not implemented"),
                )
            }
            Self::Internal(err) => {
                tracing::error!(error = ?err, "Internal server error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Internal server error".to_string(),
                )
            }
        };

        (
            status,
            Json(ErrorEnvelope {
                error: ErrorDetail { message },
            }),
        )
            .into_response()
    }
}

impl From<enginefs::error::EngineError> for AppError {
    fn from(err: enginefs::error::EngineError) -> Self {
        match err {
            enginefs::error::EngineError::TorrentNotFound(msg)
            | enginefs::error::EngineError::FileNotFound(msg) => Self::NotFound(msg),
            enginefs::error::EngineError::FileIndexOutOfRange { index, max } => Self::BadRequest(
                format!("File index {index} out of range (total files: {max})"),
            ),
            enginefs::error::EngineError::InvalidTrack(msg) => Self::BadRequest(msg),
            enginefs::error::EngineError::Timeout(msg) => Self::Timeout(msg),
            other => Self::Internal(anyhow::anyhow!(other)),
        }
    }
}

impl From<anyhow::Error> for AppError {
    fn from(err: anyhow::Error) -> Self {
        Self::Internal(err)
    }
}

impl From<std::io::Error> for AppError {
    fn from(err: std::io::Error) -> Self {
        Self::Internal(err.into())
    }
}

/// Convenience `Result` alias defaulting to [`AppError`].
pub type AppResult<T = Response> = Result<T, AppError>;
