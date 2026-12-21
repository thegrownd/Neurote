use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::types::RequestId;

/// Canonical internal error codes defined in NR-SRS-001 Section 12.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    InvalidRequest,
    Unauthorized,
    Forbidden,
    ModelNotFound,
    ModelUnavailable,
    ProviderUnavailable,
    ProviderTimeout,
    RateLimited,
    RoutingFailed,
    UpstreamError,
    InternalError,
}

impl ErrorCode {
    /// Returns the canonical `SCREAMING_SNAKE_CASE` wire representation (`NR-SRS-001 §12.1`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRequest => "INVALID_REQUEST",
            Self::Unauthorized => "UNAUTHORIZED",
            Self::Forbidden => "FORBIDDEN",
            Self::ModelNotFound => "MODEL_NOT_FOUND",
            Self::ModelUnavailable => "MODEL_UNAVAILABLE",
            Self::ProviderUnavailable => "PROVIDER_UNAVAILABLE",
            Self::ProviderTimeout => "PROVIDER_TIMEOUT",
            Self::RateLimited => "RATE_LIMITED",
            Self::RoutingFailed => "ROUTING_FAILED",
            Self::UpstreamError => "UPSTREAM_ERROR",
            Self::InternalError => "INTERNAL_ERROR",
        }
    }

    /// Maps a canonical NEUROUTE error code to its standard HTTP status code.
    #[must_use]
    pub const fn http_status_code(self) -> u16 {
        match self {
            Self::InvalidRequest => 400,
            Self::Unauthorized => 401,
            Self::Forbidden => 403,
            Self::ModelNotFound => 404,
            Self::RateLimited => 429,
            Self::InternalError => 500,
            Self::UpstreamError => 502,
            Self::ModelUnavailable | Self::ProviderUnavailable | Self::RoutingFailed => 503,
            Self::ProviderTimeout => 504,
        }
    }

    /// Indicates whether this error class is potentially retryable, subject to safe retry policy.
    #[must_use]
    pub const fn is_retryable(self) -> bool {
        matches!(
            self,
            Self::ProviderUnavailable | Self::ProviderTimeout | Self::RateLimited
        )
    }
}

/// Standardized public error envelope defined in NR-SRS-001 Section 8.4.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorEnvelope {
    pub error: ErrorBody,
}

/// Inner error object of [`ErrorEnvelope`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: ErrorCode,
    pub message: String,
    pub request_id: String,
    pub details: Option<serde_json::Value>,
}

impl ErrorEnvelope {
    #[must_use]
    pub fn new(
        code: ErrorCode,
        message: impl Into<String>,
        request_id: &RequestId,
        details: Option<serde_json::Value>,
    ) -> Self {
        Self {
            error: ErrorBody {
                code,
                message: message.into(),
                request_id: request_id.as_str().to_owned(),
                details,
            },
        }
    }
}

/// Domain-level error type independent of HTTP or storage frameworks.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("invalid request: {0}")]
    InvalidRequest(String),

    #[error("context limit exceeded: {0}")]
    ContextLimit(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("unauthorized: {0}")]
    Unauthorized(String),

    #[error("forbidden: {0}")]
    Forbidden(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("model not found: {0}")]
    ModelNotFound(String),

    #[error("model unavailable: {0}")]
    ModelUnavailable(String),

    #[error("provider unavailable: {0}")]
    ProviderUnavailable(String),

    #[error("network error: {0}")]
    NetworkError(String),

    #[error("provider timeout: {0}")]
    ProviderTimeout(String),

    #[error("rate limited: {0}")]
    RateLimited(String),

    #[error("routing failed: {0}")]
    RoutingFailed(String),

    #[error("upstream error: {0}")]
    UpstreamError(String),

    #[error("internal error: {0}")]
    Internal(String),
}

impl CoreError {
    #[must_use]
    pub const fn error_code(&self) -> ErrorCode {
        match self {
            Self::InvalidRequest(_) | Self::ContextLimit(_) | Self::Conflict(_) => {
                ErrorCode::InvalidRequest
            }
            Self::Unauthorized(_) => ErrorCode::Unauthorized,
            Self::Forbidden(_) => ErrorCode::Forbidden,
            Self::NotFound(_) | Self::ModelNotFound(_) => ErrorCode::ModelNotFound,
            Self::ModelUnavailable(_) => ErrorCode::ModelUnavailable,
            Self::ProviderUnavailable(_) | Self::NetworkError(_) => ErrorCode::ProviderUnavailable,
            Self::ProviderTimeout(_) => ErrorCode::ProviderTimeout,
            Self::RateLimited(_) => ErrorCode::RateLimited,
            Self::RoutingFailed(_) => ErrorCode::RoutingFailed,
            Self::UpstreamError(_) => ErrorCode::UpstreamError,
            Self::Internal(_) => ErrorCode::InternalError,
        }
    }

    /// HTTP status code associated with this error.
    #[must_use]
    pub const fn http_status_code(&self) -> u16 {
        match self {
            Self::Conflict(_) => 409,
            Self::NotFound(_) => 404,
            _ => self.error_code().http_status_code(),
        }
    }

    /// Converts the error into a safe client-facing [`ErrorEnvelope`].
    ///
    /// Internal details are never exposed for [`CoreError::Internal`].
    #[must_use]
    pub fn to_error_envelope(&self, request_id: &RequestId) -> ErrorEnvelope {
        let message = match self {
            Self::InvalidRequest(msg)
            | Self::ContextLimit(msg)
            | Self::Conflict(msg)
            | Self::Unauthorized(msg)
            | Self::Forbidden(msg)
            | Self::NotFound(msg)
            | Self::ModelNotFound(msg)
            | Self::ModelUnavailable(msg)
            | Self::ProviderUnavailable(msg)
            | Self::NetworkError(msg)
            | Self::ProviderTimeout(msg)
            | Self::RateLimited(msg)
            | Self::RoutingFailed(msg)
            | Self::UpstreamError(msg) => msg.clone(),
            Self::Internal(_) => "An internal server error occurred.".to_owned(),
        };

        ErrorEnvelope::new(self.error_code(), message, request_id, None)
    }
}
