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
use neuroute_providers::adapters::GeminiAdapter;
use neuroute_providers::{ProviderAdapter, SsrfPolicy, UPSTREAM_REQUEST_ID_HEADER};
use serde_json::json;
use uuid::Uuid;
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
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
        request_id: RequestId::parse_header("req_gemini_contract_01").unwrap(),
        provider_id: Uuid::new_v4(),
        provider_slug: "gemini-test".to_owned(),
        base_url,
        auth_type: AuthType::ApiKeyHeader,
        timeout_ms: 5_000,
        credential: Some(SecretString::new("AIza-gemini-contract-secret")),
    }
}

fn sample_request(stream: bool) -> ChatCompletionRequest {
    ChatCompletionRequest {
        model: "gemini-2.5-flash".to_owned(),
        messages: vec![
            ChatMessage {
                role: MessageRole::System,
                content: Some(MessageContent::Text("Answer briefly.".to_owned())),
                name: None,
                tool_calls: None,
                tool_call_id: None,
            },
            ChatMessage {
                role: MessageRole::User,
                content: Some(MessageContent::Text("Hello Gemini".to_owned())),
                name: None,
                tool_calls: None,
                tool_call_id: None,
            },
        ],
        temperature: Some(0.4),
        top_p: Some(0.9),
        max_tokens: Some(128),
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
async fn gemini_chat_completion_header_auth_and_usage() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-2.5-flash:generateContent"))
        .and(header("x-goog-api-key", "AIza-gemini-contract-secret"))
        .and(header(UPSTREAM_REQUEST_ID_HEADER, "req_gemini_contract_01"))
        .and(body_partial_json(json!({
            "systemInstruction": { "parts": [{ "text": "Answer briefly." }] },
            "generationConfig": { "maxOutputTokens": 128 }
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "candidates": [{
                "content": {
                    "role": "model",
                    "parts": [{ "text": "Hello from Gemini!" }]
                },
                "finishReason": "STOP"
            }],
            "usageMetadata": {
                "promptTokenCount": 9,
                "candidatesTokenCount": 4,
                "totalTokenCount": 13
            },
            "modelVersion": "gemini-2.5-flash"
        })))
        .mount(&server)
        .await;

    let adapter = GeminiAdapter;
    let client = client_for(&server, Duration::from_secs(5)).await;
    let ctx = call_ctx(server.uri());

    let resp = adapter
        .chat_completion(&client, &ctx, &sample_request(false))
        .await
        .unwrap();

    assert_eq!(resp.model, "gemini-2.5-flash");
    assert_eq!(resp.choices[0].message.text_content(), "Hello from Gemini!");
    assert_eq!(resp.choices[0].finish_reason.as_deref(), Some("stop"));
    let usage = resp.usage.expect("usage present");
    assert_eq!(usage.prompt_tokens, 9);
    assert_eq!(usage.completion_tokens, 4);
    assert_eq!(usage.total_tokens, 13);
}

#[tokio::test]
async fn gemini_function_call_and_missing_usage() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-2.5-flash:generateContent"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "candidates": [{
                "content": {
                    "role": "model",
                    "parts": [{
                        "functionCall": {
                            "name": "search_docs",
                            "args": { "q": "rustls" }
                        }
                    }]
                },
                "finishReason": "STOP"
            }]
        })))
        .mount(&server)
        .await;

    let mut req = sample_request(false);
    req.tools = Some(vec![ToolDefinition {
        tool_type: "function".to_owned(),
        function: FunctionDefinition {
            name: "search_docs".to_owned(),
            description: Some("Search docs".to_owned()),
            parameters: Some(json!({"type": "object"})),
        },
    }]);

    let adapter = GeminiAdapter;
    let client = client_for(&server, Duration::from_secs(5)).await;
    let ctx = call_ctx(server.uri());

    let resp = adapter.chat_completion(&client, &ctx, &req).await.unwrap();
    assert!(resp.usage.is_none());
    assert_eq!(resp.choices[0].finish_reason.as_deref(), Some("tool_calls"));
    let calls = resp.choices[0].message.tool_calls.as_ref().unwrap();
    assert_eq!(calls[0].function.name, "search_docs");
}

#[tokio::test]
async fn gemini_streaming_sse_translates_chunks_incrementally() {
    let server = MockServer::start().await;

    let sse_body = concat!(
        "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"Gem\"}]}}]}\n\n",
        "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"ini!\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":7,\"candidatesTokenCount\":3,\"totalTokenCount\":10}}\n\n"
    );

    Mock::given(method("POST"))
        .and(path(
            "/v1beta/models/gemini-2.5-flash:streamGenerateContent",
        ))
        .and(query_param("alt", "sse"))
        .and(header("x-goog-api-key", "AIza-gemini-contract-secret"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse_body),
        )
        .mount(&server)
        .await;

    let adapter = GeminiAdapter;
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

    assert_eq!(chunks.len(), 2);
    assert_eq!(
        chunks[0].choices[0].delta.role,
        Some(MessageRole::Assistant)
    );
    assert_eq!(chunks[0].choices[0].delta.content.as_deref(), Some("Gem"));
    assert_eq!(chunks[1].choices[0].delta.content.as_deref(), Some("ini!"));
    assert_eq!(chunks[1].choices[0].finish_reason.as_deref(), Some("stop"));
    assert_eq!(chunks[1].usage.as_ref().unwrap().total_tokens, 10);
}

#[tokio::test]
async fn gemini_error_mapping_and_connection_test() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-2.5-flash:generateContent"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "error": { "code": 403, "message": "API key invalid" }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/v1beta/models"))
        .and(header("x-goog-api-key", "AIza-gemini-contract-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"models": []})))
        .mount(&server)
        .await;

    let adapter = GeminiAdapter;
    let client = client_for(&server, Duration::from_secs(5)).await;
    let ctx = call_ctx(server.uri());

    let err = adapter
        .chat_completion(&client, &ctx, &sample_request(false))
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::Forbidden);

    let conn = adapter.test_connection(&client, &ctx).await;
    assert!(conn.success);
    assert_eq!(conn.status, ProviderHealthStatus::Healthy);
}

#[tokio::test]
async fn gemini_coalesces_parallel_tool_responses_into_single_user_turn() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-2.5-flash:generateContent"))
        .and(body_partial_json(json!({
            "contents": [
                { "role": "user", "parts": [{ "text": "Inspect repo" }] },
                {
                    "role": "model",
                    "parts": [
                        { "functionCall": { "name": "list_dir", "args": { "path": "." } } },
                        { "functionCall": { "name": "read_file", "args": { "path": "README.md" } } }
                    ]
                },
                {
                    "role": "user",
                    "parts": [
                        { "functionResponse": { "name": "list_dir", "response": { "content": "README.md" } } },
                        { "functionResponse": { "name": "read_file", "response": { "content": "# Hello" } } }
                    ]
                }
            ]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "candidates": [{
                "content": { "role": "model", "parts": [{ "text": "Summary complete." }] },
                "finishReason": "STOP"
            }]
        })))
        .mount(&server)
        .await;

    let mut req = sample_request(false);
    req.messages = vec![
        ChatMessage {
            role: MessageRole::User,
            content: Some(MessageContent::Text("Inspect repo".to_owned())),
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
                    id: "call_1".to_owned(),
                    call_type: "function".to_owned(),
                    function: FunctionCall {
                        name: "list_dir".to_owned(),
                        arguments: "{\"path\":\".\"}".to_owned(),
                    },
                },
                ToolCall {
                    id: "call_2".to_owned(),
                    call_type: "function".to_owned(),
                    function: FunctionCall {
                        name: "read_file".to_owned(),
                        arguments: "{\"path\":\"README.md\"}".to_owned(),
                    },
                },
            ]),
            tool_call_id: None,
        },
        ChatMessage {
            role: MessageRole::Tool,
            content: Some(MessageContent::Text("README.md".to_owned())),
            name: None, // Resolved automatically via tool_call_id lookup
            tool_calls: None,
            tool_call_id: Some("call_1".to_owned()),
        },
        ChatMessage {
            role: MessageRole::Tool,
            content: Some(MessageContent::Text("# Hello".to_owned())),
            name: Some("read_file".to_owned()),
            tool_calls: None,
            tool_call_id: Some("call_2".to_owned()),
        },
    ];

    let adapter = GeminiAdapter;
    let client = client_for(&server, Duration::from_secs(5)).await;
    let ctx = call_ctx(server.uri());

    let resp = adapter.chat_completion(&client, &ctx, &req).await.unwrap();
    assert_eq!(resp.choices[0].message.text_content(), "Summary complete.");
}
