use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use axum::extract::{DefaultBodyLimit, Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use chrono::Utc;
use http::{HeaderMap, HeaderValue, StatusCode};
use neuroute_agent::ApprovalMode;
use neuroute_auth::AuthService;
use neuroute_core::auth::{FirstRunSetupCommand, LoginCommand, Role};
use neuroute_core::error::CoreError;
use neuroute_core::services::AuthGatewayService;
use neuroute_core::types::RequestId;
use serde::{Deserialize, Serialize};
use tauri_plugin_autostart::ManagerExt;

use crate::config::{
    resolve_agent_workspace, standard_workspace_shortcuts, DesktopConfig, DesktopDbMode,
    WorkspaceShortcut,
};
use crate::desktop_agent::{
    builtin_agent_skills, AgentSkillDescriptor, ApproveDesktopAgentToolRequest,
    DesktopAgentManager, StartDesktopAgentRunRequest,
};
use crate::desktop_chats::{
    clear_local_chats, load_local_chats, save_local_chats, LocalChatHistoryStore,
};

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
    pub agent_manager: Arc<DesktopAgentManager>,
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
    require_csrf: bool,
) -> Result<(), Response> {
    let cookie = extract_cookie(headers, SESSION_COOKIE_NAME);
    let csrf = headers.get("x-csrf-token").and_then(|v| v.to_str().ok());
    let principal = state
        .auth_service
        .authenticate_admin_request(
            None,
            cookie.as_deref(),
            csrf,
            require_csrf,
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
    if let Err(resp) = verify_desktop_admin_session(&state, &headers, &request_id, true).await {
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
    if let Err(resp) = verify_desktop_admin_session(&state, &headers, &request_id, true).await {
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

#[derive(Debug, Serialize)]
struct DesktopAgentStatusResponse {
    available: bool,
    workspace_root: String,
    approval_mode: String,
    os: &'static str,
    shell: &'static str,
    shortcuts: Vec<WorkspaceShortcut>,
    skills: Vec<AgentSkillDescriptor>,
}

#[derive(Debug, Deserialize)]
struct UpdateDesktopAgentConfigRequest {
    #[serde(default)]
    workspace_root: Option<String>,
    #[serde(default)]
    approval_mode: Option<String>,
}

fn build_agent_status(state: &DesktopApiState) -> DesktopAgentStatusResponse {
    let cfg = state
        .config
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let workspace = resolve_agent_workspace(cfg.agent_workspace_root.as_deref(), &state.data_dir);
    let shell = if cfg!(target_os = "windows") {
        "PowerShell"
    } else {
        "sh"
    };
    DesktopAgentStatusResponse {
        available: true,
        workspace_root: workspace.display().to_string(),
        approval_mode: cfg.agent_approval_mode,
        os: std::env::consts::OS,
        shell,
        shortcuts: standard_workspace_shortcuts(),
        skills: builtin_agent_skills(),
    }
}

async fn get_agent_status(State(state): State<DesktopApiState>, headers: HeaderMap) -> Response {
    let request_id = RequestId::generate();
    if let Err(resp) = verify_desktop_admin_session(&state, &headers, &request_id, false).await {
        return resp;
    }
    (StatusCode::OK, Json(build_agent_status(&state))).into_response()
}

async fn update_agent_config(
    State(state): State<DesktopApiState>,
    headers: HeaderMap,
    Json(payload): Json<UpdateDesktopAgentConfigRequest>,
) -> Response {
    let request_id = RequestId::generate();
    if let Err(resp) = verify_desktop_admin_session(&state, &headers, &request_id, true).await {
        return resp;
    }

    if let Some(ref raw_path) = payload.workspace_root {
        let trimmed = raw_path.trim();
        let candidate = PathBuf::from(trimmed);
        if trimmed.is_empty() || !candidate.is_dir() {
            return json_error(
                StatusCode::BAD_REQUEST,
                "INVALID_REQUEST",
                format!(
                    "Folder kerja '{trimmed}' tidak ditemukan atau bukan direktori yang valid."
                ),
                &request_id,
            );
        }
    }

    if let Some(ref mode) = payload.approval_mode {
        if let Err(err) = ApprovalMode::parse(mode) {
            return json_error(
                StatusCode::BAD_REQUEST,
                "INVALID_REQUEST",
                err.to_string(),
                &request_id,
            );
        }
    }

    {
        let mut guard = state
            .config
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(ws) = payload.workspace_root {
            guard.agent_workspace_root = Some(ws.trim().to_owned());
        }
        if let Some(mode) = payload.approval_mode {
            if let Ok(parsed) = ApprovalMode::parse(&mode) {
                guard.agent_approval_mode = parsed.as_str().to_owned();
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
    }

    (StatusCode::OK, Json(build_agent_status(&state))).into_response()
}

async fn pick_agent_workspace(
    State(state): State<DesktopApiState>,
    headers: HeaderMap,
) -> Response {
    let request_id = RequestId::generate();
    if let Err(resp) = verify_desktop_admin_session(&state, &headers, &request_id, true).await {
        return resp;
    }

    let initial_dir = {
        let cfg = state
            .config
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        resolve_agent_workspace(cfg.agent_workspace_root.as_deref(), &state.data_dir)
    };

    let picked = tokio::task::spawn_blocking(move || {
        rfd::FileDialog::new()
            .set_title("Pilih Folder Kerja untuk Skill Agen Lokal NEUROUTE")
            .set_directory(&initial_dir)
            .pick_folder()
    })
    .await;

    match picked {
        Ok(Some(folder)) if folder.is_dir() => {
            let folder_str = folder.display().to_string();
            let mut guard = state
                .config
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.agent_workspace_root = Some(folder_str);
            if let Err(err) = guard.save(&state.data_dir) {
                return json_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "INTERNAL_ERROR",
                    err,
                    &request_id,
                );
            }
            drop(guard);
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "selected": true,
                    "status": build_agent_status(&state)
                })),
            )
                .into_response()
        }
        Ok(_) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "selected": false,
                "status": build_agent_status(&state)
            })),
        )
            .into_response(),
        Err(err) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            format!("Gagal membuka dialog pemilih folder: {err}"),
            &request_id,
        ),
    }
}

async fn start_agent_run(
    State(state): State<DesktopApiState>,
    headers: HeaderMap,
    Json(payload): Json<StartDesktopAgentRunRequest>,
) -> Response {
    let request_id = RequestId::generate();
    if let Err(resp) = verify_desktop_admin_session(&state, &headers, &request_id, true).await {
        return resp;
    }

    let cfg = state
        .config
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();

    let requested_ws = payload
        .workspace_root
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let workspace = resolve_agent_workspace(
        requested_ws.or(cfg.agent_workspace_root.as_deref()),
        &state.data_dir,
    );

    match state
        .agent_manager
        .start_run(payload, workspace, &cfg.agent_approval_mode)
    {
        Ok(started) => (StatusCode::OK, Json(started)).into_response(),
        Err(msg) => json_error(StatusCode::BAD_REQUEST, "INVALID_REQUEST", msg, &request_id),
    }
}

async fn stream_agent_run_events(
    State(state): State<DesktopApiState>,
    headers: HeaderMap,
    Path(run_id): Path<String>,
) -> Response {
    let request_id = RequestId::generate();
    if let Err(resp) = verify_desktop_admin_session(&state, &headers, &request_id, false).await {
        return resp;
    }

    match state.agent_manager.subscribe_sse(&run_id) {
        Some(sse) => sse.into_response(),
        None => json_error(
            StatusCode::NOT_FOUND,
            "INVALID_REQUEST",
            "Sesi agen tidak ditemukan atau sudah kedaluwarsa.".to_owned(),
            &request_id,
        ),
    }
}

async fn approve_agent_run_tool(
    State(state): State<DesktopApiState>,
    headers: HeaderMap,
    Path(run_id): Path<String>,
    Json(payload): Json<ApproveDesktopAgentToolRequest>,
) -> Response {
    let request_id = RequestId::generate();
    if let Err(resp) = verify_desktop_admin_session(&state, &headers, &request_id, true).await {
        return resp;
    }

    match state.agent_manager.resolve_approval(&run_id, payload) {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response(),
        Err(msg) => json_error(StatusCode::BAD_REQUEST, "INVALID_REQUEST", msg, &request_id),
    }
}

async fn cancel_agent_run(
    State(state): State<DesktopApiState>,
    headers: HeaderMap,
    Path(run_id): Path<String>,
) -> Response {
    let request_id = RequestId::generate();
    if let Err(resp) = verify_desktop_admin_session(&state, &headers, &request_id, true).await {
        return resp;
    }

    match state.agent_manager.cancel_run(&run_id) {
        Ok(()) => (
            StatusCode::OK,
            Json(serde_json::json!({ "cancelled": true })),
        )
            .into_response(),
        Err(msg) => json_error(StatusCode::NOT_FOUND, "INVALID_REQUEST", msg, &request_id),
    }
}

async fn get_desktop_chats(State(state): State<DesktopApiState>, headers: HeaderMap) -> Response {
    let request_id = RequestId::generate();
    if let Err(resp) = verify_desktop_admin_session(&state, &headers, &request_id, false).await {
        return resp;
    }
    let store = load_local_chats(&state.data_dir);
    (StatusCode::OK, Json(store)).into_response()
}

async fn put_desktop_chats(
    State(state): State<DesktopApiState>,
    headers: HeaderMap,
    Json(payload): Json<LocalChatHistoryStore>,
) -> Response {
    let request_id = RequestId::generate();
    if let Err(resp) = verify_desktop_admin_session(&state, &headers, &request_id, true).await {
        return resp;
    }
    match save_local_chats(&state.data_dir, payload) {
        Ok(saved) => (StatusCode::OK, Json(saved)).into_response(),
        Err(msg) => json_error(StatusCode::BAD_REQUEST, "INVALID_REQUEST", msg, &request_id),
    }
}

async fn delete_desktop_chats(
    State(state): State<DesktopApiState>,
    headers: HeaderMap,
) -> Response {
    let request_id = RequestId::generate();
    if let Err(resp) = verify_desktop_admin_session(&state, &headers, &request_id, true).await {
        return resp;
    }
    match clear_local_chats(&state.data_dir) {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({ "cleared": true }))).into_response(),
        Err(msg) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            msg,
            &request_id,
        ),
    }
}

/// Builds the desktop-only `/api/desktop/*` router merged exclusively inside `NEUROUTE Desktop`.
pub fn build_desktop_api_router(state: DesktopApiState) -> Router {
    Router::new()
        .route("/api/desktop/info", get(get_desktop_info))
        .route("/api/desktop/quick-enter", post(quick_enter))
        .route("/api/desktop/preferences", patch(update_preferences))
        .route("/api/desktop/open-data-folder", post(open_data_folder))
        .route("/api/desktop/agent/status", get(get_agent_status))
        .route("/api/desktop/agent/config", patch(update_agent_config))
        .route(
            "/api/desktop/agent/pick-workspace",
            post(pick_agent_workspace),
        )
        .route("/api/desktop/agent/runs", post(start_agent_run))
        .route(
            "/api/desktop/agent/runs/{run_id}/events",
            get(stream_agent_run_events),
        )
        .route(
            "/api/desktop/agent/runs/{run_id}/approve",
            post(approve_agent_run_tool),
        )
        .route(
            "/api/desktop/agent/runs/{run_id}/cancel",
            post(cancel_agent_run),
        )
        .route(
            "/api/desktop/chats",
            get(get_desktop_chats)
                .put(put_desktop_chats)
                .delete(delete_desktop_chats),
        )
        .layer(DefaultBodyLimit::max(4 * 1024 * 1024))
        .with_state(state)
}
