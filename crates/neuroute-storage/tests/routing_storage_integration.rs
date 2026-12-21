#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use chrono::Utc;
use neuroute_core::failover::{FailoverAction, FailoverEvent, FailureClass};
use neuroute_core::routing::{
    CandidateSummary, CreateRoutingPolicyCommand, ExcludedCandidate, ExclusionReason,
    RoutingDecisionOutcome, RoutingDecisionTrace, RoutingPolicyRepository, RoutingPolicyRuleInput,
    RoutingPolicyStatus, RoutingStrategy, UpdateRoutingPolicyCommand, DEFAULT_PROJECT_ID,
};
use neuroute_storage::{DatabasePool, PoolConfig};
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
async fn routing_policy_crud_traces_and_failover_events_persist() {
    let base_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => url,
        _ => {
            if std::env::var("NEUROUTE_REQUIRE_DB_TESTS").as_deref() == Ok("1") {
                panic!("NEUROUTE_REQUIRE_DB_TESTS=1 is set but DATABASE_URL is missing");
            }
            eprintln!("Skipping routing storage integration test (DATABASE_URL not set)");
            return;
        }
    };

    let admin_pool = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&base_url)
        .await
        .expect("connect admin postgres");

    let temp_db = format!("neuroute_rt_{}", Uuid::new_v4().simple());
    sqlx::query(&format!(r#"CREATE DATABASE "{temp_db}""#))
        .execute(&admin_pool)
        .await
        .expect("create temp db");

    let temp_url = replace_database_in_url(&base_url, &temp_db);
    let db = DatabasePool::connect(&temp_url, &PoolConfig::default())
        .await
        .expect("connect temp db");
    db.run_migrations().await.expect("run migrations");

    // 1. Create routing policy with rules using default seeded project.
    let policy_id = Uuid::new_v4();
    let created = db
        .create_policy(
            policy_id,
            &CreateRoutingPolicyCommand {
                project_id: None,
                name: "cost-optimized".to_owned(),
                strategy: RoutingStrategy::LowestCost,
                fallback_enabled: true,
                status: RoutingPolicyStatus::Active,
                rules: vec![RoutingPolicyRuleInput {
                    priority: 1,
                    rule_type: "fallback_models".to_owned(),
                    conditions: json!({"requested_model": "gpt-4o"}),
                    actions: json!({"fallback_models": ["gpt-4o-mini"]}),
                    enabled: true,
                }],
            },
        )
        .await
        .expect("create policy");

    assert_eq!(created.project_id, DEFAULT_PROJECT_ID);
    assert_eq!(created.version, 1);
    assert_eq!(created.rules.len(), 1);

    // 2. Lookup by name and update (bumps version).
    let found = db
        .find_active_policy(None, "cost-optimized")
        .await
        .expect("find active")
        .expect("policy found");
    assert_eq!(found.id, policy_id);

    let updated = db
        .update_policy(
            policy_id,
            &UpdateRoutingPolicyCommand {
                strategy: Some(RoutingStrategy::Priority),
                ..UpdateRoutingPolicyCommand::default()
            },
        )
        .await
        .expect("update policy");
    assert_eq!(updated.version, 2);
    assert_eq!(updated.strategy, RoutingStrategy::Priority);

    // 3. Record routing decision trace & failover event (without prompts/secrets).
    db.record_routing_decision(&RoutingDecisionTrace {
        id: Uuid::new_v4(),
        request_id: "req_storage_trace_01".to_owned(),
        project_id: Some(DEFAULT_PROJECT_ID),
        policy_id: Some(policy_id),
        policy_name: Some("cost-optimized".to_owned()),
        strategy: RoutingStrategy::Priority,
        requested_model: "gpt-4o".to_owned(),
        candidate_models: vec![CandidateSummary {
            provider_id: Uuid::new_v4(),
            provider_slug: "openai-a".to_owned(),
            model_id: Uuid::new_v4(),
            model_identifier: "gpt-4o".to_owned(),
        }],
        excluded_candidates: vec![ExcludedCandidate {
            provider_id: Uuid::new_v4(),
            provider_slug: "openai-b".to_owned(),
            model_id: Uuid::new_v4(),
            model_identifier: "gpt-4o".to_owned(),
            reason: ExclusionReason::CircuitOpen,
            detail: "circuit breaker is open".to_owned(),
        }],
        selected_provider_id: None,
        selected_model_id: None,
        model_substituted: false,
        outcome: RoutingDecisionOutcome::Selected,
        error_code: None,
        decided_at: Utc::now(),
    })
    .await
    .expect("record trace");

    db.record_failover_event(&FailoverEvent {
        id: Uuid::new_v4(),
        request_id: "req_storage_trace_01".to_owned(),
        attempt_number: 1,
        from_provider_id: None,
        from_model_id: None,
        to_provider_id: None,
        to_model_id: None,
        failure_class: FailureClass::ProviderUnavailable,
        action: FailoverAction::Retry,
        reason: "upstream returned 503".to_owned(),
        backoff_ms: Some(200),
        occurred_at: Utc::now(),
    })
    .await
    .expect("record failover event");

    let trace_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM request_routing_decisions WHERE request_id = 'req_storage_trace_01'",
    )
    .fetch_one(db.inner())
    .await
    .unwrap();
    let event_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM failover_events WHERE request_id = 'req_storage_trace_01'",
    )
    .fetch_one(db.inner())
    .await
    .unwrap();
    assert_eq!(trace_count, 1);
    assert_eq!(event_count, 1);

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
