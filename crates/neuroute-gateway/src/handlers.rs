use axum::extract::{Extension, State};
use axum::response::IntoResponse;
use axum::Json;
use http::StatusCode;
use neuroute_core::error::{ErrorCode, ErrorEnvelope};
use neuroute_core::health::DependencyCheck;
use neuroute_core::types::RequestId;
use serde::Serialize;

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

/// `GET /health` — Liveness probe (FR-OBS-005).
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

/// `GET /ready` — Readiness probe (FR-OBS-005).
///
/// Verifies critical backend dependencies (PostgreSQL) before declaring the instance ready.
pub async fn ready(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
) -> impl IntoResponse {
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

/// Fallback handler returning the canonical NEUROUTE error envelope (NR-SRS-001 Section 8.4).
pub async fn not_found(Extension(request_id): Extension<RequestId>) -> impl IntoResponse {
    let envelope = ErrorEnvelope::new(
        ErrorCode::InvalidRequest,
        "The requested endpoint does not exist.",
        &request_id,
        None,
    );
    (StatusCode::NOT_FOUND, Json(envelope))
}
