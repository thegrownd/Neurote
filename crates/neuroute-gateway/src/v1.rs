use std::convert::Infallible;
use std::time::Duration;

use axum::extract::rejection::JsonRejection;
use axum::extract::{Extension, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::StreamExt;
use http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use neuroute_core::auth::AuthenticatedApiKey;
use neuroute_core::chat::{ChatChunkStream, ChatCompletionRequest};
use neuroute_core::error::CoreError;
use neuroute_core::model::{ModelCapabilities, ModelView};
use neuroute_core::provider::ProviderType;
use neuroute_core::routing::RequestRoutingOptions;
use neuroute_core::types::RequestId;
use serde::Serialize;
use uuid::Uuid;

use crate::error::{extract_json, ApiError};
use crate::shutdown::{ActiveStreamGuard, ShutdownHandle};
use crate::GatewayState;

const HEADER_POLICY: &str = "x-neuroute-policy";
const HEADER_ALLOW_FALLBACK: &str = "x-neuroute-allow-fallback";
const HEADER_IDEMPOTENCY_KEY: &str = "idempotency-key";
const HEADER_NEUROUTE_IDEMPOTENCY_KEY: &str = "x-neuroute-idempotency-key";
const RESP_HEADER_PROVIDER: HeaderName = HeaderName::from_static("x-neuroute-provider");
const RESP_HEADER_MODEL: HeaderName = HeaderName::from_static("x-neuroute-model");
const RESP_HEADER_SUBSTITUTED: HeaderName = HeaderName::from_static("x-neuroute-model-substituted");

#[derive(Debug, Serialize)]
struct PublicModelListResponse {
    object: &'static str,
    data: Vec<PublicModelObject>,
}

#[derive(Debug, Serialize)]
struct PublicModelObject {
    id: String,
    object: &'static str,
    created: i64,
    owned_by: String,
    neuroute: PublicModelMetadata,
}

#[derive(Debug, Serialize)]
struct PublicModelMetadata {
    id: Uuid,
    provider_id: Uuid,
    provider_slug: String,
    provider_type: ProviderType,
    display_name: String,
    context_window: Option<i64>,
    capabilities: ModelCapabilities,
}

impl From<ModelView> for PublicModelObject {
    fn from(model: ModelView) -> Self {
        Self {
            id: model.model_identifier,
            object: "model",
            created: model.created_at.timestamp(),
            owned_by: model.provider_slug.clone(),
            neuroute: PublicModelMetadata {
                id: model.id,
                provider_id: model.provider_id,
                provider_slug: model.provider_slug,
                provider_type: model.provider_type,
                display_name: model.display_name,
                context_window: model.context_window,
                capabilities: model.capabilities,
            },
        }
    }
}

/// `GET /v1/models` — OpenAI-compatible listing of enabled models on active providers (`FR-API-002`).
/// When authenticated with a scoped Virtual API Key, filters models to permitted providers/models.
pub async fn list_models(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    authed_key: Option<Extension<AuthenticatedApiKey>>,
) -> Result<impl IntoResponse, ApiError> {
    let mut models = state
        .chat
        .list_public_models()
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    if let Some(Extension(key)) = authed_key {
        if let Some(ref allowed_providers) = key.constraints.allowed_providers {
            models.retain(|m| allowed_providers.contains(&m.provider_id));
        }
        if let Some(ref allowed_models) = key.constraints.allowed_models {
            models.retain(|m| {
                let scoped = format!("{}/{}", m.provider_slug, m.model_identifier);
                allowed_models
                    .iter()
                    .any(|allowed| allowed == &m.model_identifier || allowed == &scoped)
            });
        }
    }

    let data = models.into_iter().map(PublicModelObject::from).collect();
    Ok((
        StatusCode::OK,
        Json(PublicModelListResponse {
            object: "list",
            data,
        }),
    ))
}

fn extract_routing_options(
    headers: &HeaderMap,
    request_id: &RequestId,
    authed_key: Option<&AuthenticatedApiKey>,
) -> Result<RequestRoutingOptions, ApiError> {
    let header_policy = headers
        .get(HEADER_POLICY)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    let allow_fallback = match headers
        .get(HEADER_ALLOW_FALLBACK)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    {
        Some(ref v) if v == "true" => Some(true),
        Some(ref v) if v == "false" => Some(false),
        Some(other) => {
            return Err(ApiError::new(
                CoreError::InvalidRequest(format!(
                    "Invalid {HEADER_ALLOW_FALLBACK} header '{other}': expected 'true' or 'false'."
                )),
                request_id.clone(),
            ));
        }
        None => None,
    };

    let idempotency_key = headers
        .get(HEADER_IDEMPOTENCY_KEY)
        .or_else(|| headers.get(HEADER_NEUROUTE_IDEMPOTENCY_KEY))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    let policy_ref =
        header_policy.or_else(|| authed_key.and_then(|k| k.constraints.default_policy_ref.clone()));

    Ok(RequestRoutingOptions {
        organization_id: authed_key.map(|k| k.organization_id),
        project_id: authed_key.map(|k| k.project_id),
        api_key_id: authed_key.map(|k| k.api_key_id),
        policy_ref,
        allow_fallback,
        idempotency_key,
        allowed_providers: authed_key.and_then(|k| k.constraints.allowed_providers.clone()),
        allowed_models: authed_key.and_then(|k| k.constraints.allowed_models.clone()),
        excluded_providers: None,
    })
}

pub(crate) fn attach_routing_headers(
    response: &mut Response,
    provider_slug: &str,
    model_identifier: &str,
    model_substituted: bool,
) {
    if let Ok(val) = HeaderValue::from_str(provider_slug) {
        response.headers_mut().insert(RESP_HEADER_PROVIDER, val);
    }
    if let Ok(val) = HeaderValue::from_str(model_identifier) {
        response.headers_mut().insert(RESP_HEADER_MODEL, val);
    }
    if model_substituted {
        response
            .headers_mut()
            .insert(RESP_HEADER_SUBSTITUTED, HeaderValue::from_static("true"));
    }
}

/// `POST /v1/chat/completions` — OpenAI-compatible unified chat endpoint supporting both JSON
/// responses and incremental SSE streaming without forced buffering (`FR-API-001`, `FR-API-006`).
pub async fn chat_completions(
    State(state): State<GatewayState>,
    Extension(request_id): Extension<RequestId>,
    authed_key: Option<Extension<AuthenticatedApiKey>>,
    headers: HeaderMap,
    payload: Result<Json<ChatCompletionRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let req = extract_json(payload, &request_id)?;
    let key_ref = authed_key.as_ref().map(|Extension(k)| k);
    let routing_opts = extract_routing_options(&headers, &request_id, key_ref)?;

    if req.stream {
        let routed = state
            .chat
            .chat_completion_stream(&request_id, req, routing_opts)
            .await
            .map_err(|err| ApiError::new(err, request_id.clone()))?;

        let mut resp = build_sse_response(routed.stream, request_id, state.shutdown.clone());
        attach_routing_headers(
            &mut resp,
            &routed.provider_slug,
            &routed.model_identifier,
            routed.model_substituted,
        );
        return Ok(resp);
    }

    let routed = state
        .chat
        .chat_completion(&request_id, req, routing_opts)
        .await
        .map_err(|err| ApiError::new(err, request_id))?;

    let mut resp = (StatusCode::OK, Json(routed.response)).into_response();
    attach_routing_headers(
        &mut resp,
        &routed.provider_slug,
        &routed.model_identifier,
        routed.model_substituted,
    );
    Ok(resp)
}

enum SsePhase {
    Streaming,
    Finished,
}

pub(crate) fn build_sse_response(
    chunk_stream: ChatChunkStream,
    request_id: RequestId,
    shutdown: ShutdownHandle,
) -> Response {
    let stream_guard: ActiveStreamGuard = shutdown.track_stream();
    let stop_rx = shutdown.subscribe_stream_stop();

    let event_stream = futures_util::stream::unfold(
        (
            chunk_stream,
            request_id,
            stop_rx,
            stream_guard,
            SsePhase::Streaming,
        ),
        |(mut stream, req_id, mut stop_rx, guard, phase)| async move {
            if matches!(phase, SsePhase::Finished) {
                return None;
            }

            if *stop_rx.borrow() {
                let envelope = neuroute_core::error::CoreError::ProviderUnavailable(
                    "Server is shutting down; stream terminated gracefully.".to_owned(),
                )
                .to_error_envelope(&req_id);
                let payload = serde_json::to_string(&envelope).unwrap_or_default();
                return Some((
                    Ok::<Event, Infallible>(Event::default().event("error").data(payload)),
                    (stream, req_id, stop_rx, guard, SsePhase::Finished),
                ));
            }

            let next_item = tokio::select! {
                biased;
                changed = stop_rx.changed() => {
                    if changed.is_ok() && *stop_rx.borrow() {
                        let envelope = neuroute_core::error::CoreError::ProviderUnavailable(
                            "Server is shutting down; stream terminated gracefully.".to_owned(),
                        )
                        .to_error_envelope(&req_id);
                        let payload = serde_json::to_string(&envelope).unwrap_or_default();
                        return Some((
                            Ok::<Event, Infallible>(Event::default().event("error").data(payload)),
                            (stream, req_id, stop_rx, guard, SsePhase::Finished),
                        ));
                    }
                    stream.next().await
                }
                item = stream.next() => item,
            };

            match next_item {
                Some(Ok(chunk)) => {
                    let event = match serde_json::to_string(&chunk) {
                        Ok(json_str) => Event::default().data(json_str),
                        Err(err) => {
                            tracing::error!(
                                request_id = %req_id,
                                error = %err,
                                "failed to serialize SSE chat chunk"
                            );
                            let envelope = neuroute_core::error::CoreError::Internal(
                                "serialization failure".to_owned(),
                            )
                            .to_error_envelope(&req_id);
                            let payload = serde_json::to_string(&envelope).unwrap_or_default();
                            return Some((
                                Ok::<Event, Infallible>(
                                    Event::default().event("error").data(payload),
                                ),
                                (stream, req_id, stop_rx, guard, SsePhase::Finished),
                            ));
                        }
                    };
                    Some((
                        Ok(event),
                        (stream, req_id, stop_rx, guard, SsePhase::Streaming),
                    ))
                }
                Some(Err(err)) => {
                    let envelope = err.to_error_envelope(&req_id);
                    let payload = serde_json::to_string(&envelope).unwrap_or_default();
                    Some((
                        Ok(Event::default().event("error").data(payload)),
                        (stream, req_id, stop_rx, guard, SsePhase::Finished),
                    ))
                }
                None => Some((
                    Ok(Event::default().data("[DONE]")),
                    (stream, req_id, stop_rx, guard, SsePhase::Finished),
                )),
            }
        },
    );

    let mut response = Sse::new(event_stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response();

    response.headers_mut().insert(
        http::header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-transform"),
    );
    response.headers_mut().insert(
        http::header::HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );

    response
}
