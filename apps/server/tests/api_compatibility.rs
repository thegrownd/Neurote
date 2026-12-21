#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Phase 6 OpenAI-Compatible API & Canonical Error Envelope Compatibility Suite (`AC-044`).
//!
//! Validates wire-level compatibility for:
//! - `GET /v1/models`
//! - `POST /v1/chat/completions` (JSON + full OpenAI params including multi-role & tool calling)
//! - `POST /v1/chat/completions` (`stream: true` SSE framing, `[DONE]`, no-buffering headers)
//! - `x-request-id` & `x-neuroute-*` routing headers
//! - Canonical error envelope across all 11 SRS error codes (`NR-SRS-001 §8.4`, `§12.1`)

use std::sync::Arc;

use async_trait::async_trait;
use axum::body::Body;
use chrono::Utc;
use http::{Request, StatusCode};
use http_body_util::BodyExt;
use neuroute_core::audit::{AuditLogFilter, AuditLogView};
use neuroute_core::auth::{
    ApiKeyFilter, ApiKeyScopeConstraints, ApiKeyView, AuthPrincipal, AuthScheme,
    AuthenticatedApiKey, CreateApiKeyCommand, CreateOrganizationCommand, CreateProjectCommand,
    CreateUserCommand, CreatedApiKey, LoginCommand, LoginResult, OrganizationMemberView,
    OrganizationView, Permission, ProjectView, RateLimitDecision, Role,
    UpsertOrganizationMemberCommand, UserView,
};
use neuroute_core::chat::{
    ChatChoice, ChatChunkChoice, ChatChunkDelta, ChatCompletionChunk, ChatCompletionRequest,
    ChatCompletionResponse, ChatMessage, MessageContent, MessageRole, RoutedChatResponse,
    RoutedChatStream, TokenUsage,
};
use neuroute_core::error::CoreError;
use neuroute_core::health::{DependencyCheck, ReadinessChecker, ReadinessReport};
use neuroute_core::model::{
    ModelCapabilities, ModelFilter, ModelStatus, ModelView, RegisterModelCommand,
    UpdateModelCommand,
};
use neuroute_core::observability::NoopMetricsRecorder;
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
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

#[derive(Debug)]
struct CompatMockService;

#[async_trait]
impl ReadinessChecker for CompatMockService {
    async fn check_readiness(&self) -> ReadinessReport {
        ReadinessReport::from_database(DependencyCheck::up(2))
    }
}

#[async_trait]
impl ProviderAdminService for CompatMockService {
    async fn list_providers(&self) -> Result<Vec<ProviderView>, CoreError> {
        Ok(vec![])
    }
    async fn get_provider(&self, id: Uuid) -> Result<ProviderView, CoreError> {
        Err(CoreError::NotFound(id.to_string()))
    }
    async fn create_provider(&self, _: CreateProviderCommand) -> Result<ProviderView, CoreError> {
        Err(CoreError::Internal("stub".to_owned()))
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
        Err(CoreError::Internal("stub".to_owned()))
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
impl ModelAdminService for CompatMockService {
    async fn list_models(&self, _: &ModelFilter) -> Result<Vec<ModelView>, CoreError> {
        Ok(vec![])
    }
    async fn register_model(&self, _: RegisterModelCommand) -> Result<ModelView, CoreError> {
        Err(CoreError::Internal("stub".to_owned()))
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
impl RoutingPolicyAdminService for CompatMockService {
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
        Err(CoreError::Internal("stub".to_owned()))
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
impl ChatGatewayService for CompatMockService {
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
                tool_calling: CapabilityState::Supported,
                structured_output: CapabilityState::Supported,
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
        _: &RequestId,
        request: ChatCompletionRequest,
        _: RequestRoutingOptions,
    ) -> Result<RoutedChatResponse, CoreError> {
        request.validate()?;
        match request.model.as_str() {
            "trigger-not-found" => Err(CoreError::ModelNotFound("Model not found".to_owned())),
            "trigger-model-unavailable" => {
                Err(CoreError::ModelUnavailable("Model disabled".to_owned()))
            }
            "trigger-provider-unavailable" => Err(CoreError::ProviderUnavailable(
                "Provider unavailable".to_owned(),
            )),
            "trigger-timeout" => Err(CoreError::ProviderTimeout("Upstream timed out".to_owned())),
            "trigger-rate-limit" => Err(CoreError::RateLimited("Upstream 429".to_owned())),
            "trigger-routing-failed" => Err(CoreError::RoutingFailed("No candidates".to_owned())),
            "trigger-upstream-error" => Err(CoreError::UpstreamError("Bad gateway".to_owned())),
            "trigger-internal" => Err(CoreError::Internal(
                "SENSITIVE_INTERNAL_TRACE_MUST_NOT_LEAK".to_owned(),
            )),
            _ => Ok(RoutedChatResponse {
                response: ChatCompletionResponse {
                    id: "chatcmpl-compat-01".to_owned(),
                    object: "chat.completion".to_owned(),
                    created: 1_734_710_000,
                    model: request.model.clone(),
                    choices: vec![ChatChoice {
                        index: 0,
                        message: ChatMessage {
                            role: MessageRole::Assistant,
                            content: Some(MessageContent::Text("OpenAI compatible!".to_owned())),
                            name: None,
                            tool_calls: None,
                            tool_call_id: None,
                        },
                        finish_reason: Some("stop".to_owned()),
                    }],
                    usage: Some(TokenUsage {
                        prompt_tokens: 14,
                        completion_tokens: 4,
                        total_tokens: 18,
                    }),
                },
                provider_slug: "openai-primary".to_owned(),
                model_identifier: request.model,
                model_substituted: false,
            }),
        }
    }

    async fn chat_completion_stream(
        &self,
        _: &RequestId,
        request: ChatCompletionRequest,
        _: RequestRoutingOptions,
    ) -> Result<RoutedChatStream, CoreError> {
        request.validate()?;
        let model = request.model.clone();
        let chunks = vec![
            Ok(ChatCompletionChunk {
                id: "chatcmpl-sse-01".to_owned(),
                object: "chat.completion.chunk".to_owned(),
                created: 1_734_710_001,
                model: model.clone(),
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
                id: "chatcmpl-sse-01".to_owned(),
                object: "chat.completion.chunk".to_owned(),
                created: 1_734_710_001,
                model: model.clone(),
                choices: vec![ChatChunkChoice {
                    index: 0,
                    delta: ChatChunkDelta {
                        role: None,
                        content: Some("SDK!".to_owned()),
                        tool_calls: None,
                    },
                    finish_reason: Some("stop".to_owned()),
                }],
                usage: Some(TokenUsage {
                    prompt_tokens: 10,
                    completion_tokens: 2,
                    total_tokens: 12,
                }),
            }),
        ];
        Ok(RoutedChatStream {
            stream: Box::pin(futures_util::stream::iter(chunks)),
            provider_slug: "openai-primary".to_owned(),
            model_identifier: model,
            model_substituted: false,
        })
    }
}

#[async_trait]
impl AuthGatewayService for CompatMockService {
    async fn authenticate_api_key(&self, raw_key: &str) -> Result<AuthenticatedApiKey, CoreError> {
        if raw_key == "nrk_compat_full_key" {
            Ok(AuthenticatedApiKey {
                api_key_id: Uuid::new_v4(),
                project_id: DEFAULT_PROJECT_ID,
                organization_id: DEFAULT_ORG_ID,
                key_prefix: "nrk_compat_f".to_owned(),
                name: "compat-full".to_owned(),
                scopes: vec!["chat:completions".to_owned(), "models:read".to_owned()],
                constraints: ApiKeyScopeConstraints {
                    allow_all: false,
                    can_chat_completions: true,
                    can_read_models: true,
                    ..ApiKeyScopeConstraints::default()
                },
            })
        } else if raw_key == "nrk_compat_models_only" {
            Ok(AuthenticatedApiKey {
                api_key_id: Uuid::new_v4(),
                project_id: DEFAULT_PROJECT_ID,
                organization_id: DEFAULT_ORG_ID,
                key_prefix: "nrk_compat_m".to_owned(),
                name: "compat-models-only".to_owned(),
                scopes: vec!["models:read".to_owned()],
                constraints: ApiKeyScopeConstraints {
                    allow_all: false,
                    can_chat_completions: false,
                    can_read_models: true,
                    ..ApiKeyScopeConstraints::default()
                },
            })
        } else {
            Err(CoreError::Unauthorized("Invalid API key.".to_owned()))
        }
    }
    fn check_api_key_rate_limit(&self, _: Uuid, _: Option<u32>) -> RateLimitDecision {
        RateLimitDecision {
            allowed: true,
            limit: 1000,
            remaining: 999,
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
impl ApiKeyAdminService for CompatMockService {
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
impl UsageAdminService for CompatMockService {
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
impl AuditLogAdminService for CompatMockService {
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
impl IdentityAdminService for CompatMockService {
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

fn compat_app() -> axum::Router {
    let svc = Arc::new(CompatMockService);
    build_router(
        GatewayState {
            service_version: "1.1.0".to_owned(),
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
            metrics: Arc::new(NoopMetricsRecorder),
            shutdown: ShutdownCoordinator::default().handle(),
            security: GatewaySecurityOptions {
                require_api_key: true,
                session_cookie_secure: false,
                metrics_enabled: true,
                metrics_bearer_token: None,
                dashboard_dir: None,
            },
        },
        1024 * 1024,
    )
}

async fn body_json(resp: axum::response::Response) -> Value {
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn openai_models_and_chat_completions_json_and_sse_wire_compatibility() {
    let app = compat_app();

    // 1. GET /v1/models follows OpenAI List shape
    let models_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/models")
                .header("authorization", "Bearer nrk_compat_full_key")
                .header("x-request-id", "req_compat_models")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(models_resp.status(), StatusCode::OK);
    assert_eq!(
        models_resp.headers().get("x-request-id").unwrap(),
        "req_compat_models"
    );
    let models_json = body_json(models_resp).await;
    assert_eq!(models_json["object"], "list");
    assert_eq!(models_json["data"][0]["id"], "gpt-4o-mini");
    assert_eq!(models_json["data"][0]["object"], "model");
    assert_eq!(models_json["data"][0]["owned_by"], "openai-primary");
    assert!(models_json["data"][0]["created"].is_i64());

    // 2. POST /v1/chat/completions with full OpenAI SDK parameter surface (non-streaming)
    let chat_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", "Bearer nrk_compat_full_key")
                .header("content-type", "application/json")
                .header("idempotency-key", "idem-compat-01")
                .body(Body::from(
                    json!({
                        "model": "gpt-4o-mini",
                        "messages": [
                            {"role": "system", "content": "You are concise."},
                            {"role": "user", "content": "Check weather in Jakarta."},
                            {"role": "assistant", "content": null, "tool_calls": [{"id": "call_1", "type": "function", "function": {"name": "get_weather", "arguments": "{\"city\":\"Jakarta\"}"}}]},
                            {"role": "tool", "tool_call_id": "call_1", "content": "{\"temp_c\":31}"}
                        ],
                        "temperature": 0.3,
                        "top_p": 0.9,
                        "max_completion_tokens": 128,
                        "stop": ["END"],
                        "tools": [{
                            "type": "function",
                            "function": {
                                "name": "get_weather",
                                "description": "Get weather",
                                "parameters": {"type": "object", "properties": {"city": {"type": "string"}}}
                            }
                        }],
                        "tool_choice": "auto",
                        "response_format": {"type": "json_object"},
                        "user": "compat-sdk-user",
                        "stream": false
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(chat_resp.status(), StatusCode::OK);
    assert!(chat_resp.headers().contains_key("x-request-id"));
    assert_eq!(
        chat_resp.headers().get("x-neuroute-provider").unwrap(),
        "openai-primary"
    );
    assert_eq!(
        chat_resp.headers().get("x-neuroute-model").unwrap(),
        "gpt-4o-mini"
    );
    let chat_json = body_json(chat_resp).await;
    assert_eq!(chat_json["object"], "chat.completion");
    assert_eq!(chat_json["model"], "gpt-4o-mini");
    assert_eq!(chat_json["choices"][0]["index"], 0);
    assert_eq!(chat_json["choices"][0]["message"]["role"], "assistant");
    assert_eq!(chat_json["choices"][0]["finish_reason"], "stop");
    assert_eq!(chat_json["usage"]["total_tokens"], 18);

    // 3. POST /v1/chat/completions streaming SSE wire framing
    let sse_resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", "Bearer nrk_compat_full_key")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "model": "gpt-4o-mini",
                        "messages": [{"role": "user", "content": "Stream hello"}],
                        "stream": true
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), StatusCode::OK);
    assert!(sse_resp
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));
    assert_eq!(
        sse_resp.headers().get("cache-control").unwrap(),
        "no-cache, no-transform"
    );
    assert_eq!(sse_resp.headers().get("x-accel-buffering").unwrap(), "no");

    let sse_text = String::from_utf8(
        sse_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    let data_lines: Vec<&str> = sse_text
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .collect();
    assert_eq!(data_lines.len(), 3, "expected 2 JSON chunks + [DONE]");
    let chunk_0: Value = serde_json::from_str(data_lines[0]).unwrap();
    let chunk_1: Value = serde_json::from_str(data_lines[1]).unwrap();
    assert_eq!(chunk_0["object"], "chat.completion.chunk");
    assert_eq!(chunk_0["choices"][0]["delta"]["content"], "Hello ");
    assert_eq!(chunk_1["choices"][0]["delta"]["content"], "SDK!");
    assert_eq!(chunk_1["choices"][0]["finish_reason"], "stop");
    assert_eq!(data_lines[2], "[DONE]");
}

#[tokio::test]
async fn canonical_error_envelope_covers_all_eleven_srs_error_codes() {
    let app = compat_app();

    // 1. UNAUTHORIZED (401)
    let r_unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/models")
                .header("x-request-id", "req_err_unauth")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_unauth.status(), StatusCode::UNAUTHORIZED);
    let j = body_json(r_unauth).await;
    assert_eq!(j["error"]["code"], "UNAUTHORIZED");
    assert_eq!(j["error"]["request_id"], "req_err_unauth");
    assert!(j["error"]["details"].is_null());

    // 2. FORBIDDEN (403 — models-only API key calling chat/completions)
    let r_forbid = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", "Bearer nrk_compat_models_only")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"model": "gpt-4o-mini", "messages": [{"role": "user", "content": "hi"}]})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_forbid.status(), StatusCode::FORBIDDEN);
    assert_eq!(body_json(r_forbid).await["error"]["code"], "FORBIDDEN");

    // 3. INVALID_REQUEST (400 — empty messages)
    let r_invalid = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", "Bearer nrk_compat_full_key")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"model": "gpt-4o-mini", "messages": []}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_invalid.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        body_json(r_invalid).await["error"]["code"],
        "INVALID_REQUEST"
    );

    // 4..11 remaining canonical error codes
    let matrix = [
        (
            "trigger-not-found",
            StatusCode::NOT_FOUND,
            "MODEL_NOT_FOUND",
        ),
        (
            "trigger-model-unavailable",
            StatusCode::SERVICE_UNAVAILABLE,
            "MODEL_UNAVAILABLE",
        ),
        (
            "trigger-provider-unavailable",
            StatusCode::SERVICE_UNAVAILABLE,
            "PROVIDER_UNAVAILABLE",
        ),
        (
            "trigger-timeout",
            StatusCode::GATEWAY_TIMEOUT,
            "PROVIDER_TIMEOUT",
        ),
        (
            "trigger-rate-limit",
            StatusCode::TOO_MANY_REQUESTS,
            "RATE_LIMITED",
        ),
        (
            "trigger-routing-failed",
            StatusCode::SERVICE_UNAVAILABLE,
            "ROUTING_FAILED",
        ),
        (
            "trigger-upstream-error",
            StatusCode::BAD_GATEWAY,
            "UPSTREAM_ERROR",
        ),
        (
            "trigger-internal",
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
        ),
    ];

    for (model_trigger, expected_status, expected_code) in matrix {
        let req_id = format!("req_err_{}", expected_code.to_ascii_lowercase());
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/chat/completions")
                    .header("authorization", "Bearer nrk_compat_full_key")
                    .header("x-request-id", &req_id)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "model": model_trigger,
                            "messages": [{"role": "user", "content": "check error"}]
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            expected_status,
            "mismatch for {expected_code}"
        );
        let body = body_json(resp).await;
        assert_eq!(body["error"]["code"], expected_code);
        assert_eq!(body["error"]["request_id"], req_id);
        assert!(body["error"]["message"].is_string());
        assert!(body["error"]["details"].is_null());
        assert!(!body
            .to_string()
            .contains("SENSITIVE_INTERNAL_TRACE_MUST_NOT_LEAK"));
    }
}

/// Freezes `v1.0.0` public wire contracts and verifies parity with `docs/api/openapi.yaml`
/// (`AC-047`, `AC-054`).
#[tokio::test]
async fn v1_0_0_public_contract_and_openapi_parity() {
    let app = compat_app();

    // 1. Verify /health and /ready exact v1.0.0 shapes
    let health_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health_resp.status(), StatusCode::OK);
    let health = body_json(health_resp).await;
    assert_eq!(health["status"], "ok");
    assert_eq!(health["service"], "neuroute");
    assert_eq!(health["version"], "1.1.0");

    let ready_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/ready")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ready_resp.status(), StatusCode::OK);
    let ready = body_json(ready_resp).await;
    assert_eq!(ready["status"], "ready");
    assert_eq!(ready["checks"]["database"]["status"], "up");
    assert!(ready["request_id"].is_string());

    // 2. Verify GET /v1/models wire schema exposes all 8 explicit ModelCapabilities fields
    let models_resp = app
        .oneshot(
            Request::builder()
                .uri("/v1/models")
                .header("authorization", "Bearer nrk_compat_full_key")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(models_resp.status(), StatusCode::OK);
    let models = body_json(models_resp).await;
    let caps = models["data"][0]["neuroute"]["capabilities"]
        .as_object()
        .expect("capabilities object");

    let expected_cap_fields = [
        "text_input",
        "text_output",
        "image_input",
        "audio_input",
        "audio_output",
        "streaming",
        "tool_calling",
        "structured_output",
    ];
    for field in expected_cap_fields {
        assert!(
            caps.contains_key(field),
            "GET /v1/models missing capability field '{field}'"
        );
    }

    // 3. Verify OpenAPI 3.1.0 specification matches v1.0.0 version, capability fields, and all 11 error codes
    let openapi_path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/api/openapi.yaml");
    let openapi_text =
        std::fs::read_to_string(&openapi_path).expect("docs/api/openapi.yaml must exist");

    assert!(openapi_text.contains("openapi: 3.1.0"));
    assert!(openapi_text.contains("version: 1.1.0"));
    for field in expected_cap_fields {
        assert!(
            openapi_text.contains(&format!("{field}:")),
            "openapi.yaml missing ModelCapabilities field '{field}'"
        );
    }
    for code in [
        "INVALID_REQUEST",
        "UNAUTHORIZED",
        "FORBIDDEN",
        "MODEL_NOT_FOUND",
        "MODEL_UNAVAILABLE",
        "PROVIDER_UNAVAILABLE",
        "PROVIDER_TIMEOUT",
        "RATE_LIMITED",
        "ROUTING_FAILED",
        "UPSTREAM_ERROR",
        "INTERNAL_ERROR",
    ] {
        assert!(
            openapi_text.contains(code),
            "openapi.yaml missing canonical ErrorCode '{code}'"
        );
    }
}
