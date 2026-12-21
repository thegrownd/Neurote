use std::time::Instant;

use async_trait::async_trait;
use chrono::Utc;
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use neuroute_core::chat::{
    ChatChoice, ChatChunkChoice, ChatChunkDelta, ChatChunkStream, ChatCompletionChunk,
    ChatCompletionRequest, ChatCompletionResponse, ChatMessage, FunctionCall, FunctionCallDelta,
    MessageContent, MessageRole, TokenUsage, ToolCall, ToolCallDelta,
};
use neuroute_core::error::CoreError;
use neuroute_core::provider::{
    ConnectionTestResult, DiscoveredModel, ProviderCallContext, ProviderType,
};
use neuroute_core::types::ProviderHealthStatus;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::adapter::{
    build_connection_test_result, join_endpoint, map_reqwest_error, map_upstream_http_status,
    ProviderAdapter, UPSTREAM_REQUEST_ID_HEADER,
};

const ANTHROPIC_VERSION: &str = "2023-06-01";
const DEFAULT_ANTHROPIC_MAX_TOKENS: u32 = 4096;

/// Official Anthropic Messages API provider adapter (`AC-010`).
#[derive(Debug, Default, Clone, Copy)]
pub struct AnthropicAdapter;

fn anthropic_endpoint(base_url: &str, resource: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    if trimmed.ends_with("/v1") {
        join_endpoint(trimmed, resource)
    } else {
        join_endpoint(
            trimmed,
            &format!("/v1/{}", resource.trim_start_matches('/')),
        )
    }
}

fn require_api_key(ctx: &ProviderCallContext) -> Result<&str, CoreError> {
    ctx.credential
        .as_ref()
        .map(|s| s.expose_secret())
        .ok_or_else(|| {
            CoreError::Unauthorized(
                "Provider 'anthropic' requires an API key credential.".to_owned(),
            )
        })
}

fn map_stop_reason(reason: Option<&str>) -> Option<String> {
    match reason {
        Some("end_turn" | "stop_sequence") => Some("stop".to_owned()),
        Some("max_tokens") => Some("length".to_owned()),
        Some("tool_use") => Some("tool_calls".to_owned()),
        Some(other) => Some(other.to_owned()),
        None => None,
    }
}

#[derive(Debug, Serialize)]
struct AnthropicRequest {
    model: String,
    max_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<String>,
    messages: Vec<AnthropicMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_p: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stop_sequences: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<AnthropicTool>>,
    stream: bool,
}

#[derive(Debug, Serialize)]
struct AnthropicMessage {
    role: &'static str,
    content: Value,
}

#[derive(Debug, Serialize)]
struct AnthropicTool {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    input_schema: Value,
}

fn build_anthropic_request(
    req: &ChatCompletionRequest,
    stream: bool,
) -> Result<AnthropicRequest, CoreError> {
    let mut system_parts = Vec::new();
    let mut messages: Vec<AnthropicMessage> = Vec::new();
    let mut last_was_tool_result = false;

    for msg in &req.messages {
        match msg.role {
            MessageRole::System | MessageRole::Developer => {
                let text = msg.text_content();
                if !text.is_empty() {
                    system_parts.push(text);
                }
            }
            MessageRole::User => {
                last_was_tool_result = false;
                messages.push(AnthropicMessage {
                    role: "user",
                    content: Value::String(msg.text_content()),
                });
            }
            MessageRole::Assistant => {
                last_was_tool_result = false;
                if let Some(tool_calls) = &msg.tool_calls {
                    let mut blocks = Vec::new();
                    let text = msg.text_content();
                    if !text.is_empty() {
                        blocks.push(json!({ "type": "text", "text": text }));
                    }
                    for call in tool_calls {
                        let input: Value = serde_json::from_str(&call.function.arguments)
                            .unwrap_or_else(|_| json!({}));
                        blocks.push(json!({
                            "type": "tool_use",
                            "id": call.id,
                            "name": call.function.name,
                            "input": input
                        }));
                    }
                    messages.push(AnthropicMessage {
                        role: "assistant",
                        content: Value::Array(blocks),
                    });
                } else {
                    messages.push(AnthropicMessage {
                        role: "assistant",
                        content: Value::String(msg.text_content()),
                    });
                }
            }
            MessageRole::Tool => {
                let tool_use_id = msg.tool_call_id.as_deref().unwrap_or("tool_call");
                let block = json!({
                    "type": "tool_result",
                    "tool_use_id": tool_use_id,
                    "content": msg.text_content()
                });
                // Anthropic strictly requires alternating user/assistant turns, so parallel tool
                // responses must be coalesced into a single user message with multiple blocks.
                if last_was_tool_result {
                    if let Some(AnthropicMessage {
                        content: Value::Array(blocks),
                        ..
                    }) = messages.last_mut()
                    {
                        blocks.push(block);
                        continue;
                    }
                }
                messages.push(AnthropicMessage {
                    role: "user",
                    content: Value::Array(vec![block]),
                });
                last_was_tool_result = true;
            }
        }
    }

    if messages.is_empty() {
        return Err(CoreError::InvalidRequest(
            "Anthropic requires at least one non-system message.".to_owned(),
        ));
    }

    let system = if system_parts.is_empty() {
        None
    } else {
        Some(system_parts.join("\n\n"))
    };

    let tools = req.tools.as_ref().map(|tools| {
        tools
            .iter()
            .map(|tool| AnthropicTool {
                name: tool.function.name.clone(),
                description: tool.function.description.clone(),
                input_schema: tool
                    .function
                    .parameters
                    .clone()
                    .unwrap_or_else(|| json!({ "type": "object", "properties": {} })),
            })
            .collect()
    });

    Ok(AnthropicRequest {
        model: req.model.clone(),
        max_tokens: req
            .effective_max_tokens()
            .unwrap_or(DEFAULT_ANTHROPIC_MAX_TOKENS),
        system,
        messages,
        temperature: req.temperature,
        top_p: req.top_p,
        stop_sequences: req.stop.as_ref().map(|s| s.as_vec()),
        tools,
        stream,
    })
}

#[derive(Debug, Deserialize)]
struct AnthropicResponse {
    id: String,
    model: String,
    content: Vec<AnthropicContentBlock>,
    stop_reason: Option<String>,
    usage: Option<AnthropicUsage>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum AnthropicContentBlock {
    Text {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
struct AnthropicUsage {
    input_tokens: u64,
    output_tokens: u64,
}

#[derive(Debug, Deserialize)]
struct AnthropicStreamEvent {
    #[serde(rename = "type")]
    event_type: String,
    message: Option<AnthropicStreamMessage>,
    content_block: Option<AnthropicStreamContentBlock>,
    delta: Option<AnthropicStreamDelta>,
    usage: Option<AnthropicStreamUsageDelta>,
    error: Option<AnthropicStreamError>,
}

#[derive(Debug, Deserialize)]
struct AnthropicStreamMessage {
    id: String,
    model: String,
    usage: Option<AnthropicStreamUsageStart>,
}

#[derive(Debug, Deserialize)]
struct AnthropicStreamUsageStart {
    input_tokens: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct AnthropicStreamContentBlock {
    #[serde(rename = "type")]
    block_type: String,
    id: Option<String>,
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AnthropicStreamDelta {
    #[serde(rename = "type")]
    delta_type: Option<String>,
    text: Option<String>,
    partial_json: Option<String>,
    stop_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AnthropicStreamUsageDelta {
    output_tokens: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct AnthropicStreamError {
    message: Option<String>,
}

struct AnthropicStreamState<S> {
    stream: S,
    id: String,
    model: String,
    created: i64,
    input_tokens: Option<u64>,
    next_tool_index: u32,
    current_tool_index: Option<u32>,
    done: bool,
}

#[async_trait]
impl ProviderAdapter for AnthropicAdapter {
    fn provider_type(&self) -> ProviderType {
        ProviderType::Anthropic
    }

    async fn chat_completion(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
        request: &ChatCompletionRequest,
    ) -> Result<ChatCompletionResponse, CoreError> {
        let api_key = require_api_key(ctx)?;
        let endpoint = anthropic_endpoint(&ctx.base_url, "/messages");
        let wire_req = build_anthropic_request(request, false)?;

        let response = client
            .post(&endpoint)
            .header("x-api-key", api_key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .header(UPSTREAM_REQUEST_ID_HEADER, ctx.request_id.as_str())
            .json(&wire_req)
            .send()
            .await
            .map_err(|err| map_reqwest_error("anthropic", &err))?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(map_upstream_http_status("anthropic", status, &body));
        }

        let parsed: AnthropicResponse = response.json().await.map_err(|err| {
            tracing::warn!(error = %err, "failed to deserialize Anthropic response");
            CoreError::UpstreamError(
                "Upstream provider 'anthropic' returned a malformed response.".to_owned(),
            )
        })?;

        let mut text_parts = Vec::new();
        let mut tool_calls = Vec::new();

        for block in parsed.content {
            match block {
                AnthropicContentBlock::Text { text } => text_parts.push(text),
                AnthropicContentBlock::ToolUse { id, name, input } => {
                    let arguments =
                        serde_json::to_string(&input).unwrap_or_else(|_| "{}".to_owned());
                    tool_calls.push(ToolCall {
                        id,
                        call_type: "function".to_owned(),
                        function: FunctionCall { name, arguments },
                    });
                }
                AnthropicContentBlock::Other => {}
            }
        }

        let content = if text_parts.is_empty() {
            None
        } else {
            Some(MessageContent::Text(text_parts.join("")))
        };

        let usage = parsed.usage.map(|u| TokenUsage {
            prompt_tokens: u.input_tokens,
            completion_tokens: u.output_tokens,
            total_tokens: u.input_tokens.saturating_add(u.output_tokens),
        });

        Ok(ChatCompletionResponse {
            id: parsed.id,
            object: "chat.completion".to_owned(),
            created: Utc::now().timestamp(),
            model: parsed.model,
            choices: vec![ChatChoice {
                index: 0,
                message: ChatMessage {
                    role: MessageRole::Assistant,
                    content,
                    name: None,
                    tool_calls: (!tool_calls.is_empty()).then_some(tool_calls),
                    tool_call_id: None,
                },
                finish_reason: map_stop_reason(parsed.stop_reason.as_deref()),
            }],
            usage,
        })
    }

    async fn chat_completion_stream(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
        request: &ChatCompletionRequest,
    ) -> Result<ChatChunkStream, CoreError> {
        let api_key = require_api_key(ctx)?;
        let endpoint = anthropic_endpoint(&ctx.base_url, "/messages");
        let wire_req = build_anthropic_request(request, true)?;

        let response = client
            .post(&endpoint)
            .header("x-api-key", api_key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .header("accept", "text/event-stream")
            .header(UPSTREAM_REQUEST_ID_HEADER, ctx.request_id.as_str())
            .json(&wire_req)
            .send()
            .await
            .map_err(|err| map_reqwest_error("anthropic", &err))?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(map_upstream_http_status("anthropic", status, &body));
        }

        let init_state = AnthropicStreamState {
            stream: response.bytes_stream().eventsource(),
            id: format!("chatcmpl-{}", Uuid::new_v4().simple()),
            model: request.model.clone(),
            created: Utc::now().timestamp(),
            input_tokens: None,
            next_tool_index: 0,
            current_tool_index: None,
            done: false,
        };

        let chunk_stream = futures_util::stream::unfold(init_state, |mut state| async move {
            if state.done {
                return None;
            }

            while let Some(item) = state.stream.next().await {
                match item {
                    Ok(ev) => {
                        let data = ev.data.trim();
                        if data.is_empty() {
                            continue;
                        }
                        let parsed: AnthropicStreamEvent = match serde_json::from_str(data) {
                            Ok(e) => e,
                            Err(err) => {
                                tracing::warn!(error = %err, "malformed Anthropic SSE event");
                                state.done = true;
                                return Some((
                                    Err(CoreError::UpstreamError(
                                        "Upstream provider 'anthropic' emitted a malformed streaming event."
                                            .to_owned(),
                                    )),
                                    state,
                                ));
                            }
                        };

                        match parsed.event_type.as_str() {
                            "message_start" => {
                                if let Some(msg) = parsed.message {
                                    state.id = msg.id;
                                    state.model = msg.model;
                                    state.input_tokens = msg.usage.and_then(|u| u.input_tokens);
                                }
                                let chunk = ChatCompletionChunk {
                                    id: state.id.clone(),
                                    object: "chat.completion.chunk".to_owned(),
                                    created: state.created,
                                    model: state.model.clone(),
                                    choices: vec![ChatChunkChoice {
                                        index: 0,
                                        delta: ChatChunkDelta {
                                            role: Some(MessageRole::Assistant),
                                            content: None,
                                            tool_calls: None,
                                        },
                                        finish_reason: None,
                                    }],
                                    usage: None,
                                };
                                return Some((Ok(chunk), state));
                            }
                            "content_block_start" => {
                                if let Some(block) = parsed.content_block {
                                    if block.block_type == "tool_use" {
                                        let tool_idx = state.next_tool_index;
                                        state.next_tool_index =
                                            state.next_tool_index.saturating_add(1);
                                        state.current_tool_index = Some(tool_idx);

                                        let chunk = ChatCompletionChunk {
                                            id: state.id.clone(),
                                            object: "chat.completion.chunk".to_owned(),
                                            created: state.created,
                                            model: state.model.clone(),
                                            choices: vec![ChatChunkChoice {
                                                index: 0,
                                                delta: ChatChunkDelta {
                                                    role: None,
                                                    content: None,
                                                    tool_calls: Some(vec![ToolCallDelta {
                                                        index: tool_idx,
                                                        id: block.id,
                                                        call_type: Some("function".to_owned()),
                                                        function: Some(FunctionCallDelta {
                                                            name: block.name,
                                                            arguments: Some(String::new()),
                                                        }),
                                                    }]),
                                                },
                                                finish_reason: None,
                                            }],
                                            usage: None,
                                        };
                                        return Some((Ok(chunk), state));
                                    }
                                    state.current_tool_index = None;
                                }
                            }
                            "content_block_delta" => {
                                if let Some(delta) = parsed.delta {
                                    match delta.delta_type.as_deref() {
                                        Some("text_delta") => {
                                            if let Some(text) = delta.text {
                                                let chunk = ChatCompletionChunk {
                                                    id: state.id.clone(),
                                                    object: "chat.completion.chunk".to_owned(),
                                                    created: state.created,
                                                    model: state.model.clone(),
                                                    choices: vec![ChatChunkChoice {
                                                        index: 0,
                                                        delta: ChatChunkDelta {
                                                            role: None,
                                                            content: Some(text),
                                                            tool_calls: None,
                                                        },
                                                        finish_reason: None,
                                                    }],
                                                    usage: None,
                                                };
                                                return Some((Ok(chunk), state));
                                            }
                                        }
                                        Some("input_json_delta") => {
                                            if let (Some(partial_json), Some(tool_idx)) =
                                                (delta.partial_json, state.current_tool_index)
                                            {
                                                let chunk = ChatCompletionChunk {
                                                    id: state.id.clone(),
                                                    object: "chat.completion.chunk".to_owned(),
                                                    created: state.created,
                                                    model: state.model.clone(),
                                                    choices: vec![ChatChunkChoice {
                                                        index: 0,
                                                        delta: ChatChunkDelta {
                                                            role: None,
                                                            content: None,
                                                            tool_calls: Some(vec![ToolCallDelta {
                                                                index: tool_idx,
                                                                id: None,
                                                                call_type: None,
                                                                function: Some(FunctionCallDelta {
                                                                    name: None,
                                                                    arguments: Some(partial_json),
                                                                }),
                                                            }]),
                                                        },
                                                        finish_reason: None,
                                                    }],
                                                    usage: None,
                                                };
                                                return Some((Ok(chunk), state));
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            "message_delta" => {
                                let finish_reason = parsed
                                    .delta
                                    .as_ref()
                                    .and_then(|d| map_stop_reason(d.stop_reason.as_deref()));

                                let usage = match (
                                    state.input_tokens,
                                    parsed.usage.and_then(|u| u.output_tokens),
                                ) {
                                    (Some(input), Some(output)) => Some(TokenUsage {
                                        prompt_tokens: input,
                                        completion_tokens: output,
                                        total_tokens: input.saturating_add(output),
                                    }),
                                    _ => None,
                                };

                                let chunk = ChatCompletionChunk {
                                    id: state.id.clone(),
                                    object: "chat.completion.chunk".to_owned(),
                                    created: state.created,
                                    model: state.model.clone(),
                                    choices: vec![ChatChunkChoice {
                                        index: 0,
                                        delta: ChatChunkDelta::default(),
                                        finish_reason,
                                    }],
                                    usage,
                                };
                                return Some((Ok(chunk), state));
                            }
                            "message_stop" => {
                                return None;
                            }
                            "error" => {
                                let msg =
                                    parsed.error.and_then(|e| e.message).unwrap_or_else(|| {
                                        "Anthropic stream reported an error.".to_owned()
                                    });
                                state.done = true;
                                return Some((Err(CoreError::UpstreamError(msg)), state));
                            }
                            _ => {}
                        }
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "interrupted Anthropic SSE stream");
                        state.done = true;
                        return Some((
                            Err(CoreError::UpstreamError(
                                "Streaming connection to provider 'anthropic' was interrupted."
                                    .to_owned(),
                            )),
                            state,
                        ));
                    }
                }
            }

            None
        });

        Ok(Box::pin(chunk_stream))
    }

    async fn test_connection(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
    ) -> ConnectionTestResult {
        let start = Instant::now();
        let api_key = match require_api_key(ctx) {
            Ok(k) => k,
            Err(err) => {
                return ConnectionTestResult {
                    provider_id: ctx.provider_id,
                    success: false,
                    status: ProviderHealthStatus::Unavailable,
                    latency_ms: 0,
                    error_code: Some(err.error_code()),
                    message: err.to_string(),
                    checked_at: Utc::now(),
                };
            }
        };

        let endpoint = anthropic_endpoint(&ctx.base_url, "/models");
        let resp = client
            .get(&endpoint)
            .header("x-api-key", api_key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .header(UPSTREAM_REQUEST_ID_HEADER, ctx.request_id.as_str())
            .send()
            .await;

        build_connection_test_result(ctx.provider_id, "anthropic", start, resp).await
    }

    async fn discover_models(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
    ) -> Result<Vec<DiscoveredModel>, CoreError> {
        #[derive(Debug, Deserialize)]
        struct AnthropicModelsResponse {
            #[serde(default)]
            data: Vec<AnthropicModelEntry>,
        }

        #[derive(Debug, Deserialize)]
        struct AnthropicModelEntry {
            id: String,
            #[serde(default)]
            display_name: Option<String>,
        }

        let api_key = require_api_key(ctx)?;
        let endpoint = anthropic_endpoint(&ctx.base_url, "/models");
        let resp = client
            .get(&endpoint)
            .header("x-api-key", api_key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .header(UPSTREAM_REQUEST_ID_HEADER, ctx.request_id.as_str())
            .send()
            .await
            .map_err(|err| map_reqwest_error("anthropic", &err))?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(map_upstream_http_status("anthropic", status, &body));
        }

        let parsed: AnthropicModelsResponse = serde_json::from_str(&body).map_err(|_| {
            CoreError::UpstreamError(
                "Upstream provider 'anthropic' returned an invalid models catalog payload."
                    .to_owned(),
            )
        })?;

        let mut seen = std::collections::HashSet::new();
        let mut models = Vec::new();
        for item in parsed.data {
            let id = item.id.trim().to_owned();
            if id.is_empty() || id.len() > 200 || !seen.insert(id.clone()) {
                continue;
            }
            let display_name = item
                .display_name
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| id.clone());
            models.push(DiscoveredModel {
                model_identifier: id,
                display_name,
                context_window: None,
                owned_by: Some("anthropic".to_owned()),
                already_registered: false,
            });
            if models.len() >= 500 {
                break;
            }
        }
        models.sort_by(|a, b| a.model_identifier.cmp(&b.model_identifier));
        Ok(models)
    }
}
