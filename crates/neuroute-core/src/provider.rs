use std::fmt;
use std::str::FromStr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{CoreError, ErrorCode};
use crate::types::{ProviderHealthStatus, RequestId, SecretString};

/// Supported AI provider adapter types (P0 in v0.2.0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderType {
    Openai,
    Anthropic,
    Gemini,
    OpenaiCompatible,
}

impl ProviderType {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::OpenaiCompatible => "openai_compatible",
        }
    }

    #[must_use]
    pub const fn default_base_url(self) -> Option<&'static str> {
        match self {
            Self::Openai => Some("https://api.openai.com/v1"),
            Self::Anthropic => Some("https://api.anthropic.com"),
            Self::Gemini => Some("https://generativelanguage.googleapis.com"),
            Self::OpenaiCompatible => None,
        }
    }

    #[must_use]
    pub const fn default_auth_type(self) -> AuthType {
        match self {
            Self::Openai | Self::OpenaiCompatible => AuthType::Bearer,
            Self::Anthropic | Self::Gemini => AuthType::ApiKeyHeader,
        }
    }
}

impl fmt::Display for ProviderType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ProviderType {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "openai" => Ok(Self::Openai),
            "anthropic" => Ok(Self::Anthropic),
            "gemini" => Ok(Self::Gemini),
            "openai_compatible" => Ok(Self::OpenaiCompatible),
            other => Err(format!(
                "unsupported provider_type '{other}': expected one of openai, anthropic, gemini, openai_compatible"
            )),
        }
    }
}

/// Authentication mechanism used when contacting an upstream AI provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthType {
    Bearer,
    ApiKeyHeader,
    None,
}

impl AuthType {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bearer => "bearer",
            Self::ApiKeyHeader => "api_key_header",
            Self::None => "none",
        }
    }
}

impl fmt::Display for AuthType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AuthType {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "bearer" => Ok(Self::Bearer),
            "api_key_header" => Ok(Self::ApiKeyHeader),
            "none" => Ok(Self::None),
            other => Err(format!(
                "unsupported auth_type '{other}': expected one of bearer, api_key_header, none"
            )),
        }
    }
}

/// Administrative lifecycle status of a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderStatus {
    Active,
    Disabled,
}

impl ProviderStatus {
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

impl fmt::Display for ProviderStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ProviderStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "active" | "enabled" => Ok(Self::Active),
            "disabled" => Ok(Self::Disabled),
            other => Err(format!(
                "invalid provider status '{other}': expected active or disabled"
            )),
        }
    }
}

/// Safe public/admin representation of a provider (NEVER contains secret credentials).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderView {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub provider_type: ProviderType,
    pub base_url: String,
    pub auth_type: AuthType,
    pub timeout_ms: i32,
    pub status: ProviderStatus,
    pub has_credential: bool,
    pub credential_key_version: Option<String>,
    pub credential_rotated_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Encrypted credential row persisted in `provider_credentials` (NFR-SEC-002).
#[derive(Clone)]
pub struct EncryptedCredential {
    pub id: Uuid,
    pub provider_id: Uuid,
    pub credential_name: String,
    pub ciphertext: Vec<u8>,
    pub nonce: Vec<u8>,
    pub key_version: String,
    pub created_at: DateTime<Utc>,
    pub rotated_at: Option<DateTime<Utc>>,
}

impl fmt::Debug for EncryptedCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EncryptedCredential")
            .field("id", &self.id)
            .field("provider_id", &self.provider_id)
            .field("credential_name", &self.credential_name)
            .field("ciphertext", &"[REDACTED]")
            .field("nonce", &"[REDACTED]")
            .field("key_version", &self.key_version)
            .field("created_at", &self.created_at)
            .field("rotated_at", &self.rotated_at)
            .finish()
    }
}

/// Request payload to create a new provider.
#[derive(Debug, Clone)]
pub struct CreateProviderCommand {
    pub name: String,
    pub slug: String,
    pub provider_type: ProviderType,
    pub base_url: Option<String>,
    pub auth_type: Option<AuthType>,
    pub timeout_ms: Option<i32>,
    pub status: ProviderStatus,
    pub credential_name: Option<String>,
    pub api_key: Option<SecretString>,
}

/// Persisted payload passed to [`ProviderRepository::create_with_credential`].
#[derive(Debug, Clone)]
pub struct NewProviderRecord {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub provider_type: ProviderType,
    pub base_url: String,
    pub auth_type: AuthType,
    pub timeout_ms: i32,
    pub status: ProviderStatus,
}

/// Persisted encrypted credential input for creation or rotation.
#[derive(Clone)]
pub struct NewEncryptedCredential {
    pub id: Uuid,
    pub provider_id: Uuid,
    pub credential_name: String,
    pub ciphertext: Vec<u8>,
    pub nonce: Vec<u8>,
    pub key_version: String,
    pub rotated_at: Option<DateTime<Utc>>,
}

impl fmt::Debug for NewEncryptedCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewEncryptedCredential")
            .field("id", &self.id)
            .field("provider_id", &self.provider_id)
            .field("credential_name", &self.credential_name)
            .field("ciphertext", &"[REDACTED]")
            .field("nonce", &"[REDACTED]")
            .field("key_version", &self.key_version)
            .finish()
    }
}

/// Request payload to update an existing provider.
#[derive(Debug, Clone, Default)]
pub struct UpdateProviderCommand {
    pub name: Option<String>,
    pub base_url: Option<String>,
    pub auth_type: Option<AuthType>,
    pub timeout_ms: Option<i32>,
    pub status: Option<ProviderStatus>,
    pub credential_name: Option<String>,
    pub api_key: Option<SecretString>,
}

/// Patch fields passed to [`ProviderRepository::update_with_optional_credential`].
#[derive(Debug, Clone, Default)]
pub struct ProviderPatch {
    pub name: Option<String>,
    pub base_url: Option<String>,
    pub auth_type: Option<AuthType>,
    pub timeout_ms: Option<i32>,
    pub status: Option<ProviderStatus>,
}

/// Outcome of deleting or disabling a provider (`FR-PROV-003`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeleteProviderOutcome {
    Deleted,
    Disabled,
}

/// Result of testing connectivity to a provider (`FR-PROV-004`, `AC-013`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionTestResult {
    pub provider_id: Uuid,
    pub success: bool,
    pub status: ProviderHealthStatus,
    pub latency_ms: u64,
    pub error_code: Option<ErrorCode>,
    pub message: String,
    pub checked_at: DateTime<Utc>,
}

/// Single model candidate returned by upstream live model discovery (`v1.1.0`).
///
/// Discovered models never fabricate unverified capabilities; callers inspect and confirm
/// capabilities before registering them (`FR-MOD-002`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredModel {
    pub model_identifier: String,
    pub display_name: String,
    #[serde(default)]
    pub context_window: Option<i64>,
    #[serde(default)]
    pub owned_by: Option<String>,
    #[serde(default)]
    pub already_registered: bool,
}

/// Result of live upstream model discovery for a provider (`POST /api/admin/providers/{id}/discover-models`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelDiscoveryResult {
    pub provider_id: Uuid,
    pub provider_type: ProviderType,
    pub discovered_at: DateTime<Utc>,
    pub models: Vec<DiscoveredModel>,
}

/// Event row persisted in `provider_health_events` (`FR-PROV-005`).
#[derive(Debug, Clone)]
pub struct NewProviderHealthEvent {
    pub id: Uuid,
    pub provider_id: Uuid,
    pub status: ProviderHealthStatus,
    pub latency_ms: Option<i64>,
    pub error_code: Option<String>,
    pub checked_at: DateTime<Utc>,
}

/// Runtime context supplied to provider adapters during outbound execution.
///
/// Decrypted credentials are only constructed inside `neuroute-providers` (NR-SRS-001 Section 14.1).
#[derive(Debug, Clone)]
pub struct ProviderCallContext {
    pub request_id: RequestId,
    pub provider_id: Uuid,
    pub provider_slug: String,
    pub base_url: String,
    pub auth_type: AuthType,
    pub timeout_ms: u64,
    pub credential: Option<SecretString>,
}

/// Storage abstraction for providers, encrypted credentials, and health events.
#[async_trait]
pub trait ProviderRepository: Send + Sync + fmt::Debug {
    async fn create_with_credential(
        &self,
        provider: &NewProviderRecord,
        credential: Option<&NewEncryptedCredential>,
    ) -> Result<ProviderView, CoreError>;

    async fn get_by_id(&self, id: Uuid) -> Result<Option<ProviderView>, CoreError>;

    async fn list(&self) -> Result<Vec<ProviderView>, CoreError>;

    async fn update_with_optional_credential(
        &self,
        id: Uuid,
        patch: &ProviderPatch,
        credential: Option<&NewEncryptedCredential>,
    ) -> Result<ProviderView, CoreError>;

    /// Deletes a provider if unreferenced, or disables it when `disable_only` is true or
    /// historical records exist (FR-PROV-003).
    async fn delete_or_disable(
        &self,
        id: Uuid,
        disable_only: bool,
    ) -> Result<DeleteProviderOutcome, CoreError>;

    async fn get_active_credential(
        &self,
        provider_id: Uuid,
    ) -> Result<Option<EncryptedCredential>, CoreError>;

    async fn record_health_event(&self, event: &NewProviderHealthEvent) -> Result<(), CoreError>;
}
