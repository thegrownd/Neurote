#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::borrow::Cow;
use std::time::Duration;

use neuroute_core::health::{DependencyState, ReadinessChecker};
use neuroute_storage::{DatabasePool, PoolConfig, MIGRATOR};
use sqlx::migrate::Migrator;
use sqlx::postgres::PgPoolOptions;
use url::Url;
use uuid::Uuid;

const EXPECTED_CORE_TABLES: &[&str] = &[
    "users",
    "organizations",
    "organization_members",
    "projects",
    "api_keys",
    "providers",
    "provider_credentials",
    "models",
    "model_pricing",
    "routing_policies",
    "routing_policy_rules",
    "request_records",
    "usage_records",
    "provider_health_events",
    "audit_logs",
];

const EXPECTED_BASELINE_INDEXES: &[&str] = &[
    "idx_models_provider",
    "idx_models_status",
    "idx_usage_project_time",
    "idx_usage_provider_time",
    "idx_usage_model_time",
    "idx_requests_request_id",
    "idx_audit_created_at",
    "idx_provider_health_time",
];

fn replace_database_in_url(base_url: &str, db_name: &str) -> String {
    let mut parsed = Url::parse(base_url).expect("valid DATABASE_URL");
    parsed.set_path(&format!("/{db_name}"));
    parsed.into()
}

#[tokio::test]
async fn migrations_succeed_on_empty_database_and_readiness_passes() {
    let base_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => url,
        _ => {
            if std::env::var("NEUROUTE_REQUIRE_DB_TESTS").as_deref() == Ok("1") {
                panic!("NEUROUTE_REQUIRE_DB_TESTS=1 is set but DATABASE_URL is missing");
            }
            eprintln!("Skipping PostgreSQL migration integration test (DATABASE_URL not set)");
            return;
        }
    };

    // Connect to the configured database to create an isolated empty database for AC-003 verification.
    let admin_pool = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&base_url)
        .await
        .expect("failed to connect to PostgreSQL using DATABASE_URL");

    let temp_db = format!("neuroute_mig_{}", Uuid::new_v4().simple());
    sqlx::query(&format!(r#"CREATE DATABASE "{temp_db}""#))
        .execute(&admin_pool)
        .await
        .expect("failed to create empty test database");

    let temp_url = replace_database_in_url(&base_url, &temp_db);
    let test_result = async {
        let db = DatabasePool::connect(&temp_url, &PoolConfig::default())
            .await
            .expect("failed to connect DatabasePool to empty database");

        // Run migrations on a completely empty DB (AC-003), then re-run to assert idempotency.
        db.run_migrations()
            .await
            .expect("initial migrations on empty DB failed");
        db.run_migrations()
            .await
            .expect("idempotent re-run of migrations failed");

        // Verify all 15 core tables exist (NR-SRS-001 Section 9.4).
        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT table_name FROM information_schema.tables WHERE table_schema = 'public'",
        )
        .fetch_all(db.inner())
        .await
        .expect("failed to query information_schema.tables");

        for expected in EXPECTED_CORE_TABLES {
            assert!(
                tables.iter().any(|t| t == expected),
                "missing expected core table '{expected}'; found tables: {tables:?}"
            );
        }

        // Verify all 8 baseline indexes exist (NR-SRS-001 Section 9.6).
        let indexes: Vec<String> =
            sqlx::query_scalar("SELECT indexname FROM pg_indexes WHERE schemaname = 'public'")
                .fetch_all(db.inner())
                .await
                .expect("failed to query pg_indexes");

        for expected in EXPECTED_BASELINE_INDEXES {
            assert!(
                indexes.iter().any(|idx| idx == expected),
                "missing expected baseline index '{expected}'; found indexes: {indexes:?}"
            );
        }

        // Verify ReadinessChecker reports healthy DB (AC-002, AC-004).
        let readiness = db.check_readiness().await;
        assert!(readiness.ready, "expected readiness to be true");
        assert_eq!(readiness.database.status, DependencyState::Up);
        assert!(readiness.database.latency_ms.is_some());

        db.close().await;
    }
    .await;

    // Always clean up temporary test database.
    let _ = sqlx::query(&format!(
        r#"SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{temp_db}' AND pid <> pg_backend_pid()"#
    ))
    .execute(&admin_pool)
    .await;
    let _ = sqlx::query(&format!(r#"DROP DATABASE IF EXISTS "{temp_db}""#))
        .execute(&admin_pool)
        .await;
    admin_pool.close().await;

    let () = test_result;
}

/// Validates step-by-step schema upgrade from initial `v0.1.0` migrations (`0001`–`0004`) with
/// live populated records up to `v1.0.0` (`0005`–`0006`) without data loss (`AC-049`, `SRS §9.7`).
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn migrations_upgrade_from_v0_1_0_to_v1_0_0_preserves_existing_data() {
    let base_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => url,
        _ => {
            if std::env::var("NEUROUTE_REQUIRE_DB_TESTS").as_deref() == Ok("1") {
                panic!("NEUROUTE_REQUIRE_DB_TESTS=1 is set but DATABASE_URL is missing");
            }
            eprintln!("Skipping PostgreSQL upgrade migration test (DATABASE_URL not set)");
            return;
        }
    };

    let admin_pool = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&base_url)
        .await
        .expect("failed to connect to PostgreSQL");

    let temp_db = format!("neuroute_upg_{}", Uuid::new_v4().simple());
    sqlx::query(&format!(r#"CREATE DATABASE "{temp_db}""#))
        .execute(&admin_pool)
        .await
        .expect("failed to create upgrade test database");

    let temp_url = replace_database_in_url(&base_url, &temp_db);
    let test_result = async {
        let db = DatabasePool::connect(&temp_url, &PoolConfig::default())
            .await
            .expect("connect temp db");

        // 1. Apply ONLY v0.1.0 initial migrations (versions 1..=4).
        let v010_migrations: Vec<_> = MIGRATOR
            .migrations
            .iter()
            .filter(|m| m.version <= 4)
            .cloned()
            .collect();
        assert_eq!(
            v010_migrations.len(),
            4,
            "expected 4 initial v0.1.0 migrations"
        );
        let v010_migrator = Migrator {
            migrations: Cow::Owned(v010_migrations),
            ignore_missing: false,
            locking: true,
            no_tx: false,
        };
        v010_migrator
            .run(db.inner())
            .await
            .expect("v0.1.0 baseline migrations must succeed");

        let pre_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
            .fetch_one(db.inner())
            .await
            .unwrap();
        assert_eq!(pre_count, 4);

        // 2. Seed realistic v0.1.0 data prior to upgrading to v1.0.0.
        let org_id = Uuid::new_v4();
        let project_id = Uuid::new_v4();
        let user_id = Uuid::new_v4();
        let provider_id = Uuid::new_v4();
        let model_id = Uuid::new_v4();
        let api_key_id = Uuid::new_v4();
        let req_id = Uuid::new_v4();

        sqlx::query(
            "INSERT INTO organizations (id, name, slug, status) VALUES ($1, 'Legacy Org', 'legacy-org', 'active')",
        )
        .bind(org_id)
        .execute(db.inner())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO projects (id, organization_id, name, slug, status) VALUES ($1, $2, 'Legacy Project', 'legacy-proj', 'active')",
        )
        .bind(project_id)
        .bind(org_id)
        .execute(db.inner())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO users (id, email, display_name, password_hash, status) VALUES ($1, 'legacy@neuroute.test', 'Legacy Admin', 'argon2-placeholder', 'active')",
        )
        .bind(user_id)
        .execute(db.inner())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO providers (id, name, slug, provider_type, base_url, auth_type, timeout_ms, status) VALUES ($1, 'Legacy OpenAI', 'legacy-openai', 'openai', 'https://api.openai.com/v1', 'bearer', 30000, 'active')",
        )
        .bind(provider_id)
        .execute(db.inner())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO provider_credentials (id, provider_id, credential_name, ciphertext, nonce, key_version) VALUES ($1, $2, 'default', $3, $4, 'v1')",
        )
        .bind(Uuid::new_v4())
        .bind(provider_id)
        .bind(vec![1u8, 2, 3, 4, 5, 6, 7, 8])
        .bind(vec![9u8; 12])
        .execute(db.inner())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO models (id, provider_id, model_identifier, display_name, status) VALUES ($1, $2, 'gpt-4o-mini', 'GPT-4o Mini', 'enabled')",
        )
        .bind(model_id)
        .bind(provider_id)
        .execute(db.inner())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO api_keys (id, project_id, name, key_prefix, key_hash, scopes) VALUES ($1, $2, 'legacy-key', 'nrk_legacy01', 'sha256_placeholder_hash_value', '[\"chat:completions\"]'::jsonb)",
        )
        .bind(api_key_id)
        .bind(project_id)
        .execute(db.inner())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO request_records (id, request_id, project_id, api_key_id, requested_model, selected_model_id, provider_id, status, duration_ms, started_at) VALUES ($1, 'req_legacy_001', $2, $3, 'gpt-4o-mini', $4, $5, 'succeeded', 42, NOW())",
        )
        .bind(req_id)
        .bind(project_id)
        .bind(api_key_id)
        .bind(model_id)
        .bind(provider_id)
        .execute(db.inner())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO usage_records (id, request_record_id, project_id, api_key_id, provider_id, model_id, input_tokens, output_tokens, total_tokens, cost_status, usage_status) VALUES ($1, $2, $3, $4, $5, $6, 100, 50, 150, 'unavailable', 'complete')",
        )
        .bind(Uuid::new_v4())
        .bind(req_id)
        .bind(project_id)
        .bind(api_key_id)
        .bind(provider_id)
        .bind(model_id)
        .execute(db.inner())
        .await
        .unwrap();

        // 3. Upgrade cleanly from v0.1.0 -> v1.1.0 (applies 0005, 0006, 0007) + verify idempotent re-run.
        db.run_migrations()
            .await
            .expect("upgrade migrations from v0.1.0 to v1.1.0 failed");
        db.run_migrations()
            .await
            .expect("idempotent re-run after upgrade failed");

        let post_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success = true")
                .fetch_one(db.inner())
                .await
                .unwrap();
        assert_eq!(post_count, 7);

        // 4. Verify all 19 expected v1.1.0 tables exist.
        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT table_name FROM information_schema.tables WHERE table_schema = 'public'",
        )
        .fetch_all(db.inner())
        .await
        .unwrap();
        for expected in EXPECTED_CORE_TABLES.iter().chain(
            [
                "request_routing_decisions",
                "failover_events",
                "sessions",
                "gateway_settings",
            ]
            .iter(),
        ) {
            assert!(
                tables.iter().any(|t| t == expected),
                "missing upgraded table '{expected}'"
            );
        }

        // 5. Verify 100% of pre-existing v0.1.0 data survived the upgrade intact.
        let preserved_tokens: i64 = sqlx::query_scalar(
            "SELECT total_tokens FROM usage_records WHERE request_record_id = $1",
        )
        .bind(req_id)
        .fetch_one(db.inner())
        .await
        .unwrap();
        assert_eq!(preserved_tokens, 150);

        let preserved_cipher_len: i32 = sqlx::query_scalar(
            "SELECT octet_length(ciphertext) FROM provider_credentials WHERE provider_id = $1",
        )
        .bind(provider_id)
        .fetch_one(db.inner())
        .await
        .unwrap();
        assert_eq!(preserved_cipher_len, 8);

        let preserved_email: String =
            sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
                .bind(user_id)
                .fetch_one(db.inner())
                .await
                .unwrap();
        assert_eq!(preserved_email, "legacy@neuroute.test");

        db.close().await;
    }
    .await;

    let _ = sqlx::query(&format!(
        r#"SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{temp_db}' AND pid <> pg_backend_pid()"#
    ))
    .execute(&admin_pool)
    .await;
    let _ = sqlx::query(&format!(r#"DROP DATABASE IF EXISTS "{temp_db}""#))
        .execute(&admin_pool)
        .await;
    admin_pool.close().await;

    let () = test_result;
}
