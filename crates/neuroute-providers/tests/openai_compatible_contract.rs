#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use futures_util::StreamExt;
use neuroute_core::chat::{ChatCompletionRequest, ChatMessage, MessageContent, MessageRole};
use neuroute_core::error::ErrorCode;
use neuroute_core::provider::{AuthType, ProviderCallContext};
use neuroute_core::types::{ProviderHealthStatus, RequestId, SecretString};
use neuroute_providers::adapters::OpenAiCompatibleAdapter;
use neuroute_providers::{ProviderAdapter, SsrfPolicy, UPSTREAM_REQUEST_ID_HEADER};
use serde_json::json;
use uuid::Uuid;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn client_for(server: &MockServer, timeout: Duration) -> reqwest::Client {
    let endpoint = SsrfPolicy::allow_loopback_for_tests()
        .validate_and_resolve(&server.uri())
        .await
        .unwrap();
    endpoint.build_http_client(timeout).unwrap()
}

fn sample_request(stream: bool) -> ChatCompletionRequest {
    ChatCompletionRequest {
        model: "meta-llama/Llama-3.3-70B-Instruct".to_owned(),
        messages: vec![ChatMessage {
            role: MessageRole::User,
            content: Some(MessageContent::Text("Ping".to_owned())),
            name: None,
            tool_calls: None,
            tool_call_id: None,
        }],
        temperature: None,
        top_p: None,
        max_tokens: Some(32),
        max_completion_tokens: None,
        stream,
        stop: None,
        tools: None,
        tool_choice: None,
        response_format: None,
        user: None,
    }
}

#[tokio::test]
async fn openai_compatible_supports_api_key_header_and_none_auth() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("x-api-key", "custom-compat-key"))
        .and(header(UPSTREAM_REQUEST_ID_HEADER, "req_compat_01"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "compat-1",
            "object": "chat.completion",
            "created": 1734700100,
            "model": "meta-llama/Llama-3.3-70B-Instruct",
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": "Pong!" },
                "finish_reason": "stop"
            }]
        })))
        .mount(&server)
        .await;

    let adapter = OpenAiCompatibleAdapter;
    let client = client_for(&server, Duration::from_secs(5)).await;
    let ctx = ProviderCallContext {
        request_id: RequestId::parse_header("req_compat_01").unwrap(),
        provider_id: Uuid::new_v4(),
        provider_slug: "custom-vllm".to_owned(),
        base_url: format!("{}/v1", server.uri()),
        auth_type: AuthType::ApiKeyHeader,
        timeout_ms: 5_000,
        credential: Some(SecretString::new("custom-compat-key")),
    };

    let resp = adapter
        .chat_completion(&client, &ctx, &sample_request(false))
        .await
        .unwrap();
    assert_eq!(resp.choices[0].message.text_content(), "Pong!");
    assert!(resp.usage.is_none());

    // Verify AuthType::None for local self-hosted OpenAI-compatible servers.
    let local_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": []})))
        .mount(&local_server)
        .await;

    let local_client = client_for(&local_server, Duration::from_secs(5)).await;
    let local_ctx = ProviderCallContext {
        request_id: RequestId::parse_header("req_compat_local").unwrap(),
        provider_id: Uuid::new_v4(),
        provider_slug: "local-vllm".to_owned(),
        base_url: format!("{}/v1", local_server.uri()),
        auth_type: AuthType::None,
        timeout_ms: 5_000,
        credential: None,
    };

    let test_res = adapter.test_connection(&local_client, &local_ctx).await;
    assert!(test_res.success);
    assert_eq!(test_res.status, ProviderHealthStatus::Healthy);
}

#[tokio::test]
async fn openai_compatible_streaming_and_error_mapping() {
    let server = MockServer::start().await;

    let sse = concat!(
        "data: {\"id\":\"c-s1\",\"object\":\"chat.completion.chunk\",\"created\":1734700101,\"model\":\"meta-llama/Llama-3.3-70B-Instruct\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"A\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"c-s1\",\"object\":\"chat.completion.chunk\",\"created\":1734700101,\"model\":\"meta-llama/Llama-3.3-70B-Instruct\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"B\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n"
    );

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse),
        )
        .mount(&server)
        .await;

    let adapter = OpenAiCompatibleAdapter;
    let client = client_for(&server, Duration::from_secs(5)).await;
    let ctx = ProviderCallContext {
        request_id: RequestId::parse_header("req_compat_stream").unwrap(),
        provider_id: Uuid::new_v4(),
        provider_slug: "custom-vllm".to_owned(),
        base_url: format!("{}/v1", server.uri()),
        auth_type: AuthType::None,
        timeout_ms: 5_000,
        credential: None,
    };

    let mut stream = adapter
        .chat_completion_stream(&client, &ctx, &sample_request(true))
        .await
        .unwrap();

    let mut text = String::new();
    while let Some(chunk) = stream.next().await {
        if let Some(c) = chunk.unwrap().choices[0].delta.content.as_deref() {
            text.push_str(c);
        }
    }
    assert_eq!(text, "AB");

    // 503 failure test
    let err_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&err_server)
        .await;

    let err_client = client_for(&err_server, Duration::from_secs(5)).await;
    let err_ctx = ProviderCallContext {
        base_url: format!("{}/v1", err_server.uri()),
        ..ctx
    };
    let err = adapter
        .chat_completion(&err_client, &err_ctx, &sample_request(false))
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::ProviderUnavailable);
}
