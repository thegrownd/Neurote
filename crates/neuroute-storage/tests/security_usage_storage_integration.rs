#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::str::FromStr;
use std::time::Duration;

use chrono::Utc;
use neuroute_core::audit::{AuditLogEntry, AuditLogFilter, AuditLogRepository};
use neuroute_core::auth::{ApiKeyFilter, ApiKeyRepository, AuthRepository, Role};
use neuroute_core::model::{
    ModelCapabilities, ModelPricingInput, ModelRepository, ModelStatus, RegisterModelCommand,
    UpdateModelCommand,
};
use neuroute_core::provider::{
    AuthType, NewEncryptedCredential, NewProviderRecord, ProviderRepository, ProviderStatus,
    ProviderType,
};
use neuroute_core::usage::{
    CostStatus, RequestRecordInput, RequestStatus, UsageFilter, UsageRecordInput, UsageRepository,
    UsageStatus,
};
use neuroute_storage::{DatabasePool, PoolConfig};
use rust_decimal::Decimal;
use serde_json::json;
use sqlx::postgres::PgPoolOptions;
use url::Url;
use uuid::Uuid;

fn replace_database_in_url(base_url: &str, db_name: &str) -> String {
    let mut parsed = Url::parse(base_url).expect("valid DATABASE_URL");
    parsed.set_path(&format!("/{db_name}"));
    parsed.into()
}

#[tokio::test]
async fn security_tenants_api_keys_historical_pricing_usage_and_audit_persist() {
    let base_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => url,
        _ => {
            if std::env::var("NEUROUTE_REQUIRE_DB_TESTS").as_deref() == Ok("1") {
                panic!("NEUROUTE_REQUIRE_DB_TESTS=1 is set but DATABASE_URL is missing");
            }
            eprintln!("Skipping Phase 4 storage integration test (DATABASE_URL not set)");
            return;
        }
    };

    let admin_pool = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&base_url)
        .await
        .expect("connect admin postgres");

    let temp_db = format!("neuroute_p4_{}", Uuid::new_v4().simple());
    sqlx::query(&format!(r#"CREATE DATABASE "{temp_db}""#))
        .execute(&admin_pool)
        .await
        .expect("create temp db");

    let temp_url = replace_database_in_url(&base_url, &temp_db);
    let db = DatabasePool::connect(&temp_url, &PoolConfig::default())
        .await
        .expect("connect temp db");
    db.run_migrations().await.expect("run migrations");

    // 1. Multi-tenant organizations, projects, users, memberships, and sessions
    let org_a = db
        .create_organization(Uuid::new_v4(), "Acme Alpha", "acme-alpha")
        .await
        .expect("create org A");
    let org_b = db
        .create_organization(Uuid::new_v4(), "Beta Corp", "beta-corp")
        .await
        .expect("create org B");

    let proj_a = db
        .create_project(Uuid::new_v4(), org_a.id, "Alpha Prod", "alpha-prod")
        .await
        .expect("create project A");
    let proj_b = db
        .create_project(Uuid::new_v4(), org_b.id, "Beta Prod", "beta-prod")
        .await
        .expect("create project B");

    let user_a = db
        .create_user(
            Uuid::new_v4(),
            "alice@acme.test",
            "$argon2id$stub",
            "Alice",
            false,
        )
        .await
        .expect("create user");
    let member = db
        .upsert_organization_member(Uuid::new_v4(), org_a.id, user_a.id, Role::OrganizationAdmin)
        .await
        .expect("upsert member");
    assert_eq!(member.role, Role::OrganizationAdmin);

    let sess = db
        .create_session(
            Uuid::new_v4(),
            user_a.id,
            Some(org_a.id),
            "hash_sess_1",
            "csrf_1",
            Some("127.0.0.1"),
            Some("neuroute-test/1.0"),
            Utc::now() + chrono::Duration::hours(24),
        )
        .await
        .expect("create session");
    assert_eq!(sess.ip_address.as_deref(), Some("127.0.0.1"));
    db.revoke_session(sess.id).await.expect("revoke session");
    let reloaded_sess = db
        .find_session_by_hash("hash_sess_1")
        .await
        .expect("reload session")
        .expect("session exists");
    assert!(reloaded_sess.revoked_at.is_some());

    // 2. Virtual API Keys (hash-only + org isolation + revoke)
    let key_a = db
        .create_api_key(
            Uuid::new_v4(),
            proj_a.id,
            "Alpha App Key",
            "nrk_11112222",
            "sha256_hash_alpha",
            &["chat:completions".to_owned()],
            None,
        )
        .await
        .expect("create key A");
    let _key_b = db
        .create_api_key(
            Uuid::new_v4(),
            proj_b.id,
            "Beta App Key",
            "nrk_33334444",
            "sha256_hash_beta",
            &["chat:completions".to_owned()],
            None,
        )
        .await
        .expect("create key B");

    let org_a_keys = db
        .list_api_keys(&ApiKeyFilter {
            organization_id: Some(org_a.id),
            project_id: None,
            include_revoked: true,
        })
        .await
        .expect("list org A keys");
    assert_eq!(org_a_keys.len(), 1);
    assert_eq!(org_a_keys[0].id, key_a.id);

    let revoked = db.revoke_api_key(key_a.id).await.expect("revoke key A");
    assert!(revoked.revoked_at.is_some());
    assert!(!revoked.active);

    // 3. Historical pricing lookup across two effective periods (FR-MOD-004)
    let provider_id = Uuid::new_v4();
    db.create_with_credential(
        &NewProviderRecord {
            id: provider_id,
            name: "OpenAI Test".to_owned(),
            slug: "openai-p4-test".to_owned(),
            provider_type: ProviderType::Openai,
            base_url: "https://api.openai.com/v1".to_owned(),
            auth_type: AuthType::Bearer,
            timeout_ms: 10_000,
            status: ProviderStatus::Active,
        },
        Some(&NewEncryptedCredential {
            id: Uuid::new_v4(),
            provider_id,
            credential_name: "default".to_owned(),
            ciphertext: vec![1, 2, 3],
            nonce: vec![4; 12],
            key_version: "v1".to_owned(),
            rotated_at: None,
        }),
    )
    .await
    .expect("create provider");

    let t1 = Utc::now() - chrono::Duration::hours(2);
    let t_between = Utc::now() - chrono::Duration::hours(1);
    let t2 = Utc::now() - chrono::Duration::minutes(10);
    let t_after = Utc::now();

    let model_id = Uuid::new_v4();
    db.register(
        model_id,
        &RegisterModelCommand {
            provider_id,
            model_identifier: "gpt-4o-mini".to_owned(),
            display_name: "GPT-4o Mini".to_owned(),
            context_window: Some(128_000),
            capabilities: ModelCapabilities::default(),
            status: ModelStatus::Enabled,
            pricing: Some(ModelPricingInput {
                currency: "USD".to_owned(),
                input_price_per_million: Some(Decimal::from_str("0.15").unwrap()),
                output_price_per_million: Some(Decimal::from_str("0.60").unwrap()),
                effective_from: Some(t1),
                source: Some("v1-tariff".to_owned()),
            }),
        },
    )
    .await
    .expect("register model");

    db.update(
        model_id,
        &UpdateModelCommand {
            display_name: None,
            context_window: None,
            capabilities: None,
            status: None,
            pricing: Some(ModelPricingInput {
                currency: "USD".to_owned(),
                input_price_per_million: Some(Decimal::from_str("0.30").unwrap()),
                output_price_per_million: Some(Decimal::from_str("1.20").unwrap()),
                effective_from: Some(t2),
                source: Some("v2-tariff".to_owned()),
            }),
        },
    )
    .await
    .expect("append new pricing");

    let price_v1 = db
        .find_pricing_at(model_id, t_between)
        .await
        .expect("lookup v1")
        .expect("v1 exists");
    assert_eq!(
        price_v1.input_price_per_million,
        Some(Decimal::from_str("0.15").unwrap())
    );

    let price_v2 = db
        .find_pricing_at(model_id, t_after)
        .await
        .expect("lookup v2")
        .expect("v2 exists");
    assert_eq!(
        price_v2.input_price_per_million,
        Some(Decimal::from_str("0.30").unwrap())
    );

    // 4. Request + usage persistence & org-scoped aggregation
    let req_rec_id = Uuid::new_v4();
    db.insert_request_and_usage(
        &RequestRecordInput {
            id: req_rec_id,
            request_id: "req_p4_usage_1".to_owned(),
            project_id: proj_a.id,
            api_key_id: Some(key_a.id),
            requested_model: Some("gpt-4o-mini".to_owned()),
            selected_model_id: Some(model_id),
            provider_id: Some(provider_id),
            status: RequestStatus::Succeeded,
            error_code: None,
            duration_ms: Some(42),
            started_at: t_after,
            completed_at: Some(t_after),
        },
        Some(&UsageRecordInput {
            id: Uuid::new_v4(),
            request_record_id: req_rec_id,
            project_id: proj_a.id,
            api_key_id: Some(key_a.id),
            provider_id,
            model_id,
            input_tokens: Some(1_000),
            output_tokens: Some(500),
            total_tokens: Some(1_500),
            cost_amount: Some(Decimal::from_str("0.00090000").unwrap()),
            currency: Some("USD".to_owned()),
            cost_status: CostStatus::CalculatedFromProviderUsage,
            usage_status: UsageStatus::Complete,
            recorded_at: t_after,
        }),
    )
    .await
    .expect("insert request & usage");

    let report_a = db
        .query_usage(&UsageFilter {
            organization_id: Some(org_a.id),
            ..UsageFilter::default()
        })
        .await
        .expect("query org A usage");
    assert_eq!(report_a.summary.total_records, 1);
    assert_eq!(report_a.summary.total_tokens, 1_500);
    assert_eq!(report_a.summary.total_cost_by_currency.len(), 1);

    let report_b = db
        .query_usage(&UsageFilter {
            organization_id: Some(org_b.id),
            ..UsageFilter::default()
        })
        .await
        .expect("query org B usage");
    assert_eq!(report_b.summary.total_records, 0);

    // 5. Audit logs persistence & org filter
    db.append_audit_log(&AuditLogEntry {
        id: Uuid::new_v4(),
        actor_user_id: Some(user_a.id),
        organization_id: Some(org_a.id),
        action: "api_key.create".to_owned(),
        resource_type: "api_key".to_owned(),
        resource_id: Some(key_a.id),
        metadata: json!({"key_prefix": "nrk_11112222"}),
        ip_address: Some("10.0.0.5".to_owned()),
        created_at: Utc::now(),
    })
    .await
    .expect("append audit log");

    let logs_a = db
        .list_audit_logs(&AuditLogFilter {
            organization_id: Some(org_a.id),
            ..AuditLogFilter::default()
        })
        .await
        .expect("list org A audits");
    assert_eq!(logs_a.len(), 1);
    assert_eq!(logs_a[0].action, "api_key.create");

    let logs_b = db
        .list_audit_logs(&AuditLogFilter {
            organization_id: Some(org_b.id),
            ..AuditLogFilter::default()
        })
        .await
        .expect("list org B audits");
    assert!(logs_b.is_empty());

    db.close().await;

    let _ = sqlx::query(&format!(
        r#"SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{temp_db}' AND pid <> pg_backend_pid()"#
    ))
    .execute(&admin_pool)
    .await;
    let _ = sqlx::query(&format!(r#"DROP DATABASE IF EXISTS "{temp_db}""#))
        .execute(&admin_pool)
        .await;
    admin_pool.close().await;
}
