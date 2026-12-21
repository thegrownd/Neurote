use axum::extract::{Extension, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use http::{header, HeaderMap, HeaderValue, StatusCode};
use neuroute_core::error::{CoreError, ErrorCode, ErrorEnvelope};
use neuroute_core::health::DependencyCheck;
use neuroute_core::types::RequestId;
use neuroute_observability::PROMETHEUS_CONTENT_TYPE;
use serde::Serialize;
use subtle::ConstantTimeEq;

use crate::error::ApiError;
use crate::GatewayState;

#[derive(Debug, Serialize)]
pub struct HealthResponse {
    pub status: &'static str,
    pub service: &'static str,
    pub version: String,
}

#[derive(Debug, Serialize)]
pub struct ReadinessChecks {
    pub database: DependencyCheck,
}

#[derive(Debug, Serialize)]
pub struct ReadinessResponse {
    pub status: &'static str,
    pub request_id: String,
    pub checks: ReadinessChecks,
}

/// `GET /health` — Liveness probe (`FR-OBS-005`).
///
/// Confirms the gateway HTTP runtime is alive without querying external dependencies.
pub async fn health(State(state): State<GatewayState>) -> impl IntoResponse {
    (
        StatusCode::OK,
        Json(HealthResponse {
            status: "ok",
            service: "neuroute",
            version: state.service_version,
        }),
    )
}

/// `GET /ready` — Readiness probe (`FR-OBS-005`, `FR-DEPLOY-004`).
///
/// Immediately returns `503 Service Unavailable` (`status: "draining"`) once graceful shutdown
/// starts so load balancers stop routing new traffic. Otherwise checks PostgreSQL connectivity.
pub async fn ready(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
) -> impl IntoResponse {
    if state.shutdown.is_draining() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ReadinessResponse {
                status: "draining",
                request_id: request_id.as_str().to_owned(),
                checks: ReadinessChecks {
                    database: DependencyCheck::down("server_draining"),
                },
            }),
        );
    }

    let report = state.readiness.check_readiness().await;
    let status_code = if report.ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };

    let status_label = if report.ready { "ready" } else { "not_ready" };

    (
        status_code,
        Json(ReadinessResponse {
            status: status_label,
            request_id: request_id.as_str().to_owned(),
            checks: ReadinessChecks {
                database: report.database,
            },
        }),
    )
}

/// `GET /metrics` — Prometheus exposition endpoint (`FR-OBS-002`, `FR-OBS-005`, `AC-042`).
///
/// Enforces optional constant-time bearer token verification when `NEUROUTE_METRICS_TOKEN` is set.
pub async fn metrics(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    if !state.security.metrics_enabled {
        return Err(ApiError::new(
            CoreError::NotFound("The metrics endpoint is disabled.".to_owned()),
            request_id,
        ));
    }

    if let Some(expected_token) = &state.security.metrics_bearer_token {
        let presented = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|raw| {
                raw.strip_prefix("Bearer ")
                    .or_else(|| raw.strip_prefix("bearer "))
            })
            .map(str::trim);

        let authorized = presented.is_some_and(|candidate| {
            let expected_bytes = expected_token.expose_secret().as_bytes();
            let candidate_bytes = candidate.as_bytes();
            expected_bytes.len() == candidate_bytes.len()
                && bool::from(expected_bytes.ct_eq(candidate_bytes))
        });

        if !authorized {
            return Err(ApiError::new(
                CoreError::Unauthorized("Valid metrics bearer token is required.".to_owned()),
                request_id,
            ));
        }
    }

    let body = state.metrics.render_prometheus();
    let mut response = (StatusCode::OK, body).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(PROMETHEUS_CONTENT_TYPE),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

/// Fallback handler returning the canonical NEUROUTE error envelope (`NR-SRS-001 Section 8.4`).
pub async fn not_found(Extension(request_id): Extension<RequestId>) -> impl IntoResponse {
    let envelope = ErrorEnvelope::new(
        ErrorCode::InvalidRequest,
        "The requested endpoint does not exist.",
        &request_id,
        None,
    );
    let mut response = (StatusCode::NOT_FOUND, Json(envelope)).into_response();
    response.extensions_mut().insert(ErrorCode::InvalidRequest);
    response
}
