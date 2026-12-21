use std::sync::{Arc, OnceLock};
use std::time::Instant;

use axum::extract::{MatchedPath, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use http::header::HeaderName;
use http::HeaderValue;
use neuroute_core::error::ErrorCode;
use neuroute_core::observability::MetricsRecorder;
use neuroute_core::types::RequestId;
use neuroute_observability::extract_w3c_trace_context;
use tracing::Instrument;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use crate::GatewayState;

/// Canonical correlation ID HTTP header (`FR-API-007`).
pub const REQUEST_ID_HEADER: HeaderName = HeaderName::from_static("x-request-id");

/// Lock-free slot populated by [`capture_matched_route_middleware`] after Axum route matching so
/// outer middleware records bounded route templates (never raw UUIDs or scanner paths) as
/// Prometheus labels.
#[derive(Debug, Clone, Default)]
struct MatchedRouteSlot(Arc<OnceLock<String>>);

struct ActiveRequestGuard {
    metrics: Arc<dyn MetricsRecorder>,
}

impl ActiveRequestGuard {
    fn new(metrics: Arc<dyn MetricsRecorder>) -> Self {
        metrics.inc_active_requests();
        Self { metrics }
    }
}

impl Drop for ActiveRequestGuard {
    fn drop(&mut self) {
        self.metrics.dec_active_requests();
    }
}

/// Inner route layer that captures Axum's [`MatchedPath`] template (e.g. `/api/admin/providers/{id}`)
/// into the request's [`MatchedRouteSlot`].
pub async fn capture_matched_route_middleware(request: Request, next: Next) -> Response {
    if let (Some(matched), Some(slot)) = (
        request.extensions().get::<MatchedPath>(),
        request.extensions().get::<MatchedRouteSlot>(),
    ) {
        let _ = slot.0.set(matched.as_str().to_owned());
    }
    next.run(request).await
}

/// Attaches a validated or freshly generated [`RequestId`] to every request, links inbound W3C
/// `traceparent` OpenTelemetry context, tracks active requests and Prometheus HTTP latency/error
/// metrics, and echoes `x-request-id` in the HTTP response (`FR-API-007`, `FR-OBS-001`..`004`).
///
/// Request/response bodies and sensitive headers are NEVER logged or used as metric labels.
pub async fn request_id_and_trace_middleware(
    State(state): State<GatewayState>,
    mut request: Request,
    next: Next,
) -> Response {
    let _active_guard = ActiveRequestGuard::new(state.metrics.clone());

    let request_id = request
        .headers()
        .get(&REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(RequestId::parse_header)
        .unwrap_or_else(RequestId::generate);

    let method = request.method().clone();
    let route_slot = MatchedRouteSlot::default();
    let parent_ctx = extract_w3c_trace_context(request.headers());

    request.extensions_mut().insert(request_id.clone());
    request.extensions_mut().insert(route_slot.clone());

    let span = tracing::info_span!(
        "http_request",
        request_id = %request_id,
        http.method = %method,
        http.route = tracing::field::Empty,
    );
    span.set_parent(parent_ctx);

    let start = Instant::now();
    let mut response = next.run(request).instrument(span.clone()).await;
    let elapsed = start.elapsed();
    let latency_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);

    let route_label = route_slot.0.get().map_or("unmatched", String::as_str);
    span.record("http.route", route_label);

    if let Ok(header_value) = HeaderValue::from_str(request_id.as_str()) {
        response
            .headers_mut()
            .insert(REQUEST_ID_HEADER, header_value);
    }

    let status = response.status().as_u16();
    state
        .metrics
        .record_http_request(method.as_str(), route_label, status, elapsed.as_secs_f64());

    if status >= 400 {
        let error_code = response
            .extensions()
            .get::<ErrorCode>()
            .copied()
            .unwrap_or_else(|| fallback_error_code_for_status(status));
        state.metrics.record_http_error(route_label, error_code);
    }

    span.in_scope(|| {
        tracing::info!(
            status = status,
            latency_ms = latency_ms,
            "completed HTTP request"
        );
    });

    response
}

const fn fallback_error_code_for_status(status: u16) -> ErrorCode {
    match status {
        401 => ErrorCode::Unauthorized,
        403 => ErrorCode::Forbidden,
        404 => ErrorCode::ModelNotFound,
        429 => ErrorCode::RateLimited,
        502 => ErrorCode::UpstreamError,
        503 => ErrorCode::ProviderUnavailable,
        504 => ErrorCode::ProviderTimeout,
        400..=499 => ErrorCode::InvalidRequest,
        _ => ErrorCode::InternalError,
    }
}
