use std::str::FromStr;

use axum::extract::rejection::JsonRejection;
use axum::extract::{Extension, Path, Query, Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use http::StatusCode;
use neuroute_core::error::CoreError;
use neuroute_core::model::{ModelFilter, ModelStatus, RegisterModelCommand, UpdateModelCommand};
use neuroute_core::provider::{
    AuthType, CreateProviderCommand, DeleteProviderOutcome, ProviderStatus, ProviderType,
    UpdateProviderCommand,
};
use neuroute_core::routing::{CreateRoutingPolicyCommand, UpdateRoutingPolicyCommand};
use neuroute_core::types::{RequestId, SecretString};
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::error::{extract_json, ApiError};
use crate::GatewayState;

/// Transitional constant-time admin bootstrap token middleware protecting `/api/admin/*` before
/// full Phase 4 RBAC & session management (`NFR-SEC-007`).
pub async fn admin_auth_middleware(
    State(state): State<GatewayState>,
    request: Request,
    next: Next,
) -> Response {
    let Some(expected) = &state.admin_bootstrap_token else {
        return next.run(request).await;
    };

    let request_id = request
        .extensions()
        .get::<RequestId>()
        .cloned()
        .unwrap_or_else(RequestId::generate);

    let provided = request
        .headers()
        .get(http::header::AUTHORIZATION)
        .and_then(|val| val.to_str().ok())
        .and_then(|raw| raw.strip_prefix("Bearer "))
        .map(str::trim);

    let authorized = provided.is_some_and(|token| {
        let a = token.as_bytes();
        let b = expected.expose_secret().as_bytes();
        a.len() == b.len() && bool::from(a.ct_eq(b))
    });

    if !authorized {
        return ApiError::new(
            CoreError::Unauthorized("Valid administrator credentials are required.".to_owned()),
            request_id,
        )
        .into_response();
    }

    next.run(request).await
}

#[derive(Debug, Serialize)]
struct ListResponse<T> {
    data: Vec<T>,
}

#[derive(Debug, Deserialize)]
pub struct CreateProviderPayload {
    pub name: String,
    pub slug: String,
    pub provider_type: ProviderType,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub auth_type: Option<AuthType>,
    #[serde(default)]
    pub timeout_ms: Option<i32>,
    #[serde(default = "default_provider_active")]
    pub status: ProviderStatus,
    #[serde(default)]
    pub credential_name: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
}

const fn default_provider_active() -> ProviderStatus {
    ProviderStatus::Active
}

#[derive(Debug, Deserialize)]
pub struct UpdateProviderPayload {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub auth_type: Option<AuthType>,
    #[serde(default)]
    pub timeout_ms: Option<i32>,
    #[serde(default)]
    pub status: Option<ProviderStatus>,
    #[serde(default)]
    pub credential_name: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DeleteProviderQuery {
    #[serde(default)]
    pub disable_only: bool,
}

#[derive(Debug, Serialize)]
struct DeleteProviderResponse {
    id: Uuid,
    outcome: DeleteProviderOutcome,
}

#[derive(Debug, Serialize)]
struct ConnectionTestResponse {
    request_id: String,
    #[serde(flatten)]
    result: neuroute_core::provider::ConnectionTestResult,
}

#[derive(Debug, Deserialize)]
pub struct ListModelsQuery {
    #[serde(default)]
    pub provider_id: Option<Uuid>,
    #[serde(default)]
    pub status: Option<String>,
}

/// `GET /api/admin/providers`
pub async fn list_providers(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
) -> Result<impl IntoResponse, ApiError> {
    let data = state
        .providers
        .list_providers()
        .await
        .map_err(|err| ApiError::new(err, request_id))?;
    Ok((StatusCode::OK, Json(ListResponse { data })))
}

/// `POST /api/admin/providers`
pub async fn create_provider(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    payload: Result<Json<CreateProviderPayload>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let body = extract_json(payload, &request_id)?;
    let command = CreateProviderCommand {
        name: body.name,
        slug: body.slug,
        provider_type: body.provider_type,
        base_url: body.base_url,
        auth_type: body.auth_type,
        timeout_ms: body.timeout_ms,
        status: body.status,
        credential_name: body.credential_name,
        api_key: body.api_key.map(SecretString::new),
    };

    let created = state
        .providers
        .create_provider(command)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    Ok((StatusCode::CREATED, Json(created)))
}

/// `GET /api/admin/providers/{id}`
pub async fn get_provider(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let provider = state
        .providers
        .get_provider(id)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;
    Ok((StatusCode::OK, Json(provider)))
}

/// `PATCH /api/admin/providers/{id}`
pub async fn update_provider(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Path(id): Path<Uuid>,
    payload: Result<Json<UpdateProviderPayload>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let body = extract_json(payload, &request_id)?;
    let command = UpdateProviderCommand {
        name: body.name,
        base_url: body.base_url,
        auth_type: body.auth_type,
        timeout_ms: body.timeout_ms,
        status: body.status,
        credential_name: body.credential_name,
        api_key: body.api_key.map(SecretString::new),
    };

    let updated = state
        .providers
        .update_provider(id, command)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    Ok((StatusCode::OK, Json(updated)))
}

/// `DELETE /api/admin/providers/{id}`
pub async fn delete_provider(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Path(id): Path<Uuid>,
    Query(query): Query<DeleteProviderQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let outcome = state
        .providers
        .delete_provider(id, query.disable_only)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    Ok((StatusCode::OK, Json(DeleteProviderResponse { id, outcome })))
}

/// `POST /api/admin/providers/{id}/test` (`FR-PROV-004`, `AC-013`)
pub async fn test_provider(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let result = state
        .providers
        .test_provider_connection(id, &request_id)
        .await
        .map_err(|err| ApiError::new(err, request_id.clone()))?;

    Ok((
        StatusCode::OK,
        Json(ConnectionTestResponse {
            request_id: request_id.as_str().to_owned(),
            result,
        }),
    ))
}

/// `GET /api/admin/models`
pub async fn list_models(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Query(query): Query<ListModelsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let status = match query.status {
        Some(raw) if !raw.trim().is_empty() => {
            let parsed = ModelStatus::from_str(&raw)
                .map_err(|msg| ApiError::new(CoreError::InvalidRequest(msg), request_id.clone()))?;
            Some(parsed)
        }
        _ => None,
    };

    let filter = ModelFilter {
        provider_id: query.provider_id,
        status,
    };

    let data = state
        .models
        .list_models(&filter)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    Ok((StatusCode::OK, Json(ListResponse { data })))
}

/// `POST /api/admin/models` (`FR-MOD-001`, `AC-014`)
pub async fn register_model(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    payload: Result<Json<RegisterModelCommand>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let command = extract_json(payload, &request_id)?;
    let model = state
        .models
        .register_model(command)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    Ok((StatusCode::CREATED, Json(model)))
}

/// `PATCH /api/admin/models/{id}` (`FR-MOD-001`, `FR-MOD-003`)
pub async fn update_model(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Path(id): Path<Uuid>,
    payload: Result<Json<UpdateModelCommand>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let command = extract_json(payload, &request_id)?;
    let model = state
        .models
        .update_model(id, command)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    Ok((StatusCode::OK, Json(model)))
}

/// `GET /api/admin/routing-policies` (`NR-SRS-001 §8.3`)
pub async fn list_routing_policies(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
) -> Result<impl IntoResponse, ApiError> {
    let data = state
        .routing_policies
        .list_policies()
        .await
        .map_err(|err| ApiError::new(err, request_id))?;
    Ok((StatusCode::OK, Json(ListResponse { data })))
}

/// `POST /api/admin/routing-policies` (`NR-SRS-001 §8.3`, `AC-018`)
pub async fn create_routing_policy(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    payload: Result<Json<CreateRoutingPolicyCommand>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let command = extract_json(payload, &request_id)?;
    let policy = state
        .routing_policies
        .create_policy(command)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;
    Ok((StatusCode::CREATED, Json(policy)))
}

/// `PATCH /api/admin/routing-policies/{id}` (`NR-SRS-001 §8.3`, `AC-018`)
pub async fn update_routing_policy(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Path(id): Path<Uuid>,
    payload: Result<Json<UpdateRoutingPolicyCommand>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let command = extract_json(payload, &request_id)?;
    let policy = state
        .routing_policies
        .update_policy(id, command)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;
    Ok((StatusCode::OK, Json(policy)))
}
