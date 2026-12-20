use std::time::Instant;

use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use http::header::HeaderName;
use http::HeaderValue;
use neuroute_core::types::RequestId;
use tracing::Instrument;

/// Canonical correlation ID HTTP header (FR-API-007).
pub const REQUEST_ID_HEADER: HeaderName = HeaderName::from_static("x-request-id");

/// Attaches a validated or freshly generated [`RequestId`] to every request, propagates it into
/// structured tracing spans, and echoes it in the response `x-request-id` header.
///
/// Request and response bodies and sensitive headers are never logged (FR-OBS-004, NFR-PRIV-001).
pub async fn request_id_and_trace_middleware(mut request: Request, next: Next) -> Response {
    let request_id = request
        .headers()
        .get(&REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(RequestId::parse_header)
        .unwrap_or_else(RequestId::generate);

    let method = request.method().clone();
    let path = request.uri().path().to_owned();

    request.extensions_mut().insert(request_id.clone());

    let span = tracing::info_span!(
        "http_request",
        request_id = %request_id,
        method = %method,
        path = %path
    );

    let start = Instant::now();
    let mut response = next.run(request).instrument(span.clone()).await;
    let latency_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);

    if let Ok(header_value) = HeaderValue::from_str(request_id.as_str()) {
        response
            .headers_mut()
            .insert(REQUEST_ID_HEADER, header_value);
    }

    let status = response.status().as_u16();
    span.in_scope(|| {
        tracing::info!(
            status = status,
            latency_ms = latency_ms,
            "completed HTTP request"
        );
    });

    response
}
