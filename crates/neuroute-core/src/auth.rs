use std::fmt;
use std::str::FromStr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::CoreError;
use crate::types::SecretString;

/// Five canonical RBAC roles defined in NR-SRS-001 Section 2.3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    #[serde(alias = "system_administrator")]
    SystemAdmin,
    #[serde(
        rename = "org_admin",
        alias = "organization_admin",
        alias = "organization_administrator"
    )]
    OrganizationAdmin,
    Developer,
    Viewer,
    AnonymousApiClient,
}

impl Role {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SystemAdmin => "system_admin",
            Self::OrganizationAdmin => "org_admin",
            Self::Developer => "developer",
            Self::Viewer => "viewer",
            Self::AnonymousApiClient => "anonymous_api_client",
        }
    }

    #[must_use]
    pub const fn is_system_admin(self) -> bool {
        matches!(self, Self::SystemAdmin)
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Role {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "system_admin" | "system_administrator" => Ok(Self::SystemAdmin),
            "org_admin" | "organization_admin" | "organization_administrator" => {
                Ok(Self::OrganizationAdmin)
            }
            "developer" => Ok(Self::Developer),
            "viewer" => Ok(Self::Viewer),
            "anonymous_api_client" | "anonymous" => Ok(Self::AnonymousApiClient),
            other => Err(format!(
                "invalid role '{other}': expected one of system_admin, org_admin, developer, viewer, anonymous_api_client"
            )),
        }
    }
}

/// Fine-grained backend RBAC permissions enforced strictly in the server (`NFR-SEC-007`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    ProvidersRead,
    ProvidersWrite,
    ProvidersTest,
    ModelsRead,
    ModelsWrite,
    RoutingPoliciesRead,
    RoutingPoliciesWrite,
    ApiKeysRead,
    ApiKeysWrite,
    UsageRead,
    AuditLogsRead,
    OrganizationsRead,
    OrganizationsWrite,
    ProjectsRead,
    ProjectsWrite,
    UsersRead,
    UsersWrite,
    SettingsRead,
    SettingsWrite,
    PlaygroundUse,
}

impl Permission {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProvidersRead => "providers:read",
            Self::ProvidersWrite => "providers:write",
            Self::ProvidersTest => "providers:test",
            Self::ModelsRead => "models:read",
            Self::ModelsWrite => "models:write",
            Self::RoutingPoliciesRead => "routing_policies:read",
            Self::RoutingPoliciesWrite => "routing_policies:write",
            Self::ApiKeysRead => "api_keys:read",
            Self::ApiKeysWrite => "api_keys:write",
            Self::UsageRead => "usage:read",
            Self::AuditLogsRead => "audit_logs:read",
            Self::OrganizationsRead => "organizations:read",
            Self::OrganizationsWrite => "organizations:write",
            Self::ProjectsRead => "projects:read",
            Self::ProjectsWrite => "projects:write",
            Self::UsersRead => "users:read",
            Self::UsersWrite => "users:write",
            Self::SettingsRead => "settings:read",
            Self::SettingsWrite => "settings:write",
            Self::PlaygroundUse => "playground:use",
        }
    }
}

/// Authentication mechanism used to establish an [`AuthPrincipal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthScheme {
    BootstrapToken,
    SessionCookie,
    SessionBearer,
    VirtualApiKey,
    DevUnauthenticated,
    Anonymous,
}

/// Authenticated caller identity attached to request extensions by gateway middleware.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthPrincipal {
    pub scheme: AuthScheme,
    pub role: Role,
    pub actor_user_id: Option<Uuid>,
    pub actor_email: Option<String>,
    pub organization_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub api_key_id: Option<Uuid>,
    pub session_id: Option<Uuid>,
    pub csrf_token: Option<String>,
    pub scopes: Vec<String>,
    pub ip_address: Option<String>,
}

impl AuthPrincipal {
    /// Constructs an anonymous unauthenticated client principal (`Role::AnonymousApiClient`).
    #[must_use]
    pub fn anonymous(ip_address: Option<String>) -> Self {
        Self {
            scheme: AuthScheme::Anonymous,
            role: Role::AnonymousApiClient,
            actor_user_id: None,
            actor_email: None,
            organization_id: None,
            project_id: None,
            api_key_id: None,
            session_id: None,
            csrf_token: None,
            scopes: vec![],
            ip_address,
        }
    }

    /// Returns the organization filter that MUST be applied to list queries for non-SystemAdmin
    /// callers to guarantee strict cross-organization isolation (`NFR-SEC-007`).
    #[must_use]
    pub const fn enforced_org_scope(&self) -> Option<Uuid> {
        if self.role.is_system_admin() {
            None
        } else {
            self.organization_id
        }
    }
}

/// Parsed scope constraints extracted from a Virtual API Key's `scopes` JSONB array.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApiKeyScopeConstraints {
    pub allow_all: bool,
    pub can_chat_completions: bool,
    pub can_read_models: bool,
    pub allowed_models: Option<Vec<String>>,
    pub allowed_providers: Option<Vec<Uuid>>,
    pub default_policy_ref: Option<String>,
    pub rpm_limit: Option<u32>,
}

/// Authenticated Virtual API Key context attached to `/v1/*` requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedApiKey {
    pub api_key_id: Uuid,
    pub project_id: Uuid,
    pub organization_id: Uuid,
    pub key_prefix: String,
    pub name: String,
    pub scopes: Vec<String>,
    pub constraints: ApiKeyScopeConstraints,
}

/// Persisted Virtual API Key row (hash-only; never stores plaintext key; `NFR-SEC-003`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiKeyRecord {
    pub id: Uuid,
    pub project_id: Uuid,
    pub organization_id: Uuid,
    pub project_status: String,
    pub organization_status: String,
    pub name: String,
    pub key_prefix: String,
    pub key_hash: String,
    pub scopes: Vec<String>,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// Secret-free API view of a Virtual API Key (never contains raw key or `key_hash`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeyView {
    pub id: Uuid,
    pub project_id: Uuid,
    pub organization_id: Uuid,
    pub name: String,
    pub key_prefix: String,
    pub scopes: Vec<String>,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub active: bool,
}

/// One-time creation payload returning the raw Virtual API Key ONCE (`FR-AUTH-002`).
#[derive(Debug, Clone)]
pub struct CreatedApiKey {
    pub api_key: ApiKeyView,
    pub raw_key: SecretString,
}

/// Command to issue a new Virtual API Key (`POST /api/admin/api-keys`).
#[derive(Debug, Clone, Deserialize)]
pub struct CreateApiKeyCommand {
    #[serde(default)]
    pub project_id: Option<Uuid>,
    pub name: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
}

/// Filter for listing Virtual API Keys.
#[derive(Debug, Clone, Default)]
pub struct ApiKeyFilter {
    pub organization_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub include_revoked: bool,
}

/// Rate-limit decision returned by the rate limiter (`FR-AUTH-006`, `NFR-SEC-011`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimitDecision {
    pub allowed: bool,
    pub limit: u32,
    pub remaining: u32,
    pub reset_after_secs: u64,
}

/// Tenant organization view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizationView {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Command to create an organization.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateOrganizationCommand {
    pub name: String,
    pub slug: String,
}

/// Tenant project view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectView {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub name: String,
    pub slug: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Command to create a project inside an organization.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateProjectCommand {
    pub organization_id: Uuid,
    pub name: String,
    pub slug: String,
}

/// Secret-free user view (never exposes `password_hash`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserView {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    pub status: String,
    pub is_system_admin: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Internal user record including password hash for authentication verification only.
#[derive(Clone)]
pub struct UserRecord {
    pub view: UserView,
    pub password_hash: SecretString,
}

impl fmt::Debug for UserRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserRecord")
            .field("view", &self.view)
            .field("password_hash", &"[REDACTED]")
            .finish()
    }
}

/// Command to create a user account.
#[derive(Clone, Deserialize)]
pub struct CreateUserCommand {
    pub email: String,
    pub password: String,
    pub display_name: String,
    #[serde(default)]
    pub is_system_admin: bool,
    #[serde(default)]
    pub organization_id: Option<Uuid>,
    #[serde(default)]
    pub role: Option<Role>,
}

impl fmt::Debug for CreateUserCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreateUserCommand")
            .field("email", &self.email)
            .field("password", &"[REDACTED]")
            .field("display_name", &self.display_name)
            .field("is_system_admin", &self.is_system_admin)
            .field("organization_id", &self.organization_id)
            .field("role", &self.role)
            .finish()
    }
}

/// Organization membership view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizationMemberView {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub user_id: Uuid,
    pub role: Role,
    pub created_at: DateTime<Utc>,
}

/// Command to assign or update a user's role inside an organization.
#[derive(Debug, Clone, Deserialize)]
pub struct UpsertOrganizationMemberCommand {
    pub user_id: Uuid,
    pub role: Role,
}

/// Persisted session record (token stored hash-only; `NFR-SEC-010`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRecord {
    pub id: Uuid,
    pub user_id: Uuid,
    pub organization_id: Option<Uuid>,
    pub token_hash: String,
    pub csrf_token: String,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
    pub expires_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// Login request payload (`POST /api/auth/login`).
#[derive(Clone, Deserialize)]
pub struct LoginCommand {
    pub email: String,
    pub password: String,
    #[serde(default)]
    pub organization_id: Option<Uuid>,
}

impl fmt::Debug for LoginCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginCommand")
            .field("email", &self.email)
            .field("password", &"[REDACTED]")
            .field("organization_id", &self.organization_id)
            .finish()
    }
}

/// Login response containing session metadata and secret token/CSRF material.
#[derive(Debug, Clone)]
pub struct LoginResult {
    pub session_id: Uuid,
    pub session_token: SecretString,
    pub csrf_token: String,
    pub expires_at: DateTime<Utc>,
    pub user: UserView,
    pub role: Role,
    pub active_organization_id: Option<Uuid>,
    pub memberships: Vec<OrganizationMemberView>,
}

/// Public setup-state payload (`GET /api/auth/setup-status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupStatus {
    pub setup_required: bool,
}

/// First-run initial System Administrator creation payload (`POST /api/auth/setup`).
#[derive(Clone, Deserialize)]
pub struct FirstRunSetupCommand {
    pub email: String,
    pub password: String,
    pub display_name: String,
    #[serde(default)]
    pub organization_name: Option<String>,
    #[serde(default)]
    pub gateway_display_name: Option<String>,
}

impl fmt::Debug for FirstRunSetupCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FirstRunSetupCommand")
            .field("email", &self.email)
            .field("password", &"[REDACTED]")
            .field("display_name", &self.display_name)
            .field("organization_name", &self.organization_name)
            .field("gateway_display_name", &self.gateway_display_name)
            .finish()
    }
}

/// Storage abstraction for Virtual API Keys (`api_keys`).
#[async_trait]
pub trait ApiKeyRepository: Send + Sync + fmt::Debug {
    #[allow(clippy::too_many_arguments)]
    async fn create_api_key(
        &self,
        id: Uuid,
        project_id: Uuid,
        name: &str,
        key_prefix: &str,
        key_hash: &str,
        scopes: &[String],
        expires_at: Option<DateTime<Utc>>,
    ) -> Result<ApiKeyView, CoreError>;

    async fn find_by_hash(&self, key_hash: &str) -> Result<Option<ApiKeyRecord>, CoreError>;

    async fn get_api_key_by_id(&self, id: Uuid) -> Result<Option<ApiKeyView>, CoreError>;

    async fn list_api_keys(&self, filter: &ApiKeyFilter) -> Result<Vec<ApiKeyView>, CoreError>;

    async fn revoke_api_key(&self, id: Uuid) -> Result<ApiKeyView, CoreError>;

    async fn touch_last_used(&self, id: Uuid, used_at: DateTime<Utc>) -> Result<(), CoreError>;
}

/// Storage abstraction for users, organizations, projects, memberships, and sessions.
#[async_trait]
pub trait AuthRepository: Send + Sync + fmt::Debug {
    async fn create_organization(
        &self,
        id: Uuid,
        name: &str,
        slug: &str,
    ) -> Result<OrganizationView, CoreError>;

    async fn get_organization(&self, id: Uuid) -> Result<Option<OrganizationView>, CoreError>;

    async fn list_organizations(
        &self,
        org_scope: Option<Uuid>,
    ) -> Result<Vec<OrganizationView>, CoreError>;

    async fn create_project(
        &self,
        id: Uuid,
        organization_id: Uuid,
        name: &str,
        slug: &str,
    ) -> Result<ProjectView, CoreError>;

    async fn get_project(&self, id: Uuid) -> Result<Option<ProjectView>, CoreError>;

    async fn list_projects(&self, org_scope: Option<Uuid>) -> Result<Vec<ProjectView>, CoreError>;

    async fn create_user(
        &self,
        id: Uuid,
        email: &str,
        password_hash: &str,
        display_name: &str,
        is_system_admin: bool,
    ) -> Result<UserView, CoreError>;

    async fn find_user_by_email(&self, email: &str) -> Result<Option<UserRecord>, CoreError>;

    async fn get_user_by_id(&self, id: Uuid) -> Result<Option<UserView>, CoreError>;

    async fn list_users(&self, org_scope: Option<Uuid>) -> Result<Vec<UserView>, CoreError>;

    async fn upsert_organization_member(
        &self,
        id: Uuid,
        organization_id: Uuid,
        user_id: Uuid,
        role: Role,
    ) -> Result<OrganizationMemberView, CoreError>;

    async fn list_user_memberships(
        &self,
        user_id: Uuid,
    ) -> Result<Vec<OrganizationMemberView>, CoreError>;

    async fn get_membership(
        &self,
        organization_id: Uuid,
        user_id: Uuid,
    ) -> Result<Option<OrganizationMemberView>, CoreError>;

    #[allow(clippy::too_many_arguments)]
    async fn create_session(
        &self,
        id: Uuid,
        user_id: Uuid,
        organization_id: Option<Uuid>,
        token_hash: &str,
        csrf_token: &str,
        ip_address: Option<&str>,
        user_agent: Option<&str>,
        expires_at: DateTime<Utc>,
    ) -> Result<SessionRecord, CoreError>;

    async fn find_session_by_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<SessionRecord>, CoreError>;

    async fn revoke_session(&self, id: Uuid) -> Result<(), CoreError>;

    /// Counts total persisted users (used by atomic first-run setup detection).
    async fn count_users(&self) -> Result<i64, CoreError>;

    /// Atomically creates the very first System Administrator user ONLY when zero users exist.
    ///
    /// Returns [`CoreError::Conflict`] if any user already exists.
    async fn bootstrap_first_admin_user(
        &self,
        id: Uuid,
        email: &str,
        password_hash: &str,
        display_name: &str,
        default_org_name: Option<&str>,
    ) -> Result<UserView, CoreError>;
}
