#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use neuroute_core::provider::{AuthType, ProviderCallContext, ProviderType};
use neuroute_core::types::{RequestId, SecretString};
use neuroute_providers::{ProviderRegistry, SsrfPolicy};
use serde_json::json;
use uuid::Uuid;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn make_client(base_url: &str) -> reqwest::Client {
    SsrfPolicy::allow_loopback_for_tests()
        .validate_and_resolve(base_url)
        .await
        .expect("loopback SSRF allow")
        .build_http_client(Duration::from_secs(5))
        .expect("build client")
}

#[tokio::test]
async fn openai_and_openai_compatible_discover_models_contract() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header("authorization", "Bearer sk-openai-disc"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [
                { "id": "gpt-4o", "owned_by": "openai" },
                { "id": "gpt-4o-mini", "owned_by": "openai" },
                { "id": "gpt-4o", "owned_by": "openai" }
            ]
        })))
        .mount(&server)
        .await;

    let base_url = format!("{}/v1", server.uri());
    let client = make_client(&base_url).await;
    let registry = ProviderRegistry::default_p0();
    let adapter = registry.get(ProviderType::Openai).unwrap();

    let ctx = ProviderCallContext {
        request_id: RequestId::generate(),
        provider_id: Uuid::new_v4(),
        provider_slug: "openai".to_owned(),
        base_url: base_url.clone(),
        auth_type: AuthType::Bearer,
        timeout_ms: 5_000,
        credential: Some(SecretString::new("sk-openai-disc")),
    };

    let models = adapter.discover_models(&client, &ctx).await.unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].model_identifier, "gpt-4o");
    assert_eq!(models[1].model_identifier, "gpt-4o-mini");

    // Local OpenAI-compatible (Ollama-style) with AuthType::None
    let local_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{ "id": "llama3.2", "owned_by": "library", "context_length": 131072 }]
        })))
        .mount(&local_server)
        .await;

    let local_url = format!("{}/v1", local_server.uri());
    let local_client = make_client(&local_url).await;
    let compat = registry.get(ProviderType::OpenaiCompatible).unwrap();
    let local_ctx = ProviderCallContext {
        request_id: RequestId::generate(),
        provider_id: Uuid::new_v4(),
        provider_slug: "ollama-local".to_owned(),
        base_url: local_url,
        auth_type: AuthType::None,
        timeout_ms: 5_000,
        credential: None,
    };
    let local_models = compat
        .discover_models(&local_client, &local_ctx)
        .await
        .unwrap();
    assert_eq!(local_models.len(), 1);
    assert_eq!(local_models[0].model_identifier, "llama3.2");
    assert_eq!(local_models[0].context_window, Some(131_072));
}

#[tokio::test]
async fn anthropic_discover_models_contract() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header("x-api-key", "sk-ant-disc"))
        .and(header("anthropic-version", "2023-06-01"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [
                { "id": "claude-sonnet-4-20250514", "display_name": "Claude Sonnet 4" },
                { "id": "claude-3-5-haiku-20241022", "display_name": "Claude 3.5 Haiku" }
            ]
        })))
        .mount(&server)
        .await;

    let client = make_client(&server.uri()).await;
    let adapter = ProviderRegistry::default_p0()
        .get(ProviderType::Anthropic)
        .unwrap();
    let ctx = ProviderCallContext {
        request_id: RequestId::generate(),
        provider_id: Uuid::new_v4(),
        provider_slug: "anthropic".to_owned(),
        base_url: server.uri(),
        auth_type: AuthType::ApiKeyHeader,
        timeout_ms: 5_000,
        credential: Some(SecretString::new("sk-ant-disc")),
    };

    let models = adapter.discover_models(&client, &ctx).await.unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].model_identifier, "claude-3-5-haiku-20241022");
    assert_eq!(models[1].display_name, "Claude Sonnet 4");
}

#[tokio::test]
async fn gemini_discover_models_strips_prefix_and_filters_non_chat_models() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1beta/models"))
        .and(header("x-goog-api-key", "AIza-disc-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "models": [
                {
                    "name": "models/gemini-2.5-flash",
                    "displayName": "Gemini 2.5 Flash",
                    "inputTokenLimit": 1048576,
                    "supportedGenerationMethods": ["generateContent", "countTokens"]
                },
                {
                    "name": "models/text-embedding-004",
                    "displayName": "Text Embedding 004",
                    "inputTokenLimit": 2048,
                    "supportedGenerationMethods": ["embedContent"]
                }
            ]
        })))
        .mount(&server)
        .await;

    let client = make_client(&server.uri()).await;
    let adapter = ProviderRegistry::default_p0()
        .get(ProviderType::Gemini)
        .unwrap();
    let ctx = ProviderCallContext {
        request_id: RequestId::generate(),
        provider_id: Uuid::new_v4(),
        provider_slug: "gemini".to_owned(),
        base_url: server.uri(),
        auth_type: AuthType::ApiKeyHeader,
        timeout_ms: 5_000,
        credential: Some(SecretString::new("AIza-disc-key")),
    };

    let models = adapter.discover_models(&client, &ctx).await.unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].model_identifier, "gemini-2.5-flash");
    assert_eq!(models[0].display_name, "Gemini 2.5 Flash");
    assert_eq!(models[0].context_window, Some(1_048_576));
}
