#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use neuroute_core::health::{DependencyState, ReadinessChecker};
use neuroute_storage::{DatabasePool, PoolConfig};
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
