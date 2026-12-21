use std::net::IpAddr;

use axum::extract::rejection::JsonRejection;
use axum::extract::{Extension, Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use neuroute_core::auth::{
    AuthPrincipal, AuthScheme, FirstRunSetupCommand, LoginCommand, OrganizationMemberView,
    RateLimitDecision, Role, UserView,
};
use neuroute_core::error::CoreError;
use neuroute_core::settings::UpdateRuntimeSettingsCommand;
use neuroute_core::types::RequestId;
use serde::Serialize;
use uuid::Uuid;

use crate::error::{extract_json, ApiError};
use crate::GatewayState;

pub const SESSION_COOKIE_NAME: &str = "neuroute_session";
const HEADER_CSRF: &str = "x-csrf-token";
const HEADER_API_KEY: &str = "x-api-key";
const HEADER_RATELIMIT_LIMIT: HeaderName = HeaderName::from_static("x-ratelimit-limit");
const HEADER_RATELIMIT_REMAINING: HeaderName = HeaderName::from_static("x-ratelimit-remaining");
const HEADER_RATELIMIT_RESET: HeaderName = HeaderName::from_static("x-ratelimit-reset");

pub fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(http::header::AUTHORIZATION)
        .and_then(|val| val.to_str().ok())
        .and_then(|raw| {
            raw.strip_prefix("Bearer ")
                .or_else(|| raw.strip_prefix("bearer "))
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub fn extract_api_key_token(headers: &HeaderMap) -> Option<&str> {
    extract_bearer_token(headers).or_else(|| {
        headers
            .get(HEADER_API_KEY)
            .and_then(|val| val.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
}

pub fn extract_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(http::header::COOKIE)?.to_str().ok()?;
    for pair in raw.split(';') {
        if let Some((k, v)) = pair.trim().split_once('=') {
            if k.trim() == name {
                let value = v.trim();
                if !value.is_empty() {
                    return Some(value.to_owned());
                }
            }
        }
    }
    None
}

pub fn extract_client_ip(headers: &HeaderMap) -> Option<String> {
    let forwarded = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim);

    let real_ip = headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .map(str::trim);

    forwarded
        .or(real_ip)
        .and_then(|candidate| candidate.parse::<IpAddr>().ok())
        .map(|ip| ip.to_string())
}

fn attach_rate_limit_headers(response: &mut Response, decision: RateLimitDecision) {
    if let Ok(v) = HeaderValue::from_str(&decision.limit.to_string()) {
        response.headers_mut().insert(HEADER_RATELIMIT_LIMIT, v);
    }
    if let Ok(v) = HeaderValue::from_str(&decision.remaining.to_string()) {
        response.headers_mut().insert(HEADER_RATELIMIT_REMAINING, v);
    }
    if let Ok(v) = HeaderValue::from_str(&decision.reset_after_secs.to_string()) {
        response.headers_mut().insert(HEADER_RATELIMIT_RESET, v);
    }
    if !decision.allowed {
        if let Ok(v) = HeaderValue::from_str(&decision.reset_after_secs.to_string()) {
            response.headers_mut().insert(http::header::RETRY_AFTER, v);
        }
    }
}

/// Virtual API Key authentication, scope verification, and per-key rate-limiting middleware for
/// `/v1/*` (`FR-AUTH-002`, `FR-AUTH-003`, `FR-AUTH-006`, `AC-023`, `AC-024`, `AC-026`).
pub async fn v1_api_key_middleware(
    State(state): State<GatewayState>,
    mut request: Request,
    next: Next,
) -> Response {
    let request_id = request
        .extensions()
        .get::<RequestId>()
        .cloned()
        .unwrap_or_else(RequestId::generate);

    let presented_key = extract_api_key_token(request.headers()).map(ToOwned::to_owned);
    let Some(raw_key) = presented_key else {
        if state.security.require_api_key {
            return ApiError::new(
                CoreError::Unauthorized(
                    "Virtual API key is required. Pass 'Authorization: Bearer <key>'.".to_owned(),
                ),
                request_id,
            )
            .into_response();
        }
        return next.run(request).await;
    };

    let authed = match state.auth.authenticate_api_key(&raw_key).await {
        Ok(key) => key,
        Err(err) => return ApiError::new(err, request_id).into_response(),
    };

    let path = request.uri().path();
    let scope_allowed = if path.ends_with("/chat/completions") {
        authed.constraints.allow_all || authed.constraints.can_chat_completions
    } else if path.ends_with("/models") {
        authed.constraints.allow_all
            || authed.constraints.can_read_models
            || authed.constraints.can_chat_completions
    } else {
        authed.constraints.allow_all
    };

    if !scope_allowed {
        return ApiError::new(
            CoreError::Forbidden(format!(
                "API key '{}' does not have the required scope for '{path}'.",
                authed.key_prefix
            )),
            request_id,
        )
        .into_response();
    }

    let decision = state
        .auth
        .check_api_key_rate_limit(authed.api_key_id, authed.constraints.rpm_limit);
    if !decision.allowed {
        let mut resp = ApiError::new(
            CoreError::RateLimited(format!(
                "API key rate limit exceeded ({} requests/minute).",
                decision.limit
            )),
            request_id,
        )
        .into_response();
        attach_rate_limit_headers(&mut resp, decision);
        return resp;
    }

    request.extensions_mut().insert(authed);
    let mut response = next.run(request).await;
    attach_rate_limit_headers(&mut response, decision);
    response
}

async fn authenticate_admin_inner(
    state: GatewayState,
    mut request: Request,
    next: Next,
    require_explicit_credential: bool,
) -> Response {
    let request_id = request
        .extensions()
        .get::<RequestId>()
        .cloned()
        .unwrap_or_else(RequestId::generate);

    let bearer = extract_bearer_token(request.headers()).map(ToOwned::to_owned);
    let session_cookie = extract_cookie(request.headers(), SESSION_COOKIE_NAME);
    let csrf_header = request
        .headers()
        .get(HEADER_CSRF)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    let ip_address = extract_client_ip(request.headers());
    let is_mutating = !matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );

    let principal = match state
        .auth
        .authenticate_admin_request(
            bearer.as_deref(),
            session_cookie.as_deref(),
            csrf_header.as_deref(),
            is_mutating,
            require_explicit_credential,
            ip_address,
        )
        .await
    {
        Ok(p) => p,
        Err(err) => return ApiError::new(err, request_id).into_response(),
    };

    request.extensions_mut().insert(principal);
    next.run(request).await
}

/// Backend RBAC authentication & CSRF protection middleware for `/api/admin/*`
/// (`NFR-SEC-007`, `NFR-SEC-010`, `AC-025`).
pub async fn admin_rbac_middleware(
    State(state): State<GatewayState>,
    request: Request,
    next: Next,
) -> Response {
    authenticate_admin_inner(state, request, next, false).await
}

/// Explicit-credential session authentication middleware for `/api/auth/me` and `/api/auth/logout`.
/// Never falls back to unauthenticated development mode so browsers accurately detect login state.
pub async fn session_auth_middleware(
    State(state): State<GatewayState>,
    request: Request,
    next: Next,
) -> Response {
    authenticate_admin_inner(state, request, next, true).await
}

#[derive(Debug, Serialize)]
struct LoginResponse {
    session_id: Uuid,
    session_token: String,
    csrf_token: String,
    expires_at: DateTime<Utc>,
    user: UserView,
    role: Role,
    active_organization_id: Option<Uuid>,
    memberships: Vec<OrganizationMemberView>,
}

#[derive(Debug, Serialize)]
struct LogoutResponse {
    logged_out: bool,
}

#[derive(Debug, Serialize)]
struct MeResponse {
    scheme: AuthScheme,
    role: Role,
    actor_user_id: Option<Uuid>,
    actor_email: Option<String>,
    organization_id: Option<Uuid>,
    csrf_token: Option<String>,
    permissions: Vec<&'static str>,
}

fn build_session_cookie_header(token: &str, max_age_secs: i64, secure: bool) -> String {
    let mut cookie = format!(
        "{SESSION_COOKIE_NAME}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={}",
        max_age_secs.max(0)
    );
    if secure {
        cookie.push_str("; Secure");
    }
    cookie
}

/// `POST /api/auth/login` — Authenticates a dashboard/admin user with Argon2id + login rate limit
/// (`NFR-SEC-010`, `NFR-SEC-011`).
pub async fn login(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    headers: HeaderMap,
    payload: Result<Json<LoginCommand>, JsonRejection>,
) -> Result<Response, ApiError> {
    let cmd = extract_json(payload, &request_id)?;
    let ip_address = extract_client_ip(&headers);
    let user_agent = headers
        .get(http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    let result = state
        .auth
        .login(cmd, ip_address, user_agent)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    let max_age = (result.expires_at - Utc::now()).num_seconds().max(0);
    let set_cookie = build_session_cookie_header(
        result.session_token.expose_secret(),
        max_age,
        state.security.session_cookie_secure,
    );

    let mut resp = (
        StatusCode::OK,
        Json(LoginResponse {
            session_id: result.session_id,
            session_token: result.session_token.expose_secret().to_owned(),
            csrf_token: result.csrf_token,
            expires_at: result.expires_at,
            user: result.user,
            role: result.role,
            active_organization_id: result.active_organization_id,
            memberships: result.memberships,
        }),
    )
        .into_response();

    if let Ok(val) = HeaderValue::from_str(&set_cookie) {
        resp.headers_mut().insert(http::header::SET_COOKIE, val);
    }

    Ok(resp)
}

/// `POST /api/auth/logout` — Revokes the active session and clears the session cookie.
pub async fn logout(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    Extension(principal): Extension<AuthPrincipal>,
) -> Result<Response, ApiError> {
    state
        .auth
        .logout(&principal)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    let clear_cookie = build_session_cookie_header("", 0, state.security.session_cookie_secure);
    let mut resp = (StatusCode::OK, Json(LogoutResponse { logged_out: true })).into_response();
    if let Ok(val) = HeaderValue::from_str(&clear_cookie) {
        resp.headers_mut().insert(http::header::SET_COOKIE, val);
    }
    Ok(resp)
}

/// `GET /api/auth/me` — Returns the currently authenticated principal and effective RBAC permissions.
pub async fn me(
    State(state): State<GatewayState>,
    Extension(principal): Extension<AuthPrincipal>,
) -> impl IntoResponse {
    let permissions = state.auth.permissions_for(&principal);
    (
        StatusCode::OK,
        Json(MeResponse {
            scheme: principal.scheme,
            role: principal.role,
            actor_user_id: principal.actor_user_id,
            actor_email: principal.actor_email,
            organization_id: principal.organization_id,
            csrf_token: principal.csrf_token,
            permissions,
        }),
    )
}

/// `GET /api/auth/setup-status` — Reports whether the instance still requires first-run admin setup.
pub async fn setup_status(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
) -> Result<impl IntoResponse, ApiError> {
    let status = state
        .auth
        .setup_status()
        .await
        .map_err(|err| ApiError::new(err, request_id))?;
    Ok((StatusCode::OK, Json(status)))
}

/// `POST /api/auth/setup` — Atomically creates the very first System Administrator when zero users
/// exist and signs them in with an `HttpOnly` session cookie + CSRF token (`v1.1.0`).
pub async fn first_run_setup(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    headers: HeaderMap,
    payload: Result<Json<FirstRunSetupCommand>, JsonRejection>,
) -> Result<Response, ApiError> {
    let cmd = extract_json(payload, &request_id)?;
    let gateway_display_name = cmd
        .gateway_display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let ip_address = extract_client_ip(&headers);
    let user_agent = headers
        .get(http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    let result = state
        .auth
        .complete_first_run_setup(cmd, ip_address, user_agent)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    if let Some(display_name) = gateway_display_name {
        let patch = UpdateRuntimeSettingsCommand {
            gateway_display_name: Some(display_name),
            ..UpdateRuntimeSettingsCommand::default()
        };
        if let Err(err) = state
            .settings
            .update_settings(patch, Some(result.user.id))
            .await
        {
            tracing::warn!(
                error = %err,
                "failed to persist gateway_display_name during first-run setup"
            );
        }
    }

    let max_age = (result.expires_at - Utc::now()).num_seconds().max(0);
    let set_cookie = build_session_cookie_header(
        result.session_token.expose_secret(),
        max_age,
        state.security.session_cookie_secure,
    );

    let mut resp = (
        StatusCode::CREATED,
        Json(LoginResponse {
            session_id: result.session_id,
            session_token: result.session_token.expose_secret().to_owned(),
            csrf_token: result.csrf_token,
            expires_at: result.expires_at,
            user: result.user,
            role: result.role,
            active_organization_id: result.active_organization_id,
            memberships: result.memberships,
        }),
    )
        .into_response();

    if let Ok(val) = HeaderValue::from_str(&set_cookie) {
        resp.headers_mut().insert(http::header::SET_COOKIE, val);
    }

    Ok(resp)
}
