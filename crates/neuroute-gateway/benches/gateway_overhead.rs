#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use async_trait::async_trait;
use axum::body::Body;
use chrono::Utc;
use criterion::{black_box, criterion_group, criterion_main, Criterion};
use http::Request;
use neuroute_core::audit::{AuditLogFilter, AuditLogView};
use neuroute_core::auth::{
    ApiKeyFilter, ApiKeyScopeConstraints, ApiKeyView, AuthPrincipal, AuthScheme,
    AuthenticatedApiKey, CreateApiKeyCommand, CreateOrganizationCommand, CreateProjectCommand,
    CreateUserCommand, CreatedApiKey, LoginCommand, LoginResult, OrganizationMemberView,
    OrganizationView, Permission, ProjectView, RateLimitDecision, Role,
    UpsertOrganizationMemberCommand, UserView,
};
use neuroute_core::chat::{
    ChatChoice, ChatCompletionRequest, ChatCompletionResponse, ChatMessage, MessageContent,
    MessageRole, RoutedChatResponse, RoutedChatStream, TokenUsage,
};
use neuroute_core::error::CoreError;
use neuroute_core::health::{DependencyCheck, ReadinessChecker, ReadinessReport};
use neuroute_core::model::{
    ModelCapabilities, ModelFilter, ModelStatus, ModelView, RegisterModelCommand,
    UpdateModelCommand,
};
use neuroute_core::provider::{
    ConnectionTestResult, CreateProviderCommand, DeleteProviderOutcome, ProviderType, ProviderView,
    UpdateProviderCommand,
};
use neuroute_core::routing::{
    CreateRoutingPolicyCommand, RequestRoutingOptions, RoutingPolicyView,
    UpdateRoutingPolicyCommand, DEFAULT_ORG_ID, DEFAULT_PROJECT_ID,
};
use neuroute_core::services::{
    ApiKeyAdminService, AuditLogAdminService, AuthGatewayService, ChatGatewayService,
    IdentityAdminService, ModelAdminService, ProviderAdminService, RoutingPolicyAdminService,
    UsageAdminService,
};
use neuroute_core::types::{CapabilityState, RequestId};
use neuroute_core::usage::{
    MonitoringSnapshot, RequestLogFilter, RequestLogView, UsageFilter, UsageReport, UsageSummary,
};
use neuroute_gateway::{build_router, GatewaySecurityOptions, GatewayState, ShutdownCoordinator};
use neuroute_observability::PrometheusMetrics;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

#[derive(Debug)]
struct ZeroLatencyBenchServices {
    api_key_id: Uuid,
    model_view: ModelView,
}

impl ZeroLatencyBenchServices {
    fn new() -> Self {
        let now = Utc::now();
        Self {
            api_key_id: Uuid::new_v4(),
            model_view: ModelView {
                id: Uuid::new_v4(),
                provider_id: Uuid::new_v4(),
                provider_slug: "bench-openai".to_owned(),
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
            },
        }
    }
}

#[async_trait]
impl ReadinessChecker for ZeroLatencyBenchServices {
    async fn check_readiness(&self) -> ReadinessReport {
        ReadinessReport::from_database(DependencyCheck::up(1))
    }
}

#[async_trait]
impl ProviderAdminService for ZeroLatencyBenchServices {
    async fn list_providers(&self) -> Result<Vec<ProviderView>, CoreError> {
        Ok(vec![])
    }
    async fn get_provider(&self, id: Uuid) -> Result<ProviderView, CoreError> {
        Err(CoreError::NotFound(id.to_string()))
    }
    async fn create_provider(&self, _: CreateProviderCommand) -> Result<ProviderView, CoreError> {
        Err(CoreError::Internal("bench stub".to_owned()))
    }
    async fn update_provider(
        &self,
        id: Uuid,
        _: UpdateProviderCommand,
    ) -> Result<ProviderView, CoreError> {
        Err(CoreError::NotFound(id.to_string()))
    }
    async fn delete_provider(&self, _: Uuid, _: bool) -> Result<DeleteProviderOutcome, CoreError> {
        Ok(DeleteProviderOutcome::Disabled)
    }
    async fn test_provider_connection(
        &self,
        _: Uuid,
        _: &RequestId,
    ) -> Result<ConnectionTestResult, CoreError> {
        Err(CoreError::Internal("bench stub".to_owned()))
    }
    async fn discover_provider_models(
        &self,
        id: Uuid,
        _: &RequestId,
    ) -> Result<neuroute_core::provider::ModelDiscoveryResult, CoreError> {
        Ok(neuroute_core::provider::ModelDiscoveryResult {
            provider_id: id,
            provider_type: ProviderType::Openai,
            discovered_at: Utc::now(),
            models: vec![],
        })
    }
}

#[async_trait]
impl ModelAdminService for ZeroLatencyBenchServices {
    async fn list_models(&self, _: &ModelFilter) -> Result<Vec<ModelView>, CoreError> {
        Ok(vec![self.model_view.clone()])
    }
    async fn register_model(&self, _: RegisterModelCommand) -> Result<ModelView, CoreError> {
        Err(CoreError::Internal("bench stub".to_owned()))
    }
    async fn batch_register_models(
        &self,
        _: neuroute_core::model::BatchRegisterModelsCommand,
    ) -> Result<neuroute_core::model::BatchRegisterModelsResult, CoreError> {
        Ok(neuroute_core::model::BatchRegisterModelsResult::default())
    }
    async fn update_model(&self, id: Uuid, _: UpdateModelCommand) -> Result<ModelView, CoreError> {
        Err(CoreError::ModelNotFound(id.to_string()))
    }
}

#[async_trait]
impl RoutingPolicyAdminService for ZeroLatencyBenchServices {
    async fn list_policies(&self, _: Option<Uuid>) -> Result<Vec<RoutingPolicyView>, CoreError> {
        Ok(vec![])
    }
    async fn get_policy(&self, _: Uuid) -> Result<Option<RoutingPolicyView>, CoreError> {
        Ok(None)
    }
    async fn create_policy(
        &self,
        _: CreateRoutingPolicyCommand,
    ) -> Result<RoutingPolicyView, CoreError> {
        Err(CoreError::Internal("bench stub".to_owned()))
    }
    async fn update_policy(
        &self,
        id: Uuid,
        _: UpdateRoutingPolicyCommand,
    ) -> Result<RoutingPolicyView, CoreError> {
        Err(CoreError::NotFound(id.to_string()))
    }
}

#[async_trait]
impl ChatGatewayService for ZeroLatencyBenchServices {
    async fn list_public_models(&self) -> Result<Vec<ModelView>, CoreError> {
        Ok(vec![self.model_view.clone()])
    }

    async fn chat_completion(
        &self,
        _request_id: &RequestId,
        request: ChatCompletionRequest,
        _routing: RequestRoutingOptions,
    ) -> Result<RoutedChatResponse, CoreError> {
        request.validate()?;
        Ok(RoutedChatResponse {
            response: ChatCompletionResponse {
                id: "chatcmpl-bench".to_owned(),
                object: "chat.completion".to_owned(),
                created: 1_734_700_000,
                model: request.model.clone(),
                choices: vec![ChatChoice {
                    index: 0,
                    message: ChatMessage {
                        role: MessageRole::Assistant,
                        content: Some(MessageContent::Text("ok".to_owned())),
                        name: None,
                        tool_calls: None,
                        tool_call_id: None,
                    },
                    finish_reason: Some("stop".to_owned()),
                }],
                usage: Some(TokenUsage {
                    prompt_tokens: 8,
                    completion_tokens: 2,
                    total_tokens: 10,
                }),
            },
            provider_slug: "bench-openai".to_owned(),
            model_identifier: request.model,
            model_substituted: false,
        })
    }

    async fn chat_completion_stream(
        &self,
        _: &RequestId,
        _: ChatCompletionRequest,
        _: RequestRoutingOptions,
    ) -> Result<RoutedChatStream, CoreError> {
        Err(CoreError::Internal("bench stub".to_owned()))
    }
}

#[async_trait]
impl AuthGatewayService for ZeroLatencyBenchServices {
    async fn authenticate_api_key(&self, raw_key: &str) -> Result<AuthenticatedApiKey, CoreError> {
        if raw_key == "nrk_bench_valid_key" {
            Ok(AuthenticatedApiKey {
                api_key_id: self.api_key_id,
                project_id: DEFAULT_PROJECT_ID,
                organization_id: DEFAULT_ORG_ID,
                key_prefix: "nrk_bench_va".to_owned(),
                name: "bench-key".to_owned(),
                scopes: vec!["chat:completions".to_owned(), "models:read".to_owned()],
                constraints: ApiKeyScopeConstraints {
                    allow_all: false,
                    can_chat_completions: true,
                    can_read_models: true,
                    ..ApiKeyScopeConstraints::default()
                },
            })
        } else {
            Err(CoreError::Unauthorized("Invalid API key".to_owned()))
        }
    }

    fn check_api_key_rate_limit(&self, _: Uuid, _: Option<u32>) -> RateLimitDecision {
        RateLimitDecision {
            allowed: true,
            limit: 100_000,
            remaining: 99_999,
            reset_after_secs: 60,
        }
    }

    async fn authenticate_admin_request(
        &self,
        _: Option<&str>,
        _: Option<&str>,
        _: Option<&str>,
        _: bool,
        _: bool,
        _: Option<String>,
    ) -> Result<AuthPrincipal, CoreError> {
        Ok(AuthPrincipal {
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
            ip_address: None,
        })
    }

    fn authorize(
        &self,
        _: &AuthPrincipal,
        _: Permission,
        _: Option<Uuid>,
    ) -> Result<(), CoreError> {
        Ok(())
    }

    async fn login(
        &self,
        _: LoginCommand,
        _: Option<String>,
        _: Option<String>,
    ) -> Result<LoginResult, CoreError> {
        Err(CoreError::Unauthorized("stub".to_owned()))
    }

    async fn logout(&self, _: &AuthPrincipal) -> Result<(), CoreError> {
        Ok(())
    }

    fn permissions_for(&self, _: &AuthPrincipal) -> Vec<&'static str> {
        vec![]
    }
    async fn setup_status(&self) -> Result<neuroute_core::auth::SetupStatus, CoreError> {
        Ok(neuroute_core::auth::SetupStatus {
            setup_required: false,
        })
    }
    async fn complete_first_run_setup(
        &self,
        _: neuroute_core::auth::FirstRunSetupCommand,
        _: Option<String>,
        _: Option<String>,
    ) -> Result<LoginResult, CoreError> {
        Err(CoreError::Conflict("stub".to_owned()))
    }
}

#[async_trait]
impl ApiKeyAdminService for ZeroLatencyBenchServices {
    async fn list_api_keys(&self, _: &ApiKeyFilter) -> Result<Vec<ApiKeyView>, CoreError> {
        Ok(vec![])
    }
    async fn get_api_key(&self, _: Uuid) -> Result<Option<ApiKeyView>, CoreError> {
        Ok(None)
    }
    async fn create_api_key(&self, _: CreateApiKeyCommand) -> Result<CreatedApiKey, CoreError> {
        Err(CoreError::Internal("stub".to_owned()))
    }
    async fn revoke_api_key(&self, id: Uuid) -> Result<ApiKeyView, CoreError> {
        Err(CoreError::NotFound(id.to_string()))
    }
}

#[async_trait]
impl UsageAdminService for ZeroLatencyBenchServices {
    async fn query_usage(&self, _: &UsageFilter) -> Result<UsageReport, CoreError> {
        Ok(UsageReport {
            summary: UsageSummary::default(),
            data: vec![],
        })
    }
    async fn export_usage_csv(&self, _: &UsageFilter) -> Result<String, CoreError> {
        Ok(String::new())
    }
    async fn list_request_logs(
        &self,
        _: &RequestLogFilter,
    ) -> Result<Vec<RequestLogView>, CoreError> {
        Ok(vec![])
    }
    async fn get_monitoring_snapshot(
        &self,
        _: Option<Uuid>,
        _: i64,
    ) -> Result<MonitoringSnapshot, CoreError> {
        Ok(MonitoringSnapshot {
            provider_health: vec![],
            recent_routing_decisions: vec![],
            recent_failovers: vec![],
        })
    }
}

#[async_trait]
impl AuditLogAdminService for ZeroLatencyBenchServices {
    async fn record_audit(
        &self,
        _: &AuthPrincipal,
        _: Option<Uuid>,
        _: &str,
        _: &str,
        _: Option<Uuid>,
        _: Value,
    ) {
    }
    async fn list_audit_logs(&self, _: &AuditLogFilter) -> Result<Vec<AuditLogView>, CoreError> {
        Ok(vec![])
    }
}

#[async_trait]
impl IdentityAdminService for ZeroLatencyBenchServices {
    async fn list_organizations(
        &self,
        _: Option<Uuid>,
    ) -> Result<Vec<OrganizationView>, CoreError> {
        Ok(vec![])
    }
    async fn create_organization(
        &self,
        _: CreateOrganizationCommand,
    ) -> Result<OrganizationView, CoreError> {
        Err(CoreError::Internal("stub".to_owned()))
    }
    async fn list_projects(&self, _: Option<Uuid>) -> Result<Vec<ProjectView>, CoreError> {
        Ok(vec![])
    }
    async fn get_project(&self, _: Uuid) -> Result<Option<ProjectView>, CoreError> {
        Ok(None)
    }
    async fn create_project(&self, _: CreateProjectCommand) -> Result<ProjectView, CoreError> {
        Err(CoreError::Internal("stub".to_owned()))
    }
    async fn list_users(&self, _: Option<Uuid>) -> Result<Vec<UserView>, CoreError> {
        Ok(vec![])
    }
    async fn create_user(&self, _: CreateUserCommand) -> Result<UserView, CoreError> {
        Err(CoreError::Internal("stub".to_owned()))
    }
    async fn upsert_organization_member(
        &self,
        _: Uuid,
        _: UpsertOrganizationMemberCommand,
    ) -> Result<OrganizationMemberView, CoreError> {
        Err(CoreError::Internal("stub".to_owned()))
    }
}

fn bench_gateway_overhead(c: &mut Criterion) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();

    let svc = Arc::new(ZeroLatencyBenchServices::new());
    let prom = Arc::new(PrometheusMetrics::try_new().unwrap());
    let shutdown = ShutdownCoordinator::new(prom.clone());
    let router = build_router(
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
            settings: Arc::new(neuroute_core::settings::InMemorySettingsService::default()),
            metrics: prom,
            shutdown: shutdown.handle(),
            security: GatewaySecurityOptions {
                require_api_key: true,
                session_cookie_secure: false,
                metrics_enabled: true,
                metrics_bearer_token: None,
                dashboard_dir: None,
            },
        },
        2 * 1024 * 1024,
    );

    let chat_payload = json!({
        "model": "gpt-4o-mini",
        "messages": [{"role": "user", "content": "hello benchmark"}],
        "max_tokens": 16,
        "stream": false
    })
    .to_string();

    let mut group = c.benchmark_group("gateway_http_overhead");

    group.bench_function("get_health", |b| {
        b.to_async(&rt).iter(|| {
            let app = router.clone();
            async move {
                let req = Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap();
                let resp = app.oneshot(req).await.unwrap();
                black_box(resp.status())
            }
        });
    });

    group.bench_function("get_v1_models_authenticated", |b| {
        b.to_async(&rt).iter(|| {
            let app = router.clone();
            async move {
                let req = Request::builder()
                    .uri("/v1/models")
                    .header("authorization", "Bearer nrk_bench_valid_key")
                    .body(Body::empty())
                    .unwrap();
                let resp = app.oneshot(req).await.unwrap();
                black_box(resp.status())
            }
        });
    });

    group.bench_function("post_v1_chat_completions_zero_upstream", |b| {
        b.to_async(&rt).iter(|| {
            let app = router.clone();
            let body_str = chat_payload.clone();
            async move {
                let req = Request::builder()
                    .method("POST")
                    .uri("/v1/chat/completions")
                    .header("authorization", "Bearer nrk_bench_valid_key")
                    .header("content-type", "application/json")
                    .body(Body::from(body_str))
                    .unwrap();
                let resp = app.oneshot(req).await.unwrap();
                black_box(resp.status())
            }
        });
    });

    group.finish();
}

criterion_group!(benches, bench_gateway_overhead);
criterion_main!(benches);
