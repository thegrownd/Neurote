use axum::extract::rejection::JsonRejection;
use axum::response::{IntoResponse, Response};
use axum::Json;
use http::StatusCode;
use neuroute_core::error::CoreError;
use neuroute_core::types::RequestId;

/// HTTP error wrapper ensuring every error response obeys the canonical NEUROUTE error envelope
/// (`NR-SRS-001 Section 8.4`) and never leaks stack traces or internal secrets.
#[derive(Debug)]
pub struct ApiError {
    pub inner: CoreError,
    pub request_id: RequestId,
    pub status_override: Option<StatusCode>,
}

impl ApiError {
    #[must_use]
    pub const fn new(inner: CoreError, request_id: RequestId) -> Self {
        Self {
            inner,
            request_id,
            status_override: None,
        }
    }

    #[must_use]
    pub const fn with_status(inner: CoreError, request_id: RequestId, status: StatusCode) -> Self {
        Self {
            inner,
            request_id,
            status_override: Some(status),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let error_code = self.inner.error_code();
        let status = self.status_override.unwrap_or_else(|| {
            StatusCode::from_u16(self.inner.http_status_code())
                .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
        });
        let envelope = self.inner.to_error_envelope(&self.request_id);
        let mut response = (status, Json(envelope)).into_response();
        response.extensions_mut().insert(error_code);
        response
    }
}

/// Unwraps an Axum JSON extraction result, converting malformed JSON rejections into a canonical
/// `INVALID_REQUEST` [`ApiError`] with the current `request_id`, while preserving `413 Payload Too
/// Large` when a body exceeds [`tower_http::limit::RequestBodyLimitLayer`].
///
/// # Errors
/// Returns [`ApiError`] with `ErrorCode::InvalidRequest` when JSON parsing or body buffering fails.
pub fn extract_json<T>(
    payload: Result<Json<T>, JsonRejection>,
    request_id: &RequestId,
) -> Result<T, ApiError> {
    match payload {
        Ok(Json(value)) => Ok(value),
        Err(rejection) if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            Err(ApiError::with_status(
                CoreError::InvalidRequest(
                    "Request payload exceeds maximum allowed size.".to_owned(),
                ),
                request_id.clone(),
                StatusCode::PAYLOAD_TOO_LARGE,
            ))
        }
        Err(rejection) => Err(ApiError::new(
            CoreError::InvalidRequest(format!("Invalid JSON payload: {}", rejection.body_text())),
            request_id.clone(),
        )),
    }
}
