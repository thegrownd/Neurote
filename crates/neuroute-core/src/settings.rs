use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use uuid::Uuid;

use crate::error::CoreError;
use crate::model::{ModelCapabilities, ModelPricingInput, ModelStatus};
use crate::provider::{AuthType, ProviderStatus, ProviderType};
use crate::routing::{RoutingPolicyRuleInput, RoutingPolicyStatus, RoutingStrategy};

/// Deterministic singleton row identifier for `gateway_settings` (`0007_runtime_settings.sql`).
pub const GATEWAY_SETTINGS_SINGLETON_ID: Uuid =
    Uuid::from_u128(0x0000_0000_0000_4000_8000_0000_0000_0010);

/// Soft-coded, hot-reloadable non-secret runtime settings persisted in PostgreSQL (`v1.1.0`).
///
/// Immutable security invariants (`NEUROUTE_MASTER_KEY_FILE`, `NEUROUTE_ENV`, production SSRF
/// protections, and privacy-by-default prompt redaction) are intentionally excluded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeSettings {
    pub gateway_display_name: String,
    pub public_base_url: Option<String>,
    pub default_routing_policy_id: Option<Uuid>,
    pub default_api_key_rpm: u32,
    pub login_rate_limit_rpm: u32,
    pub retry_max_attempts: u32,
    pub retry_initial_backoff_ms: u64,
    pub retry_max_backoff_ms: u64,
    pub cb_failure_threshold: u32,
    pub cb_open_duration_secs: u64,
    pub cb_half_open_max_probes: u32,
    pub provider_max_concurrency: Option<usize>,
    pub updated_by_user_id: Option<Uuid>,
    pub updated_at: DateTime<Utc>,
}

impl Default for RuntimeSettings {
    fn default() -> Self {
        Self {
            gateway_display_name: "NEUROUTE".to_owned(),
            public_base_url: None,
            default_routing_policy_id: None,
            default_api_key_rpm: 60,
            login_rate_limit_rpm: 10,
            retry_max_attempts: 2,
            retry_initial_backoff_ms: 200,
            retry_max_backoff_ms: 2_000,
            cb_failure_threshold: 5,
            cb_open_duration_secs: 30,
            cb_half_open_max_probes: 1,
            provider_max_concurrency: None,
            updated_by_user_id: None,
            updated_at: Utc::now(),
        }
    }
}

impl RuntimeSettings {
    /// Validates all runtime setting bounds before persisting or applying live.
    ///
    /// # Errors
    /// Returns [`CoreError::InvalidRequest`] if any setting violates safe operational limits.
    pub fn validate(&self) -> Result<(), CoreError> {
        let name = self.gateway_display_name.trim();
        if name.is_empty() || name.len() > 120 {
            return Err(CoreError::InvalidRequest(
                "gateway_display_name must be between 1 and 120 characters.".to_owned(),
            ));
        }

        if let Some(ref base_url) = self.public_base_url {
            let trimmed = base_url.trim();
            if trimmed.len() > 512
                || (!trimmed.starts_with("http://") && !trimmed.starts_with("https://"))
            {
                return Err(CoreError::InvalidRequest(
                    "public_base_url must be a valid http:// or https:// URL (max 512 chars)."
                        .to_owned(),
                ));
            }
        }

        if !(1..=100_000).contains(&self.default_api_key_rpm) {
            return Err(CoreError::InvalidRequest(
                "default_api_key_rpm must be between 1 and 100000.".to_owned(),
            ));
        }
        if !(1..=10_000).contains(&self.login_rate_limit_rpm) {
            return Err(CoreError::InvalidRequest(
                "login_rate_limit_rpm must be between 1 and 10000.".to_owned(),
            ));
        }
        if !(1..=10).contains(&self.retry_max_attempts) {
            return Err(CoreError::InvalidRequest(
                "retry_max_attempts must be between 1 and 10.".to_owned(),
            ));
        }
        if !(10..=60_000).contains(&self.retry_initial_backoff_ms) {
            return Err(CoreError::InvalidRequest(
                "retry_initial_backoff_ms must be between 10 and 60000 ms.".to_owned(),
            ));
        }
        if self.retry_max_backoff_ms < self.retry_initial_backoff_ms
            || self.retry_max_backoff_ms > 120_000
        {
            return Err(CoreError::InvalidRequest(
                "retry_max_backoff_ms must be >= retry_initial_backoff_ms and <= 120000 ms."
                    .to_owned(),
            ));
        }
        if !(1..=1_000).contains(&self.cb_failure_threshold) {
            return Err(CoreError::InvalidRequest(
                "cb_failure_threshold must be between 1 and 1000.".to_owned(),
            ));
        }
        if !(1..=3_600).contains(&self.cb_open_duration_secs) {
            return Err(CoreError::InvalidRequest(
                "cb_open_duration_secs must be between 1 and 3600 seconds.".to_owned(),
            ));
        }
        if !(1..=100).contains(&self.cb_half_open_max_probes) {
            return Err(CoreError::InvalidRequest(
                "cb_half_open_max_probes must be between 1 and 100.".to_owned(),
            ));
        }
        if let Some(concurrency) = self.provider_max_concurrency {
            if !(1..=100_000).contains(&concurrency) {
                return Err(CoreError::InvalidRequest(
                    "provider_max_concurrency must be between 1 and 100000 when set.".to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// Applies a partial [`UpdateRuntimeSettingsCommand`] and returns the validated next state.
    ///
    /// # Errors
    /// Returns [`CoreError::InvalidRequest`] if the resulting settings fail validation.
    pub fn apply_patch(
        &self,
        cmd: &UpdateRuntimeSettingsCommand,
        actor_user_id: Option<Uuid>,
    ) -> Result<Self, CoreError> {
        let mut next = self.clone();

        if let Some(ref name) = cmd.gateway_display_name {
            next.gateway_display_name = name.trim().to_owned();
        }
        if let Some(ref public_base_url) = cmd.public_base_url {
            next.public_base_url = public_base_url
                .as_ref()
                .map(|s| s.trim().trim_end_matches('/').to_owned())
                .filter(|s| !s.is_empty());
        }
        if let Some(policy_id) = cmd.default_routing_policy_id {
            next.default_routing_policy_id = policy_id;
        }
        if let Some(rpm) = cmd.default_api_key_rpm {
            next.default_api_key_rpm = rpm;
        }
        if let Some(login_rpm) = cmd.login_rate_limit_rpm {
            next.login_rate_limit_rpm = login_rpm;
        }
        if let Some(attempts) = cmd.retry_max_attempts {
            next.retry_max_attempts = attempts;
        }
        if let Some(initial_ms) = cmd.retry_initial_backoff_ms {
            next.retry_initial_backoff_ms = initial_ms;
        }
        if let Some(max_ms) = cmd.retry_max_backoff_ms {
            next.retry_max_backoff_ms = max_ms;
        }
        if let Some(threshold) = cmd.cb_failure_threshold {
            next.cb_failure_threshold = threshold;
        }
        if let Some(open_secs) = cmd.cb_open_duration_secs {
            next.cb_open_duration_secs = open_secs;
        }
        if let Some(probes) = cmd.cb_half_open_max_probes {
            next.cb_half_open_max_probes = probes;
        }
        if let Some(concurrency) = cmd.provider_max_concurrency {
            next.provider_max_concurrency = concurrency;
        }

        next.updated_by_user_id = actor_user_id;
        next.updated_at = Utc::now();
        next.validate()?;
        Ok(next)
    }
}

fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

/// Partial update command for `PATCH /api/admin/settings`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateRuntimeSettingsCommand {
    #[serde(default)]
    pub gateway_display_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub public_base_url: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub default_routing_policy_id: Option<Option<Uuid>>,
    #[serde(default)]
    pub default_api_key_rpm: Option<u32>,
    #[serde(default)]
    pub login_rate_limit_rpm: Option<u32>,
    #[serde(default)]
    pub retry_max_attempts: Option<u32>,
    #[serde(default)]
    pub retry_initial_backoff_ms: Option<u64>,
    #[serde(default)]
    pub retry_max_backoff_ms: Option<u64>,
    #[serde(default)]
    pub cb_failure_threshold: Option<u32>,
    #[serde(default)]
    pub cb_open_duration_secs: Option<u64>,
    #[serde(default)]
    pub cb_half_open_max_probes: Option<u32>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub provider_max_concurrency: Option<Option<usize>>,
}

/// Storage abstraction for soft-coded gateway runtime settings (`gateway_settings`).
#[async_trait]
pub trait RuntimeSettingsRepository: Send + Sync + fmt::Debug {
    /// Seeds the singleton settings row from startup defaults if absent, then returns the persisted row.
    async fn ensure_initialized(
        &self,
        defaults: &RuntimeSettings,
    ) -> Result<RuntimeSettings, CoreError>;

    /// Loads the current singleton settings row (or returns `None` if uninitialized).
    async fn get_settings(&self) -> Result<Option<RuntimeSettings>, CoreError>;

    /// Persists updated runtime settings atomically and returns the saved snapshot.
    async fn save_settings(&self, settings: &RuntimeSettings)
        -> Result<RuntimeSettings, CoreError>;
}

// ============================================================================
// Portable Secret-Free Configuration Bundle (Export / Import)
// ============================================================================

/// Portable secret-free provider metadata for config export/import.
///
/// Intentionally omits API keys and encrypted credentials (`NFR-SEC-002`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderBundleItem {
    pub name: String,
    pub slug: String,
    pub provider_type: ProviderType,
    pub base_url: String,
    pub auth_type: AuthType,
    pub timeout_ms: i32,
    pub status: ProviderStatus,
}

/// Portable model definition and optional reference pricing linked by `provider_slug`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelBundleItem {
    pub provider_slug: String,
    pub model_identifier: String,
    pub display_name: String,
    #[serde(default)]
    pub context_window: Option<i64>,
    #[serde(default)]
    pub capabilities: ModelCapabilities,
    pub status: ModelStatus,
    #[serde(default)]
    pub pricing: Option<ModelPricingInput>,
}

/// Portable routing policy definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingPolicyBundleItem {
    pub name: String,
    pub strategy: RoutingStrategy,
    pub fallback_enabled: bool,
    pub status: RoutingPolicyStatus,
    #[serde(default)]
    pub rules: Vec<RoutingPolicyRuleInput>,
}

/// Portable runtime settings block (referenced by policy name rather than instance-specific UUID).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeSettingsBundle {
    pub gateway_display_name: String,
    #[serde(default)]
    pub public_base_url: Option<String>,
    #[serde(default)]
    pub default_routing_policy_name: Option<String>,
    pub default_api_key_rpm: u32,
    pub login_rate_limit_rpm: u32,
    pub retry_max_attempts: u32,
    pub retry_initial_backoff_ms: u64,
    pub retry_max_backoff_ms: u64,
    pub cb_failure_threshold: u32,
    pub cb_open_duration_secs: u64,
    pub cb_half_open_max_probes: u32,
    #[serde(default)]
    pub provider_max_concurrency: Option<usize>,
}

/// Portable, secret-free configuration bundle (`GET /api/admin/config/export`, `POST /api/admin/config/import`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigBundle {
    pub schema_version: String,
    pub exported_at: DateTime<Utc>,
    #[serde(default)]
    pub settings: Option<RuntimeSettingsBundle>,
    #[serde(default)]
    pub providers: Vec<ProviderBundleItem>,
    #[serde(default)]
    pub models: Vec<ModelBundleItem>,
    #[serde(default)]
    pub routing_policies: Vec<RoutingPolicyBundleItem>,
}

/// Request payload for `POST /api/admin/config/import`.
#[derive(Debug, Clone, Deserialize)]
pub struct ImportConfigCommand {
    #[serde(default)]
    pub dry_run: bool,
    pub bundle: ConfigBundle,
}

/// Summary returned after validating or importing a [`ConfigBundle`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportConfigReport {
    pub dry_run: bool,
    pub providers_created: usize,
    pub providers_skipped: usize,
    pub models_created: usize,
    pub models_skipped: usize,
    pub policies_created: usize,
    pub policies_skipped: usize,
    pub settings_updated: bool,
    pub warnings: Vec<String>,
}

/// Lightweight in-memory [`crate::services::SettingsAdminService`] implementation for tests,
/// benchmarks, and embedded unit harnesses.
#[derive(Debug)]
pub struct InMemorySettingsService {
    inner: std::sync::RwLock<RuntimeSettings>,
}

impl Default for InMemorySettingsService {
    fn default() -> Self {
        Self::new(RuntimeSettings::default())
    }
}

impl InMemorySettingsService {
    #[must_use]
    pub fn new(initial: RuntimeSettings) -> Self {
        Self {
            inner: std::sync::RwLock::new(initial),
        }
    }
}

#[async_trait]
impl crate::services::SettingsAdminService for InMemorySettingsService {
    fn get_live_settings(&self) -> RuntimeSettings {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    async fn update_settings(
        &self,
        command: UpdateRuntimeSettingsCommand,
        actor_user_id: Option<Uuid>,
    ) -> Result<RuntimeSettings, CoreError> {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let next = guard.apply_patch(&command, actor_user_id)?;
        *guard = next.clone();
        Ok(next)
    }
}
