use std::time::Instant;

use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use neuroute_core::chat::{
    ChatChunkStream, ChatCompletionChunk, ChatCompletionRequest, ChatCompletionResponse,
};
use neuroute_core::error::CoreError;
use neuroute_core::provider::{
    AuthType, ConnectionTestResult, DiscoveredModel, ProviderCallContext,
};
use reqwest::{Client, RequestBuilder};
use serde::Serialize;

use crate::adapter::{
    build_connection_test_result, join_endpoint, map_reqwest_error, map_upstream_http_status,
    UPSTREAM_REQUEST_ID_HEADER,
};

#[derive(Debug, Serialize)]
struct OpenAiStreamOptions {
    include_usage: bool,
}

#[derive(Debug, Serialize)]
struct OpenAiWireRequest<'a> {
    #[serde(flatten)]
    base: &'a ChatCompletionRequest,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_options: Option<OpenAiStreamOptions>,
}

pub(crate) fn apply_openai_auth(
    builder: RequestBuilder,
    ctx: &ProviderCallContext,
    provider_label: &str,
    allow_none: bool,
) -> Result<RequestBuilder, CoreError> {
    let builder = builder.header(UPSTREAM_REQUEST_ID_HEADER, ctx.request_id.as_str());

    match ctx.auth_type {
        AuthType::Bearer => {
            let secret = ctx.credential.as_ref().ok_or_else(|| {
                CoreError::Unauthorized(format!(
                    "Provider '{provider_label}' requires a bearer API credential."
                ))
            })?;
            Ok(builder.bearer_auth(secret.expose_secret()))
        }
        AuthType::ApiKeyHeader => {
            let secret = ctx.credential.as_ref().ok_or_else(|| {
                CoreError::Unauthorized(format!(
                    "Provider '{provider_label}' requires an API key credential."
                ))
            })?;
            Ok(builder.header("x-api-key", secret.expose_secret()))
        }
        AuthType::None => {
            if allow_none {
                Ok(builder)
            } else {
                Err(CoreError::Unauthorized(format!(
                    "Provider '{provider_label}' does not permit unauthenticated requests."
                )))
            }
        }
    }
}

pub(crate) async fn execute_chat_completion(
    client: &Client,
    ctx: &ProviderCallContext,
    request: &ChatCompletionRequest,
    provider_label: &str,
    allow_none_auth: bool,
) -> Result<ChatCompletionResponse, CoreError> {
    let endpoint = join_endpoint(&ctx.base_url, "/chat/completions");
    let mut non_stream_req = request.clone();
    non_stream_req.stream = false;

    let req_builder = apply_openai_auth(
        client.post(&endpoint).json(&non_stream_req),
        ctx,
        provider_label,
        allow_none_auth,
    )?;

    let response = req_builder
        .send()
        .await
        .map_err(|err| map_reqwest_error(provider_label, &err))?;

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(map_upstream_http_status(provider_label, status, &body));
    }

    response.json::<ChatCompletionResponse>().await.map_err(|err| {
        tracing::warn!(error = %err, provider = provider_label, "failed to deserialize OpenAI chat response");
        CoreError::UpstreamError(format!(
            "Upstream provider '{provider_label}' returned a malformed chat completion response."
        ))
    })
}

pub(crate) async fn execute_chat_completion_stream(
    client: &Client,
    ctx: &ProviderCallContext,
    request: &ChatCompletionRequest,
    provider_label: &str,
    allow_none_auth: bool,
    include_usage_option: bool,
) -> Result<ChatChunkStream, CoreError> {
    let endpoint = join_endpoint(&ctx.base_url, "/chat/completions");
    let mut stream_req = request.clone();
    stream_req.stream = true;

    let wire_req = OpenAiWireRequest {
        base: &stream_req,
        stream_options: include_usage_option.then_some(OpenAiStreamOptions {
            include_usage: true,
        }),
    };

    let req_builder = apply_openai_auth(
        client
            .post(&endpoint)
            .header("accept", "text/event-stream")
            .json(&wire_req),
        ctx,
        provider_label,
        allow_none_auth,
    )?;

    let response = req_builder
        .send()
        .await
        .map_err(|err| map_reqwest_error(provider_label, &err))?;

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(map_upstream_http_status(provider_label, status, &body));
    }

    let label = provider_label.to_owned();
    let sse_stream = response.bytes_stream().eventsource();

    let chunk_stream = futures_util::stream::unfold(
        (sse_stream, label, false),
        |(mut stream, label, done)| async move {
            if done {
                return None;
            }

            while let Some(item) = stream.next().await {
                match item {
                    Ok(event) => {
                        let data = event.data.trim();
                        if data.is_empty() {
                            continue;
                        }
                        if data == "[DONE]" {
                            return None;
                        }
                        match serde_json::from_str::<ChatCompletionChunk>(data) {
                            Ok(chunk) => return Some((Ok(chunk), (stream, label, false))),
                            Err(err) => {
                                tracing::warn!(
                                    error = %err,
                                    provider = %label,
                                    "malformed SSE chunk from OpenAI-compatible upstream"
                                );
                                return Some((
                                    Err(CoreError::UpstreamError(format!(
                                        "Upstream provider '{label}' emitted a malformed streaming chunk."
                                    ))),
                                    (stream, label, true),
                                ));
                            }
                        }
                    }
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            provider = %label,
                            "interrupted SSE stream from OpenAI-compatible upstream"
                        );
                        return Some((
                            Err(CoreError::UpstreamError(format!(
                                "Streaming connection to provider '{label}' was interrupted."
                            ))),
                            (stream, label, true),
                        ));
                    }
                }
            }

            None
        },
    );

    Ok(Box::pin(chunk_stream))
}

pub(crate) async fn execute_connection_test(
    client: &Client,
    ctx: &ProviderCallContext,
    provider_label: &str,
    allow_none_auth: bool,
) -> ConnectionTestResult {
    let endpoint = join_endpoint(&ctx.base_url, "/models");
    let start = Instant::now();

    let req_builder =
        match apply_openai_auth(client.get(&endpoint), ctx, provider_label, allow_none_auth) {
            Ok(b) => b,
            Err(err) => {
                return ConnectionTestResult {
                    provider_id: ctx.provider_id,
                    success: false,
                    status: neuroute_core::types::ProviderHealthStatus::Unavailable,
                    latency_ms: 0,
                    error_code: Some(err.error_code()),
                    message: err.to_string(),
                    checked_at: chrono::Utc::now(),
                };
            }
        };

    build_connection_test_result(
        ctx.provider_id,
        provider_label,
        start,
        req_builder.send().await,
    )
    .await
}

#[derive(Debug, serde::Deserialize)]
struct OpenAiModelsListResponse {
    #[serde(default)]
    data: Vec<OpenAiModelEntry>,
}

#[derive(Debug, serde::Deserialize)]
struct OpenAiModelEntry {
    id: String,
    #[serde(default)]
    owned_by: Option<String>,
    #[serde(default, alias = "context_length", alias = "max_model_len")]
    context_window: Option<i64>,
}

pub(crate) async fn execute_discover_models(
    client: &Client,
    ctx: &ProviderCallContext,
    provider_label: &str,
    allow_none_auth: bool,
) -> Result<Vec<DiscoveredModel>, CoreError> {
    let endpoint = join_endpoint(&ctx.base_url, "/models");
    let req_builder =
        apply_openai_auth(client.get(&endpoint), ctx, provider_label, allow_none_auth)?;

    let resp = req_builder
        .send()
        .await
        .map_err(|err| map_reqwest_error(provider_label, &err))?;

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(map_upstream_http_status(provider_label, status, &body));
    }

    let parsed: OpenAiModelsListResponse = serde_json::from_str(&body).map_err(|_| {
        CoreError::UpstreamError(format!(
            "Upstream provider '{provider_label}' returned an invalid models catalog payload."
        ))
    })?;

    let mut seen = std::collections::HashSet::new();
    let mut models = Vec::new();
    for item in parsed.data {
        let id = item.id.trim().to_owned();
        if id.is_empty() || id.len() > 200 || !seen.insert(id.clone()) {
            continue;
        }
        models.push(DiscoveredModel {
            display_name: id.clone(),
            model_identifier: id,
            context_window: item.context_window.filter(|&v| v > 0),
            owned_by: item.owned_by.filter(|s| !s.trim().is_empty()),
            already_registered: false,
        });
        if models.len() >= 500 {
            break;
        }
    }

    models.sort_by(|a, b| a.model_identifier.cmp(&b.model_identifier));
    Ok(models)
}
