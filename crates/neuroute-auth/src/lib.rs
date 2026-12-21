pub mod api_keys;
pub mod audit;
pub mod passwords;
pub mod rate_limit;
pub mod rbac;
pub mod service;

pub use api_keys::{
    constant_time_eq_str, generate_csrf_token, generate_virtual_api_key, hash_secret_token,
    parse_scope_constraints, validate_and_normalize_scopes, verify_api_key_record,
    SESSION_TOKEN_PREFIX, VIRTUAL_API_KEY_PREFIX,
};
pub use audit::sanitize_audit_metadata;
pub use passwords::{hash_password, verify_password};
pub use rate_limit::{Clock, MockClock, RateLimiter, SystemClock};
pub use rbac::{authorize, has_permission, permissions_for_role};
pub use service::{AuthService, AuthServiceConfig};

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::sync::Arc;

    use chrono::{Duration, Utc};
    use neuroute_core::auth::{ApiKeyRecord, AuthPrincipal, AuthScheme, Permission, Role};
    use neuroute_core::error::ErrorCode;
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn virtual_api_key_generation_hash_only_and_lifecycle_checks() {
        let (raw, prefix, hash) = generate_virtual_api_key().unwrap();
        assert!(raw.expose_secret().starts_with("nrk_"));
        assert_eq!(prefix.len(), 12);
        assert!(raw.expose_secret().starts_with(&prefix));
        assert_eq!(hash.len(), 64);
        assert_ne!(raw.expose_secret(), hash);

        let now = Utc::now();
        let allowed_provider = Uuid::new_v4();
        let scopes = validate_and_normalize_scopes(&[
            "chat:completions".to_owned(),
            "model:gpt-4o-mini".to_owned(),
            format!("provider:{allowed_provider}"),
            "policy:cost-first".to_owned(),
            "rpm:25".to_owned(),
        ])
        .unwrap();

        let base_record = ApiKeyRecord {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            organization_id: Uuid::new_v4(),
            project_status: "active".to_owned(),
            organization_status: "active".to_owned(),
            name: "prod-key".to_owned(),
            key_prefix: prefix,
            key_hash: hash,
            scopes,
            expires_at: Some(now + Duration::hours(1)),
            revoked_at: None,
            last_used_at: None,
            created_at: now,
        };

        let authed = verify_api_key_record(raw.expose_secret(), &base_record, now).unwrap();
        assert!(authed.constraints.can_chat_completions);
        assert!(!authed.constraints.can_read_models);
        assert_eq!(
            authed.constraints.allowed_models,
            Some(vec!["gpt-4o-mini".to_owned()])
        );
        assert_eq!(
            authed.constraints.allowed_providers,
            Some(vec![allowed_provider])
        );
        assert_eq!(
            authed.constraints.default_policy_ref.as_deref(),
            Some("cost-first")
        );
        assert_eq!(authed.constraints.rpm_limit, Some(25));

        // Revoked key rejected (401)
        let mut revoked = base_record.clone();
        revoked.revoked_at = Some(now - Duration::seconds(1));
        assert_eq!(
            verify_api_key_record(raw.expose_secret(), &revoked, now)
                .unwrap_err()
                .error_code(),
            ErrorCode::Unauthorized
        );

        // Expired key rejected (401)
        let mut expired = base_record.clone();
        expired.expires_at = Some(now - Duration::seconds(1));
        assert_eq!(
            verify_api_key_record(raw.expose_secret(), &expired, now)
                .unwrap_err()
                .error_code(),
            ErrorCode::Unauthorized
        );

        // Inactive tenant rejected (403)
        let mut inactive = base_record;
        inactive.organization_status = "suspended".to_owned();
        assert_eq!(
            verify_api_key_record(raw.expose_secret(), &inactive, now)
                .unwrap_err()
                .error_code(),
            ErrorCode::Forbidden
        );
    }

    #[test]
    fn rbac_matrix_and_cross_organization_isolation_are_strict() {
        let org_a = Uuid::new_v4();
        let org_b = Uuid::new_v4();

        let sys_admin = AuthPrincipal {
            scheme: AuthScheme::BootstrapToken,
            role: Role::SystemAdmin,
            actor_user_id: None,
            actor_email: None,
            organization_id: None,
            project_id: None,
            api_key_id: None,
            session_id: None,
            csrf_token: None,
            scopes: vec![],
            ip_address: None,
        };
        assert!(authorize(&sys_admin, Permission::ProvidersWrite, Some(org_b)).is_ok());

        let org_admin_a = AuthPrincipal {
            scheme: AuthScheme::SessionCookie,
            role: Role::OrganizationAdmin,
            actor_user_id: Some(Uuid::new_v4()),
            actor_email: Some("admin@org-a.test".to_owned()),
            organization_id: Some(org_a),
            project_id: None,
            api_key_id: None,
            session_id: Some(Uuid::new_v4()),
            csrf_token: Some("csrf-test".to_owned()),
            scopes: vec![],
            ip_address: None,
        };
        assert!(authorize(&org_admin_a, Permission::ApiKeysWrite, Some(org_a)).is_ok());
        assert!(authorize(&org_admin_a, Permission::AuditLogsRead, Some(org_a)).is_ok());
        // Cross-org access MUST be forbidden
        assert_eq!(
            authorize(&org_admin_a, Permission::ApiKeysRead, Some(org_b))
                .unwrap_err()
                .error_code(),
            ErrorCode::Forbidden
        );
        // Global provider mutation reserved for SystemAdmin
        assert_eq!(
            authorize(&org_admin_a, Permission::ProvidersWrite, None)
                .unwrap_err()
                .error_code(),
            ErrorCode::Forbidden
        );

        let dev_a = AuthPrincipal {
            role: Role::Developer,
            ..org_admin_a.clone()
        };
        assert!(authorize(&dev_a, Permission::RoutingPoliciesWrite, Some(org_a)).is_ok());
        assert!(authorize(&dev_a, Permission::ApiKeysWrite, Some(org_a)).is_ok());
        assert_eq!(
            authorize(&dev_a, Permission::AuditLogsRead, Some(org_a))
                .unwrap_err()
                .error_code(),
            ErrorCode::Forbidden
        );

        let viewer_a = AuthPrincipal {
            role: Role::Viewer,
            ..org_admin_a
        };
        assert!(authorize(&viewer_a, Permission::UsageRead, Some(org_a)).is_ok());
        assert_eq!(
            authorize(&viewer_a, Permission::ApiKeysWrite, Some(org_a))
                .unwrap_err()
                .error_code(),
            ErrorCode::Forbidden
        );

        let anon = AuthPrincipal::anonymous(None);
        assert_eq!(
            authorize(&anon, Permission::ModelsRead, None)
                .unwrap_err()
                .error_code(),
            ErrorCode::Forbidden
        );
    }

    #[test]
    fn argon2id_password_hashing_and_verification() {
        assert!(hash_password("short").is_err());
        let hash = hash_password("correct-horse-battery-staple").unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert!(verify_password("correct-horse-battery-staple", &hash));
        assert!(!verify_password("wrong-password", &hash));
    }

    #[test]
    fn rate_limiter_enforces_limit_and_resets_next_window() {
        let clock = Arc::new(MockClock::new(1_000));
        let limiter = RateLimiter::new(clock.clone());

        let d1 = limiter.check_and_consume("api_key:test", 2);
        assert!(d1.allowed);
        assert_eq!(d1.remaining, 1);

        let d2 = limiter.check_and_consume("api_key:test", 2);
        assert!(d2.allowed);
        assert_eq!(d2.remaining, 0);

        let d3 = limiter.check_and_consume("api_key:test", 2);
        assert!(!d3.allowed);
        assert_eq!(d3.remaining, 0);

        // Advance into the next 60s window
        clock.advance(60);
        let d4 = limiter.check_and_consume("api_key:test", 2);
        assert!(d4.allowed);
        assert_eq!(d4.remaining, 1);
    }

    #[test]
    fn audit_metadata_sanitizer_redacts_secrets_and_prompts() {
        let raw = json!({
            "name": "openai-primary",
            "api_key": "sk-secret-provider-key",
            "nested": {
                "password": "my-password",
                "raw_key": "nrk_0123456789abcdef",
                "prompt": "super private user message",
                "note": "nrk_leaked_in_plain_field"
            },
            "safe_count": 3
        });

        let sanitized = sanitize_audit_metadata(raw);
        let serialized = sanitized.to_string();
        assert!(!serialized.contains("sk-secret-provider-key"));
        assert!(!serialized.contains("my-password"));
        assert!(!serialized.contains("nrk_0123456789abcdef"));
        assert!(!serialized.contains("super private user message"));
        assert!(!serialized.contains("nrk_leaked_in_plain_field"));
        assert_eq!(sanitized["name"], "openai-primary");
        assert_eq!(sanitized["safe_count"], 3);
    }
}
