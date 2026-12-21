use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{Duration, Utc};
use neuroute_core::audit::{AuditLogEntry, AuditLogFilter, AuditLogRepository, AuditLogView};
use neuroute_core::auth::{
    ApiKeyFilter, ApiKeyRepository, ApiKeyView, AuthPrincipal, AuthRepository, AuthScheme,
    AuthenticatedApiKey, CreateApiKeyCommand, CreateOrganizationCommand, CreateProjectCommand,
    CreateUserCommand, CreatedApiKey, FirstRunSetupCommand, LoginCommand, LoginResult,
    OrganizationMemberView, OrganizationView, Permission, ProjectView, RateLimitDecision, Role,
    SetupStatus, UpsertOrganizationMemberCommand, UserView,
};
use neuroute_core::error::CoreError;
use neuroute_core::routing::DEFAULT_PROJECT_ID;
use neuroute_core::services::{
    ApiKeyAdminService, AuditLogAdminService, AuthGatewayService, IdentityAdminService,
};
use neuroute_core::types::SecretString;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::api_keys::{
    constant_time_eq_str, generate_csrf_token, generate_prefixed_secret, generate_virtual_api_key,
    hash_secret_token, validate_and_normalize_scopes, verify_api_key_record, SESSION_TOKEN_PREFIX,
};
use crate::audit::sanitize_audit_metadata;
use crate::passwords::{hash_password, verify_password};
use crate::rate_limit::RateLimiter;
use crate::rbac::{authorize, permissions_for_role};

/// Runtime settings for [`AuthService`].
#[derive(Debug, Clone)]
pub struct AuthServiceConfig {
    pub bootstrap_token: Option<SecretString>,
    /// Permitted ONLY in local development when `bootstrap_token` is not configured.
    pub allow_unauthenticated_dev_admin: bool,
    pub default_api_key_rpm: u32,
    pub login_rate_limit_rpm: u32,
    pub session_ttl_hours: u64,
}

/// Concrete Phase 4 authentication, RBAC, Virtual API Key, rate-limit, and audit service.
#[derive(Debug, Clone)]
pub struct AuthService {
    auth_repo: Arc<dyn AuthRepository>,
    api_key_repo: Arc<dyn ApiKeyRepository>,
    audit_repo: Arc<dyn AuditLogRepository>,
    rate_limiter: Arc<RateLimiter>,
    config: AuthServiceConfig,
    live_default_api_key_rpm: Arc<AtomicU32>,
    live_login_rate_limit_rpm: Arc<AtomicU32>,
}

impl AuthService {
    #[must_use]
    pub fn new(
        auth_repo: Arc<dyn AuthRepository>,
        api_key_repo: Arc<dyn ApiKeyRepository>,
        audit_repo: Arc<dyn AuditLogRepository>,
        rate_limiter: Arc<RateLimiter>,
        config: AuthServiceConfig,
    ) -> Self {
        let live_default_api_key_rpm = Arc::new(AtomicU32::new(config.default_api_key_rpm.max(1)));
        let live_login_rate_limit_rpm =
            Arc::new(AtomicU32::new(config.login_rate_limit_rpm.max(1)));
        Self {
            auth_repo,
            api_key_repo,
            audit_repo,
            rate_limiter,
            config,
            live_default_api_key_rpm,
            live_login_rate_limit_rpm,
        }
    }

    /// Hot-reloads default API key and login RPM limits live without restarting (`v1.1.0`).
    pub fn update_rate_limits(&self, default_api_key_rpm: u32, login_rate_limit_rpm: u32) {
        self.live_default_api_key_rpm
            .store(default_api_key_rpm.max(1), Ordering::Release);
        self.live_login_rate_limit_rpm
            .store(login_rate_limit_rpm.max(1), Ordering::Release);
    }

    async fn resolve_session_principal(
        &self,
        raw_session_token: &str,
        scheme: AuthScheme,
        csrf_header: Option<&str>,
        is_mutating: bool,
        ip_address: Option<String>,
    ) -> Result<AuthPrincipal, CoreError> {
        let token_hash = hash_secret_token(raw_session_token);
        let session = self
            .auth_repo
            .find_session_by_hash(&token_hash)
            .await?
            .ok_or_else(|| CoreError::Unauthorized("Invalid or expired session.".to_owned()))?;

        if !constant_time_eq_str(&token_hash, &session.token_hash) {
            return Err(CoreError::Unauthorized(
                "Invalid or expired session.".to_owned(),
            ));
        }

        if session.revoked_at.is_some() || session.expires_at <= Utc::now() {
            return Err(CoreError::Unauthorized(
                "Session has expired or been revoked.".to_owned(),
            ));
        }

        if scheme == AuthScheme::SessionCookie && is_mutating {
            let valid_csrf = csrf_header
                .map(str::trim)
                .is_some_and(|hdr| constant_time_eq_str(hdr, &session.csrf_token));
            if !valid_csrf {
                return Err(CoreError::Forbidden(
                    "Missing or invalid X-CSRF-Token header.".to_owned(),
                ));
            }
        }

        let user = self
            .auth_repo
            .get_user_by_id(session.user_id)
            .await?
            .ok_or_else(|| CoreError::Unauthorized("Session user no longer exists.".to_owned()))?;

        if !user.status.eq_ignore_ascii_case("active") {
            return Err(CoreError::Forbidden(
                "User account is not active.".to_owned(),
            ));
        }

        let (role, organization_id) = if user.is_system_admin {
            (Role::SystemAdmin, session.organization_id)
        } else if let Some(org_id) = session.organization_id {
            let membership = self
                .auth_repo
                .get_membership(org_id, user.id)
                .await?
                .ok_or_else(|| {
                    CoreError::Forbidden(
                        "User is no longer a member of the session organization.".to_owned(),
                    )
                })?;
            (membership.role, Some(org_id))
        } else {
            return Err(CoreError::Forbidden(
                "No organization role is assigned to this session.".to_owned(),
            ));
        };

        Ok(AuthPrincipal {
            scheme,
            role,
            actor_user_id: Some(user.id),
            actor_email: Some(user.email),
            organization_id,
            project_id: None,
            api_key_id: None,
            session_id: Some(session.id),
            csrf_token: (scheme == AuthScheme::SessionCookie).then_some(session.csrf_token),
            scopes: vec![],
            ip_address,
        })
    }

    /// Idempotently seeds an initial `SystemAdmin` account at server startup if not already
    /// present in PostgreSQL (never logs plaintext password; `NFR-SEC-010`).
    ///
    /// # Errors
    /// Returns [`CoreError`] if password hashing or database persistence fails.
    pub async fn ensure_bootstrap_admin(
        &self,
        email: &str,
        password: &SecretString,
    ) -> Result<bool, CoreError> {
        let normalized = email.trim().to_ascii_lowercase();
        if self
            .auth_repo
            .find_user_by_email(&normalized)
            .await?
            .is_some()
        {
            return Ok(false);
        }
        let pw_hash = hash_password(password.expose_secret())?;
        let user_id = Uuid::new_v4();
        let _ = self
            .auth_repo
            .create_user(user_id, &normalized, &pw_hash, "System Administrator", true)
            .await?;
        Ok(true)
    }

    async fn write_audit_entry(&self, entry: AuditLogEntry) {
        if let Err(err) = self.audit_repo.append_audit_log(&entry).await {
            tracing::warn!(
                action = %entry.action,
                resource_type = %entry.resource_type,
                error = %err,
                "failed to persist audit log entry"
            );
        }
    }
}

fn validate_slug(slug: &str, field: &str) -> Result<(), CoreError> {
    let trimmed = slug.trim();
    let valid = !trimmed.is_empty()
        && trimmed.len() <= 150
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if !valid {
        return Err(CoreError::InvalidRequest(format!(
            "Invalid {field} '{trimmed}': expected 1..=150 lowercase ASCII letters, digits, '-' or '_'."
        )));
    }
    Ok(())
}

#[async_trait]
impl AuthGatewayService for AuthService {
    async fn authenticate_api_key(&self, raw_key: &str) -> Result<AuthenticatedApiKey, CoreError> {
        let trimmed = raw_key.trim();
        if trimmed.is_empty() {
            return Err(CoreError::Unauthorized("API key is required.".to_owned()));
        }

        let key_hash = hash_secret_token(trimmed);
        let record = self
            .api_key_repo
            .find_by_hash(&key_hash)
            .await?
            .ok_or_else(|| CoreError::Unauthorized("Invalid API key.".to_owned()))?;

        let authenticated = verify_api_key_record(trimmed, &record, Utc::now())?;

        // Best-effort update of last_used_at without failing the authenticated request.
        if let Err(err) = self
            .api_key_repo
            .touch_last_used(authenticated.api_key_id, Utc::now())
            .await
        {
            tracing::warn!(
                api_key_id = %authenticated.api_key_id,
                error = %err,
                "failed to update api_key last_used_at"
            );
        }

        Ok(authenticated)
    }

    fn check_api_key_rate_limit(
        &self,
        api_key_id: Uuid,
        rpm_override: Option<u32>,
    ) -> RateLimitDecision {
        let default_rpm = self.live_default_api_key_rpm.load(Ordering::Acquire);
        let limit = rpm_override.unwrap_or(default_rpm);
        let bucket = format!("api_key:{api_key_id}");
        self.rate_limiter.check_and_consume(&bucket, limit)
    }

    async fn authenticate_admin_request(
        &self,
        bearer_token: Option<&str>,
        session_cookie: Option<&str>,
        csrf_header: Option<&str>,
        is_mutating: bool,
        require_explicit_credential: bool,
        ip_address: Option<String>,
    ) -> Result<AuthPrincipal, CoreError> {
        if let Some(token) = bearer_token.map(str::trim).filter(|t| !t.is_empty()) {
            if let Some(expected) = &self.config.bootstrap_token {
                if constant_time_eq_str(token, expected.expose_secret()) {
                    return Ok(AuthPrincipal {
                        scheme: AuthScheme::BootstrapToken,
                        role: Role::SystemAdmin,
                        actor_user_id: None,
                        actor_email: None,
                        organization_id: None,
                        project_id: None,
                        api_key_id: None,
                        session_id: None,
                        csrf_token: None,
                        scopes: vec!["*".to_owned()],
                        ip_address,
                    });
                }
            }

            if token.starts_with(SESSION_TOKEN_PREFIX) {
                return self
                    .resolve_session_principal(
                        token,
                        AuthScheme::SessionBearer,
                        None,
                        is_mutating,
                        ip_address,
                    )
                    .await;
            }

            // Explicit invalid bearer credential is NEVER allowed to fall back to dev mode.
            return Err(CoreError::Unauthorized(
                "Valid administrator credentials are required.".to_owned(),
            ));
        }

        if let Some(cookie) = session_cookie.map(str::trim).filter(|c| !c.is_empty()) {
            return self
                .resolve_session_principal(
                    cookie,
                    AuthScheme::SessionCookie,
                    csrf_header,
                    is_mutating,
                    ip_address,
                )
                .await;
        }

        if !require_explicit_credential
            && self.config.allow_unauthenticated_dev_admin
            && self.config.bootstrap_token.is_none()
        {
            return Ok(AuthPrincipal {
                scheme: AuthScheme::DevUnauthenticated,
                role: Role::SystemAdmin,
                actor_user_id: None,
                actor_email: None,
                organization_id: None,
                project_id: None,
                api_key_id: None,
                session_id: None,
                csrf_token: None,
                scopes: vec!["*".to_owned()],
                ip_address,
            });
        }

        Err(CoreError::Unauthorized(
            "Valid administrator credentials are required.".to_owned(),
        ))
    }

    fn authorize(
        &self,
        principal: &AuthPrincipal,
        permission: Permission,
        target_org_id: Option<Uuid>,
    ) -> Result<(), CoreError> {
        authorize(principal, permission, target_org_id)
    }

    async fn login(
        &self,
        command: LoginCommand,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> Result<LoginResult, CoreError> {
        let email = command.email.trim().to_ascii_lowercase();
        if email.is_empty() || !email.contains('@') || command.password.is_empty() {
            return Err(CoreError::InvalidRequest(
                "Valid email and password are required.".to_owned(),
            ));
        }

        // Brute-force login rate limiting by IP and email (NFR-SEC-011).
        let login_rpm = self.live_login_rate_limit_rpm.load(Ordering::Acquire);
        let email_bucket = format!("login:email:{email}");
        let email_limit = self
            .rate_limiter
            .check_and_consume(&email_bucket, login_rpm);
        if !email_limit.allowed {
            return Err(CoreError::RateLimited(
                "Too many login attempts. Please try again later.".to_owned(),
            ));
        }
        if let Some(ref ip) = ip_address {
            let ip_bucket = format!("login:ip:{ip}");
            let ip_limit = self.rate_limiter.check_and_consume(&ip_bucket, login_rpm);
            if !ip_limit.allowed {
                return Err(CoreError::RateLimited(
                    "Too many login attempts from this address. Please try again later.".to_owned(),
                ));
            }
        }

        let user_opt = self.auth_repo.find_user_by_email(&email).await?;
        let Some(user_record) = user_opt else {
            self.write_audit_entry(AuditLogEntry {
                id: Uuid::new_v4(),
                actor_user_id: None,
                organization_id: None,
                action: "auth.login.failed".to_owned(),
                resource_type: "session".to_owned(),
                resource_id: None,
                metadata: sanitize_audit_metadata(json!({ "reason": "invalid_credentials" })),
                ip_address,
                created_at: Utc::now(),
            })
            .await;
            return Err(CoreError::Unauthorized(
                "Invalid email or password.".to_owned(),
            ));
        };

        if !verify_password(&command.password, user_record.password_hash.expose_secret()) {
            self.write_audit_entry(AuditLogEntry {
                id: Uuid::new_v4(),
                actor_user_id: Some(user_record.view.id),
                organization_id: None,
                action: "auth.login.failed".to_owned(),
                resource_type: "session".to_owned(),
                resource_id: None,
                metadata: sanitize_audit_metadata(json!({ "reason": "invalid_credentials" })),
                ip_address,
                created_at: Utc::now(),
            })
            .await;
            return Err(CoreError::Unauthorized(
                "Invalid email or password.".to_owned(),
            ));
        }

        if !user_record.view.status.eq_ignore_ascii_case("active") {
            return Err(CoreError::Forbidden("User account is disabled.".to_owned()));
        }

        let memberships = self
            .auth_repo
            .list_user_memberships(user_record.view.id)
            .await?;

        let (role, active_org_id) = if user_record.view.is_system_admin {
            let org = command
                .organization_id
                .or_else(|| memberships.first().map(|m| m.organization_id));
            (Role::SystemAdmin, org)
        } else if let Some(requested_org) = command.organization_id {
            let matched = memberships
                .iter()
                .find(|m| m.organization_id == requested_org)
                .ok_or_else(|| {
                    CoreError::Forbidden(
                        "User does not belong to the requested organization.".to_owned(),
                    )
                })?;
            (matched.role, Some(matched.organization_id))
        } else if let Some(first) = memberships.first() {
            (first.role, Some(first.organization_id))
        } else {
            return Err(CoreError::Forbidden(
                "User does not belong to any organization.".to_owned(),
            ));
        };

        let (raw_token, _prefix, token_hash) = generate_prefixed_secret(SESSION_TOKEN_PREFIX)?;
        let csrf_token = generate_csrf_token()?;
        let session_id = Uuid::new_v4();
        let ttl_hours = i64::try_from(self.config.session_ttl_hours).unwrap_or(24);
        let expires_at = Utc::now() + Duration::hours(ttl_hours);

        self.auth_repo
            .create_session(
                session_id,
                user_record.view.id,
                active_org_id,
                &token_hash,
                &csrf_token,
                ip_address.as_deref(),
                user_agent.as_deref(),
                expires_at,
            )
            .await?;

        self.write_audit_entry(AuditLogEntry {
            id: Uuid::new_v4(),
            actor_user_id: Some(user_record.view.id),
            organization_id: active_org_id,
            action: "auth.login.succeeded".to_owned(),
            resource_type: "session".to_owned(),
            resource_id: Some(session_id),
            metadata: sanitize_audit_metadata(json!({ "role": role.as_str() })),
            ip_address,
            created_at: Utc::now(),
        })
        .await;

        Ok(LoginResult {
            session_id,
            session_token: raw_token,
            csrf_token,
            expires_at,
            user: user_record.view,
            role,
            active_organization_id: active_org_id,
            memberships,
        })
    }

    async fn logout(&self, principal: &AuthPrincipal) -> Result<(), CoreError> {
        if let Some(session_id) = principal.session_id {
            self.auth_repo.revoke_session(session_id).await?;
            self.write_audit_entry(AuditLogEntry {
                id: Uuid::new_v4(),
                actor_user_id: principal.actor_user_id,
                organization_id: principal.organization_id,
                action: "auth.logout".to_owned(),
                resource_type: "session".to_owned(),
                resource_id: Some(session_id),
                metadata: json!({}),
                ip_address: principal.ip_address.clone(),
                created_at: Utc::now(),
            })
            .await;
        }
        Ok(())
    }

    fn permissions_for(&self, principal: &AuthPrincipal) -> Vec<&'static str> {
        permissions_for_role(principal.role)
    }

    async fn setup_status(&self) -> Result<SetupStatus, CoreError> {
        let count = self.auth_repo.count_users().await?;
        Ok(SetupStatus {
            setup_required: count == 0,
        })
    }

    async fn complete_first_run_setup(
        &self,
        command: FirstRunSetupCommand,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> Result<LoginResult, CoreError> {
        let login_rpm = self.live_login_rate_limit_rpm.load(Ordering::Acquire);
        if let Some(ref ip) = ip_address {
            let ip_bucket = format!("setup:ip:{ip}");
            let ip_limit = self.rate_limiter.check_and_consume(&ip_bucket, login_rpm);
            if !ip_limit.allowed {
                return Err(CoreError::RateLimited(
                    "Too many setup attempts from this address. Please try again later.".to_owned(),
                ));
            }
        }

        let email = command.email.trim().to_ascii_lowercase();
        if email.is_empty() || !email.contains('@') || email.len() > 255 {
            return Err(CoreError::InvalidRequest(
                "A valid administrator email address is required.".to_owned(),
            ));
        }
        if command.password.len() < 8 {
            return Err(CoreError::InvalidRequest(
                "Administrator password must be at least 8 characters long.".to_owned(),
            ));
        }
        let display_name = command.display_name.trim();
        if display_name.is_empty() || display_name.len() > 150 {
            return Err(CoreError::InvalidRequest(
                "Display name must be between 1 and 150 characters.".to_owned(),
            ));
        }
        if let Some(ref org_name) = command.organization_name {
            if org_name.trim().len() > 150 {
                return Err(CoreError::InvalidRequest(
                    "Organization name must be 150 characters or fewer.".to_owned(),
                ));
            }
        }

        let pw_hash = hash_password(&command.password)?;
        let user_id = Uuid::new_v4();
        let user = self
            .auth_repo
            .bootstrap_first_admin_user(
                user_id,
                &email,
                &pw_hash,
                display_name,
                command.organization_name.as_deref(),
            )
            .await?;

        let memberships = self.auth_repo.list_user_memberships(user.id).await?;
        let active_org_id = memberships.first().map(|m| m.organization_id);

        let (raw_token, _prefix, token_hash) = generate_prefixed_secret(SESSION_TOKEN_PREFIX)?;
        let csrf_token = generate_csrf_token()?;
        let session_id = Uuid::new_v4();
        let ttl_hours = i64::try_from(self.config.session_ttl_hours).unwrap_or(24);
        let expires_at = Utc::now() + Duration::hours(ttl_hours);

        self.auth_repo
            .create_session(
                session_id,
                user.id,
                active_org_id,
                &token_hash,
                &csrf_token,
                ip_address.as_deref(),
                user_agent.as_deref(),
                expires_at,
            )
            .await?;

        self.write_audit_entry(AuditLogEntry {
            id: Uuid::new_v4(),
            actor_user_id: Some(user.id),
            organization_id: active_org_id,
            action: "auth.first_run_setup".to_owned(),
            resource_type: "user".to_owned(),
            resource_id: Some(user.id),
            metadata: sanitize_audit_metadata(json!({
                "email": user.email,
                "role": Role::SystemAdmin.as_str(),
            })),
            ip_address,
            created_at: Utc::now(),
        })
        .await;

        Ok(LoginResult {
            session_id,
            session_token: raw_token,
            csrf_token,
            expires_at,
            user,
            role: Role::SystemAdmin,
            active_organization_id: active_org_id,
            memberships,
        })
    }
}

#[async_trait]
impl ApiKeyAdminService for AuthService {
    async fn list_api_keys(&self, filter: &ApiKeyFilter) -> Result<Vec<ApiKeyView>, CoreError> {
        self.api_key_repo.list_api_keys(filter).await
    }

    async fn get_api_key(&self, id: Uuid) -> Result<Option<ApiKeyView>, CoreError> {
        self.api_key_repo.get_api_key_by_id(id).await
    }

    async fn create_api_key(
        &self,
        command: CreateApiKeyCommand,
    ) -> Result<CreatedApiKey, CoreError> {
        if command.name.trim().is_empty() || command.name.len() > 150 {
            return Err(CoreError::InvalidRequest(
                "API key name must be between 1 and 150 characters.".to_owned(),
            ));
        }

        if let Some(exp) = command.expires_at {
            if exp <= Utc::now() {
                return Err(CoreError::InvalidRequest(
                    "API key expires_at must be in the future.".to_owned(),
                ));
            }
        }

        let scopes = validate_and_normalize_scopes(&command.scopes)?;
        let project_id = command.project_id.unwrap_or(DEFAULT_PROJECT_ID);
        let (raw_key, key_prefix, key_hash) = generate_virtual_api_key()?;

        let api_key = self
            .api_key_repo
            .create_api_key(
                Uuid::new_v4(),
                project_id,
                &command.name,
                &key_prefix,
                &key_hash,
                &scopes,
                command.expires_at,
            )
            .await?;

        Ok(CreatedApiKey { api_key, raw_key })
    }

    async fn revoke_api_key(&self, id: Uuid) -> Result<ApiKeyView, CoreError> {
        self.api_key_repo.revoke_api_key(id).await
    }
}

#[async_trait]
impl AuditLogAdminService for AuthService {
    async fn record_audit(
        &self,
        principal: &AuthPrincipal,
        organization_id: Option<Uuid>,
        action: &str,
        resource_type: &str,
        resource_id: Option<Uuid>,
        metadata: Value,
    ) {
        let entry = AuditLogEntry {
            id: Uuid::new_v4(),
            actor_user_id: principal.actor_user_id,
            organization_id: organization_id.or(principal.organization_id),
            action: action.to_owned(),
            resource_type: resource_type.to_owned(),
            resource_id,
            metadata: sanitize_audit_metadata(metadata),
            ip_address: principal.ip_address.clone(),
            created_at: Utc::now(),
        };
        self.write_audit_entry(entry).await;
    }

    async fn list_audit_logs(
        &self,
        filter: &AuditLogFilter,
    ) -> Result<Vec<AuditLogView>, CoreError> {
        self.audit_repo.list_audit_logs(filter).await
    }
}

#[async_trait]
impl IdentityAdminService for AuthService {
    async fn list_organizations(
        &self,
        org_scope: Option<Uuid>,
    ) -> Result<Vec<OrganizationView>, CoreError> {
        self.auth_repo.list_organizations(org_scope).await
    }

    async fn create_organization(
        &self,
        command: CreateOrganizationCommand,
    ) -> Result<OrganizationView, CoreError> {
        if command.name.trim().is_empty() || command.name.len() > 150 {
            return Err(CoreError::InvalidRequest(
                "Organization name must be between 1 and 150 characters.".to_owned(),
            ));
        }
        validate_slug(&command.slug, "organization slug")?;
        self.auth_repo
            .create_organization(Uuid::new_v4(), &command.name, &command.slug)
            .await
    }

    async fn list_projects(&self, org_scope: Option<Uuid>) -> Result<Vec<ProjectView>, CoreError> {
        self.auth_repo.list_projects(org_scope).await
    }

    async fn get_project(&self, id: Uuid) -> Result<Option<ProjectView>, CoreError> {
        self.auth_repo.get_project(id).await
    }

    async fn create_project(
        &self,
        command: CreateProjectCommand,
    ) -> Result<ProjectView, CoreError> {
        if command.name.trim().is_empty() || command.name.len() > 150 {
            return Err(CoreError::InvalidRequest(
                "Project name must be between 1 and 150 characters.".to_owned(),
            ));
        }
        validate_slug(&command.slug, "project slug")?;
        self.auth_repo
            .create_project(
                Uuid::new_v4(),
                command.organization_id,
                &command.name,
                &command.slug,
            )
            .await
    }

    async fn list_users(&self, org_scope: Option<Uuid>) -> Result<Vec<UserView>, CoreError> {
        self.auth_repo.list_users(org_scope).await
    }

    async fn create_user(&self, command: CreateUserCommand) -> Result<UserView, CoreError> {
        let email = command.email.trim();
        if email.is_empty() || !email.contains('@') || email.len() > 255 {
            return Err(CoreError::InvalidRequest(
                "A valid email address is required.".to_owned(),
            ));
        }
        if command.display_name.trim().is_empty() || command.display_name.len() > 120 {
            return Err(CoreError::InvalidRequest(
                "Display name must be between 1 and 120 characters.".to_owned(),
            ));
        }

        let password_hash = hash_password(&command.password)?;
        let user_id = Uuid::new_v4();
        let created = self
            .auth_repo
            .create_user(
                user_id,
                email,
                &password_hash,
                &command.display_name,
                command.is_system_admin,
            )
            .await?;

        if let Some(org_id) = command.organization_id {
            let role = command.role.unwrap_or(Role::Viewer);
            if role == Role::SystemAdmin || role == Role::AnonymousApiClient {
                return Err(CoreError::InvalidRequest(
                    "Organization member role must be org_admin, developer, or viewer.".to_owned(),
                ));
            }
            self.auth_repo
                .upsert_organization_member(Uuid::new_v4(), org_id, user_id, role)
                .await?;
        }

        Ok(created)
    }

    async fn upsert_organization_member(
        &self,
        organization_id: Uuid,
        command: UpsertOrganizationMemberCommand,
    ) -> Result<OrganizationMemberView, CoreError> {
        if matches!(command.role, Role::SystemAdmin | Role::AnonymousApiClient) {
            return Err(CoreError::InvalidRequest(
                "Organization member role must be org_admin, developer, or viewer.".to_owned(),
            ));
        }
        self.auth_repo
            .upsert_organization_member(
                Uuid::new_v4(),
                organization_id,
                command.user_id,
                command.role,
            )
            .await
    }
}
