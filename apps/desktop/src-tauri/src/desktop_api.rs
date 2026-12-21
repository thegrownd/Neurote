use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use chrono::Utc;
use http::{HeaderMap, HeaderValue, StatusCode};
use neuroute_auth::AuthService;
use neuroute_core::auth::{FirstRunSetupCommand, LoginCommand, Role};
use neuroute_core::error::CoreError;
use neuroute_core::services::AuthGatewayService;
use neuroute_core::types::RequestId;
use serde::{Deserialize, Serialize};
use tauri_plugin_autostart::ManagerExt;

use crate::config::{DesktopConfig, DesktopDbMode};

const LOCAL_PERSONAL_EMAIL: &str = "local@neuroute.desktop";
const SESSION_COOKIE_NAME: &str = "neuroute_session";

#[derive(Clone)]
pub struct DesktopApiState {
    pub app_handle: tauri::AppHandle,
    pub data_dir: PathBuf,
    pub gateway_url: String,
    pub local_session_secret: String,
    pub config: Arc<RwLock<DesktopConfig>>,
    pub auth_service: Arc<AuthService>,
}

#[derive(Debug, Serialize)]
pub struct DesktopInfoResponse {
    pub is_desktop: bool,
    pub version: String,
    pub gateway_url: String,
    pub data_dir: String,
    pub db_mode: DesktopDbMode,
    pub external_database_configured: bool,
    pub minimize_to_tray: bool,
    pub autostart: bool,
    pub password_lock_enabled: bool,
    pub local_quick_mode_available: bool,
}

#[derive(Debug, Deserialize)]
pub struct UpdateDesktopPreferencesRequest {
    #[serde(default)]
    pub minimize_to_tray: Option<bool>,
    #[serde(default)]
    pub autostart: Option<bool>,
    #[serde(default)]
    pub password_lock_enabled: Option<bool>,
    #[serde(default)]
    pub db_mode: Option<DesktopDbMode>,
    #[serde(default)]
    pub external_database_url: Option<String>,
}

#[derive(Debug, Serialize)]
struct QuickLoginResponse {
    session_id: uuid::Uuid,
    csrf_token: String,
    expires_at: chrono::DateTime<Utc>,
    user: neuroute_core::auth::UserView,
    role: Role,
    active_organization_id: Option<uuid::Uuid>,
    memberships: Vec<neuroute_core::auth::OrganizationMemberView>,
}

#[derive(Debug, Serialize)]
struct ErrorEnvelopeBody {
    error: ErrorDetailBody,
}

#[derive(Debug, Serialize)]
struct ErrorDetailBody {
    code: &'static str,
    message: String,
    request_id: String,
    details: Option<serde_json::Value>,
}

fn json_error(
    status: StatusCode,
    code: &'static str,
    message: String,
    req_id: &RequestId,
) -> Response {
    (
        status,
        Json(ErrorEnvelopeBody {
            error: ErrorDetailBody {
                code,
                message,
                request_id: req_id.as_str().to_owned(),
                details: None,
            },
        }),
    )
        .into_response()
}

fn build_desktop_info(state: &DesktopApiState) -> DesktopInfoResponse {
    let cfg = state
        .config
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    DesktopInfoResponse {
        is_desktop: true,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        gateway_url: state.gateway_url.clone(),
        data_dir: state.data_dir.display().to_string(),
        db_mode: cfg.db_mode,
        external_database_configured: cfg
            .external_database_url
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty()),
        minimize_to_tray: cfg.minimize_to_tray,
        autostart: cfg.autostart,
        password_lock_enabled: cfg.password_lock_enabled,
        local_quick_mode_available: !cfg.password_lock_enabled,
    }
}

async fn get_desktop_info(State(state): State<DesktopApiState>) -> impl IntoResponse {
    (StatusCode::OK, Json(build_desktop_info(&state)))
}

async fn quick_enter(State(state): State<DesktopApiState>) -> Response {
    let request_id = RequestId::generate();
    let locked = state
        .config
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .password_lock_enabled;
    if locked {
        return json_error(
            StatusCode::FORBIDDEN,
            "FORBIDDEN",
            "Kunci password aktif pada NEUROUTE Desktop. Silakan masuk dengan email & password Anda."
                .to_owned(),
            &request_id,
        );
    }

    let setup_required = match state.auth_service.setup_status().await {
        Ok(s) => s.setup_required,
        Err(err) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                err.to_string(),
                &request_id,
            );
        }
    };

    let login_result = if setup_required {
        state
            .auth_service
            .complete_first_run_setup(
                FirstRunSetupCommand {
                    email: LOCAL_PERSONAL_EMAIL.to_owned(),
                    password: state.local_session_secret.clone(),
                    display_name: "Pengguna Desktop".to_owned(),
                    organization_name: Some("Ruang Kerja Pribadi".to_owned()),
                    gateway_display_name: Some("NEUROUTE Desktop".to_owned()),
                },
                Some("127.0.0.1".to_owned()),
                Some("NEUROUTE-Desktop".to_owned()),
            )
            .await
    } else {
        state
            .auth_service
            .login(
                LoginCommand {
                    email: LOCAL_PERSONAL_EMAIL.to_owned(),
                    password: state.local_session_secret.clone(),
                    organization_id: None,
                },
                Some("127.0.0.1".to_owned()),
                Some("NEUROUTE-Desktop".to_owned()),
            )
            .await
    };

    let result = match login_result {
        Ok(res) => res,
        Err(CoreError::Unauthorized(_)) => {
            return json_error(
                StatusCode::FORBIDDEN,
                "FORBIDDEN",
                "Akun admin kustom sudah dibuat sebelumnya. Silakan masuk dengan email & password Anda."
                    .to_owned(),
                &request_id,
            );
        }
        Err(err) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                err.to_string(),
                &request_id,
            );
        }
    };

    let max_age = (result.expires_at - Utc::now()).num_seconds().max(0);
    let set_cookie = format!(
        "{SESSION_COOKIE_NAME}={}; HttpOnly; SameSite=Lax; Path=/; Max-Age={max_age}",
        result.session_token.expose_secret()
    );

    let mut resp = (
        StatusCode::OK,
        Json(QuickLoginResponse {
            session_id: result.session_id,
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
    resp
}

fn extract_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(http::header::COOKIE)?.to_str().ok()?;
    for pair in raw.split(';') {
        if let Some((k, v)) = pair.trim().split_once('=') {
            if k.trim() == name {
                let val = v.trim();
                if !val.is_empty() {
                    return Some(val.to_owned());
                }
            }
        }
    }
    None
}

async fn verify_desktop_admin_session(
    state: &DesktopApiState,
    headers: &HeaderMap,
    request_id: &RequestId,
) -> Result<(), Response> {
    let cookie = extract_cookie(headers, SESSION_COOKIE_NAME);
    let csrf = headers.get("x-csrf-token").and_then(|v| v.to_str().ok());
    let principal = state
        .auth_service
        .authenticate_admin_request(
            None,
            cookie.as_deref(),
            csrf,
            true,
            true,
            Some("127.0.0.1".to_owned()),
        )
        .await
        .map_err(|err| match err {
            CoreError::Forbidden(msg) => {
                json_error(StatusCode::FORBIDDEN, "FORBIDDEN", msg, request_id)
            }
            other => json_error(
                StatusCode::UNAUTHORIZED,
                "UNAUTHORIZED",
                other.to_string(),
                request_id,
            ),
        })?;
    if !principal.role.is_system_admin() {
        return Err(json_error(
            StatusCode::FORBIDDEN,
            "FORBIDDEN",
            "Hanya Administrator yang dapat mengubah preferensi NEUROUTE Desktop.".to_owned(),
            request_id,
        ));
    }
    Ok(())
}

async fn update_preferences(
    State(state): State<DesktopApiState>,
    headers: HeaderMap,
    Json(payload): Json<UpdateDesktopPreferencesRequest>,
) -> Response {
    let request_id = RequestId::generate();
    if let Err(resp) = verify_desktop_admin_session(&state, &headers, &request_id).await {
        return resp;
    }

    if let Some(ref ext_url) = payload.external_database_url {
        let trimmed = ext_url.trim();
        if !trimmed.is_empty()
            && !trimmed.starts_with("postgres://")
            && !trimmed.starts_with("postgresql://")
        {
            return json_error(
                StatusCode::BAD_REQUEST,
                "INVALID_REQUEST",
                "URL PostgreSQL eksternal harus diawali dengan postgres:// atau postgresql://."
                    .to_owned(),
                &request_id,
            );
        }
    }

    let autostart_change = payload.autostart;
    let updated = {
        let mut guard = state
            .config
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(v) = payload.minimize_to_tray {
            guard.minimize_to_tray = v;
        }
        if let Some(v) = payload.autostart {
            guard.autostart = v;
        }
        if let Some(v) = payload.password_lock_enabled {
            guard.password_lock_enabled = v;
        }
        if let Some(mode) = payload.db_mode {
            guard.db_mode = mode;
        }
        if let Some(ext_url) = payload.external_database_url {
            let trimmed = ext_url.trim().to_owned();
            if !trimmed.is_empty() {
                guard.external_database_url = Some(trimmed);
            }
        }
        if let Err(err) = guard.save(&state.data_dir) {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                err,
                &request_id,
            );
        }
        guard.clone()
    };

    if let Some(enable) = autostart_change {
        let autolaunch = state.app_handle.autolaunch();
        let res = if enable {
            autolaunch.enable()
        } else {
            autolaunch.disable()
        };
        if let Err(err) = res {
            tracing::warn!(error = %err, "failed to toggle OS autostart");
        }
    }

    let _ = updated;
    (StatusCode::OK, Json(build_desktop_info(&state))).into_response()
}

async fn open_data_folder(State(state): State<DesktopApiState>, headers: HeaderMap) -> Response {
    let request_id = RequestId::generate();
    if let Err(resp) = verify_desktop_admin_session(&state, &headers, &request_id).await {
        return resp;
    }

    let dir = state.data_dir.clone();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(&dir).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(&dir).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();

    (StatusCode::OK, Json(serde_json::json!({ "opened": true }))).into_response()
}

/// Builds the desktop-only `/api/desktop/*` router merged exclusively inside `NEUROUTE Desktop`.
pub fn build_desktop_api_router(state: DesktopApiState) -> Router {
    Router::new()
        .route("/api/desktop/info", get(get_desktop_info))
        .route("/api/desktop/quick-enter", post(quick_enter))
        .route("/api/desktop/preferences", patch(update_preferences))
        .route("/api/desktop/open-data-folder", post(open_data_folder))
        .with_state(state)
}
