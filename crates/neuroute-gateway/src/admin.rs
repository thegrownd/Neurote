use std::str::FromStr;

use axum::extract::rejection::JsonRejection;
use axum::extract::{Extension, Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use http::{HeaderValue, StatusCode};
use neuroute_core::audit::AuditLogFilter;
use neuroute_core::auth::{
    ApiKeyFilter, ApiKeyView, AuthPrincipal, CreateApiKeyCommand, CreateOrganizationCommand,
    CreateProjectCommand, CreateUserCommand, Permission, UpsertOrganizationMemberCommand,
};
use neuroute_core::error::CoreError;
use neuroute_core::model::{ModelFilter, ModelStatus, RegisterModelCommand, UpdateModelCommand};
use neuroute_core::provider::{
    AuthType, CreateProviderCommand, DeleteProviderOutcome, ProviderStatus, ProviderType,
    UpdateProviderCommand,
};
use neuroute_core::routing::{
    CreateRoutingPolicyCommand, UpdateRoutingPolicyCommand, DEFAULT_ORG_ID, DEFAULT_PROJECT_ID,
};
use neuroute_core::types::{RequestId, SecretString};
use neuroute_core::usage::UsageFilter;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::error::{extract_json, ApiError};
use crate::GatewayState;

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

#[derive(Debug, Deserialize)]
pub struct ListApiKeysQuery {
    #[serde(default)]
    pub organization_id: Option<Uuid>,
    #[serde(default)]
    pub project_id: Option<Uuid>,
    #[serde(default)]
    pub include_revoked: bool,
}

#[derive(Debug, Serialize)]
struct CreatedApiKeyResponse {
    #[serde(flatten)]
    api_key: ApiKeyView,
    /// Returned ONCE at creation time; never retrievable again (`FR-AUTH-002`).
    key: String,
}

#[derive(Debug, Deserialize)]
pub struct UsageQuery {
    #[serde(default)]
    pub organization_id: Option<Uuid>,
    #[serde(default)]
    pub project_id: Option<Uuid>,
    #[serde(default)]
    pub api_key_id: Option<Uuid>,
    #[serde(default)]
    pub provider_id: Option<Uuid>,
    #[serde(default)]
    pub model_id: Option<Uuid>,
    #[serde(default)]
    pub from: Option<DateTime<Utc>>,
    #[serde(default)]
    pub to: Option<DateTime<Utc>>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
    #[serde(default)]
    pub format: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AuditLogsQuery {
    #[serde(default)]
    pub organization_id: Option<Uuid>,
    #[serde(default)]
    pub actor_user_id: Option<Uuid>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub resource_type: Option<String>,
    #[serde(default)]
    pub from: Option<DateTime<Utc>>,
    #[serde(default)]
    pub to: Option<DateTime<Utc>>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct OrgScopeQuery {
    #[serde(default)]
    pub organization_id: Option<Uuid>,
}

fn authorize_or_err(
    state: &GatewayState,
    principal: &AuthPrincipal,
    permission: Permission,
    target_org_id: Option<Uuid>,
    request_id: &RequestId,
) -> Result<(), ApiError> {
    state
        .auth
        .authorize(principal, permission, target_org_id)
        .map_err(|err| ApiError::new(err, request_id.clone()))
}

fn resolve_org_filter(
    state: &GatewayState,
    principal: &AuthPrincipal,
    permission: Permission,
    requested_org: Option<Uuid>,
    request_id: &RequestId,
) -> Result<Option<Uuid>, ApiError> {
    authorize_or_err(state, principal, permission, requested_org, request_id)?;
    if principal.role.is_system_admin() {
        Ok(requested_org)
    } else {
        Ok(principal.enforced_org_scope())
    }
}

async fn resolve_authorized_project(
    state: &GatewayState,
    principal: &AuthPrincipal,
    permission: Permission,
    requested_project_id: Option<Uuid>,
    request_id: &RequestId,
) -> Result<(Uuid, Uuid), ApiError> {
    if let Some(pid) = requested_project_id {
        let project = state
            .identity
            .get_project(pid)
            .await
            .map_err(|err| ApiError::new(err, request_id.clone()))?
            .ok_or_else(|| {
                ApiError::new(
                    CoreError::NotFound(format!("Project '{pid}' was not found.")),
                    request_id.clone(),
                )
            })?;
        authorize_or_err(
            state,
            principal,
            permission,
            Some(project.organization_id),
            request_id,
        )?;
        return Ok((project.id, project.organization_id));
    }

    if principal.role.is_system_admin() {
        authorize_or_err(state, principal, permission, None, request_id)?;
        return Ok((DEFAULT_PROJECT_ID, DEFAULT_ORG_ID));
    }

    let org_id = principal.organization_id.ok_or_else(|| {
        ApiError::new(
            CoreError::Forbidden("Principal does not belong to an organization.".to_owned()),
            request_id.clone(),
        )
    })?;
    authorize_or_err(state, principal, permission, Some(org_id), request_id)?;

    let projects = state
        .identity
        .list_projects(Some(org_id))
        .await
        .map_err(|err| ApiError::new(err, request_id.clone()))?;
    let first = projects.first().ok_or_else(|| {
        ApiError::new(
            CoreError::InvalidRequest(
                "Explicit project_id is required because this organization has no project yet."
                    .to_owned(),
            ),
            request_id.clone(),
        )
    })?;
    Ok((first.id, first.organization_id))
}

/// `GET /api/admin/providers`
pub async fn list_providers(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
) -> Result<impl IntoResponse, ApiError> {
    authorize_or_err(
        &state,
        &principal,
        Permission::ProvidersRead,
        None,
        &request_id,
    )?;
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
    Extension(principal): Extension<AuthPrincipal>,
    payload: Result<Json<CreateProviderPayload>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    authorize_or_err(
        &state,
        &principal,
        Permission::ProvidersWrite,
        None,
        &request_id,
    )?;
    let body = extract_json(payload, &request_id)?;
    let has_api_key = body.api_key.is_some();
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

    state
        .audit_logs
        .record_audit(
            &principal,
            None,
            "provider.create",
            "provider",
            Some(created.id),
            json!({
                "name": created.name,
                "slug": created.slug,
                "provider_type": created.provider_type,
                "has_credential": has_api_key,
            }),
        )
        .await;

    Ok((StatusCode::CREATED, Json(created)))
}

/// `GET /api/admin/providers/{id}`
pub async fn get_provider(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    authorize_or_err(
        &state,
        &principal,
        Permission::ProvidersRead,
        None,
        &request_id,
    )?;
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
    Extension(principal): Extension<AuthPrincipal>,
    Path(id): Path<Uuid>,
    payload: Result<Json<UpdateProviderPayload>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    authorize_or_err(
        &state,
        &principal,
        Permission::ProvidersWrite,
        None,
        &request_id,
    )?;
    let body = extract_json(payload, &request_id)?;
    let rotated_credential = body.api_key.is_some();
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

    state
        .audit_logs
        .record_audit(
            &principal,
            None,
            "provider.update",
            "provider",
            Some(updated.id),
            json!({
                "slug": updated.slug,
                "status": updated.status,
                "rotated_credential": rotated_credential,
            }),
        )
        .await;

    Ok((StatusCode::OK, Json(updated)))
}

/// `DELETE /api/admin/providers/{id}`
pub async fn delete_provider(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    Path(id): Path<Uuid>,
    Query(query): Query<DeleteProviderQuery>,
) -> Result<impl IntoResponse, ApiError> {
    authorize_or_err(
        &state,
        &principal,
        Permission::ProvidersWrite,
        None,
        &request_id,
    )?;
    let outcome = state
        .providers
        .delete_provider(id, query.disable_only)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    state
        .audit_logs
        .record_audit(
            &principal,
            None,
            "provider.delete",
            "provider",
            Some(id),
            json!({ "disable_only": query.disable_only, "outcome": outcome }),
        )
        .await;

    Ok((StatusCode::OK, Json(DeleteProviderResponse { id, outcome })))
}

/// `POST /api/admin/providers/{id}/test` (`FR-PROV-004`, `AC-013`)
pub async fn test_provider(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    authorize_or_err(
        &state,
        &principal,
        Permission::ProvidersTest,
        None,
        &request_id,
    )?;
    let result = state
        .providers
        .test_provider_connection(id, &request_id)
        .await
        .map_err(|err| ApiError::new(err, request_id.clone()))?;

    state
        .audit_logs
        .record_audit(
            &principal,
            principal.organization_id,
            "provider.test",
            "provider",
            Some(id),
            json!({ "success": result.success, "status": result.status }),
        )
        .await;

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
    Extension(principal): Extension<AuthPrincipal>,
    Query(query): Query<ListModelsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    authorize_or_err(
        &state,
        &principal,
        Permission::ModelsRead,
        None,
        &request_id,
    )?;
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
    Extension(principal): Extension<AuthPrincipal>,
    payload: Result<Json<RegisterModelCommand>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    authorize_or_err(
        &state,
        &principal,
        Permission::ModelsWrite,
        None,
        &request_id,
    )?;
    let command = extract_json(payload, &request_id)?;
    let model = state
        .models
        .register_model(command)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    state
        .audit_logs
        .record_audit(
            &principal,
            None,
            "model.register",
            "model",
            Some(model.id),
            json!({
                "provider_id": model.provider_id,
                "model_identifier": model.model_identifier,
                "status": model.status,
            }),
        )
        .await;

    Ok((StatusCode::CREATED, Json(model)))
}

/// `PATCH /api/admin/models/{id}` (`FR-MOD-001`, `FR-MOD-003`, `FR-MOD-004`)
pub async fn update_model(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    Path(id): Path<Uuid>,
    payload: Result<Json<UpdateModelCommand>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    authorize_or_err(
        &state,
        &principal,
        Permission::ModelsWrite,
        None,
        &request_id,
    )?;
    let command = extract_json(payload, &request_id)?;
    let pricing_updated = command.pricing.is_some();
    let model = state
        .models
        .update_model(id, command)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    state
        .audit_logs
        .record_audit(
            &principal,
            None,
            "model.update",
            "model",
            Some(model.id),
            json!({
                "model_identifier": model.model_identifier,
                "status": model.status,
                "pricing_updated": pricing_updated,
            }),
        )
        .await;

    Ok((StatusCode::OK, Json(model)))
}

/// `GET /api/admin/routing-policies` (`NR-SRS-001 §8.3`, org-isolated)
pub async fn list_routing_policies(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    Query(query): Query<OrgScopeQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let org_scope = resolve_org_filter(
        &state,
        &principal,
        Permission::RoutingPoliciesRead,
        query.organization_id,
        &request_id,
    )?;
    let data = state
        .routing_policies
        .list_policies(org_scope)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;
    Ok((StatusCode::OK, Json(ListResponse { data })))
}

/// `POST /api/admin/routing-policies` (`NR-SRS-001 §8.3`, `AC-018`)
pub async fn create_routing_policy(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    payload: Result<Json<CreateRoutingPolicyCommand>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let mut command = extract_json(payload, &request_id)?;
    let (project_id, org_id) = resolve_authorized_project(
        &state,
        &principal,
        Permission::RoutingPoliciesWrite,
        command.project_id,
        &request_id,
    )
    .await?;
    command.project_id = Some(project_id);

    let policy = state
        .routing_policies
        .create_policy(command)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    state
        .audit_logs
        .record_audit(
            &principal,
            Some(org_id),
            "routing_policy.create",
            "routing_policy",
            Some(policy.id),
            json!({
                "project_id": policy.project_id,
                "name": policy.name,
                "strategy": policy.strategy,
                "fallback_enabled": policy.fallback_enabled,
            }),
        )
        .await;

    Ok((StatusCode::CREATED, Json(policy)))
}

/// `PATCH /api/admin/routing-policies/{id}` (`NR-SRS-001 §8.3`, `AC-018`)
pub async fn update_routing_policy(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    Path(id): Path<Uuid>,
    payload: Result<Json<UpdateRoutingPolicyCommand>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let existing = state
        .routing_policies
        .get_policy(id)
        .await
        .map_err(|err| ApiError::new(err, request_id.clone()))?
        .ok_or_else(|| {
            ApiError::new(
                CoreError::NotFound(format!("Routing policy '{id}' was not found.")),
                request_id.clone(),
            )
        })?;
    authorize_or_err(
        &state,
        &principal,
        Permission::RoutingPoliciesWrite,
        Some(existing.organization_id),
        &request_id,
    )?;

    let command = extract_json(payload, &request_id)?;
    let policy = state
        .routing_policies
        .update_policy(id, command)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    state
        .audit_logs
        .record_audit(
            &principal,
            Some(policy.organization_id),
            "routing_policy.update",
            "routing_policy",
            Some(policy.id),
            json!({
                "name": policy.name,
                "strategy": policy.strategy,
                "status": policy.status,
                "version": policy.version,
            }),
        )
        .await;

    Ok((StatusCode::OK, Json(policy)))
}

/// `GET /api/admin/api-keys` (`NR-SRS-001 §8.3`, `AC-023` — never returns raw keys or hashes)
pub async fn list_api_keys(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    Query(query): Query<ListApiKeysQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let org_scope = resolve_org_filter(
        &state,
        &principal,
        Permission::ApiKeysRead,
        query.organization_id,
        &request_id,
    )?;

    let data = state
        .api_keys
        .list_api_keys(&ApiKeyFilter {
            organization_id: org_scope,
            project_id: query.project_id,
            include_revoked: query.include_revoked,
        })
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    Ok((StatusCode::OK, Json(ListResponse { data })))
}

/// `POST /api/admin/api-keys` (`FR-AUTH-002`, `AC-023` — returns raw key ONCE)
pub async fn create_api_key(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    payload: Result<Json<CreateApiKeyCommand>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let mut command = extract_json(payload, &request_id)?;
    let (project_id, org_id) = resolve_authorized_project(
        &state,
        &principal,
        Permission::ApiKeysWrite,
        command.project_id,
        &request_id,
    )
    .await?;
    command.project_id = Some(project_id);

    let created = state
        .api_keys
        .create_api_key(command)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    state
        .audit_logs
        .record_audit(
            &principal,
            Some(org_id),
            "api_key.create",
            "api_key",
            Some(created.api_key.id),
            json!({
                "project_id": created.api_key.project_id,
                "name": created.api_key.name,
                "key_prefix": created.api_key.key_prefix,
                "scopes": created.api_key.scopes,
                "expires_at": created.api_key.expires_at,
            }),
        )
        .await;

    Ok((
        StatusCode::CREATED,
        Json(CreatedApiKeyResponse {
            api_key: created.api_key,
            key: created.raw_key.expose_secret().to_owned(),
        }),
    ))
}

/// `DELETE /api/admin/api-keys/{id}` (`FR-AUTH-002`, `AC-023` — revokes key)
pub async fn revoke_api_key(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let existing = state
        .api_keys
        .get_api_key(id)
        .await
        .map_err(|err| ApiError::new(err, request_id.clone()))?
        .ok_or_else(|| {
            ApiError::new(
                CoreError::NotFound(format!("API key '{id}' was not found.")),
                request_id.clone(),
            )
        })?;
    authorize_or_err(
        &state,
        &principal,
        Permission::ApiKeysWrite,
        Some(existing.organization_id),
        &request_id,
    )?;

    let revoked = state
        .api_keys
        .revoke_api_key(id)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    state
        .audit_logs
        .record_audit(
            &principal,
            Some(revoked.organization_id),
            "api_key.revoke",
            "api_key",
            Some(revoked.id),
            json!({ "key_prefix": revoked.key_prefix, "name": revoked.name }),
        )
        .await;

    Ok((StatusCode::OK, Json(revoked)))
}

/// `GET /api/admin/usage` (`NR-SRS-001 §8.3`, `AC-027`, `AC-028` — JSON or CSV export)
pub async fn get_usage(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    Query(query): Query<UsageQuery>,
) -> Result<Response, ApiError> {
    let org_scope = resolve_org_filter(
        &state,
        &principal,
        Permission::UsageRead,
        query.organization_id,
        &request_id,
    )?;

    let filter = UsageFilter {
        organization_id: org_scope,
        project_id: query.project_id,
        api_key_id: query.api_key_id,
        provider_id: query.provider_id,
        model_id: query.model_id,
        from: query.from,
        to: query.to,
        limit: query.limit.unwrap_or(100),
        offset: query.offset.unwrap_or(0),
    };

    if query
        .format
        .as_deref()
        .is_some_and(|f| f.trim().eq_ignore_ascii_case("csv"))
    {
        let csv = state
            .usage
            .export_usage_csv(&filter)
            .await
            .map_err(|err| ApiError::new(err, request_id))?;
        let mut resp = (StatusCode::OK, csv).into_response();
        resp.headers_mut().insert(
            http::header::CONTENT_TYPE,
            HeaderValue::from_static("text/csv; charset=utf-8"),
        );
        resp.headers_mut().insert(
            http::header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment; filename=\"neuroute-usage.csv\""),
        );
        return Ok(resp);
    }

    let report = state
        .usage
        .query_usage(&filter)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    Ok((StatusCode::OK, Json(report)).into_response())
}

/// `GET /api/admin/audit-logs` (`NR-SRS-001 §8.3`, `AC-029` — org-isolated, secret-free)
pub async fn list_audit_logs(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    Query(query): Query<AuditLogsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let org_scope = resolve_org_filter(
        &state,
        &principal,
        Permission::AuditLogsRead,
        query.organization_id,
        &request_id,
    )?;

    let data = state
        .audit_logs
        .list_audit_logs(&AuditLogFilter {
            organization_id: org_scope,
            actor_user_id: query.actor_user_id,
            action: query.action.filter(|s| !s.trim().is_empty()),
            resource_type: query.resource_type.filter(|s| !s.trim().is_empty()),
            from: query.from,
            to: query.to,
            limit: query.limit.unwrap_or(100),
            offset: query.offset.unwrap_or(0),
        })
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    Ok((StatusCode::OK, Json(ListResponse { data })))
}

/// `GET /api/admin/organizations`
pub async fn list_organizations(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
) -> Result<impl IntoResponse, ApiError> {
    authorize_or_err(
        &state,
        &principal,
        Permission::OrganizationsRead,
        None,
        &request_id,
    )?;
    let data = state
        .identity
        .list_organizations(principal.enforced_org_scope())
        .await
        .map_err(|err| ApiError::new(err, request_id))?;
    Ok((StatusCode::OK, Json(ListResponse { data })))
}

/// `POST /api/admin/organizations` (`SystemAdmin` only)
pub async fn create_organization(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    payload: Result<Json<CreateOrganizationCommand>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    authorize_or_err(
        &state,
        &principal,
        Permission::OrganizationsWrite,
        None,
        &request_id,
    )?;
    let command = extract_json(payload, &request_id)?;
    let created = state
        .identity
        .create_organization(command)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    state
        .audit_logs
        .record_audit(
            &principal,
            Some(created.id),
            "organization.create",
            "organization",
            Some(created.id),
            json!({ "name": created.name, "slug": created.slug }),
        )
        .await;

    Ok((StatusCode::CREATED, Json(created)))
}

/// `GET /api/admin/projects`
pub async fn list_projects(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    Query(query): Query<OrgScopeQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let org_scope = resolve_org_filter(
        &state,
        &principal,
        Permission::ProjectsRead,
        query.organization_id,
        &request_id,
    )?;
    let data = state
        .identity
        .list_projects(org_scope)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;
    Ok((StatusCode::OK, Json(ListResponse { data })))
}

/// `POST /api/admin/projects`
pub async fn create_project(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    payload: Result<Json<CreateProjectCommand>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let command = extract_json(payload, &request_id)?;
    authorize_or_err(
        &state,
        &principal,
        Permission::ProjectsWrite,
        Some(command.organization_id),
        &request_id,
    )?;
    let created = state
        .identity
        .create_project(command)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    state
        .audit_logs
        .record_audit(
            &principal,
            Some(created.organization_id),
            "project.create",
            "project",
            Some(created.id),
            json!({ "name": created.name, "slug": created.slug }),
        )
        .await;

    Ok((StatusCode::CREATED, Json(created)))
}

/// `GET /api/admin/users`
pub async fn list_users(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    Query(query): Query<OrgScopeQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let org_scope = resolve_org_filter(
        &state,
        &principal,
        Permission::UsersRead,
        query.organization_id,
        &request_id,
    )?;
    let data = state
        .identity
        .list_users(org_scope)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;
    Ok((StatusCode::OK, Json(ListResponse { data })))
}

/// `POST /api/admin/users`
pub async fn create_user(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    payload: Result<Json<CreateUserCommand>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let mut command = extract_json(payload, &request_id)?;
    if !principal.role.is_system_admin() {
        if command.is_system_admin {
            return Err(ApiError::new(
                CoreError::Forbidden(
                    "Only System Administrator can create system admin accounts.".to_owned(),
                ),
                request_id,
            ));
        }
        let target_org = command.organization_id.or(principal.organization_id);
        authorize_or_err(
            &state,
            &principal,
            Permission::UsersWrite,
            target_org,
            &request_id,
        )?;
        command.organization_id = principal.organization_id;
    } else {
        authorize_or_err(
            &state,
            &principal,
            Permission::UsersWrite,
            None,
            &request_id,
        )?;
    }

    let audit_org = command.organization_id;
    let assigned_role = command.role;
    let created = state
        .identity
        .create_user(command)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    state
        .audit_logs
        .record_audit(
            &principal,
            audit_org,
            "user.create",
            "user",
            Some(created.id),
            json!({
                "email": created.email,
                "is_system_admin": created.is_system_admin,
                "assigned_role": assigned_role,
            }),
        )
        .await;

    Ok((StatusCode::CREATED, Json(created)))
}

/// `POST /api/admin/organizations/{org_id}/members`
pub async fn upsert_organization_member(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
    Path(org_id): Path<Uuid>,
    payload: Result<Json<UpsertOrganizationMemberCommand>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    authorize_or_err(
        &state,
        &principal,
        Permission::UsersWrite,
        Some(org_id),
        &request_id,
    )?;
    let command = extract_json(payload, &request_id)?;
    let member = state
        .identity
        .upsert_organization_member(org_id, command)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    state
        .audit_logs
        .record_audit(
            &principal,
            Some(org_id),
            "organization_member.upsert",
            "organization_member",
            Some(member.id),
            json!({ "user_id": member.user_id, "role": member.role }),
        )
        .await;

    Ok((StatusCode::OK, Json(member)))
}
