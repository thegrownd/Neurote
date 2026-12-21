use std::collections::HashMap;
use std::fmt::Debug;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use chrono::Utc;
use http::StatusCode;
use neuroute_core::chat::{ChatChunkStream, ChatCompletionRequest, ChatCompletionResponse};
use neuroute_core::error::{CoreError, ErrorCode};
use neuroute_core::provider::{
    ConnectionTestResult, DiscoveredModel, ProviderCallContext, ProviderType,
};
use neuroute_core::types::ProviderHealthStatus;
use neuroute_observability::redaction::redact_sensitive_text;
use reqwest::Client;
use serde_json::Value;
use uuid::Uuid;

use crate::adapters::{AnthropicAdapter, GeminiAdapter, OpenAiAdapter, OpenAiCompatibleAdapter};

/// Correlation header forwarded upstream to provider APIs without leaking credentials.
pub const UPSTREAM_REQUEST_ID_HEADER: &str = "x-client-request-id";

/// Uniform contract implemented by every AI provider adapter (`NR-SRS-001 §3.5`).
#[async_trait]
pub trait ProviderAdapter: Send + Sync + Debug {
    fn provider_type(&self) -> ProviderType;

    async fn chat_completion(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
        request: &ChatCompletionRequest,
    ) -> Result<ChatCompletionResponse, CoreError>;

    async fn chat_completion_stream(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
        request: &ChatCompletionRequest,
    ) -> Result<ChatChunkStream, CoreError>;

    /// Executes a zero-token-cost connectivity & auth check (`FR-PROV-004`, `AC-013`).
    async fn test_connection(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
    ) -> ConnectionTestResult;

    /// Discovers live upstream models available to this provider credential (`v1.1.0`).
    async fn discover_models(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
    ) -> Result<Vec<DiscoveredModel>, CoreError>;
}

/// Registry resolving a [`ProviderType`] to its concrete [`ProviderAdapter`].
#[derive(Debug, Clone)]
pub struct ProviderRegistry {
    adapters: HashMap<ProviderType, Arc<dyn ProviderAdapter>>,
}

impl ProviderRegistry {
    /// Creates the default registry containing all P0 provider adapters (`v0.2.0`).
    #[must_use]
    pub fn default_p0() -> Self {
        let mut adapters: HashMap<ProviderType, Arc<dyn ProviderAdapter>> = HashMap::new();
        adapters.insert(ProviderType::Openai, Arc::new(OpenAiAdapter));
        adapters.insert(ProviderType::Anthropic, Arc::new(AnthropicAdapter));
        adapters.insert(ProviderType::Gemini, Arc::new(GeminiAdapter));
        adapters.insert(
            ProviderType::OpenaiCompatible,
            Arc::new(OpenAiCompatibleAdapter),
        );
        Self { adapters }
    }

    /// Looks up the adapter for a given [`ProviderType`].
    ///
    /// # Errors
    /// Returns [`CoreError::ProviderUnavailable`] if no adapter is registered for the type.
    pub fn get(&self, provider_type: ProviderType) -> Result<Arc<dyn ProviderAdapter>, CoreError> {
        self.adapters.get(&provider_type).cloned().ok_or_else(|| {
            CoreError::ProviderUnavailable(format!(
                "No adapter registered for provider type '{provider_type}'."
            ))
        })
    }
}

/// Joins a provider `base_url` and an endpoint path cleanly without duplicate slashes.
#[must_use]
pub fn join_endpoint(base_url: &str, path: &str) -> String {
    let base = base_url.trim_end_matches('/');
    let suffix = path.trim_start_matches('/');
    format!("{base}/{suffix}")
}

/// Extracts a safe, redacted, bounded human-readable error message from a provider JSON error body.
#[must_use]
pub fn extract_safe_error_summary(body: &str) -> Option<String> {
    let parsed: Value = serde_json::from_str(body).ok()?;
    let msg = parsed
        .pointer("/error/message")
        .or_else(|| parsed.pointer("/message"))
        .and_then(Value::as_str)?;
    let trimmed = msg.trim();
    if trimmed.is_empty() {
        return None;
    }
    let sanitized = redact_sensitive_text(trimmed);
    let bounded: String = sanitized.chars().take(360).collect();
    Some(bounded)
}

/// Maps low-level [`reqwest::Error`] transport failures into canonical [`CoreError`].
#[must_use]
pub fn map_reqwest_error(provider_label: &str, err: &reqwest::Error) -> CoreError {
    if err.is_timeout() {
        return CoreError::ProviderTimeout(format!(
            "Upstream provider '{provider_label}' timed out."
        ));
    }
    if err.is_redirect() {
        return CoreError::UpstreamError(format!(
            "Upstream provider '{provider_label}' attempted a disallowed HTTP redirect."
        ));
    }
    if err.is_connect() {
        return CoreError::NetworkError(format!(
            "Failed to establish network connection to provider '{provider_label}'."
        ));
    }
    CoreError::ProviderUnavailable(format!(
        "Failed to reach upstream provider '{provider_label}'."
    ))
}

fn looks_like_context_limit(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("context length")
        || lower.contains("context_length")
        || lower.contains("maximum context")
        || lower.contains("too many tokens")
        || lower.contains("prompt is too long")
        || lower.contains("token limit")
}

/// Maps non-2xx upstream HTTP responses into canonical [`CoreError`] (`NR-SRS-001 §12`).
#[must_use]
pub fn map_upstream_http_status(provider_label: &str, status: StatusCode, body: &str) -> CoreError {
    let detail = extract_safe_error_summary(body);

    if status.is_redirection() {
        return CoreError::UpstreamError(format!(
            "Upstream provider '{provider_label}' returned a disallowed redirect ({}).",
            status.as_u16()
        ));
    }

    match status.as_u16() {
        400 | 413 | 422 => {
            if detail.as_deref().is_some_and(looks_like_context_limit)
                || looks_like_context_limit(body)
            {
                return CoreError::ContextLimit(detail.unwrap_or_else(|| {
                    format!(
                        "Request exceeded context window limit for provider '{provider_label}'."
                    )
                }));
            }
            CoreError::InvalidRequest(detail.unwrap_or_else(|| {
                format!("Upstream provider '{provider_label}' rejected the request payload.")
            }))
        }
        401 => CoreError::Unauthorized(detail.map_or_else(
            || format!("Upstream provider '{provider_label}' rejected credentials."),
            |msg| format!("Upstream provider '{provider_label}' rejected credentials: {msg}"),
        )),
        402 => CoreError::Forbidden(detail.map_or_else(
            || format!("Upstream provider '{provider_label}' reported insufficient balance or billing required (HTTP 402)."),
            |msg| format!("Upstream provider '{provider_label}' billing/balance error (HTTP 402): {msg}"),
        )),
        403 => CoreError::Forbidden(detail.map_or_else(
            || format!("Upstream provider '{provider_label}' denied access to the requested resource."),
            |msg| format!("Upstream provider '{provider_label}' denied access: {msg}"),
        )),
        404 => CoreError::ModelNotFound(detail.unwrap_or_else(|| {
            format!("Requested model or endpoint was not found on provider '{provider_label}'.")
        })),
        408 | 504 => CoreError::ProviderTimeout(format!(
            "Upstream provider '{provider_label}' timed out ({}).",
            status.as_u16()
        )),
        429 => CoreError::RateLimited(detail.unwrap_or_else(|| {
            format!("Upstream provider '{provider_label}' rate limit exceeded.")
        })),
        500 | 502 | 503 | 529 => CoreError::ProviderUnavailable(detail.map_or_else(
            || {
                format!(
                    "Upstream provider '{provider_label}' is currently unavailable ({}).",
                    status.as_u16()
                )
            },
            |msg| {
                format!(
                    "Upstream provider '{provider_label}' is currently unavailable ({}): {msg}",
                    status.as_u16()
                )
            },
        )),
        code => CoreError::UpstreamError(detail.map_or_else(
            || format!("Upstream provider '{provider_label}' returned HTTP {code}."),
            |msg| format!("Upstream provider '{provider_label}' returned HTTP {code}: {msg}"),
        )),
    }
}

/// Builds a standardized [`ConnectionTestResult`] from an upstream probe response.
pub async fn build_connection_test_result(
    provider_id: Uuid,
    provider_label: &str,
    start: Instant,
    response_result: Result<reqwest::Response, reqwest::Error>,
) -> ConnectionTestResult {
    let latency_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    let checked_at = Utc::now();

    match response_result {
        Ok(resp) => {
            let status = resp.status();
            if status.is_success() {
                ConnectionTestResult {
                    provider_id,
                    success: true,
                    status: ProviderHealthStatus::Healthy,
                    latency_ms,
                    error_code: None,
                    message: format!("Provider '{provider_label}' connection verified."),
                    checked_at,
                }
            } else {
                let body = resp.text().await.unwrap_or_default();
                let mapped = map_upstream_http_status(provider_label, status, &body);
                let code = mapped.error_code();
                let health = if code == ErrorCode::RateLimited {
                    ProviderHealthStatus::Degraded
                } else {
                    ProviderHealthStatus::Unavailable
                };
                ConnectionTestResult {
                    provider_id,
                    success: false,
                    status: health,
                    latency_ms,
                    error_code: Some(code),
                    message: mapped.to_string(),
                    checked_at,
                }
            }
        }
        Err(err) => {
            let mapped = map_reqwest_error(provider_label, &err);
            ConnectionTestResult {
                provider_id,
                success: false,
                status: ProviderHealthStatus::Unavailable,
                latency_ms,
                error_code: Some(mapped.error_code()),
                message: mapped.to_string(),
                checked_at,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_http_402_billing_error_to_forbidden_with_upstream_detail() {
        let body = r#"{"error":{"message":"Insufficient Balance"}}"#;
        let err = map_upstream_http_status("openai_compatible", StatusCode::PAYMENT_REQUIRED, body);
        assert_eq!(err.error_code(), ErrorCode::Forbidden);
        assert!(err.to_string().contains("Insufficient Balance"));
        assert!(err.to_string().contains("402"));
    }

    #[test]
    fn maps_http_404_model_deprecation_preserving_replacement_guidance_and_redacting_secrets() {
        let body = r#"{"error":{"message":"This model models/gemini-2.5-flash is no longer available to new users. Please update your code to use models/gemini-3.5-flash-lite. Key AIzaSySecretToken1234567890"}}"#;
        let err = map_upstream_http_status("gemini", StatusCode::NOT_FOUND, body);
        assert_eq!(err.error_code(), ErrorCode::ModelNotFound);
        let msg = err.to_string();
        assert!(msg.contains("gemini-3.5-flash-lite"));
        assert!(!msg.contains("AIzaSySecretToken1234567890"));
    }
}
