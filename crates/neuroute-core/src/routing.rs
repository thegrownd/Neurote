use std::fmt;
use std::str::FromStr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::error::{CoreError, ErrorCode};
use crate::failover::FailoverEvent;
use crate::model::ResolvedModelTarget;
use crate::types::ProviderHealthStatus;

/// Deterministic UUID for the seeded default organization (single-tenant Phase 3 baseline).
pub const DEFAULT_ORG_ID: Uuid = Uuid::from_bytes([
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
]);

/// Deterministic UUID for the seeded default project (single-tenant Phase 3 baseline).
pub const DEFAULT_PROJECT_ID: Uuid = Uuid::from_bytes([
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02,
]);

/// Eight deterministic routing strategies defined in NR-SRS-001 Section 13.3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutingStrategy {
    Direct,
    Priority,
    LowestCost,
    LowestLatency,
    Weighted,
    RoundRobin,
    AvailabilityFirst,
    CapabilityMatch,
}

impl RoutingStrategy {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Priority => "priority",
            Self::LowestCost => "lowest_cost",
            Self::LowestLatency => "lowest_latency",
            Self::Weighted => "weighted",
            Self::RoundRobin => "round_robin",
            Self::AvailabilityFirst => "availability_first",
            Self::CapabilityMatch => "capability_match",
        }
    }
}

impl fmt::Display for RoutingStrategy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for RoutingStrategy {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "direct" => Ok(Self::Direct),
            "priority" => Ok(Self::Priority),
            "lowest_cost" => Ok(Self::LowestCost),
            "lowest_latency" => Ok(Self::LowestLatency),
            "weighted" => Ok(Self::Weighted),
            "round_robin" => Ok(Self::RoundRobin),
            "availability_first" => Ok(Self::AvailabilityFirst),
            "capability_match" => Ok(Self::CapabilityMatch),
            other => Err(format!(
                "unsupported routing strategy '{other}': expected one of direct, priority, lowest_cost, lowest_latency, weighted, round_robin, availability_first, capability_match"
            )),
        }
    }
}

/// Lifecycle status of a routing policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutingPolicyStatus {
    Active,
    Disabled,
}

impl RoutingPolicyStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Disabled => "disabled",
        }
    }

    #[must_use]
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Active)
    }
}

impl fmt::Display for RoutingPolicyStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for RoutingPolicyStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "active" | "enabled" => Ok(Self::Active),
            "disabled" => Ok(Self::Disabled),
            other => Err(format!(
                "invalid routing policy status '{other}': expected active or disabled"
            )),
        }
    }
}

/// Reason why a candidate was excluded during deterministic routing evaluation (`FR-ROUTE-006`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExclusionReason {
    ModelMismatch,
    ProviderDisabled,
    ModelDisabled,
    ProviderUnhealthy,
    CircuitOpen,
    UnsupportedCapability,
    PermissionDenied,
    ProviderRestricted,
    ConcurrencyLimitReached,
    FallbackNotAllowed,
}

/// Single rule inside a [`RoutingPolicyView`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingPolicyRuleView {
    pub id: Uuid,
    pub policy_id: Uuid,
    pub priority: i32,
    pub rule_type: String,
    pub conditions: Value,
    pub actions: Value,
    pub enabled: bool,
}

/// Input specification for a routing policy rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingPolicyRuleInput {
    pub priority: i32,
    pub rule_type: String,
    #[serde(default = "default_empty_object")]
    pub conditions: Value,
    #[serde(default = "default_empty_object")]
    pub actions: Value,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_empty_object() -> Value {
    Value::Object(serde_json::Map::new())
}

const fn default_true() -> bool {
    true
}

/// Persisted routing policy with its ordered rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingPolicyView {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub strategy: RoutingStrategy,
    pub fallback_enabled: bool,
    pub status: RoutingPolicyStatus,
    pub version: i32,
    pub rules: Vec<RoutingPolicyRuleView>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Command to create a new routing policy (`POST /api/admin/routing-policies`).
#[derive(Debug, Clone, Deserialize)]
pub struct CreateRoutingPolicyCommand {
    #[serde(default)]
    pub project_id: Option<Uuid>,
    pub name: String,
    pub strategy: RoutingStrategy,
    #[serde(default)]
    pub fallback_enabled: bool,
    #[serde(default = "default_policy_active")]
    pub status: RoutingPolicyStatus,
    #[serde(default)]
    pub rules: Vec<RoutingPolicyRuleInput>,
}

const fn default_policy_active() -> RoutingPolicyStatus {
    RoutingPolicyStatus::Active
}

/// Command to update an existing routing policy (`PATCH /api/admin/routing-policies/{id}`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateRoutingPolicyCommand {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub strategy: Option<RoutingStrategy>,
    #[serde(default)]
    pub fallback_enabled: Option<bool>,
    #[serde(default)]
    pub status: Option<RoutingPolicyStatus>,
    #[serde(default)]
    pub rules: Option<Vec<RoutingPolicyRuleInput>>,
}

/// Candidate model + provider enriched with pricing, health, latency, priority, and weight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutingCandidate {
    pub target: ResolvedModelTarget,
    pub input_price_per_million: Option<Decimal>,
    pub output_price_per_million: Option<Decimal>,
    pub latest_health: ProviderHealthStatus,
    pub observed_latency_ms: Option<u64>,
    pub priority: i32,
    pub weight: u32,
}

impl RoutingCandidate {
    /// Combined reference price per 1M input + 1M output tokens when pricing is known.
    ///
    /// Returns `None` when pricing is unavailable so unknown prices are NEVER fabricated as zero.
    #[must_use]
    pub fn combined_price_per_million(&self) -> Option<Decimal> {
        match (self.input_price_per_million, self.output_price_per_million) {
            (Some(i), Some(o)) => Some(i + o),
            (Some(i), None) => Some(i),
            (None, Some(o)) => Some(o),
            (None, None) => None,
        }
    }

    #[must_use]
    pub fn summary(&self) -> CandidateSummary {
        CandidateSummary {
            provider_id: self.target.model.provider_id,
            provider_slug: self.target.model.provider_slug.clone(),
            model_id: self.target.model.id,
            model_identifier: self.target.model.model_identifier.clone(),
        }
    }
}

/// Compact, secret-free candidate summary recorded in [`RoutingDecisionTrace`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateSummary {
    pub provider_id: Uuid,
    pub provider_slug: String,
    pub model_id: Uuid,
    pub model_identifier: String,
}

/// Secret-free excluded candidate entry recorded in [`RoutingDecisionTrace`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcludedCandidate {
    pub provider_id: Uuid,
    pub provider_slug: String,
    pub model_id: Uuid,
    pub model_identifier: String,
    pub reason: ExclusionReason,
    pub detail: String,
}

/// Outcome of routing evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutingDecisionOutcome {
    Selected,
    Failed,
}

impl RoutingDecisionOutcome {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Selected => "selected",
            Self::Failed => "failed",
        }
    }
}

/// Immutable, prompt-free and secret-free routing decision trace (`FR-ROUTE-006`, `AC-019`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingDecisionTrace {
    pub id: Uuid,
    pub request_id: String,
    pub project_id: Option<Uuid>,
    pub policy_id: Option<Uuid>,
    pub policy_name: Option<String>,
    pub strategy: RoutingStrategy,
    pub requested_model: String,
    pub candidate_models: Vec<CandidateSummary>,
    pub excluded_candidates: Vec<ExcludedCandidate>,
    pub selected_provider_id: Option<Uuid>,
    pub selected_model_id: Option<Uuid>,
    pub model_substituted: bool,
    pub outcome: RoutingDecisionOutcome,
    pub error_code: Option<ErrorCode>,
    pub decided_at: DateTime<Utc>,
}

/// Per-request routing options extracted from explicit client headers or API key scopes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestRoutingOptions {
    pub organization_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub api_key_id: Option<Uuid>,
    pub policy_ref: Option<String>,
    pub allow_fallback: Option<bool>,
    pub idempotency_key: Option<String>,
    pub allowed_providers: Option<Vec<Uuid>>,
    pub excluded_providers: Option<Vec<Uuid>>,
    pub allowed_models: Option<Vec<String>>,
}

/// Storage abstraction for routing policies, candidate lookup, decision traces, and failover logs.
#[async_trait]
pub trait RoutingPolicyRepository: Send + Sync + fmt::Debug {
    async fn create_policy(
        &self,
        id: Uuid,
        command: &CreateRoutingPolicyCommand,
    ) -> Result<RoutingPolicyView, CoreError>;

    async fn get_policy_by_id(&self, id: Uuid) -> Result<Option<RoutingPolicyView>, CoreError>;

    async fn list_policies(
        &self,
        org_scope: Option<Uuid>,
    ) -> Result<Vec<RoutingPolicyView>, CoreError>;

    async fn update_policy(
        &self,
        id: Uuid,
        command: &UpdateRoutingPolicyCommand,
    ) -> Result<RoutingPolicyView, CoreError>;

    /// Resolves an active routing policy by UUID or name within an optional tenant project scope.
    async fn find_active_policy(
        &self,
        project_scope: Option<Uuid>,
        policy_ref: &str,
    ) -> Result<Option<RoutingPolicyView>, CoreError>;

    /// Fetches all registered models joined with provider metadata, active pricing, and latest health.
    async fn list_routing_candidates(&self) -> Result<Vec<RoutingCandidate>, CoreError>;

    /// Persists a prompt-free, secret-free routing decision trace (`FR-ROUTE-006`).
    async fn record_routing_decision(&self, trace: &RoutingDecisionTrace) -> Result<(), CoreError>;

    /// Persists a failover / retry / circuit-open event (`FR-FAIL-005`).
    async fn record_failover_event(&self, event: &FailoverEvent) -> Result<(), CoreError>;
}
