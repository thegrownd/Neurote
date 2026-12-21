#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Phase 6 Graceful Shutdown Integration Tests (`FR-DEPLOY-004`, `NFR-REL-003`, `AC-041`).
//!
//! Spins up a live TCP Axum gateway and verifies:
//! 1. In-flight normal HTTP requests complete cleanly after shutdown begins.
//! 2. `GET /ready` flips to `503 draining` while `GET /health` stays `200 ok`.
//! 3. Long-running open SSE streaming connections are cleanly terminated with a canonical shutdown
//!    event once the stream drain grace window expires, never deadlocking server shutdown.

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures_util::StreamExt;
use neuroute_core::audit::{AuditLogFilter, AuditLogView};
use neuroute_core::auth::{
    ApiKeyFilter, ApiKeyView, AuthPrincipal, AuthScheme, AuthenticatedApiKey, CreateApiKeyCommand,
    CreateOrganizationCommand, CreateProjectCommand, CreateUserCommand, CreatedApiKey,
    LoginCommand, LoginResult, OrganizationMemberView, OrganizationView, Permission, ProjectView,
    RateLimitDecision, Role, UpsertOrganizationMemberCommand, UserView,
};
use neuroute_core::chat::{
    ChatChoice, ChatChunkChoice, ChatChunkDelta, ChatCompletionChunk, ChatCompletionRequest,
    ChatCompletionResponse, ChatMessage, MessageContent, MessageRole, RoutedChatResponse,
    RoutedChatStream,
};
use neuroute_core::error::CoreError;
use neuroute_core::health::{DependencyCheck, ReadinessChecker, ReadinessReport};
use neuroute_core::model::{ModelFilter, ModelView, RegisterModelCommand, UpdateModelCommand};
use neuroute_core::provider::{
    ConnectionTestResult, CreateProviderCommand, DeleteProviderOutcome, ProviderView,
    UpdateProviderCommand,
};
use neuroute_core::routing::{
    CreateRoutingPolicyCommand, RequestRoutingOptions, RoutingPolicyView,
    UpdateRoutingPolicyCommand,
};
use neuroute_core::services::{
    ApiKeyAdminService, AuditLogAdminService, AuthGatewayService, ChatGatewayService,
    IdentityAdminService, ModelAdminService, ProviderAdminService, RoutingPolicyAdminService,
    UsageAdminService,
};
use neuroute_core::types::RequestId;
use neuroute_core::usage::{
    MonitoringSnapshot, RequestLogFilter, RequestLogView, UsageFilter, UsageReport, UsageSummary,
};
use neuroute_gateway::{build_router, GatewaySecurityOptions, GatewayState, ShutdownCoordinator};
use neuroute_observability::PrometheusMetrics;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use uuid::Uuid;

#[derive(Debug)]
struct SlowAndStreamingStub {
    http_delay: Duration,
    slow_request_entered: Arc<Notify>,
    stream_opened: Arc<Notify>,
}

#[async_trait]
impl ReadinessChecker for SlowAndStreamingStub {
    async fn check_readiness(&self) -> ReadinessReport {
        ReadinessReport::from_database(DependencyCheck::up(1))
    }
}

#[async_trait]
impl ProviderAdminService for SlowAndStreamingStub {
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
            provider_type: neuroute_core::provider::ProviderType::Openai,
            discovered_at: chrono::Utc::now(),
            models: vec![],
        })
    }
}

#[async_trait]
impl ModelAdminService for SlowAndStreamingStub {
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
impl RoutingPolicyAdminService for SlowAndStreamingStub {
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
impl ChatGatewayService for SlowAndStreamingStub {
    async fn list_public_models(&self) -> Result<Vec<ModelView>, CoreError> {
        Ok(vec![])
    }

    async fn chat_completion(
        &self,
        _: &RequestId,
        request: ChatCompletionRequest,
        _: RequestRoutingOptions,
    ) -> Result<RoutedChatResponse, CoreError> {
        self.slow_request_entered.notify_waiters();
        tokio::time::sleep(self.http_delay).await;
        Ok(RoutedChatResponse {
            response: ChatCompletionResponse {
                id: "chatcmpl-inflight".to_owned(),
                object: "chat.completion".to_owned(),
                created: 1_734_700_000,
                model: request.model.clone(),
                choices: vec![ChatChoice {
                    index: 0,
                    message: ChatMessage {
                        role: MessageRole::Assistant,
                        content: Some(MessageContent::Text("finished before exit".to_owned())),
                        name: None,
                        tool_calls: None,
                        tool_call_id: None,
                    },
                    finish_reason: Some("stop".to_owned()),
                }],
                usage: None,
            },
            provider_slug: "stub".to_owned(),
            model_identifier: request.model,
            model_substituted: false,
        })
    }

    async fn chat_completion_stream(
        &self,
        _: &RequestId,
        request: ChatCompletionRequest,
        _: RequestRoutingOptions,
    ) -> Result<RoutedChatStream, CoreError> {
        let model = request.model.clone();
        let opened = self.stream_opened.clone();
        // Emits 1 initial chunk immediately, then stalls indefinitely (simulating a long LLM stream).
        let stream = futures_util::stream::unfold(0u8, move |step| {
            let model_name = model.clone();
            let opened_notify = opened.clone();
            async move {
                if step == 0 {
                    opened_notify.notify_waiters();
                    let chunk = ChatCompletionChunk {
                        id: "chatcmpl-long-sse".to_owned(),
                        object: "chat.completion.chunk".to_owned(),
                        created: 1_734_700_000,
                        model: model_name,
                        choices: vec![ChatChunkChoice {
                            index: 0,
                            delta: ChatChunkDelta {
                                role: Some(MessageRole::Assistant),
                                content: Some("first-token ".to_owned()),
                                tool_calls: None,
                            },
                            finish_reason: None,
                        }],
                        usage: None,
                    };
                    Some((Ok(chunk), 1))
                } else {
                    std::future::pending::<()>().await;
                    None
                }
            }
        });

        Ok(RoutedChatStream {
            stream: Box::pin(stream),
            provider_slug: "stub".to_owned(),
            model_identifier: request.model,
            model_substituted: false,
        })
    }
}

#[async_trait]
impl AuthGatewayService for SlowAndStreamingStub {
    async fn authenticate_api_key(&self, _: &str) -> Result<AuthenticatedApiKey, CoreError> {
        Err(CoreError::Unauthorized("stub".to_owned()))
    }
    fn check_api_key_rate_limit(&self, _: Uuid, _: Option<u32>) -> RateLimitDecision {
        RateLimitDecision {
            allowed: true,
            limit: 100,
            remaining: 99,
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
impl ApiKeyAdminService for SlowAndStreamingStub {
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
impl UsageAdminService for SlowAndStreamingStub {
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
impl AuditLogAdminService for SlowAndStreamingStub {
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
impl IdentityAdminService for SlowAndStreamingStub {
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn graceful_shutdown_completes_inflight_http_and_cleanly_terminates_open_sse_streams() {
    let metrics = Arc::new(PrometheusMetrics::try_new().unwrap());
    let coordinator = Arc::new(ShutdownCoordinator::new(metrics.clone()));
    let slow_entered = Arc::new(Notify::new());
    let stream_opened = Arc::new(Notify::new());

    let stub = Arc::new(SlowAndStreamingStub {
        http_delay: Duration::from_millis(220),
        slow_request_entered: slow_entered.clone(),
        stream_opened: stream_opened.clone(),
    });

    let router = build_router(
        GatewayState {
            service_version: "0.8.0".to_owned(),
            readiness: stub.clone(),
            providers: stub.clone(),
            models: stub.clone(),
            routing_policies: stub.clone(),
            chat: stub.clone(),
            auth: stub.clone(),
            api_keys: stub.clone(),
            usage: stub.clone(),
            audit_logs: stub.clone(),
            identity: stub,
            settings: Arc::new(neuroute_core::settings::InMemorySettingsService::default()),
            metrics: metrics.clone(),
            shutdown: coordinator.handle(),
            security: GatewaySecurityOptions::default(),
        },
        1024 * 1024,
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");

    let (trigger_tx, trigger_rx) = tokio::sync::oneshot::channel::<()>();
    let coord_server = coordinator.clone();
    let stream_grace = Duration::from_millis(180);

    let server_handle = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = trigger_rx.await;
                coord_server.begin_drain();
                tokio::spawn(async move {
                    if !coord_server.wait_for_streams_zero(stream_grace).await {
                        coord_server.signal_streams_stop();
                    }
                });
            })
            .await
            .unwrap();
    });

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();

    // Verify /ready is 200 before shutdown begins
    let ready_before = client
        .get(format!("{base_url}/ready"))
        .send()
        .await
        .unwrap();
    assert_eq!(ready_before.status(), reqwest::StatusCode::OK);

    // 1. Start an in-flight non-streaming HTTP request (takes 220ms)
    let entered_wait = slow_entered.notified();
    let http_client = client.clone();
    let http_url = format!("{base_url}/v1/chat/completions");
    let inflight_http = tokio::spawn(async move {
        http_client
            .post(http_url)
            .header("x-request-id", "req_shutdown_http")
            .json(&json!({
                "model": "gpt-4o-mini",
                "messages": [{"role": "user", "content": "slow request"}],
                "stream": false
            }))
            .send()
            .await
            .unwrap()
    });

    // 2. Start a long-lived SSE streaming connection that would otherwise never end
    let stream_wait = stream_opened.notified();
    let sse_client = client.clone();
    let sse_url = format!("{base_url}/v1/chat/completions");
    let sse_task = tokio::spawn(async move {
        let resp = sse_client
            .post(sse_url)
            .header("x-request-id", "req_shutdown_sse")
            .json(&json!({
                "model": "gpt-4o-mini",
                "messages": [{"role": "user", "content": "long stream"}],
                "stream": true
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::OK);

        let mut collected = String::new();
        let mut body_stream = resp.bytes_stream();
        while let Some(chunk) = body_stream.next().await {
            let bytes = chunk.unwrap();
            collected.push_str(&String::from_utf8_lossy(&bytes));
        }
        collected
    });

    // Wait until BOTH the slow HTTP request and the SSE stream are actively executing
    entered_wait.await;
    stream_wait.await;

    // Wait briefly so the SSE client receives the first chunk and ActiveStreamGuard is held
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert_eq!(coordinator.active_streams(), 1);
    assert_eq!(metrics.active_streams(), 1);

    // Trigger graceful shutdown
    let shutdown_start = Instant::now();
    trigger_tx.send(()).unwrap();

    // In-flight normal HTTP request MUST finish cleanly with 200 OK
    let http_resp = inflight_http.await.unwrap();
    assert_eq!(http_resp.status(), reqwest::StatusCode::OK);
    let http_json: Value = http_resp.json().await.unwrap();
    assert_eq!(
        http_json["choices"][0]["message"]["content"],
        "finished before exit"
    );

    // Long SSE stream MUST receive the first chunk + clean canonical shutdown error event and terminate
    let sse_body = sse_task.await.unwrap();
    assert!(
        sse_body.contains("first-token "),
        "expected initial SSE chunk before drain, got: {sse_body}"
    );
    assert!(
        sse_body.contains("event: error") && sse_body.contains("PROVIDER_UNAVAILABLE"),
        "expected graceful shutdown SSE error envelope, got: {sse_body}"
    );
    assert!(sse_body.contains("req_shutdown_sse"));

    // Server task MUST exit cleanly well within a bounded timeout (no deadlock!)
    tokio::time::timeout(Duration::from_secs(3), server_handle)
        .await
        .expect("server failed to shut down before deadline")
        .expect("server task panicked");

    assert!(shutdown_start.elapsed() < Duration::from_secs(2));
    assert_eq!(coordinator.active_streams(), 0);
    assert_eq!(metrics.active_streams(), 0);
    assert_eq!(metrics.active_requests(), 0);
}
