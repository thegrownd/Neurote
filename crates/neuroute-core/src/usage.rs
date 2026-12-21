use std::fmt;
use std::str::FromStr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::chat::TokenUsage;
use crate::error::{CoreError, ErrorCode};

/// Request lifecycle status recorded in `request_records`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestStatus {
    Succeeded,
    Failed,
    Cancelled,
}

impl RequestStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Honesty status for token accounting (`FR-USAGE-007`).
///
/// Missing or mid-stream disconnected usage is NEVER fabricated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageStatus {
    Complete,
    Partial,
    Missing,
}

impl UsageStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Partial => "partial",
            Self::Missing => "missing",
        }
    }
}

impl fmt::Display for UsageStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for UsageStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "complete" => Ok(Self::Complete),
            "partial" => Ok(Self::Partial),
            "missing" => Ok(Self::Missing),
            other => Err(format!(
                "invalid usage_status '{other}': expected complete, partial, or missing"
            )),
        }
    }
}

/// Canonical cost accuracy status (`FR-USAGE-003`, `AGENTS.md §4 #4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostStatus {
    ProviderReported,
    CalculatedFromProviderUsage,
    Estimated,
    Unavailable,
}

impl CostStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProviderReported => "provider_reported",
            Self::CalculatedFromProviderUsage => "calculated_from_provider_usage",
            Self::Estimated => "estimated",
            Self::Unavailable => "unavailable",
        }
    }
}

impl fmt::Display for CostStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CostStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "provider_reported" => Ok(Self::ProviderReported),
            "calculated_from_provider_usage" => Ok(Self::CalculatedFromProviderUsage),
            "estimated" => Ok(Self::Estimated),
            "unavailable" => Ok(Self::Unavailable),
            other => Err(format!(
                "invalid cost_status '{other}': expected provider_reported, calculated_from_provider_usage, estimated, or unavailable"
            )),
        }
    }
}

/// Historical pricing version resolved from `model_pricing` for a specific point in time (`FR-MOD-004`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelPricingRecord {
    pub id: Uuid,
    pub model_id: Uuid,
    pub currency: String,
    pub input_price_per_million: Option<Decimal>,
    pub output_price_per_million: Option<Decimal>,
    pub effective_from: DateTime<Utc>,
    pub effective_until: Option<DateTime<Utc>>,
    pub source: Option<String>,
}

/// Metadata-only request execution event (NEVER contains prompts or response bodies; `NFR-PRIV-001`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedRequestEvent {
    pub request_id: String,
    pub project_id: Uuid,
    pub api_key_id: Option<Uuid>,
    pub requested_model: Option<String>,
    pub selected_model_id: Option<Uuid>,
    pub provider_id: Option<Uuid>,
    pub status: RequestStatus,
    pub error_code: Option<ErrorCode>,
    pub duration_ms: Option<i64>,
    pub started_at: DateTime<Utc>,
    pub completed_at: DateTime<Utc>,
    pub token_usage: Option<TokenUsage>,
    pub provider_reported_cost: Option<(Decimal, String)>,
    pub stream_interrupted: bool,
}

/// Persisted request record row input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestRecordInput {
    pub id: Uuid,
    pub request_id: String,
    pub project_id: Uuid,
    pub api_key_id: Option<Uuid>,
    pub requested_model: Option<String>,
    pub selected_model_id: Option<Uuid>,
    pub provider_id: Option<Uuid>,
    pub status: RequestStatus,
    pub error_code: Option<String>,
    pub duration_ms: Option<i64>,
    pub started_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

/// Persisted usage record row input (`usage_records`, append-oriented).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageRecordInput {
    pub id: Uuid,
    pub request_record_id: Uuid,
    pub project_id: Uuid,
    pub api_key_id: Option<Uuid>,
    pub provider_id: Uuid,
    pub model_id: Uuid,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub total_tokens: Option<i64>,
    pub cost_amount: Option<Decimal>,
    pub currency: Option<String>,
    pub cost_status: CostStatus,
    pub usage_status: UsageStatus,
    pub recorded_at: DateTime<Utc>,
}

/// API view of an individual usage record (`GET /api/admin/usage`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageRecordView {
    pub id: Uuid,
    pub request_record_id: Uuid,
    pub request_id: String,
    pub organization_id: Uuid,
    pub project_id: Uuid,
    pub api_key_id: Option<Uuid>,
    pub provider_id: Uuid,
    pub provider_slug: String,
    pub model_id: Uuid,
    pub model_identifier: String,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub total_tokens: Option<i64>,
    pub cost_amount: Option<Decimal>,
    pub currency: Option<String>,
    pub cost_status: CostStatus,
    pub usage_status: UsageStatus,
    pub recorded_at: DateTime<Utc>,
}

/// Filter for usage queries & CSV/JSON export (`GET /api/admin/usage`).
#[derive(Debug, Clone, Default)]
pub struct UsageFilter {
    pub organization_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub api_key_id: Option<Uuid>,
    pub provider_id: Option<Uuid>,
    pub model_id: Option<Uuid>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub limit: i64,
    pub offset: i64,
}

/// Aggregated cost total grouped by currency (never mixes currencies!).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrencyCostTotal {
    pub currency: String,
    pub amount: Decimal,
}

/// Aggregated summary of usage records matching a query filter.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageSummary {
    pub total_records: i64,
    pub total_input_tokens: i64,
    pub total_output_tokens: i64,
    pub total_tokens: i64,
    pub complete_usage_records: i64,
    pub partial_usage_records: i64,
    pub missing_usage_records: i64,
    pub calculated_cost_records: i64,
    pub provider_reported_cost_records: i64,
    pub estimated_cost_records: i64,
    pub unavailable_cost_records: i64,
    pub total_cost_by_currency: Vec<CurrencyCostTotal>,
}

/// Complete usage report returned by `GET /api/admin/usage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageReport {
    pub summary: UsageSummary,
    pub data: Vec<UsageRecordView>,
}

/// Metadata-only request execution log entry (`GET /api/admin/requests`).
///
/// Strictly excludes prompts and response bodies (`NFR-PRIV-001`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestLogView {
    pub id: Uuid,
    pub request_id: String,
    pub organization_id: Uuid,
    pub project_id: Uuid,
    pub api_key_id: Option<Uuid>,
    pub requested_model: Option<String>,
    pub provider_id: Option<Uuid>,
    pub provider_slug: Option<String>,
    pub selected_model_id: Option<Uuid>,
    pub model_identifier: Option<String>,
    pub status: String,
    pub error_code: Option<String>,
    pub duration_ms: Option<i64>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub total_tokens: Option<i64>,
    pub cost_amount: Option<Decimal>,
    pub currency: Option<String>,
    pub cost_status: Option<CostStatus>,
    pub usage_status: Option<UsageStatus>,
    pub started_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

/// Filter for listing request execution logs (`GET /api/admin/requests`).
#[derive(Debug, Clone, Default)]
pub struct RequestLogFilter {
    pub organization_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub provider_id: Option<Uuid>,
    pub status: Option<String>,
    pub request_id: Option<String>,
    pub limit: i64,
    pub offset: i64,
}

/// Latest operational health snapshot for a single provider (`GET /api/admin/monitoring`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderHealthSummary {
    pub provider_id: Uuid,
    pub name: String,
    pub slug: String,
    pub provider_type: String,
    pub provider_status: String,
    pub health_status: String,
    pub latency_ms: Option<i64>,
    pub error_code: Option<String>,
    pub checked_at: Option<DateTime<Utc>>,
}

/// Compact prompt-free routing decision record for monitoring (`GET /api/admin/monitoring`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingDecisionSummary {
    pub id: Uuid,
    pub request_id: String,
    pub project_id: Option<Uuid>,
    pub policy_name: Option<String>,
    pub strategy: String,
    pub requested_model: String,
    pub selected_provider_slug: Option<String>,
    pub selected_model_identifier: Option<String>,
    pub model_substituted: bool,
    pub outcome: String,
    pub error_code: Option<String>,
    pub decided_at: DateTime<Utc>,
}

/// Compact failover / retry / circuit-open event for monitoring (`GET /api/admin/monitoring`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailoverEventSummary {
    pub id: Uuid,
    pub request_id: String,
    pub attempt_number: i32,
    pub from_provider_slug: Option<String>,
    pub to_provider_slug: Option<String>,
    pub failure_class: String,
    pub action: String,
    pub reason: String,
    pub backoff_ms: Option<i64>,
    pub occurred_at: DateTime<Utc>,
}

/// Aggregated monitoring telemetry snapshot (`GET /api/admin/monitoring`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitoringSnapshot {
    pub provider_health: Vec<ProviderHealthSummary>,
    pub recent_routing_decisions: Vec<RoutingDecisionSummary>,
    pub recent_failovers: Vec<FailoverEventSummary>,
}

/// Non-blocking usage recorder abstraction injected into the execution pipeline (`SRS §3.5 #6`).
#[async_trait]
pub trait UsageRecorder: Send + Sync + fmt::Debug {
    async fn record_completed(&self, event: CompletedRequestEvent);
}

/// Storage abstraction for `request_records`, `usage_records`, monitoring, and historical `model_pricing`.
#[async_trait]
pub trait UsageRepository: Send + Sync + fmt::Debug {
    /// Looks up the historical `model_pricing` row effective at exact timestamp `at` (`FR-MOD-004`).
    async fn find_pricing_at(
        &self,
        model_id: Uuid,
        at: DateTime<Utc>,
    ) -> Result<Option<ModelPricingRecord>, CoreError>;

    /// Atomically persists a `request_records` row and optional `usage_records` row.
    async fn insert_request_and_usage(
        &self,
        request: &RequestRecordInput,
        usage: Option<&UsageRecordInput>,
    ) -> Result<(), CoreError>;

    /// Queries usage records and summary totals scoped by filter (enforcing org isolation).
    async fn query_usage(&self, filter: &UsageFilter) -> Result<UsageReport, CoreError>;

    /// Lists metadata-only request logs (zero prompts/response bodies; org-isolated).
    async fn list_request_logs(
        &self,
        filter: &RequestLogFilter,
    ) -> Result<Vec<RequestLogView>, CoreError>;

    /// Fetches live provider health summaries, recent routing traces, and failover events.
    async fn get_monitoring_snapshot(
        &self,
        org_scope: Option<Uuid>,
        limit: i64,
    ) -> Result<MonitoringSnapshot, CoreError>;
}
