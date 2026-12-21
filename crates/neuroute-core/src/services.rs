use std::fmt::Debug;

use async_trait::async_trait;
use serde_json::Value;
use uuid::Uuid;

use crate::audit::{AuditLogFilter, AuditLogView};
use crate::auth::{
    ApiKeyFilter, ApiKeyView, AuthPrincipal, AuthenticatedApiKey, CreateApiKeyCommand,
    CreateOrganizationCommand, CreateProjectCommand, CreateUserCommand, CreatedApiKey,
    FirstRunSetupCommand, LoginCommand, LoginResult, OrganizationMemberView, OrganizationView,
    Permission, ProjectView, RateLimitDecision, SetupStatus, UpsertOrganizationMemberCommand,
    UserView,
};
use crate::chat::{ChatCompletionRequest, RoutedChatResponse, RoutedChatStream};
use crate::error::CoreError;
use crate::model::{
    BatchRegisterModelsCommand, BatchRegisterModelsResult, ModelFilter, ModelView,
    RegisterModelCommand, UpdateModelCommand,
};
use crate::provider::{
    ConnectionTestResult, CreateProviderCommand, DeleteProviderOutcome, ModelDiscoveryResult,
    ProviderView, UpdateProviderCommand,
};
use crate::routing::{
    CreateRoutingPolicyCommand, RequestRoutingOptions, RoutingPolicyView,
    UpdateRoutingPolicyCommand,
};
use crate::settings::{RuntimeSettings, UpdateRuntimeSettingsCommand};
use crate::types::RequestId;
use crate::usage::{
    MonitoringSnapshot, RequestLogFilter, RequestLogView, UsageFilter, UsageReport,
};

/// Administrative service trait for Provider Management (`FR-PROV-001`..`005`, `AC-012`, `AC-013`).
#[async_trait]
pub trait ProviderAdminService: Send + Sync + Debug {
    async fn list_providers(&self) -> Result<Vec<ProviderView>, CoreError>;

    async fn get_provider(&self, id: Uuid) -> Result<ProviderView, CoreError>;

    async fn create_provider(
        &self,
        command: CreateProviderCommand,
    ) -> Result<ProviderView, CoreError>;

    async fn update_provider(
        &self,
        id: Uuid,
        command: UpdateProviderCommand,
    ) -> Result<ProviderView, CoreError>;

    async fn delete_provider(
        &self,
        id: Uuid,
        disable_only: bool,
    ) -> Result<DeleteProviderOutcome, CoreError>;

    async fn test_provider_connection(
        &self,
        id: Uuid,
        request_id: &RequestId,
    ) -> Result<ConnectionTestResult, CoreError>;

    /// Discovers live upstream models for a configured provider via its SSRF-safe adapter (`v1.1.0`).
    async fn discover_provider_models(
        &self,
        id: Uuid,
        request_id: &RequestId,
    ) -> Result<ModelDiscoveryResult, CoreError>;
}

/// Administrative service trait for Model Registry management (`FR-MOD-001`..`004`, `AC-014`).
#[async_trait]
pub trait ModelAdminService: Send + Sync + Debug {
    async fn list_models(&self, filter: &ModelFilter) -> Result<Vec<ModelView>, CoreError>;

    async fn register_model(&self, command: RegisterModelCommand) -> Result<ModelView, CoreError>;

    async fn batch_register_models(
        &self,
        command: BatchRegisterModelsCommand,
    ) -> Result<BatchRegisterModelsResult, CoreError>;

    async fn update_model(
        &self,
        id: Uuid,
        command: UpdateModelCommand,
    ) -> Result<ModelView, CoreError>;
}

/// Administrative service trait for Routing Policy management (`NR-SRS-001 §8.3`, `AC-018`).
#[async_trait]
pub trait RoutingPolicyAdminService: Send + Sync + Debug {
    async fn list_policies(
        &self,
        org_scope: Option<Uuid>,
    ) -> Result<Vec<RoutingPolicyView>, CoreError>;

    async fn get_policy(&self, id: Uuid) -> Result<Option<RoutingPolicyView>, CoreError>;

    async fn create_policy(
        &self,
        command: CreateRoutingPolicyCommand,
    ) -> Result<RoutingPolicyView, CoreError>;

    async fn update_policy(
        &self,
        id: Uuid,
        command: UpdateRoutingPolicyCommand,
    ) -> Result<RoutingPolicyView, CoreError>;
}

/// Public gateway execution trait consumed by `/v1/models` and `/v1/chat/completions`.
#[async_trait]
pub trait ChatGatewayService: Send + Sync + Debug {
    async fn list_public_models(&self) -> Result<Vec<ModelView>, CoreError>;

    async fn chat_completion(
        &self,
        request_id: &RequestId,
        request: ChatCompletionRequest,
        routing: RequestRoutingOptions,
    ) -> Result<RoutedChatResponse, CoreError>;

    async fn chat_completion_stream(
        &self,
        request_id: &RequestId,
        request: ChatCompletionRequest,
        routing: RequestRoutingOptions,
    ) -> Result<RoutedChatStream, CoreError>;
}

/// Authentication, backend RBAC, session management, and rate-limiting service (`AC-023`..`AC-026`).
#[async_trait]
pub trait AuthGatewayService: Send + Sync + Debug {
    /// Authenticates a Virtual API Key presented on `/v1/*` and verifies active status,
    /// expiration, revocation, and tenant status (`FR-AUTH-002`, `AC-024`).
    async fn authenticate_api_key(&self, raw_key: &str) -> Result<AuthenticatedApiKey, CoreError>;

    /// Evaluates per-API-key RPM rate limits (`FR-AUTH-006`, `AC-026`).
    fn check_api_key_rate_limit(
        &self,
        api_key_id: Uuid,
        rpm_override: Option<u32>,
    ) -> RateLimitDecision;

    /// Authenticates an administrative caller via Bootstrap Bearer Token, Session Cookie + CSRF,
    /// or Session Bearer Token (`NFR-SEC-007`, `NFR-SEC-010`).
    ///
    /// When `require_explicit_credential` is `true` (e.g. `/api/auth/me`, `/api/auth/logout`),
    /// unauthenticated development fallback is disabled so browsers cleanly detect logged-out state.
    #[allow(clippy::too_many_arguments)]
    async fn authenticate_admin_request(
        &self,
        bearer_token: Option<&str>,
        session_cookie: Option<&str>,
        csrf_header: Option<&str>,
        is_mutating: bool,
        require_explicit_credential: bool,
        ip_address: Option<String>,
    ) -> Result<AuthPrincipal, CoreError>;

    /// Enforces backend RBAC permission and strict cross-organization isolation (`AC-025`).
    fn authorize(
        &self,
        principal: &AuthPrincipal,
        permission: Permission,
        target_org_id: Option<Uuid>,
    ) -> Result<(), CoreError>;

    /// Authenticates a user with Argon2id password verification + login rate limiting (`NFR-SEC-011`).
    async fn login(
        &self,
        command: LoginCommand,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> Result<LoginResult, CoreError>;

    /// Revokes an active session (`POST /api/auth/logout`).
    async fn logout(&self, principal: &AuthPrincipal) -> Result<(), CoreError>;

    /// Lists all permissions granted to the given principal (for `/api/auth/me`).
    fn permissions_for(&self, principal: &AuthPrincipal) -> Vec<&'static str>;

    /// Returns whether the instance still requires first-run administrator setup (`GET /api/auth/setup-status`).
    async fn setup_status(&self) -> Result<SetupStatus, CoreError>;

    /// Atomically creates the initial System Administrator when zero users exist and logs them in (`POST /api/auth/setup`).
    async fn complete_first_run_setup(
        &self,
        command: FirstRunSetupCommand,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> Result<LoginResult, CoreError>;
}

/// Administrative service trait for Virtual API Key lifecycle (`POST/GET/DELETE /api/admin/api-keys`).
#[async_trait]
pub trait ApiKeyAdminService: Send + Sync + Debug {
    async fn list_api_keys(&self, filter: &ApiKeyFilter) -> Result<Vec<ApiKeyView>, CoreError>;

    async fn get_api_key(&self, id: Uuid) -> Result<Option<ApiKeyView>, CoreError>;

    async fn create_api_key(
        &self,
        command: CreateApiKeyCommand,
    ) -> Result<CreatedApiKey, CoreError>;

    async fn revoke_api_key(&self, id: Uuid) -> Result<ApiKeyView, CoreError>;
}

/// Administrative service trait for usage, request logs, & monitoring (`AC-027`, `AC-028`, `AC-035`, `AC-036`).
#[async_trait]
pub trait UsageAdminService: Send + Sync + Debug {
    async fn query_usage(&self, filter: &UsageFilter) -> Result<UsageReport, CoreError>;

    async fn export_usage_csv(&self, filter: &UsageFilter) -> Result<String, CoreError>;

    async fn list_request_logs(
        &self,
        filter: &RequestLogFilter,
    ) -> Result<Vec<RequestLogView>, CoreError>;

    async fn get_monitoring_snapshot(
        &self,
        org_scope: Option<Uuid>,
        limit: i64,
    ) -> Result<MonitoringSnapshot, CoreError>;
}

/// Administrative service trait for redacted audit trail (`GET /api/admin/audit-logs`, `AC-029`).
#[async_trait]
pub trait AuditLogAdminService: Send + Sync + Debug {
    async fn record_audit(
        &self,
        principal: &AuthPrincipal,
        organization_id: Option<Uuid>,
        action: &str,
        resource_type: &str,
        resource_id: Option<Uuid>,
        metadata: Value,
    );

    async fn list_audit_logs(
        &self,
        filter: &AuditLogFilter,
    ) -> Result<Vec<AuditLogView>, CoreError>;
}

/// Administrative service trait for multi-tenant organizations, projects, users, and memberships.
#[async_trait]
pub trait IdentityAdminService: Send + Sync + Debug {
    async fn list_organizations(
        &self,
        org_scope: Option<Uuid>,
    ) -> Result<Vec<OrganizationView>, CoreError>;

    async fn create_organization(
        &self,
        command: CreateOrganizationCommand,
    ) -> Result<OrganizationView, CoreError>;

    async fn list_projects(&self, org_scope: Option<Uuid>) -> Result<Vec<ProjectView>, CoreError>;

    async fn get_project(&self, id: Uuid) -> Result<Option<ProjectView>, CoreError>;

    async fn create_project(&self, command: CreateProjectCommand)
        -> Result<ProjectView, CoreError>;

    async fn list_users(&self, org_scope: Option<Uuid>) -> Result<Vec<UserView>, CoreError>;

    async fn create_user(&self, command: CreateUserCommand) -> Result<UserView, CoreError>;

    async fn upsert_organization_member(
        &self,
        organization_id: Uuid,
        command: UpsertOrganizationMemberCommand,
    ) -> Result<OrganizationMemberView, CoreError>;
}

/// Administrative service trait for soft-coded, hot-reloadable runtime gateway settings (`v1.1.0`).
#[async_trait]
pub trait SettingsAdminService: Send + Sync + Debug {
    /// Returns the current live runtime settings snapshot.
    fn get_live_settings(&self) -> RuntimeSettings;

    /// Persists and atomically hot-reloads runtime settings across gateway subsystems.
    async fn update_settings(
        &self,
        command: UpdateRuntimeSettingsCommand,
        actor_user_id: Option<Uuid>,
    ) -> Result<RuntimeSettings, CoreError>;
}
