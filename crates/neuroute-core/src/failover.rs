use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::chat::{ChatChunkStream, ChatCompletionRequest, ChatCompletionResponse};
use crate::error::CoreError;
use crate::model::ResolvedModelTarget;
use crate::types::RequestId;

/// Nine canonical provider failure classes defined in NR-SRS-001 Section 4.5 (`FR-FAIL-003`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    AuthenticationError,
    AuthorizationError,
    RateLimitError,
    ProviderUnavailable,
    Timeout,
    InvalidRequest,
    ContextLimit,
    NetworkError,
    UnknownProviderError,
}

impl FailureClass {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AuthenticationError => "authentication_error",
            Self::AuthorizationError => "authorization_error",
            Self::RateLimitError => "rate_limit_error",
            Self::ProviderUnavailable => "provider_unavailable",
            Self::Timeout => "timeout",
            Self::InvalidRequest => "invalid_request",
            Self::ContextLimit => "context_limit",
            Self::NetworkError => "network_error",
            Self::UnknownProviderError => "unknown_provider_error",
        }
    }

    /// Whether this failure indicates provider-side health degradation for the circuit breaker.
    ///
    /// Client-side errors (`InvalidRequest`, `ContextLimit`) MUST NOT trip a provider's breaker.
    #[must_use]
    pub const fn counts_for_circuit_breaker(self) -> bool {
        matches!(
            self,
            Self::ProviderUnavailable
                | Self::Timeout
                | Self::NetworkError
                | Self::RateLimitError
                | Self::UnknownProviderError
        )
    }

    /// Whether the upstream provider may already have begun processing the request before this
    /// failure was observed (`FR-FAIL-004`).
    #[must_use]
    pub const fn may_have_been_processed_upstream(self) -> bool {
        matches!(self, Self::Timeout | Self::UnknownProviderError)
    }

    /// Whether retrying the same provider could succeed under safe retry rules.
    #[must_use]
    pub const fn is_retryable_on_same_provider(self) -> bool {
        matches!(
            self,
            Self::RateLimitError | Self::ProviderUnavailable | Self::Timeout | Self::NetworkError
        )
    }

    /// Whether failing over to an authorized alternative provider/model is sensible.
    #[must_use]
    pub const fn allows_provider_fallback(self) -> bool {
        !matches!(self, Self::InvalidRequest)
    }
}

impl fmt::Display for FailureClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Circuit breaker operational state (`FR-FAIL-002`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CircuitState {
    Closed,
    Open,
    HalfOpen,
}

/// Action recorded in `failover_events` (`FR-FAIL-005`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailoverAction {
    Retry,
    Fallback,
    CircuitOpen,
    Aborted,
}

impl FailoverAction {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Retry => "retry",
            Self::Fallback => "fallback",
            Self::CircuitOpen => "circuit_open",
            Self::Aborted => "aborted",
        }
    }
}

/// Prompt-free, secret-free failover / retry audit event (`FR-FAIL-005`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailoverEvent {
    pub id: Uuid,
    pub request_id: String,
    pub attempt_number: i32,
    pub from_provider_id: Option<Uuid>,
    pub from_model_id: Option<Uuid>,
    pub to_provider_id: Option<Uuid>,
    pub to_model_id: Option<Uuid>,
    pub failure_class: FailureClass,
    pub action: FailoverAction,
    pub reason: String,
    pub backoff_ms: Option<i64>,
    pub occurred_at: DateTime<Utc>,
}

/// Safe retry and exponential backoff configuration (`FR-FAIL-001`, `FR-FAIL-004`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub initial_backoff_ms: u64,
    pub max_backoff_ms: u64,
    pub allow_unsafe_retry: bool,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 2,
            initial_backoff_ms: 200,
            max_backoff_ms: 2_000,
            allow_unsafe_retry: false,
        }
    }
}

/// Per-provider circuit breaker thresholds (`FR-FAIL-002`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CircuitBreakerConfig {
    pub failure_threshold: u32,
    pub open_duration_secs: u64,
    pub half_open_max_probes: u32,
    pub success_threshold: u32,
}

impl Default for CircuitBreakerConfig {
    fn default() -> Self {
        Self {
            failure_threshold: 5,
            open_duration_secs: 30,
            half_open_max_probes: 1,
            success_threshold: 1,
        }
    }
}

/// Abstraction for executing a chat request against a resolved provider/model target.
///
/// Implemented by `neuroute-providers` (`ProviderRuntimeService`) and invoked by `neuroute-failover`
/// so neither `neuroute-router` nor `neuroute-failover` depends on HTTP clients (`NR-SRS-001 §3.5`).
#[async_trait]
pub trait UpstreamExecutor: Send + Sync + fmt::Debug {
    async fn execute_chat(
        &self,
        target: &ResolvedModelTarget,
        request_id: &RequestId,
        request: ChatCompletionRequest,
    ) -> Result<ChatCompletionResponse, CoreError>;

    async fn execute_chat_stream(
        &self,
        target: &ResolvedModelTarget,
        request_id: &RequestId,
        request: ChatCompletionRequest,
    ) -> Result<ChatChunkStream, CoreError>;
}
