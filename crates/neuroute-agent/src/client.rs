use std::fmt;
use std::time::Duration;

use neuroute_core::chat::{ChatCompletionRequest, ChatCompletionResponse};
use neuroute_observability::redaction::redact_sensitive_text;
use reqwest::Client;
use serde::Deserialize;
use uuid::Uuid;

use crate::error::AgentError;

/// Metadata returned alongside a chat completion response from NEUROUTE Gateway headers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TurnMetadata {
    pub request_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub model_substituted: bool,
}

/// Chat completion paired with safe routing headers from NEUROUTE Gateway.
#[derive(Debug, Clone)]
pub struct GatewayChatResult {
    pub response: ChatCompletionResponse,
    pub metadata: TurnMetadata,
}

/// HTTP client talking exclusively to NEUROUTE Gateway's public OpenAI-compatible API
/// (`/v1/chat/completions` and `/v1/models`) using pure Rustls.
#[derive(Clone)]
pub struct GatewayClient {
    http: Client,
    base_url: String,
    api_key: Option<String>,
    routing_policy: Option<String>,
    allow_fallback: Option<bool>,
}

impl fmt::Debug for GatewayClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GatewayClient")
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("routing_policy", &self.routing_policy)
            .field("allow_fallback", &self.allow_fallback)
            .finish()
    }
}

#[derive(Debug, Deserialize)]
struct GatewayErrorEnvelope {
    error: GatewayErrorDetail,
}

#[derive(Debug, Deserialize)]
struct GatewayErrorDetail {
    code: Option<String>,
    message: String,
    request_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ModelsListResponse {
    #[serde(default)]
    data: Vec<ModelListEntry>,
}

#[derive(Debug, Deserialize)]
struct ModelListEntry {
    id: String,
}

impl GatewayClient {
    /// Builds a new NEUROUTE Gateway client.
    ///
    /// # Errors
    /// Returns [`AgentError::Config`] if `gateway_url` is empty or the HTTP client fails to build.
    pub fn new(
        gateway_url: impl Into<String>,
        api_key: Option<String>,
        routing_policy: Option<String>,
        timeout: Duration,
    ) -> Result<Self, AgentError> {
        let base_url = gateway_url.into().trim().trim_end_matches('/').to_owned();
        if base_url.is_empty()
            || (!base_url.starts_with("http://") && !base_url.starts_with("https://"))
        {
            return Err(AgentError::Config(
                "gateway_url harus diawali dengan http:// atau https://.".to_owned(),
            ));
        }

        let http = Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|err| AgentError::Config(format!("Gagal membuat HTTP client: {err}")))?;

        let cleaned_key = api_key
            .map(|k| k.trim().to_owned())
            .filter(|k| !k.is_empty());
        let cleaned_policy = routing_policy
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty());

        Ok(Self {
            http,
            base_url,
            api_key: cleaned_key,
            routing_policy: cleaned_policy,
            allow_fallback: None,
        })
    }

    /// Configures the optional explicit fallback header (`x-neuroute-allow-fallback`).
    #[must_use]
    pub fn with_allow_fallback(mut self, allow_fallback: Option<bool>) -> Self {
        self.allow_fallback = allow_fallback;
        self
    }

    fn endpoint(&self, suffix: &str) -> String {
        if self.base_url.ends_with("/v1") {
            format!("{}{suffix}", self.base_url)
        } else {
            format!("{}/v1{suffix}", self.base_url)
        }
    }

    /// Queries `GET /v1/models` to discover models currently active in NEUROUTE.
    ///
    /// # Errors
    /// Returns [`AgentError`] when transport or gateway authorization fails.
    pub async fn list_models(&self) -> Result<Vec<String>, AgentError> {
        let url = self.endpoint("/models");
        let req_id = format!("req_agent_{}", Uuid::new_v4().simple());
        let mut req = self.http.get(&url).header("x-request-id", &req_id);
        if let Some(ref key) = self.api_key {
            req = req.bearer_auth(key);
        }

        let resp = req
            .send()
            .await
            .map_err(|err| AgentError::GatewayTransport(redact_sensitive_text(&err.to_string())))?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(map_gateway_error(status.as_u16(), &body, None));
        }

        let parsed: ModelsListResponse = serde_json::from_str(&body).map_err(|err| {
            AgentError::InvalidResponse(format!("Gagal mem-parse daftar model: {err}"))
        })?;
        Ok(parsed.data.into_iter().map(|m| m.id).collect())
    }

    /// Sends a single OpenAI-compatible turn to `POST /v1/chat/completions`.
    ///
    /// # Errors
    /// Returns [`AgentError::ToolCallingUnsupported`] when the selected model rejects tools, or
    /// [`AgentError::GatewayApi`] / [`AgentError::GatewayTransport`] on upstream/network errors.
    pub async fn chat_completion(
        &self,
        request: &ChatCompletionRequest,
    ) -> Result<GatewayChatResult, AgentError> {
        let url = self.endpoint("/chat/completions");
        let req_id = format!("req_agent_{}", Uuid::new_v4().simple());

        let mut builder = self
            .http
            .post(&url)
            .header("x-request-id", &req_id)
            .json(request);

        if let Some(ref key) = self.api_key {
            builder = builder.bearer_auth(key);
        }
        if let Some(ref policy) = self.routing_policy {
            builder = builder.header("x-neuroute-policy", policy);
        }
        if let Some(allow_fb) = self.allow_fallback {
            builder = builder.header(
                "x-neuroute-allow-fallback",
                if allow_fb { "true" } else { "false" },
            );
        }

        let resp = builder
            .send()
            .await
            .map_err(|err| AgentError::GatewayTransport(redact_sensitive_text(&err.to_string())))?;

        let status = resp.status();
        let headers = resp.headers().clone();
        let body = resp.text().await.unwrap_or_default();

        if !status.is_success() {
            return Err(map_gateway_error(
                status.as_u16(),
                &body,
                Some(request.model.as_str()),
            ));
        }

        let parsed: ChatCompletionResponse = serde_json::from_str(&body).map_err(|err| {
            AgentError::InvalidResponse(format!("Gagal mem-parse respons chat completion: {err}"))
        })?;

        let metadata = TurnMetadata {
            request_id: header_str(&headers, "x-request-id").or(Some(req_id)),
            provider: header_str(&headers, "x-neuroute-provider"),
            model: header_str(&headers, "x-neuroute-model").or_else(|| Some(parsed.model.clone())),
            model_substituted: header_str(&headers, "x-neuroute-model-substituted")
                .is_some_and(|v| v.eq_ignore_ascii_case("true")),
        };

        Ok(GatewayChatResult {
            response: parsed,
            metadata,
        })
    }
}

fn header_str(headers: &reqwest::header::HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn map_gateway_error(status: u16, body: &str, requested_model: Option<&str>) -> AgentError {
    if let Ok(env) = serde_json::from_str::<GatewayErrorEnvelope>(body) {
        let msg = redact_sensitive_text(&env.error.message);
        if let Some(model) = requested_model {
            if looks_like_tool_calling_unsupported(&msg) {
                return AgentError::ToolCallingUnsupported {
                    model: model.to_owned(),
                    detail: msg,
                };
            }
        }
        return AgentError::GatewayApi {
            status,
            code: env.error.code,
            message: msg,
            request_id: env.error.request_id,
        };
    }

    let safe_body = redact_sensitive_text(body.trim());
    let summary = if safe_body.is_empty() {
        format!("HTTP {status}")
    } else {
        safe_body.chars().take(400).collect()
    };

    if let Some(model) = requested_model {
        if looks_like_tool_calling_unsupported(&summary) {
            return AgentError::ToolCallingUnsupported {
                model: model.to_owned(),
                detail: summary,
            };
        }
    }

    AgentError::GatewayApi {
        status,
        code: None,
        message: summary,
        request_id: None,
    }
}

fn looks_like_tool_calling_unsupported(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("tool_calling")
        || lower.contains("does not support tools")
        || lower.contains("does not support function")
        || lower.contains("function calling is not enabled")
        || lower.contains("tool use is not supported")
        || lower.contains("tools are not supported")
        || lower.contains("support tool use")
        || lower.contains("unsupported parameter: tools")
        || lower.contains("tool_choice")
        || (lower.contains("capability") && lower.contains("tool"))
}
