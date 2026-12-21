#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use futures_util::StreamExt;
use neuroute_core::chat::{
    ChatCompletionRequest, ChatMessage, FunctionCall, FunctionDefinition, MessageContent,
    MessageRole, ToolCall, ToolDefinition,
};
use neuroute_core::error::ErrorCode;
use neuroute_core::provider::{AuthType, ProviderCallContext};
use neuroute_core::types::{ProviderHealthStatus, RequestId, SecretString};
use neuroute_providers::adapters::AnthropicAdapter;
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
        request_id: RequestId::parse_header("req_anthropic_contract_01").unwrap(),
        provider_id: Uuid::new_v4(),
        provider_slug: "anthropic-test".to_owned(),
        base_url,
        auth_type: AuthType::ApiKeyHeader,
        timeout_ms: 5_000,
        credential: Some(SecretString::new("sk-ant-contract-secret")),
    }
}

fn sample_request(stream: bool) -> ChatCompletionRequest {
    ChatCompletionRequest {
        model: "claude-sonnet-4-5".to_owned(),
        messages: vec![
            ChatMessage {
                role: MessageRole::System,
                content: Some(MessageContent::Text("Be helpful.".to_owned())),
                name: None,
                tool_calls: None,
                tool_call_id: None,
            },
            ChatMessage {
                role: MessageRole::User,
                content: Some(MessageContent::Text("Hi Claude".to_owned())),
                name: None,
                tool_calls: None,
                tool_call_id: None,
            },
        ],
        temperature: Some(0.3),
        top_p: None,
        max_tokens: Some(256),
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
async fn anthropic_chat_completion_translation_and_usage() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("x-api-key", "sk-ant-contract-secret"))
        .and(header("anthropic-version", "2023-06-01"))
        .and(header(
            UPSTREAM_REQUEST_ID_HEADER,
            "req_anthropic_contract_01",
        ))
        .and(body_partial_json(json!({
            "model": "claude-sonnet-4-5",
            "system": "Be helpful.",
            "max_tokens": 256,
            "stream": false
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "msg_01abc",
            "type": "message",
            "role": "assistant",
            "model": "claude-sonnet-4-5",
            "content": [{"type": "text", "text": "Hello from Anthropic!"}],
            "stop_reason": "end_turn",
            "usage": {
                "input_tokens": 18,
                "output_tokens": 6
            }
        })))
        .mount(&server)
        .await;

    let adapter = AnthropicAdapter;
    let client = client_for(&server, Duration::from_secs(5)).await;
    let ctx = call_ctx(server.uri());

    let resp = adapter
        .chat_completion(&client, &ctx, &sample_request(false))
        .await
        .unwrap();

    assert_eq!(resp.id, "msg_01abc");
    assert_eq!(resp.choices[0].finish_reason.as_deref(), Some("stop"));
    assert_eq!(
        resp.choices[0].message.text_content(),
        "Hello from Anthropic!"
    );
    let usage = resp.usage.expect("usage mapped");
    assert_eq!(usage.prompt_tokens, 18);
    assert_eq!(usage.completion_tokens, 6);
    assert_eq!(usage.total_tokens, 24);
}

#[tokio::test]
async fn anthropic_tool_use_and_missing_usage_honesty() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "msg_tool_1",
            "type": "message",
            "role": "assistant",
            "model": "claude-sonnet-4-5",
            "content": [{
                "type": "tool_use",
                "id": "toolu_01",
                "name": "lookup_price",
                "input": {"ticker": "RUST"}
            }],
            "stop_reason": "tool_use"
        })))
        .mount(&server)
        .await;

    let mut req = sample_request(false);
    req.tools = Some(vec![ToolDefinition {
        tool_type: "function".to_owned(),
        function: FunctionDefinition {
            name: "lookup_price".to_owned(),
            description: Some("Lookup price".to_owned()),
            parameters: Some(json!({"type": "object"})),
        },
    }]);

    let adapter = AnthropicAdapter;
    let client = client_for(&server, Duration::from_secs(5)).await;
    let ctx = call_ctx(server.uri());

    let resp = adapter.chat_completion(&client, &ctx, &req).await.unwrap();
    assert!(resp.usage.is_none());
    assert_eq!(resp.choices[0].finish_reason.as_deref(), Some("tool_calls"));
    let calls = resp.choices[0].message.tool_calls.as_ref().unwrap();
    assert_eq!(calls[0].id, "toolu_01");
    assert_eq!(calls[0].function.name, "lookup_price");
}

#[tokio::test]
async fn anthropic_streaming_sse_translates_events_incrementally() {
    let server = MockServer::start().await;

    let sse_body = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_s1\",\"model\":\"claude-sonnet-4-5\",\"usage\":{\"input_tokens\":14}}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello \"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"stream!\"}}\n\n",
        "event: message_delta\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":5}}\n\n",
        "event: message_stop\n",
        "data: {\"type\":\"message_stop\"}\n\n"
    );

    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(body_partial_json(json!({ "stream": true })))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse_body),
        )
        .mount(&server)
        .await;

    let adapter = AnthropicAdapter;
    let client = client_for(&server, Duration::from_secs(5)).await;
    let ctx = call_ctx(server.uri());

    let mut stream = adapter
        .chat_completion_stream(&client, &ctx, &sample_request(true))
        .await
        .unwrap();

    let mut chunks = Vec::new();
    while let Some(item) = stream.next().await {
        chunks.push(item.unwrap());
    }

    assert_eq!(chunks.len(), 4);
    assert_eq!(
        chunks[0].choices[0].delta.role,
        Some(MessageRole::Assistant)
    );
    assert_eq!(
        chunks[1].choices[0].delta.content.as_deref(),
        Some("Hello ")
    );
    assert_eq!(
        chunks[2].choices[0].delta.content.as_deref(),
        Some("stream!")
    );
    assert_eq!(chunks[3].choices[0].finish_reason.as_deref(), Some("stop"));
    let usage = chunks[3].usage.as_ref().unwrap();
    assert_eq!(usage.prompt_tokens, 14);
    assert_eq!(usage.completion_tokens, 5);
    assert_eq!(usage.total_tokens, 19);
}

#[tokio::test]
async fn anthropic_error_mapping_and_connection_test() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(429).set_body_json(json!({
            "type": "error",
            "error": { "type": "rate_limit_error", "message": "Too many requests" }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header("x-api-key", "sk-ant-contract-secret"))
        .and(header("anthropic-version", "2023-06-01"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": []})))
        .mount(&server)
        .await;

    let adapter = AnthropicAdapter;
    let client = client_for(&server, Duration::from_secs(5)).await;
    let ctx = call_ctx(server.uri());

    let err = adapter
        .chat_completion(&client, &ctx, &sample_request(false))
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::RateLimited);

    let conn = adapter.test_connection(&client, &ctx).await;
    assert!(conn.success);
    assert_eq!(conn.status, ProviderHealthStatus::Healthy);
}

#[tokio::test]
async fn anthropic_coalesces_parallel_tool_results_into_single_user_message() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(body_partial_json(json!({
            "messages": [
                { "role": "user", "content": "Inspect files" },
                {
                    "role": "assistant",
                    "content": [
                        { "type": "tool_use", "id": "toolu_1", "name": "list_dir", "input": { "path": "." } },
                        { "type": "tool_use", "id": "toolu_2", "name": "read_file", "input": { "path": "Cargo.toml" } }
                    ]
                },
                {
                    "role": "user",
                    "content": [
                        { "type": "tool_result", "tool_use_id": "toolu_1", "content": "Cargo.toml" },
                        { "type": "tool_result", "tool_use_id": "toolu_2", "content": "[workspace]" }
                    ]
                }
            ]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "msg_parallel_ok",
            "type": "message",
            "role": "assistant",
            "model": "claude-sonnet-4-5",
            "content": [{"type": "text", "text": "Done inspecting."}],
            "stop_reason": "end_turn"
        })))
        .mount(&server)
        .await;

    let mut req = sample_request(false);
    req.messages = vec![
        ChatMessage {
            role: MessageRole::User,
            content: Some(MessageContent::Text("Inspect files".to_owned())),
            name: None,
            tool_calls: None,
            tool_call_id: None,
        },
        ChatMessage {
            role: MessageRole::Assistant,
            content: None,
            name: None,
            tool_calls: Some(vec![
                ToolCall {
                    id: "toolu_1".to_owned(),
                    call_type: "function".to_owned(),
                    function: FunctionCall {
                        name: "list_dir".to_owned(),
                        arguments: "{\"path\":\".\"}".to_owned(),
                    },
                },
                ToolCall {
                    id: "toolu_2".to_owned(),
                    call_type: "function".to_owned(),
                    function: FunctionCall {
                        name: "read_file".to_owned(),
                        arguments: "{\"path\":\"Cargo.toml\"}".to_owned(),
                    },
                },
            ]),
            tool_call_id: None,
        },
        ChatMessage {
            role: MessageRole::Tool,
            content: Some(MessageContent::Text("Cargo.toml".to_owned())),
            name: Some("list_dir".to_owned()),
            tool_calls: None,
            tool_call_id: Some("toolu_1".to_owned()),
        },
        ChatMessage {
            role: MessageRole::Tool,
            content: Some(MessageContent::Text("[workspace]".to_owned())),
            name: Some("read_file".to_owned()),
            tool_calls: None,
            tool_call_id: Some("toolu_2".to_owned()),
        },
    ];

    let adapter = AnthropicAdapter;
    let client = client_for(&server, Duration::from_secs(5)).await;
    let ctx = call_ctx(server.uri());

    let resp = adapter.chat_completion(&client, &ctx, &req).await.unwrap();
    assert_eq!(resp.choices[0].message.text_content(), "Done inspecting.");
}
