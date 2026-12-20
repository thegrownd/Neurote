pub mod admin;
pub mod error;
pub mod handlers;
pub mod middleware;
pub mod v1;

use std::sync::Arc;

use axum::routing::{get, patch, post};
use axum::Router;
use neuroute_core::health::ReadinessChecker;
use neuroute_core::services::{
    ChatGatewayService, ModelAdminService, ProviderAdminService, RoutingPolicyAdminService,
};
use neuroute_core::types::SecretString;
use tower_http::limit::RequestBodyLimitLayer;

/// Shared application state injected into the Axum gateway router.
///
/// Consumes only `neuroute-core` traits so `neuroute-gateway` never depends on concrete storage
/// drivers, routing engines, HTTP clients, or cryptography libraries (`NR-SRS-001 Section 3.5`).
#[derive(Debug, Clone)]
pub struct GatewayState {
    pub service_version: String,
    pub readiness: Arc<dyn ReadinessChecker>,
    pub providers: Arc<dyn ProviderAdminService>,
    pub models: Arc<dyn ModelAdminService>,
    pub routing_policies: Arc<dyn RoutingPolicyAdminService>,
    pub chat: Arc<dyn ChatGatewayService>,
    pub admin_bootstrap_token: Option<SecretString>,
}

/// Constructs the NEUROUTE HTTP gateway [`Router`] with ops, public `/v1/*`, and `/api/admin/*`
/// endpoints.
pub fn build_router(state: GatewayState, request_body_limit_bytes: usize) -> Router {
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
            "/models",
            get(admin::list_models).post(admin::register_model),
        )
        .route("/models/{id}", patch(admin::update_model))
        .route(
            "/routing-policies",
            get(admin::list_routing_policies).post(admin::create_routing_policy),
        )
        .route(
            "/routing-policies/{id}",
            patch(admin::update_routing_policy),
        )
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            admin::admin_auth_middleware,
        ));

    Router::new()
        .route("/health", get(handlers::health))
        .route("/ready", get(handlers::ready))
        .route("/v1/models", get(v1::list_models))
        .route("/v1/chat/completions", post(v1::chat_completions))
        .nest("/api/admin", admin_router)
        .fallback(handlers::not_found)
        .with_state(state)
        .layer(RequestBodyLimitLayer::new(request_body_limit_bytes))
        .layer(axum::middleware::from_fn(
            middleware::request_id_and_trace_middleware,
        ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use axum::body::Body;
    use chrono::Utc;
    use http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use neuroute_core::chat::{
        ChatChoice, ChatChunkChoice, ChatChunkDelta, ChatCompletionChunk, ChatCompletionRequest,
        ChatCompletionResponse, ChatMessage, MessageContent, MessageRole, RoutedChatResponse,
        RoutedChatStream,
    };
    use neuroute_core::error::CoreError;
    use neuroute_core::health::{DependencyCheck, ReadinessReport};
    use neuroute_core::model::{
        ModelCapabilities, ModelFilter, ModelStatus, ModelView, RegisterModelCommand,
        UpdateModelCommand,
    };
    use neuroute_core::provider::{
        AuthType, ConnectionTestResult, CreateProviderCommand, DeleteProviderOutcome, ProviderType,
        ProviderView, UpdateProviderCommand,
    };
    use neuroute_core::routing::{
        CreateRoutingPolicyCommand, RequestRoutingOptions, RoutingPolicyView,
        UpdateRoutingPolicyCommand, DEFAULT_PROJECT_ID,
    };
    use neuroute_core::types::{CapabilityState, ProviderHealthStatus, RequestId};
    use serde_json::{json, Value};
    use tower::ServiceExt;
    use uuid::Uuid;

    #[derive(Debug)]
    struct MockServices {
        db_up: bool,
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
                created_at: now,
                updated_at: now,
            })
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
        async fn list_policies(&self) -> Result<Vec<RoutingPolicyView>, CoreError> {
            Ok(vec![])
        }

        async fn create_policy(
            &self,
            cmd: CreateRoutingPolicyCommand,
        ) -> Result<RoutingPolicyView, CoreError> {
            let now = Utc::now();
            Ok(RoutingPolicyView {
                id: Uuid::new_v4(),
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

    fn test_router(db_up: bool, admin_token: Option<&str>) -> Router {
        let svc = Arc::new(MockServices { db_up });
        build_router(
            GatewayState {
                service_version: "0.3.0".to_owned(),
                readiness: svc.clone(),
                providers: svc.clone(),
                models: svc.clone(),
                routing_policies: svc.clone(),
                chat: svc,
                admin_bootstrap_token: admin_token.map(SecretString::new),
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
        let app = test_router(false, None);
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
        assert_eq!(body["version"], "0.3.0");
    }

    #[tokio::test]
    async fn ready_returns_200_when_database_is_up() {
        let app = test_router(true, None);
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
        let app = test_router(false, None);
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
        let app = test_router(true, None);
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
        let app = test_router(true, None);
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
        let app = test_router(true, None);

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
        assert_eq!(
            sse_resp.headers().get("x-neuroute-provider").unwrap(),
            "openai-primary"
        );
        let sse_bytes = sse_resp.into_body().collect().await.unwrap().to_bytes();
        let sse_text = String::from_utf8(sse_bytes.to_vec()).unwrap();
        assert!(sse_text.contains("data: [DONE]"));

        // Invalid x-neuroute-allow-fallback header rejected cleanly with INVALID_REQUEST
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
    async fn admin_endpoints_enforce_bootstrap_token_and_support_routing_policies() {
        let app = test_router(true, Some("super-secret-admin-token-0123456"));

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

        let created_policy = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/routing-policies")
                    .header("authorization", "Bearer super-secret-admin-token-0123456")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "name": "primary-failover",
                            "strategy": "priority",
                            "fallback_enabled": true
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(created_policy.status(), StatusCode::CREATED);
        let body = json_body(created_policy).await;
        assert_eq!(body["name"], "primary-failover");
        assert_eq!(body["strategy"], "priority");
        assert_eq!(body["fallback_enabled"], true);
    }
}
