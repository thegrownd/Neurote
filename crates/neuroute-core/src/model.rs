use std::fmt;
use std::str::FromStr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::CoreError;
use crate::provider::{AuthType, ProviderStatus, ProviderType};
use crate::types::CapabilityState;

/// Explicit capability flags stored for each registered model (`FR-MOD-002`).
///
/// Every capability defaults to [`CapabilityState::Unknown`], which MUST NEVER be treated as
/// [`CapabilityState::Supported`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCapabilities {
    #[serde(default = "default_unknown")]
    pub text_input: CapabilityState,
    #[serde(default = "default_unknown")]
    pub text_output: CapabilityState,
    #[serde(default = "default_unknown")]
    pub image_input: CapabilityState,
    #[serde(default = "default_unknown")]
    pub audio_input: CapabilityState,
    #[serde(default = "default_unknown")]
    pub audio_output: CapabilityState,
    #[serde(default = "default_unknown")]
    pub streaming: CapabilityState,
    #[serde(default = "default_unknown")]
    pub tool_calling: CapabilityState,
    #[serde(default = "default_unknown")]
    pub structured_output: CapabilityState,
}

const fn default_unknown() -> CapabilityState {
    CapabilityState::Unknown
}

impl Default for ModelCapabilities {
    fn default() -> Self {
        Self {
            text_input: CapabilityState::Unknown,
            text_output: CapabilityState::Unknown,
            image_input: CapabilityState::Unknown,
            audio_input: CapabilityState::Unknown,
            audio_output: CapabilityState::Unknown,
            streaming: CapabilityState::Unknown,
            tool_calling: CapabilityState::Unknown,
            structured_output: CapabilityState::Unknown,
        }
    }
}

/// Lifecycle status of a registered model (`FR-MOD-003`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelStatus {
    Enabled,
    Disabled,
}

impl ModelStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Enabled => "enabled",
            Self::Disabled => "disabled",
        }
    }

    #[must_use]
    pub const fn is_enabled(self) -> bool {
        matches!(self, Self::Enabled)
    }
}

impl fmt::Display for ModelStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ModelStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "enabled" | "active" => Ok(Self::Enabled),
            "disabled" => Ok(Self::Disabled),
            other => Err(format!(
                "invalid model status '{other}': expected enabled or disabled"
            )),
        }
    }
}

/// Immutable pricing input registered alongside a model (`FR-MOD-004`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelPricingInput {
    pub currency: String,
    #[serde(default)]
    pub input_price_per_million: Option<Decimal>,
    #[serde(default)]
    pub output_price_per_million: Option<Decimal>,
    #[serde(default)]
    pub effective_from: Option<DateTime<Utc>>,
    #[serde(default)]
    pub source: Option<String>,
}

/// Active historical pricing snapshot displayed alongside a model (`FR-MOD-004`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveModelPricing {
    pub currency: String,
    pub input_price_per_million: Option<Decimal>,
    pub output_price_per_million: Option<Decimal>,
    pub effective_from: DateTime<Utc>,
    pub source: Option<String>,
}

/// Model Registry entry returned by Admin APIs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelView {
    pub id: Uuid,
    pub provider_id: Uuid,
    pub provider_slug: String,
    pub provider_type: ProviderType,
    pub model_identifier: String,
    pub display_name: String,
    pub context_window: Option<i64>,
    pub capabilities: ModelCapabilities,
    pub status: ModelStatus,
    #[serde(default)]
    pub active_pricing: Option<ActiveModelPricing>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Resolved model + provider metadata used internally when executing a chat completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedModelTarget {
    pub model: ModelView,
    pub provider_base_url: String,
    pub provider_auth_type: AuthType,
    pub provider_timeout_ms: i32,
    pub provider_status: ProviderStatus,
}

/// Input command to register a new model in the Model Registry (`FR-MOD-001`).
#[derive(Debug, Clone, Deserialize)]
pub struct RegisterModelCommand {
    pub provider_id: Uuid,
    pub model_identifier: String,
    pub display_name: String,
    #[serde(default)]
    pub context_window: Option<i64>,
    #[serde(default)]
    pub capabilities: ModelCapabilities,
    #[serde(default = "default_enabled")]
    pub status: ModelStatus,
    #[serde(default)]
    pub pricing: Option<ModelPricingInput>,
}

const fn default_enabled() -> ModelStatus {
    ModelStatus::Enabled
}

/// Input command to update an existing model (`FR-MOD-001`, `FR-MOD-003`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateModelCommand {
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub context_window: Option<i64>,
    #[serde(default)]
    pub capabilities: Option<ModelCapabilities>,
    #[serde(default)]
    pub status: Option<ModelStatus>,
    #[serde(default)]
    pub pricing: Option<ModelPricingInput>,
}

/// Filter options for listing registered models.
#[derive(Debug, Clone, Default)]
pub struct ModelFilter {
    pub provider_id: Option<Uuid>,
    pub status: Option<ModelStatus>,
}

/// Batch registration command for 1-click model catalog / auto-discovery import (`v1.1.0`).
#[derive(Debug, Clone, Deserialize)]
pub struct BatchRegisterModelsCommand {
    pub models: Vec<RegisterModelCommand>,
    #[serde(default = "default_true")]
    pub skip_existing: bool,
}

const fn default_true() -> bool {
    true
}

/// Model skipped during batch registration because it already existed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchModelSkipped {
    pub provider_id: Uuid,
    pub model_identifier: String,
    pub reason: String,
}

/// Model that failed validation or persistence during batch registration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchModelFailure {
    pub provider_id: Uuid,
    pub model_identifier: String,
    pub error: String,
}

/// Summary returned by `POST /api/admin/models/batch`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchRegisterModelsResult {
    pub created: Vec<ModelView>,
    pub skipped: Vec<BatchModelSkipped>,
    pub failed: Vec<BatchModelFailure>,
}

/// Storage abstraction for Model Registry and historical pricing.
#[async_trait]
pub trait ModelRepository: Send + Sync + fmt::Debug {
    async fn register(
        &self,
        id: Uuid,
        command: &RegisterModelCommand,
    ) -> Result<ModelView, CoreError>;

    async fn get_by_id(&self, id: Uuid) -> Result<Option<ModelView>, CoreError>;

    async fn update(&self, id: Uuid, command: &UpdateModelCommand) -> Result<ModelView, CoreError>;

    async fn list(&self, filter: &ModelFilter) -> Result<Vec<ModelView>, CoreError>;

    async fn list_public_enabled(&self) -> Result<Vec<ModelView>, CoreError>;

    /// Resolves a requested model identifier (`model_identifier` or `provider_slug/model_identifier`).
    async fn resolve_for_chat(
        &self,
        model_ref: &str,
    ) -> Result<Option<ResolvedModelTarget>, CoreError>;
}
