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

/// Official Google Gemini API provider adapter (`AC-011`).
///
/// Always authenticates via the `x-goog-api-key` header (never query string) so API keys do not
/// appear in URLs or HTTP access logs (`FR-OBS-004`, `NFR-SEC-005`).
#[derive(Debug, Default, Clone, Copy)]
pub struct GeminiAdapter;

fn gemini_api_prefix(base_url: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    if trimmed.ends_with("/v1beta") || trimmed.ends_with("/v1") {
        trimmed.to_owned()
    } else {
        join_endpoint(trimmed, "/v1beta")
    }
}

fn require_api_key(ctx: &ProviderCallContext) -> Result<&str, CoreError> {
    ctx.credential
        .as_ref()
        .map(|s| s.expose_secret())
        .ok_or_else(|| {
            CoreError::Unauthorized("Provider 'gemini' requires an API key credential.".to_owned())
        })
}

fn map_finish_reason(reason: Option<&str>) -> Option<String> {
    match reason {
        Some("STOP") => Some("stop".to_owned()),
        Some("MAX_TOKENS") => Some("length".to_owned()),
        Some("SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT") => {
            Some("content_filter".to_owned())
        }
        Some(other) => Some(other.to_ascii_lowercase()),
        None => None,
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    system_instruction: Option<GeminiContent>,
    contents: Vec<GeminiContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    generation_config: Option<GeminiGenerationConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<GeminiToolGroup>>,
}

#[derive(Debug, Serialize)]
struct GeminiContent {
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<&'static str>,
    parts: Vec<Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiGenerationConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_p: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_output_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stop_sequences: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_mime_type: Option<&'static str>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiToolGroup {
    function_declarations: Vec<GeminiFunctionDeclaration>,
}

#[derive(Debug, Serialize)]
struct GeminiFunctionDeclaration {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parameters: Option<Value>,
}

fn build_gemini_request(req: &ChatCompletionRequest) -> Result<GeminiRequest, CoreError> {
    let mut system_parts = Vec::new();
    let mut contents: Vec<GeminiContent> = Vec::new();
    let mut tool_names_by_id: std::collections::HashMap<&str, &str> =
        std::collections::HashMap::new();
    let mut last_was_tool_turn = false;

    for msg in &req.messages {
        match msg.role {
            MessageRole::System | MessageRole::Developer => {
                let text = msg.text_content();
                if !text.is_empty() {
                    system_parts.push(json!({ "text": text }));
                }
            }
            MessageRole::User => {
                last_was_tool_turn = false;
                contents.push(GeminiContent {
                    role: Some("user"),
                    parts: vec![json!({ "text": msg.text_content() })],
                });
            }
            MessageRole::Assistant => {
                last_was_tool_turn = false;
                let mut parts = Vec::new();
                let text = msg.text_content();
                if !text.is_empty() {
                    parts.push(json!({ "text": text }));
                }
                if let Some(tool_calls) = &msg.tool_calls {
                    for call in tool_calls {
                        tool_names_by_id.insert(call.id.as_str(), call.function.name.as_str());
                        let args: Value = serde_json::from_str(&call.function.arguments)
                            .unwrap_or_else(|_| json!({}));
                        parts.push(json!({
                            "functionCall": {
                                "name": call.function.name,
                                "args": args
                            }
                        }));
                    }
                }
                if !parts.is_empty() {
                    contents.push(GeminiContent {
                        role: Some("model"),
                        parts,
                    });
                }
            }
            MessageRole::Tool => {
                let fn_name = msg
                    .name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        msg.tool_call_id
                            .as_deref()
                            .and_then(|id| tool_names_by_id.get(id).copied())
                    })
                    .unwrap_or("tool");
                let part = json!({
                    "functionResponse": {
                        "name": fn_name,
                        "response": { "content": msg.text_content() }
                    }
                });
                // Gemini requires all functionResponse parts for a parallel tool turn in a single user content entry.
                if last_was_tool_turn {
                    if let Some(last) = contents.last_mut() {
                        last.parts.push(part);
                        continue;
                    }
                }
                contents.push(GeminiContent {
                    role: Some("user"),
                    parts: vec![part],
                });
                last_was_tool_turn = true;
            }
        }
    }

    if contents.is_empty() {
        return Err(CoreError::InvalidRequest(
            "Gemini requires at least one non-system message.".to_owned(),
        ));
    }

    let system_instruction = if system_parts.is_empty() {
        None
    } else {
        Some(GeminiContent {
            role: None,
            parts: system_parts,
        })
    };

    let response_mime_type = req.response_format.as_ref().and_then(|fmt| {
        matches!(fmt.format_type.as_str(), "json_object" | "json_schema")
            .then_some("application/json")
    });

    let generation_config = GeminiGenerationConfig {
        temperature: req.temperature,
        top_p: req.top_p,
        max_output_tokens: req.effective_max_tokens(),
        stop_sequences: req.stop.as_ref().map(|s| s.as_vec()),
        response_mime_type,
    };

    let has_gen_config = generation_config.temperature.is_some()
        || generation_config.top_p.is_some()
        || generation_config.max_output_tokens.is_some()
        || generation_config.stop_sequences.is_some()
        || generation_config.response_mime_type.is_some();

    let tools = req.tools.as_ref().map(|tools| {
        vec![GeminiToolGroup {
            function_declarations: tools
                .iter()
                .map(|tool| GeminiFunctionDeclaration {
                    name: tool.function.name.clone(),
                    description: tool.function.description.clone(),
                    parameters: tool.function.parameters.clone(),
                })
                .collect(),
        }]
    });

    Ok(GeminiRequest {
        system_instruction,
        contents,
        generation_config: has_gen_config.then_some(generation_config),
        tools,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiResponse {
    #[serde(default)]
    candidates: Vec<GeminiCandidate>,
    usage_metadata: Option<GeminiUsageMetadata>,
    model_version: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiCandidate {
    content: Option<GeminiCandidateContent>,
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GeminiCandidateContent {
    #[serde(default)]
    parts: Vec<GeminiResponsePart>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiResponsePart {
    text: Option<String>,
    function_call: Option<GeminiFunctionCall>,
}

#[derive(Debug, Deserialize)]
struct GeminiFunctionCall {
    name: String,
    args: Option<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiUsageMetadata {
    prompt_token_count: Option<u64>,
    candidates_token_count: Option<u64>,
    total_token_count: Option<u64>,
}

fn extract_usage(meta: Option<&GeminiUsageMetadata>) -> Option<TokenUsage> {
    let meta = meta?;
    let prompt = meta.prompt_token_count?;
    let completion = meta.candidates_token_count.unwrap_or(0);
    let total = meta
        .total_token_count
        .unwrap_or_else(|| prompt.saturating_add(completion));
    Some(TokenUsage {
        prompt_tokens: prompt,
        completion_tokens: completion,
        total_tokens: total,
    })
}

struct GeminiStreamState<S> {
    stream: S,
    id: String,
    model: String,
    created: i64,
    sent_role: bool,
    tool_index: u32,
    done: bool,
}

#[async_trait]
impl ProviderAdapter for GeminiAdapter {
    fn provider_type(&self) -> ProviderType {
        ProviderType::Gemini
    }

    async fn chat_completion(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
        request: &ChatCompletionRequest,
    ) -> Result<ChatCompletionResponse, CoreError> {
        let api_key = require_api_key(ctx)?;
        let prefix = gemini_api_prefix(&ctx.base_url);
        let endpoint = join_endpoint(
            &prefix,
            &format!("/models/{}:generateContent", request.model),
        );
        let wire_req = build_gemini_request(request)?;

        let response = client
            .post(&endpoint)
            .header("x-goog-api-key", api_key)
            .header(UPSTREAM_REQUEST_ID_HEADER, ctx.request_id.as_str())
            .json(&wire_req)
            .send()
            .await
            .map_err(|err| map_reqwest_error("gemini", &err))?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(map_upstream_http_status("gemini", status, &body));
        }

        let parsed: GeminiResponse = response.json().await.map_err(|err| {
            tracing::warn!(error = %err, "failed to deserialize Gemini response");
            CoreError::UpstreamError(
                "Upstream provider 'gemini' returned a malformed response.".to_owned(),
            )
        })?;

        let candidate = parsed.candidates.into_iter().next();
        let mut text_parts = Vec::new();
        let mut tool_calls = Vec::new();
        let mut finish_reason = None;

        if let Some(cand) = candidate {
            finish_reason = map_finish_reason(cand.finish_reason.as_deref());
            if let Some(content) = cand.content {
                for part in content.parts {
                    if let Some(text) = part.text {
                        text_parts.push(text);
                    }
                    if let Some(fc) = part.function_call {
                        let arguments =
                            serde_json::to_string(&fc.args.unwrap_or_else(|| json!({})))
                                .unwrap_or_else(|_| "{}".to_owned());
                        tool_calls.push(ToolCall {
                            id: format!("call_{}", Uuid::new_v4().simple()),
                            call_type: "function".to_owned(),
                            function: FunctionCall {
                                name: fc.name,
                                arguments,
                            },
                        });
                    }
                }
            }
        }

        if !tool_calls.is_empty() && finish_reason.as_deref() == Some("stop") {
            finish_reason = Some("tool_calls".to_owned());
        }

        let content = if text_parts.is_empty() {
            None
        } else {
            Some(MessageContent::Text(text_parts.join("")))
        };

        Ok(ChatCompletionResponse {
            id: format!("chatcmpl-{}", Uuid::new_v4().simple()),
            object: "chat.completion".to_owned(),
            created: Utc::now().timestamp(),
            model: parsed
                .model_version
                .unwrap_or_else(|| request.model.clone()),
            choices: vec![ChatChoice {
                index: 0,
                message: ChatMessage {
                    role: MessageRole::Assistant,
                    content,
                    name: None,
                    tool_calls: (!tool_calls.is_empty()).then_some(tool_calls),
                    tool_call_id: None,
                },
                finish_reason,
            }],
            usage: extract_usage(parsed.usage_metadata.as_ref()),
        })
    }

    async fn chat_completion_stream(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
        request: &ChatCompletionRequest,
    ) -> Result<ChatChunkStream, CoreError> {
        let api_key = require_api_key(ctx)?;
        let prefix = gemini_api_prefix(&ctx.base_url);
        let endpoint = format!(
            "{}?alt=sse",
            join_endpoint(
                &prefix,
                &format!("/models/{}:streamGenerateContent", request.model)
            )
        );
        let wire_req = build_gemini_request(request)?;

        let response = client
            .post(&endpoint)
            .header("x-goog-api-key", api_key)
            .header("accept", "text/event-stream")
            .header(UPSTREAM_REQUEST_ID_HEADER, ctx.request_id.as_str())
            .json(&wire_req)
            .send()
            .await
            .map_err(|err| map_reqwest_error("gemini", &err))?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(map_upstream_http_status("gemini", status, &body));
        }

        let init_state = GeminiStreamState {
            stream: response.bytes_stream().eventsource(),
            id: format!("chatcmpl-{}", Uuid::new_v4().simple()),
            model: request.model.clone(),
            created: Utc::now().timestamp(),
            sent_role: false,
            tool_index: 0,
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
                        if data == "[DONE]" {
                            return None;
                        }

                        let parsed: GeminiResponse = match serde_json::from_str(data) {
                            Ok(r) => r,
                            Err(err) => {
                                tracing::warn!(error = %err, "malformed Gemini SSE event");
                                state.done = true;
                                return Some((
                                    Err(CoreError::UpstreamError(
                                        "Upstream provider 'gemini' emitted a malformed streaming event."
                                            .to_owned(),
                                    )),
                                    state,
                                ));
                            }
                        };

                        if let Some(model_ver) = parsed.model_version {
                            state.model = model_ver;
                        }

                        let mut text_parts = Vec::new();
                        let mut tool_deltas = Vec::new();
                        let mut finish_reason = None;

                        if let Some(cand) = parsed.candidates.into_iter().next() {
                            finish_reason = map_finish_reason(cand.finish_reason.as_deref());
                            if let Some(content) = cand.content {
                                for part in content.parts {
                                    if let Some(text) = part.text {
                                        text_parts.push(text);
                                    }
                                    if let Some(fc) = part.function_call {
                                        let idx = state.tool_index;
                                        state.tool_index = state.tool_index.saturating_add(1);
                                        let arguments = serde_json::to_string(
                                            &fc.args.unwrap_or_else(|| json!({})),
                                        )
                                        .unwrap_or_else(|_| "{}".to_owned());
                                        tool_deltas.push(ToolCallDelta {
                                            index: idx,
                                            id: Some(format!("call_{}", Uuid::new_v4().simple())),
                                            call_type: Some("function".to_owned()),
                                            function: Some(FunctionCallDelta {
                                                name: Some(fc.name),
                                                arguments: Some(arguments),
                                            }),
                                        });
                                    }
                                }
                            }
                        }

                        let role = if state.sent_role {
                            None
                        } else {
                            state.sent_role = true;
                            Some(MessageRole::Assistant)
                        };

                        let content = (!text_parts.is_empty()).then(|| text_parts.join(""));
                        let tool_calls = (!tool_deltas.is_empty()).then_some(tool_deltas);
                        let usage = extract_usage(parsed.usage_metadata.as_ref());

                        let chunk = ChatCompletionChunk {
                            id: state.id.clone(),
                            object: "chat.completion.chunk".to_owned(),
                            created: state.created,
                            model: state.model.clone(),
                            choices: vec![ChatChunkChoice {
                                index: 0,
                                delta: ChatChunkDelta {
                                    role,
                                    content,
                                    tool_calls,
                                },
                                finish_reason,
                            }],
                            usage,
                        };
                        return Some((Ok(chunk), state));
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "interrupted Gemini SSE stream");
                        state.done = true;
                        return Some((
                            Err(CoreError::UpstreamError(
                                "Streaming connection to provider 'gemini' was interrupted."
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

        let prefix = gemini_api_prefix(&ctx.base_url);
        let endpoint = join_endpoint(&prefix, "/models");
        let resp = client
            .get(&endpoint)
            .header("x-goog-api-key", api_key)
            .header(UPSTREAM_REQUEST_ID_HEADER, ctx.request_id.as_str())
            .send()
            .await;

        build_connection_test_result(ctx.provider_id, "gemini", start, resp).await
    }

    async fn discover_models(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
    ) -> Result<Vec<DiscoveredModel>, CoreError> {
        #[derive(Debug, Deserialize)]
        struct GeminiModelsResponse {
            #[serde(default)]
            models: Vec<GeminiModelEntry>,
        }

        #[derive(Debug, Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct GeminiModelEntry {
            name: String,
            #[serde(default)]
            display_name: Option<String>,
            #[serde(default)]
            input_token_limit: Option<i64>,
            #[serde(default)]
            supported_generation_methods: Vec<String>,
        }

        let api_key = require_api_key(ctx)?;
        let prefix = gemini_api_prefix(&ctx.base_url);
        let endpoint = join_endpoint(&prefix, "/models");
        let resp = client
            .get(&endpoint)
            .header("x-goog-api-key", api_key)
            .header(UPSTREAM_REQUEST_ID_HEADER, ctx.request_id.as_str())
            .send()
            .await
            .map_err(|err| map_reqwest_error("gemini", &err))?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(map_upstream_http_status("gemini", status, &body));
        }

        let parsed: GeminiModelsResponse = serde_json::from_str(&body).map_err(|_| {
            CoreError::UpstreamError(
                "Upstream provider 'gemini' returned an invalid models catalog payload.".to_owned(),
            )
        })?;

        let mut seen = std::collections::HashSet::new();
        let mut models = Vec::new();
        for item in parsed.models {
            if !item.supported_generation_methods.is_empty()
                && !item
                    .supported_generation_methods
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case("generateContent"))
            {
                continue;
            }
            let raw_id = item
                .name
                .trim()
                .strip_prefix("models/")
                .unwrap_or(item.name.trim())
                .to_owned();
            if raw_id.is_empty() || raw_id.len() > 200 || !seen.insert(raw_id.clone()) {
                continue;
            }
            let display_name = item
                .display_name
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| raw_id.clone());
            models.push(DiscoveredModel {
                model_identifier: raw_id,
                display_name,
                context_window: item.input_token_limit.filter(|&v| v > 0),
                owned_by: Some("google".to_owned()),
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
