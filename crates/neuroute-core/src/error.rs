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

    #[error("unauthorized: {0}")]
    Unauthorized(String),

    #[error("forbidden: {0}")]
    Forbidden(String),

    #[error("model not found: {0}")]
    ModelNotFound(String),

    #[error("service unavailable: {0}")]
    ServiceUnavailable(String),

    #[error("internal error: {0}")]
    Internal(String),
}

impl CoreError {
    #[must_use]
    pub const fn error_code(&self) -> ErrorCode {
        match self {
            Self::InvalidRequest(_) => ErrorCode::InvalidRequest,
            Self::Unauthorized(_) => ErrorCode::Unauthorized,
            Self::Forbidden(_) => ErrorCode::Forbidden,
            Self::ModelNotFound(_) => ErrorCode::ModelNotFound,
            Self::ServiceUnavailable(_) => ErrorCode::ProviderUnavailable,
            Self::Internal(_) => ErrorCode::InternalError,
        }
    }

    /// Converts the error into a safe client-facing [`ErrorEnvelope`].
    ///
    /// Internal details are never exposed for [`CoreError::Internal`].
    #[must_use]
    pub fn to_error_envelope(&self, request_id: &RequestId) -> ErrorEnvelope {
        let message = match self {
            Self::InvalidRequest(msg)
            | Self::Unauthorized(msg)
            | Self::Forbidden(msg)
            | Self::ModelNotFound(msg)
            | Self::ServiceUnavailable(msg) => msg.clone(),
            Self::Internal(_) => "An internal server error occurred.".to_owned(),
        };

        ErrorEnvelope::new(self.error_code(), message, request_id, None)
    }
}
