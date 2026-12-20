#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use futures_util::StreamExt;
use neuroute_core::chat::{
    ChatCompletionRequest, ChatMessage, FunctionDefinition, MessageContent, MessageRole,
    ToolDefinition,
};
use neuroute_core::error::ErrorCode;
use neuroute_core::provider::{AuthType, ProviderCallContext};
use neuroute_core::types::{ProviderHealthStatus, RequestId, SecretString};
use neuroute_providers::adapters::OpenAiAdapter;
use neuroute_providers::{ProviderAdapter, SsrfPolicy, UPSTREAM_REQUEST_ID_HEADER};
use serde_json::json;
use uuid::Uuid;
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn client_for(server: &MockServer, timeout: Duration) -> reqwest::Client {
    let endpoint = SsrfPolicy::allow_loopback_for_tests()
        .validate_and_resolve(&server.uri())
        .await
        .unwrap();
    endpoint.build_http_client(timeout).unwrap()
}

fn call_ctx(base_url: String) -> ProviderCallContext {
    ProviderCallContext {
        request_id: RequestId::parse_header("req_openai_contract_01").unwrap(),
        provider_id: Uuid::new_v4(),
        provider_slug: "openai-test".to_owned(),
        base_url,
        auth_type: AuthType::Bearer,
        timeout_ms: 5_000,
        credential: Some(SecretString::new("sk-openai-contract-secret")),
    }
}

fn sample_request(stream: bool) -> ChatCompletionRequest {
    ChatCompletionRequest {
        model: "gpt-4o-mini".to_owned(),
        messages: vec![
            ChatMessage {
                role: MessageRole::System,
                content: Some(MessageContent::Text("You are concise.".to_owned())),
                name: None,
                tool_calls: None,
                tool_call_id: None,
            },
            ChatMessage {
                role: MessageRole::User,
                content: Some(MessageContent::Text("Say hello".to_owned())),
                name: None,
                tool_calls: None,
                tool_call_id: None,
            },
        ],
        temperature: Some(0.2),
        top_p: None,
        max_tokens: Some(64),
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
async fn openai_chat_completion_serialization_deserialization_and_usage() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("authorization", "Bearer sk-openai-contract-secret"))
        .and(header(UPSTREAM_REQUEST_ID_HEADER, "req_openai_contract_01"))
        .and(body_partial_json(json!({
            "model": "gpt-4o-mini",
            "stream": false
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "chatcmpl-123",
            "object": "chat.completion",
            "created": 1734700000,
            "model": "gpt-4o-mini",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": "Hello from OpenAI!"
                },
                "finish_reason": "stop"
            }],
            "usage": {
                "prompt_tokens": 12,
                "completion_tokens": 4,
                "total_tokens": 16
            }
        })))
        .mount(&server)
        .await;

    let adapter = OpenAiAdapter;
    let client = client_for(&server, Duration::from_secs(5)).await;
    let ctx = call_ctx(format!("{}/v1", server.uri()));

    let resp = adapter
        .chat_completion(&client, &ctx, &sample_request(false))
        .await
        .unwrap();

    assert_eq!(resp.id, "chatcmpl-123");
    assert_eq!(resp.choices[0].message.text_content(), "Hello from OpenAI!");
    let usage = resp.usage.expect("usage present");
    assert_eq!(usage.prompt_tokens, 12);
    assert_eq!(usage.completion_tokens, 4);
    assert_eq!(usage.total_tokens, 16);
}

#[tokio::test]
async fn openai_missing_usage_is_never_fabricated_and_tool_calls_parse() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "chatcmpl-tool",
            "object": "chat.completion",
            "created": 1734700001,
            "model": "gpt-4o-mini",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_weather_1",
                        "type": "function",
                        "function": {
                            "name": "get_weather",
                            "arguments": "{\"city\":\"Jakarta\"}"
                        }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        })))
        .mount(&server)
        .await;

    let mut req = sample_request(false);
    req.tools = Some(vec![ToolDefinition {
        tool_type: "function".to_owned(),
        function: FunctionDefinition {
            name: "get_weather".to_owned(),
            description: Some("Get weather".to_owned()),
            parameters: Some(json!({"type":"object"})),
        },
    }]);

    let adapter = OpenAiAdapter;
    let client = client_for(&server, Duration::from_secs(5)).await;
    let ctx = call_ctx(format!("{}/v1", server.uri()));

    let resp = adapter.chat_completion(&client, &ctx, &req).await.unwrap();
    assert!(resp.usage.is_none(), "missing usage must remain None");
    let calls = resp.choices[0].message.tool_calls.as_ref().unwrap();
    assert_eq!(calls[0].function.name, "get_weather");
}

#[tokio::test]
async fn openai_streaming_sse_forwards_incremental_chunks_and_usage() {
    let server = MockServer::start().await;

    let sse_body = concat!(
        "data: {\"id\":\"chatcmpl-s1\",\"object\":\"chat.completion.chunk\",\"created\":1734700002,\"model\":\"gpt-4o-mini\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Hel\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"chatcmpl-s1\",\"object\":\"chat.completion.chunk\",\"created\":1734700002,\"model\":\"gpt-4o-mini\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo!\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":2,\"total_tokens\":12}}\n\n",
        "data: [DONE]\n\n"
    );

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_partial_json(json!({
            "stream": true,
            "stream_options": { "include_usage": true }
        })))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse_body),
        )
        .mount(&server)
        .await;

    let adapter = OpenAiAdapter;
    let client = client_for(&server, Duration::from_secs(5)).await;
    let ctx = call_ctx(format!("{}/v1", server.uri()));

    let mut stream = adapter
        .chat_completion_stream(&client, &ctx, &sample_request(true))
        .await
        .unwrap();

    let mut chunks = Vec::new();
    while let Some(item) = stream.next().await {
        chunks.push(item.unwrap());
    }

    assert_eq!(chunks.len(), 2);
    assert_eq!(chunks[0].choices[0].delta.content.as_deref(), Some("Hel"));
    assert_eq!(chunks[1].choices[0].delta.content.as_deref(), Some("lo!"));
    assert_eq!(chunks[1].usage.as_ref().unwrap().total_tokens, 12);
}

#[tokio::test]
async fn openai_error_mapping_timeout_and_disallowed_redirect() {
    let server = MockServer::start().await;
    let adapter = OpenAiAdapter;

    let cases = [
        (401, ErrorCode::Unauthorized),
        (403, ErrorCode::Forbidden),
        (404, ErrorCode::ModelNotFound),
        (429, ErrorCode::RateLimited),
        (400, ErrorCode::InvalidRequest),
        (503, ErrorCode::ProviderUnavailable),
        (302, ErrorCode::UpstreamError),
    ];

    for (status, expected_code) in cases {
        let sub_server = MockServer::start().await;
        let mut tmpl = ResponseTemplate::new(status).set_body_json(json!({
            "error": { "message": format!("upstream error {status}") }
        }));
        if status == 302 {
            tmpl = tmpl.insert_header("location", "http://169.254.169.254/latest/meta-data");
        }
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(tmpl)
            .mount(&sub_server)
            .await;

        let client = client_for(&sub_server, Duration::from_secs(5)).await;
        let ctx = call_ctx(format!("{}/v1", sub_server.uri()));
        let err = adapter
            .chat_completion(&client, &ctx, &sample_request(false))
            .await
            .unwrap_err();
        assert_eq!(err.error_code(), expected_code, "status {status}");
    }

    // Timeout mapping
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(400)))
        .mount(&server)
        .await;

    let fast_client = client_for(&server, Duration::from_millis(100)).await;
    let ctx = call_ctx(format!("{}/v1", server.uri()));
    let timeout_err = adapter
        .chat_completion(&fast_client, &ctx, &sample_request(false))
        .await
        .unwrap_err();
    assert_eq!(timeout_err.error_code(), ErrorCode::ProviderTimeout);
}

#[tokio::test]
async fn openai_connection_test_uses_zero_cost_models_endpoint() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header("authorization", "Bearer sk-openai-contract-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": []})))
        .mount(&server)
        .await;

    let adapter = OpenAiAdapter;
    let client = client_for(&server, Duration::from_secs(5)).await;
    let ctx = call_ctx(format!("{}/v1", server.uri()));

    let res = adapter.test_connection(&client, &ctx).await;
    assert!(res.success);
    assert_eq!(res.status, ProviderHealthStatus::Healthy);
    assert!(res.error_code.is_none());
    assert!(!res.message.contains("sk-openai-contract-secret"));
}
