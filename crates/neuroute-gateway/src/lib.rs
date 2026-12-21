pub mod admin;
pub mod auth;
pub mod error;
pub mod handlers;
pub mod middleware;
pub mod shutdown;
pub mod v1;

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::Extension;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::Router;
use http::{HeaderValue, Method, Request};
use neuroute_core::health::ReadinessChecker;
use neuroute_core::observability::MetricsRecorder;
use neuroute_core::services::{
    ApiKeyAdminService, AuditLogAdminService, AuthGatewayService, ChatGatewayService,
    IdentityAdminService, ModelAdminService, ProviderAdminService, RoutingPolicyAdminService,
    SettingsAdminService, UsageAdminService,
};
use neuroute_core::types::{RequestId, SecretString};
use tower::ServiceExt;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::services::{ServeDir, ServeFile};

pub use shutdown::{ActiveStreamGuard, ShutdownCoordinator, ShutdownHandle};

/// Gateway-level security toggles injected from validated startup configuration.
#[derive(Debug, Clone)]
pub struct GatewaySecurityOptions {
    pub require_api_key: bool,
    pub session_cookie_secure: bool,
    pub metrics_enabled: bool,
    pub metrics_bearer_token: Option<SecretString>,
    pub dashboard_dir: Option<PathBuf>,
}

impl Default for GatewaySecurityOptions {
    fn default() -> Self {
        Self {
            require_api_key: false,
            session_cookie_secure: false,
            metrics_enabled: true,
            metrics_bearer_token: None,
            dashboard_dir: None,
        }
    }
}

/// Shared application state injected into the Axum gateway router.
///
/// Consumes only `neuroute-core` traits so `neuroute-gateway` never depends on concrete storage
/// drivers, routing engines, auth/usage implementations, HTTP clients, or cryptography libraries
/// (`NR-SRS-001 Section 3.5`).
#[derive(Debug, Clone)]
pub struct GatewayState {
    pub service_version: String,
    pub readiness: Arc<dyn ReadinessChecker>,
    pub providers: Arc<dyn ProviderAdminService>,
    pub models: Arc<dyn ModelAdminService>,
    pub routing_policies: Arc<dyn RoutingPolicyAdminService>,
    pub chat: Arc<dyn ChatGatewayService>,
    pub auth: Arc<dyn AuthGatewayService>,
    pub api_keys: Arc<dyn ApiKeyAdminService>,
    pub usage: Arc<dyn UsageAdminService>,
    pub audit_logs: Arc<dyn AuditLogAdminService>,
    pub identity: Arc<dyn IdentityAdminService>,
    pub settings: Arc<dyn SettingsAdminService>,
    pub metrics: Arc<dyn MetricsRecorder>,
    pub shutdown: ShutdownHandle,
    pub security: GatewaySecurityOptions,
}

/// Constructs the NEUROUTE HTTP gateway [`Router`] with ops, `/v1/*`, `/api/auth/*`, and
/// `/api/admin/*` endpoints.
pub fn build_router(state: GatewayState, request_body_limit_bytes: usize) -> Router {
    let v1_router = Router::new()
        .route("/models", get(v1::list_models))
        .route("/chat/completions", post(v1::chat_completions))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::v1_api_key_middleware,
        ));

    let auth_protected_router = Router::new()
        .route("/logout", post(auth::logout))
        .route("/me", get(auth::me))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::session_auth_middleware,
        ));

    let auth_router = Router::new()
        .route("/login", post(auth::login))
        .route("/setup-status", get(auth::setup_status))
        .route("/setup", post(auth::first_run_setup))
        .merge(auth_protected_router);

    let admin_router = Router::new()
        .route(
            "/providers",
            get(admin::list_providers).post(admin::create_provider),
        )
        .route(
            "/providers/{id}",
            get(admin::get_provider)
                .patch(admin::update_provider)
                .delete(admin::delete_provider),
        )
        .route("/providers/{id}/test", post(admin::test_provider))
        .route(
            "/providers/{id}/discover-models",
            post(admin::discover_provider_models),
        )
        .route(
            "/models",
            get(admin::list_models).post(admin::register_model),
        )
        .route("/models/batch", post(admin::batch_register_models))
        .route("/models/{id}", patch(admin::update_model))
        .route(
            "/routing-policies",
            get(admin::list_routing_policies).post(admin::create_routing_policy),
        )
        .route(
            "/routing-policies/{id}",
            patch(admin::update_routing_policy),
        )
        .route(
            "/api-keys",
            get(admin::list_api_keys).post(admin::create_api_key),
        )
        .route("/api-keys/{id}", delete(admin::revoke_api_key))
        .route("/playground/chat", post(admin::playground_chat))
        .route(
            "/settings",
            get(admin::get_settings).patch(admin::update_settings),
        )
        .route("/config/export", get(admin::export_config))
        .route("/config/import", post(admin::import_config))
        .route("/usage", get(admin::get_usage))
        .route("/requests", get(admin::list_request_logs))
        .route("/monitoring", get(admin::get_monitoring))
        .route("/audit-logs", get(admin::list_audit_logs))
        .route(
            "/organizations",
            get(admin::list_organizations).post(admin::create_organization),
        )
        .route(
            "/organizations/{org_id}/members",
            post(admin::upsert_organization_member),
        )
        .route(
            "/projects",
            get(admin::list_projects).post(admin::create_project),
        )
        .route("/users", get(admin::list_users).post(admin::create_user))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::admin_rbac_middleware,
        ));

    let dashboard_dir = state.security.dashboard_dir.clone();
    let outer_state = state.clone();
    let base_router = Router::new()
        .route("/health", get(handlers::health))
        .route("/ready", get(handlers::ready))
        .route("/metrics", get(handlers::metrics))
        .nest("/v1", v1_router)
        .nest("/api/auth", auth_router)
        .nest("/api/admin", admin_router)
        .route_layer(axum::middleware::from_fn(
            middleware::capture_matched_route_middleware,
        ));

    let routed = if let Some(dir) = dashboard_dir {
        let index_file = dir.join("index.html");
        let serve_dir = ServeDir::new(dir).fallback(ServeFile::new(index_file));
        base_router.fallback(
            move |request_id: Extension<RequestId>, req: Request<Body>| {
                let service = serve_dir.clone();
                async move {
                    let path = req.uri().path();
                    let is_api_path = path == "/v1"
                        || path.starts_with("/v1/")
                        || path == "/api"
                        || path.starts_with("/api/")
                        || path == "/health"
                        || path == "/ready"
                        || path == "/metrics";
                    let is_read_method = matches!(*req.method(), Method::GET | Method::HEAD);
                    if is_api_path || !is_read_method {
                        return handlers::not_found(request_id).await.into_response();
                    }

                    match service.oneshot(req).await {
                        Ok(resp) => {
                            let mut response: Response = resp.map(Body::new);
                            response.headers_mut().insert(
                                http::header::X_FRAME_OPTIONS,
                                HeaderValue::from_static("DENY"),
                            );
                            response.headers_mut().insert(
                                http::header::X_CONTENT_TYPE_OPTIONS,
                                HeaderValue::from_static("nosniff"),
                            );
                            response.headers_mut().insert(
                                http::header::REFERRER_POLICY,
                                HeaderValue::from_static("strict-origin-when-cross-origin"),
                            );
                            response
                        }
                        Err(_) => handlers::not_found(request_id).await.into_response(),
                    }
                }
            },
        )
    } else {
        base_router.fallback(handlers::not_found)
    };

    routed
        .with_state(state)
        .layer(RequestBodyLimitLayer::new(request_body_limit_bytes))
        .layer(axum::middleware::from_fn_with_state(
            outer_state,
            middleware::request_id_and_trace_middleware,
        ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;
    use async_trait::async_trait;
    use axum::body::Body;
    use chrono::Utc;
    use http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use neuroute_core::audit::{AuditLogFilter, AuditLogView};
    use neuroute_core::auth::{
        ApiKeyFilter, ApiKeyScopeConstraints, ApiKeyView, AuthPrincipal, AuthScheme,
        AuthenticatedApiKey, CreateApiKeyCommand, CreateOrganizationCommand, CreateProjectCommand,
        CreateUserCommand, CreatedApiKey, FirstRunSetupCommand, LoginCommand, LoginResult,
        OrganizationMemberView, OrganizationView, Permission, ProjectView, RateLimitDecision, Role,
        SetupStatus, UpsertOrganizationMemberCommand, UserView,
    };
    use neuroute_core::chat::{
        ChatChoice, ChatChunkChoice, ChatChunkDelta, ChatCompletionChunk, ChatCompletionRequest,
        ChatCompletionResponse, ChatMessage, MessageContent, MessageRole, RoutedChatResponse,
        RoutedChatStream,
    };
    use neuroute_core::error::CoreError;
    use neuroute_core::health::{DependencyCheck, ReadinessReport};
    use neuroute_core::model::{
        BatchRegisterModelsCommand, BatchRegisterModelsResult, ModelCapabilities, ModelFilter,
        ModelStatus, ModelView, RegisterModelCommand, UpdateModelCommand,
    };
    use neuroute_core::observability::NoopMetricsRecorder;
    use neuroute_core::provider::{
        AuthType, ConnectionTestResult, CreateProviderCommand, DeleteProviderOutcome,
        ModelDiscoveryResult, ProviderType, ProviderView, UpdateProviderCommand,
    };
    use neuroute_core::routing::{
        CreateRoutingPolicyCommand, RequestRoutingOptions, RoutingPolicyView,
        UpdateRoutingPolicyCommand, DEFAULT_ORG_ID, DEFAULT_PROJECT_ID,
    };
    use neuroute_core::settings::InMemorySettingsService;
    use neuroute_core::types::{CapabilityState, ProviderHealthStatus, RequestId, SecretString};
    use neuroute_core::usage::{
        MonitoringSnapshot, RequestLogFilter, RequestLogView, UsageFilter, UsageReport,
        UsageSummary,
    };
    use serde_json::{json, Value};
    use tower::ServiceExt;
    use uuid::Uuid;

    #[derive(Debug)]
    struct MockServices {
        db_up: bool,
        admin_token: Option<String>,
        rate_limit_hits: AtomicU32,
        rate_limit_max: u32,
    }

    #[async_trait]
    impl ReadinessChecker for MockServices {
        async fn check_readiness(&self) -> ReadinessReport {
            if self.db_up {
                ReadinessReport::from_database(DependencyCheck::up(4))
            } else {
                ReadinessReport::from_database(DependencyCheck::down("database_unavailable"))
            }
        }
    }

    #[async_trait]
    impl ProviderAdminService for MockServices {
        async fn list_providers(&self) -> Result<Vec<ProviderView>, CoreError> {
            Ok(vec![])
        }

        async fn get_provider(&self, id: Uuid) -> Result<ProviderView, CoreError> {
            Err(CoreError::NotFound(format!("Provider '{id}' not found")))
        }

        async fn create_provider(
            &self,
            cmd: CreateProviderCommand,
        ) -> Result<ProviderView, CoreError> {
            let now = Utc::now();
            Ok(ProviderView {
                id: Uuid::new_v4(),
                name: cmd.name,
                slug: cmd.slug,
                provider_type: cmd.provider_type,
                base_url: cmd
                    .base_url
                    .unwrap_or_else(|| "https://api.openai.com/v1".to_owned()),
                auth_type: cmd.auth_type.unwrap_or(AuthType::Bearer),
                timeout_ms: cmd.timeout_ms.unwrap_or(30_000),
                status: cmd.status,
                has_credential: cmd.api_key.is_some(),
                credential_key_version: Some("v1".to_owned()),
                credential_rotated_at: None,
                created_at: now,
                updated_at: now,
            })
        }

        async fn update_provider(
            &self,
            id: Uuid,
            _cmd: UpdateProviderCommand,
        ) -> Result<ProviderView, CoreError> {
            Err(CoreError::NotFound(format!("Provider '{id}' not found")))
        }

        async fn delete_provider(
            &self,
            _id: Uuid,
            _disable_only: bool,
        ) -> Result<DeleteProviderOutcome, CoreError> {
            Ok(DeleteProviderOutcome::Disabled)
        }

        async fn test_provider_connection(
            &self,
            id: Uuid,
            _request_id: &RequestId,
        ) -> Result<ConnectionTestResult, CoreError> {
            Ok(ConnectionTestResult {
                provider_id: id,
                success: true,
                status: ProviderHealthStatus::Healthy,
                latency_ms: 12,
                error_code: None,
                message: "Connection verified.".to_owned(),
                checked_at: Utc::now(),
            })
        }

        async fn discover_provider_models(
            &self,
            id: Uuid,
            _request_id: &RequestId,
        ) -> Result<ModelDiscoveryResult, CoreError> {
            Ok(ModelDiscoveryResult {
                provider_id: id,
                provider_type: ProviderType::Openai,
                discovered_at: Utc::now(),
                models: vec![],
            })
        }
    }

    #[async_trait]
    impl ModelAdminService for MockServices {
        async fn list_models(&self, _filter: &ModelFilter) -> Result<Vec<ModelView>, CoreError> {
            Ok(vec![])
        }

        async fn register_model(&self, cmd: RegisterModelCommand) -> Result<ModelView, CoreError> {
            let now = Utc::now();
            Ok(ModelView {
                id: Uuid::new_v4(),
                provider_id: cmd.provider_id,
                provider_slug: "openai-primary".to_owned(),
                provider_type: ProviderType::Openai,
                model_identifier: cmd.model_identifier,
                display_name: cmd.display_name,
                context_window: cmd.context_window,
                capabilities: cmd.capabilities,
                status: cmd.status,
                active_pricing: None,
                created_at: now,
                updated_at: now,
            })
        }

        async fn batch_register_models(
            &self,
            command: BatchRegisterModelsCommand,
        ) -> Result<BatchRegisterModelsResult, CoreError> {
            let mut result = BatchRegisterModelsResult::default();
            for item in command.models {
                result.created.push(self.register_model(item).await?);
            }
            Ok(result)
        }

        async fn update_model(
            &self,
            id: Uuid,
            _cmd: UpdateModelCommand,
        ) -> Result<ModelView, CoreError> {
            Err(CoreError::ModelNotFound(format!("Model '{id}' not found")))
        }
    }

    #[async_trait]
    impl RoutingPolicyAdminService for MockServices {
        async fn list_policies(
            &self,
            _org_scope: Option<Uuid>,
        ) -> Result<Vec<RoutingPolicyView>, CoreError> {
            Ok(vec![])
        }

        async fn get_policy(&self, _id: Uuid) -> Result<Option<RoutingPolicyView>, CoreError> {
            Ok(None)
        }

        async fn create_policy(
            &self,
            cmd: CreateRoutingPolicyCommand,
        ) -> Result<RoutingPolicyView, CoreError> {
            let now = Utc::now();
            Ok(RoutingPolicyView {
                id: Uuid::new_v4(),
                organization_id: DEFAULT_ORG_ID,
                project_id: cmd.project_id.unwrap_or(DEFAULT_PROJECT_ID),
                name: cmd.name,
                strategy: cmd.strategy,
                fallback_enabled: cmd.fallback_enabled,
                status: cmd.status,
                version: 1,
                rules: vec![],
                created_at: now,
                updated_at: now,
            })
        }

        async fn update_policy(
            &self,
            id: Uuid,
            _cmd: UpdateRoutingPolicyCommand,
        ) -> Result<RoutingPolicyView, CoreError> {
            Err(CoreError::NotFound(format!("Policy '{id}' not found")))
        }
    }

    #[async_trait]
    impl ChatGatewayService for MockServices {
        async fn list_public_models(&self) -> Result<Vec<ModelView>, CoreError> {
            let now = Utc::now();
            Ok(vec![ModelView {
                id: Uuid::new_v4(),
                provider_id: Uuid::new_v4(),
                provider_slug: "openai-primary".to_owned(),
                provider_type: ProviderType::Openai,
                model_identifier: "gpt-4o-mini".to_owned(),
                display_name: "GPT-4o Mini".to_owned(),
                context_window: Some(128_000),
                capabilities: ModelCapabilities {
                    text_input: CapabilityState::Supported,
                    text_output: CapabilityState::Supported,
                    streaming: CapabilityState::Supported,
                    ..ModelCapabilities::default()
                },
                status: ModelStatus::Enabled,
                active_pricing: None,
                created_at: now,
                updated_at: now,
            }])
        }

        async fn chat_completion(
            &self,
            _request_id: &RequestId,
            request: ChatCompletionRequest,
            _routing: RequestRoutingOptions,
        ) -> Result<RoutedChatResponse, CoreError> {
            request.validate()?;
            if request.model == "unknown-model" {
                return Err(CoreError::ModelNotFound("Model not found".to_owned()));
            }
            let model_name = request.model.clone();
            Ok(RoutedChatResponse {
                response: ChatCompletionResponse {
                    id: "chatcmpl-mock-1".to_owned(),
                    object: "chat.completion".to_owned(),
                    created: 1_734_700_000,
                    model: model_name.clone(),
                    choices: vec![ChatChoice {
                        index: 0,
                        message: ChatMessage {
                            role: MessageRole::Assistant,
                            content: Some(MessageContent::Text("Mock hello!".to_owned())),
                            name: None,
                            tool_calls: None,
                            tool_call_id: None,
                        },
                        finish_reason: Some("stop".to_owned()),
                    }],
                    usage: None,
                },
                provider_slug: "openai-primary".to_owned(),
                model_identifier: model_name,
                model_substituted: false,
            })
        }

        async fn chat_completion_stream(
            &self,
            _request_id: &RequestId,
            request: ChatCompletionRequest,
            _routing: RequestRoutingOptions,
        ) -> Result<RoutedChatStream, CoreError> {
            request.validate()?;
            let model_name = request.model.clone();
            let chunks = vec![
                Ok(ChatCompletionChunk {
                    id: "chatcmpl-stream-1".to_owned(),
                    object: "chat.completion.chunk".to_owned(),
                    created: 1_734_700_000,
                    model: model_name.clone(),
                    choices: vec![ChatChunkChoice {
                        index: 0,
                        delta: ChatChunkDelta {
                            role: Some(MessageRole::Assistant),
                            content: Some("Hello ".to_owned()),
                            tool_calls: None,
                        },
                        finish_reason: None,
                    }],
                    usage: None,
                }),
                Ok(ChatCompletionChunk {
                    id: "chatcmpl-stream-1".to_owned(),
                    object: "chat.completion.chunk".to_owned(),
                    created: 1_734_700_000,
                    model: model_name.clone(),
                    choices: vec![ChatChunkChoice {
                        index: 0,
                        delta: ChatChunkDelta {
                            role: None,
                            content: Some("world!".to_owned()),
                            tool_calls: None,
                        },
                        finish_reason: Some("stop".to_owned()),
                    }],
                    usage: None,
                }),
            ];
            Ok(RoutedChatStream {
                stream: Box::pin(futures_util::stream::iter(chunks)),
                provider_slug: "openai-primary".to_owned(),
                model_identifier: model_name,
                model_substituted: false,
            })
        }
    }

    #[async_trait]
    impl AuthGatewayService for MockServices {
        async fn authenticate_api_key(
            &self,
            raw_key: &str,
        ) -> Result<AuthenticatedApiKey, CoreError> {
            if raw_key == "nrk_valid_chat_key" {
                return Ok(AuthenticatedApiKey {
                    api_key_id: Uuid::new_v4(),
                    project_id: DEFAULT_PROJECT_ID,
                    organization_id: DEFAULT_ORG_ID,
                    key_prefix: "nrk_valid_ch".to_owned(),
                    name: "valid-key".to_owned(),
                    scopes: vec!["chat:completions".to_owned(), "models:read".to_owned()],
                    constraints: ApiKeyScopeConstraints {
                        allow_all: false,
                        can_chat_completions: true,
                        can_read_models: true,
                        ..ApiKeyScopeConstraints::default()
                    },
                });
            }
            if raw_key == "nrk_models_only_key" {
                return Ok(AuthenticatedApiKey {
                    api_key_id: Uuid::new_v4(),
                    project_id: DEFAULT_PROJECT_ID,
                    organization_id: DEFAULT_ORG_ID,
                    key_prefix: "nrk_models_o".to_owned(),
                    name: "models-only".to_owned(),
                    scopes: vec!["models:read".to_owned()],
                    constraints: ApiKeyScopeConstraints {
                        allow_all: false,
                        can_chat_completions: false,
                        can_read_models: true,
                        ..ApiKeyScopeConstraints::default()
                    },
                });
            }
            Err(CoreError::Unauthorized("Invalid API key.".to_owned()))
        }

        fn check_api_key_rate_limit(
            &self,
            _api_key_id: Uuid,
            _rpm_override: Option<u32>,
        ) -> RateLimitDecision {
            let count = self.rate_limit_hits.fetch_add(1, Ordering::SeqCst) + 1;
            let allowed = count <= self.rate_limit_max;
            RateLimitDecision {
                allowed,
                limit: self.rate_limit_max,
                remaining: self.rate_limit_max.saturating_sub(count),
                reset_after_secs: 60,
            }
        }

        async fn authenticate_admin_request(
            &self,
            bearer_token: Option<&str>,
            _session_cookie: Option<&str>,
            _csrf_header: Option<&str>,
            _is_mutating: bool,
            require_explicit_credential: bool,
            ip_address: Option<String>,
        ) -> Result<AuthPrincipal, CoreError> {
            match &self.admin_token {
                Some(expected) => {
                    if bearer_token == Some(expected.as_str()) {
                        Ok(AuthPrincipal {
                            scheme: AuthScheme::BootstrapToken,
                            role: Role::SystemAdmin,
                            actor_user_id: None,
                            actor_email: None,
                            organization_id: None,
                            project_id: None,
                            api_key_id: None,
                            session_id: None,
                            csrf_token: None,
                            scopes: vec!["*".to_owned()],
                            ip_address,
                        })
                    } else if bearer_token == Some("viewer-session") {
                        Ok(AuthPrincipal {
                            scheme: AuthScheme::SessionBearer,
                            role: Role::Viewer,
                            actor_user_id: Some(Uuid::new_v4()),
                            actor_email: Some("viewer@acme.test".to_owned()),
                            organization_id: Some(DEFAULT_ORG_ID),
                            project_id: None,
                            api_key_id: None,
                            session_id: Some(Uuid::new_v4()),
                            csrf_token: None,
                            scopes: vec![],
                            ip_address,
                        })
                    } else {
                        Err(CoreError::Unauthorized(
                            "Valid administrator credentials are required.".to_owned(),
                        ))
                    }
                }
                None if !require_explicit_credential => Ok(AuthPrincipal {
                    scheme: AuthScheme::DevUnauthenticated,
                    role: Role::SystemAdmin,
                    actor_user_id: None,
                    actor_email: None,
                    organization_id: None,
                    project_id: None,
                    api_key_id: None,
                    session_id: None,
                    csrf_token: None,
                    scopes: vec!["*".to_owned()],
                    ip_address,
                }),
                None => Err(CoreError::Unauthorized(
                    "Valid administrator credentials are required.".to_owned(),
                )),
            }
        }

        fn authorize(
            &self,
            principal: &AuthPrincipal,
            permission: Permission,
            _target_org_id: Option<Uuid>,
        ) -> Result<(), CoreError> {
            if principal.role == Role::Viewer
                && matches!(
                    permission,
                    Permission::ProvidersWrite
                        | Permission::ModelsWrite
                        | Permission::RoutingPoliciesWrite
                        | Permission::ApiKeysWrite
                        | Permission::OrganizationsWrite
                        | Permission::ProjectsWrite
                        | Permission::UsersWrite
                )
            {
                return Err(CoreError::Forbidden("Viewer cannot mutate.".to_owned()));
            }
            Ok(())
        }

        async fn login(
            &self,
            _command: LoginCommand,
            _ip_address: Option<String>,
            _user_agent: Option<String>,
        ) -> Result<LoginResult, CoreError> {
            Err(CoreError::Unauthorized("Mock login".to_owned()))
        }

        async fn logout(&self, _principal: &AuthPrincipal) -> Result<(), CoreError> {
            Ok(())
        }

        fn permissions_for(&self, _principal: &AuthPrincipal) -> Vec<&'static str> {
            vec!["providers:read"]
        }

        async fn setup_status(&self) -> Result<SetupStatus, CoreError> {
            Ok(SetupStatus {
                setup_required: false,
            })
        }

        async fn complete_first_run_setup(
            &self,
            _command: FirstRunSetupCommand,
            _ip_address: Option<String>,
            _user_agent: Option<String>,
        ) -> Result<LoginResult, CoreError> {
            Err(CoreError::Conflict("Already initialized".to_owned()))
        }
    }

    #[async_trait]
    impl ApiKeyAdminService for MockServices {
        async fn list_api_keys(
            &self,
            _filter: &ApiKeyFilter,
        ) -> Result<Vec<ApiKeyView>, CoreError> {
            Ok(vec![])
        }

        async fn get_api_key(&self, _id: Uuid) -> Result<Option<ApiKeyView>, CoreError> {
            Ok(None)
        }

        async fn create_api_key(
            &self,
            cmd: CreateApiKeyCommand,
        ) -> Result<CreatedApiKey, CoreError> {
            let now = Utc::now();
            Ok(CreatedApiKey {
                api_key: ApiKeyView {
                    id: Uuid::new_v4(),
                    project_id: cmd.project_id.unwrap_or(DEFAULT_PROJECT_ID),
                    organization_id: DEFAULT_ORG_ID,
                    name: cmd.name,
                    key_prefix: "nrk_mock1234".to_owned(),
                    scopes: if cmd.scopes.is_empty() {
                        vec!["chat:completions".to_owned()]
                    } else {
                        cmd.scopes
                    },
                    expires_at: cmd.expires_at,
                    revoked_at: None,
                    last_used_at: None,
                    created_at: now,
                    active: true,
                },
                raw_key: SecretString::new("nrk_mock1234_once_only_secret"),
            })
        }

        async fn revoke_api_key(&self, id: Uuid) -> Result<ApiKeyView, CoreError> {
            Err(CoreError::NotFound(format!("API key '{id}' not found")))
        }
    }

    #[async_trait]
    impl UsageAdminService for MockServices {
        async fn query_usage(&self, _filter: &UsageFilter) -> Result<UsageReport, CoreError> {
            Ok(UsageReport {
                summary: UsageSummary::default(),
                data: vec![],
            })
        }

        async fn export_usage_csv(&self, _filter: &UsageFilter) -> Result<String, CoreError> {
            Ok("id,request_id\n".to_owned())
        }

        async fn list_request_logs(
            &self,
            _filter: &RequestLogFilter,
        ) -> Result<Vec<RequestLogView>, CoreError> {
            Ok(vec![])
        }

        async fn get_monitoring_snapshot(
            &self,
            _org_scope: Option<Uuid>,
            _limit: i64,
        ) -> Result<MonitoringSnapshot, CoreError> {
            Ok(MonitoringSnapshot {
                provider_health: vec![],
                recent_routing_decisions: vec![],
                recent_failovers: vec![],
            })
        }
    }

    #[async_trait]
    impl AuditLogAdminService for MockServices {
        async fn record_audit(
            &self,
            _principal: &AuthPrincipal,
            _organization_id: Option<Uuid>,
            _action: &str,
            _resource_type: &str,
            _resource_id: Option<Uuid>,
            _metadata: Value,
        ) {
        }

        async fn list_audit_logs(
            &self,
            _filter: &AuditLogFilter,
        ) -> Result<Vec<AuditLogView>, CoreError> {
            Ok(vec![])
        }
    }

    #[async_trait]
    impl IdentityAdminService for MockServices {
        async fn list_organizations(
            &self,
            _org_scope: Option<Uuid>,
        ) -> Result<Vec<OrganizationView>, CoreError> {
            Ok(vec![])
        }

        async fn create_organization(
            &self,
            cmd: CreateOrganizationCommand,
        ) -> Result<OrganizationView, CoreError> {
            let now = Utc::now();
            Ok(OrganizationView {
                id: Uuid::new_v4(),
                name: cmd.name,
                slug: cmd.slug,
                status: "active".to_owned(),
                created_at: now,
                updated_at: now,
            })
        }

        async fn list_projects(
            &self,
            _org_scope: Option<Uuid>,
        ) -> Result<Vec<ProjectView>, CoreError> {
            Ok(vec![])
        }

        async fn get_project(&self, _id: Uuid) -> Result<Option<ProjectView>, CoreError> {
            Ok(None)
        }

        async fn create_project(
            &self,
            cmd: CreateProjectCommand,
        ) -> Result<ProjectView, CoreError> {
            let now = Utc::now();
            Ok(ProjectView {
                id: Uuid::new_v4(),
                organization_id: cmd.organization_id,
                name: cmd.name,
                slug: cmd.slug,
                status: "active".to_owned(),
                created_at: now,
                updated_at: now,
            })
        }

        async fn list_users(&self, _org_scope: Option<Uuid>) -> Result<Vec<UserView>, CoreError> {
            Ok(vec![])
        }

        async fn create_user(&self, cmd: CreateUserCommand) -> Result<UserView, CoreError> {
            let now = Utc::now();
            Ok(UserView {
                id: Uuid::new_v4(),
                email: cmd.email,
                display_name: cmd.display_name,
                status: "active".to_owned(),
                is_system_admin: cmd.is_system_admin,
                created_at: now,
                updated_at: now,
            })
        }

        async fn upsert_organization_member(
            &self,
            organization_id: Uuid,
            cmd: UpsertOrganizationMemberCommand,
        ) -> Result<OrganizationMemberView, CoreError> {
            Ok(OrganizationMemberView {
                id: Uuid::new_v4(),
                organization_id,
                user_id: cmd.user_id,
                role: cmd.role,
                created_at: Utc::now(),
            })
        }
    }

    fn test_router(
        db_up: bool,
        admin_token: Option<&str>,
        require_api_key: bool,
        rate_limit_max: u32,
    ) -> Router {
        let svc = Arc::new(MockServices {
            db_up,
            admin_token: admin_token.map(ToOwned::to_owned),
            rate_limit_hits: AtomicU32::new(0),
            rate_limit_max,
        });
        build_router(
            GatewayState {
                service_version: "0.5.0".to_owned(),
                readiness: svc.clone(),
                providers: svc.clone(),
                models: svc.clone(),
                routing_policies: svc.clone(),
                chat: svc.clone(),
                auth: svc.clone(),
                api_keys: svc.clone(),
                usage: svc.clone(),
                audit_logs: svc.clone(),
                identity: svc,
                settings: Arc::new(InMemorySettingsService::default()),
                metrics: Arc::new(NoopMetricsRecorder),
                shutdown: ShutdownCoordinator::default().handle(),
                security: GatewaySecurityOptions {
                    require_api_key,
                    session_cookie_secure: false,
                    metrics_enabled: true,
                    metrics_bearer_token: None,
                    dashboard_dir: None,
                },
            },
            1024 * 1024,
        )
    }

    async fn json_body(response: axum::response::Response) -> Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn health_liveness_returns_200_even_when_db_is_down() {
        let app = test_router(false, None, false, 100);
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        assert!(resp.headers().contains_key("x-request-id"));

        let body = json_body(resp).await;
        assert_eq!(body["status"], "ok");
        assert_eq!(body["service"], "neuroute");
        assert_eq!(body["version"], "0.5.0");
    }

    #[tokio::test]
    async fn ready_returns_200_when_database_is_up() {
        let app = test_router(true, None, false, 100);
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/ready")
                    .header("x-request-id", "req_custom_123")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get("x-request-id").unwrap(),
            "req_custom_123"
        );
    }

    #[tokio::test]
    async fn ready_returns_503_when_database_is_down() {
        let app = test_router(false, None, false, 100);
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn invalid_incoming_request_id_is_replaced_safely() {
        let app = test_router(true, None, false, 100);
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .header("x-request-id", "unsafe value with spaces")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        let header = resp
            .headers()
            .get("x-request-id")
            .unwrap()
            .to_str()
            .unwrap();
        assert!(header.starts_with("req_"));
    }

    #[tokio::test]
    async fn unknown_route_returns_standard_error_envelope() {
        let app = test_router(true, None, false, 100);
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/non-existent")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        let body = json_body(resp).await;
        assert_eq!(body["error"]["code"], "INVALID_REQUEST");
        assert_eq!(body["error"]["details"], Value::Null);
    }

    #[tokio::test]
    async fn v1_models_and_chat_completions_non_stream_and_sse_include_routing_headers() {
        let app = test_router(true, None, false, 100);

        let models_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/v1/models")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(models_resp.status(), StatusCode::OK);

        let chat_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/chat/completions")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "model": "gpt-4o-mini",
                            "messages": [{"role": "user", "content": "Hi"}]
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(chat_resp.status(), StatusCode::OK);
        assert_eq!(
            chat_resp.headers().get("x-neuroute-provider").unwrap(),
            "openai-primary"
        );
        assert_eq!(
            chat_resp.headers().get("x-neuroute-model").unwrap(),
            "gpt-4o-mini"
        );

        let sse_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/chat/completions")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "model": "gpt-4o-mini",
                            "messages": [{"role": "user", "content": "Hi"}],
                            "stream": true
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(sse_resp.status(), StatusCode::OK);
        let sse_bytes = sse_resp.into_body().collect().await.unwrap().to_bytes();
        let sse_text = String::from_utf8(sse_bytes.to_vec()).unwrap();
        assert!(sse_text.contains("data: [DONE]"));

        let bad_hdr = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/chat/completions")
                    .header("content-type", "application/json")
                    .header("x-neuroute-allow-fallback", "maybe")
                    .body(Body::from(
                        json!({
                            "model": "gpt-4o-mini",
                            "messages": [{"role": "user", "content": "Hi"}]
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_hdr.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn v1_enforces_virtual_api_key_scopes_and_rate_limits() {
        let app = test_router(true, Some("bootstrap-secret-0123456"), true, 2);

        // Missing API key -> 401
        let missing = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/v1/models")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);

        // Models-only key rejected on chat completions -> 403
        let wrong_scope = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/chat/completions")
                    .header("authorization", "Bearer nrk_models_only_key")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"model": "gpt-4o-mini", "messages": [{"role": "user", "content": "Hi"}]})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(wrong_scope.status(), StatusCode::FORBIDDEN);

        // Valid key succeeds twice, then 3rd request hits 429 RATE_LIMITED
        for _ in 0..2 {
            let ok = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/v1/models")
                        .header("authorization", "Bearer nrk_valid_chat_key")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(ok.status(), StatusCode::OK);
            assert_eq!(ok.headers().get("x-ratelimit-limit").unwrap(), "2");
        }

        let limited = app
            .oneshot(
                Request::builder()
                    .uri("/v1/models")
                    .header("authorization", "Bearer nrk_valid_chat_key")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(limited.headers().contains_key("retry-after"));
        let body = json_body(limited).await;
        assert_eq!(body["error"]["code"], "RATE_LIMITED");
    }

    #[tokio::test]
    async fn admin_endpoints_enforce_rbac_and_expose_api_keys_usage_and_audit() {
        let app = test_router(true, Some("super-secret-admin-token-0123456"), true, 100);

        let unauth = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/admin/routing-policies")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        // Viewer cannot create an API key (403 FORBIDDEN)
        let viewer_write = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/api-keys")
                    .header("authorization", "Bearer viewer-session")
                    .header("content-type", "application/json")
                    .body(Body::from(json!({"name": "forbidden-key"}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(viewer_write.status(), StatusCode::FORBIDDEN);

        // SystemAdmin creates API key and gets raw key ONCE
        let created_key = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/api-keys")
                    .header("authorization", "Bearer super-secret-admin-token-0123456")
                    .header("content-type", "application/json")
                    .body(Body::from(json!({"name": "service-key"}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(created_key.status(), StatusCode::CREATED);
        let key_json = json_body(created_key).await;
        assert_eq!(key_json["key"], "nrk_mock1234_once_only_secret");
        assert_eq!(key_json["key_prefix"], "nrk_mock1234");

        // Usage CSV export & Audit Logs endpoint work
        let csv_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/admin/usage?format=csv")
                    .header("authorization", "Bearer super-secret-admin-token-0123456")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(csv_resp.status(), StatusCode::OK);
        assert!(csv_resp
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/csv"));

        let audit_resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/admin/audit-logs")
                    .header("authorization", "Bearer super-secret-admin-token-0123456")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(audit_resp.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn metrics_endpoint_exports_prometheus_and_enforces_optional_bearer_token() {
        let svc = Arc::new(MockServices {
            db_up: true,
            admin_token: None,
            rate_limit_hits: AtomicU32::new(0),
            rate_limit_max: 100,
        });
        let prom = Arc::new(neuroute_observability::PrometheusMetrics::try_new().unwrap());
        let shutdown = ShutdownCoordinator::new(prom.clone());
        let app = build_router(
            GatewayState {
                service_version: "0.8.0".to_owned(),
                readiness: svc.clone(),
                providers: svc.clone(),
                models: svc.clone(),
                routing_policies: svc.clone(),
                chat: svc.clone(),
                auth: svc.clone(),
                api_keys: svc.clone(),
                usage: svc.clone(),
                audit_logs: svc.clone(),
                identity: svc,
                settings: Arc::new(InMemorySettingsService::default()),
                metrics: prom.clone(),
                shutdown: shutdown.handle(),
                security: GatewaySecurityOptions {
                    require_api_key: false,
                    session_cookie_secure: false,
                    metrics_enabled: true,
                    metrics_bearer_token: Some(SecretString::new("metrics-secret-token-123456")),
                    dashboard_dir: None,
                },
            },
            1024 * 1024,
        );

        // Hit /health to populate route metrics
        let h = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(h.status(), StatusCode::OK);

        // Unauthorized /metrics request rejected
        let unauth = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/metrics")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        // Authorized /metrics request returns Prometheus text exposition with matched route label
        let ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/metrics")
                    .header("authorization", "Bearer metrics-secret-token-123456")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
        let text =
            String::from_utf8(ok.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
        assert!(text.contains("neuroute_http_requests_total"));
        assert!(text.contains("route=\"/health\""));
        assert!(text.contains("neuroute_http_errors_total"));

        // Draining flips /ready to 503 while /health remains 200
        shutdown.begin_drain();
        let ready_draining = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ready_draining.status(), StatusCode::SERVICE_UNAVAILABLE);
        let ready_json = json_body(ready_draining).await;
        assert_eq!(ready_json["status"], "draining");

        let health_still_ok = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(health_still_ok.status(), StatusCode::OK);
    }
}
