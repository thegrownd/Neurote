#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use chrono::Utc;
use neuroute_core::model::{
    ModelCapabilities, ModelFilter, ModelPricingInput, ModelRepository, ModelStatus,
    RegisterModelCommand, UpdateModelCommand,
};
use neuroute_core::provider::{
    AuthType, DeleteProviderOutcome, NewEncryptedCredential, NewProviderHealthEvent,
    NewProviderRecord, ProviderRepository, ProviderStatus, ProviderType,
};
use neuroute_core::types::{CapabilityState, ProviderHealthStatus};
use neuroute_storage::{DatabasePool, PoolConfig};
use rust_decimal::Decimal;
use sqlx::postgres::PgPoolOptions;
use url::Url;
use uuid::Uuid;

fn replace_database_in_url(base_url: &str, db_name: &str) -> String {
    let mut parsed = Url::parse(base_url).expect("valid DATABASE_URL");
    parsed.set_path(&format!("/{db_name}"));
    parsed.into()
}

#[tokio::test]
async fn provider_and_model_repositories_persist_and_preserve_history() {
    let base_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => url,
        _ => {
            if std::env::var("NEUROUTE_REQUIRE_DB_TESTS").as_deref() == Ok("1") {
                panic!("NEUROUTE_REQUIRE_DB_TESTS=1 is set but DATABASE_URL is missing");
            }
            eprintln!("Skipping provider/model storage integration test (DATABASE_URL not set)");
            return;
        }
    };

    let admin_pool = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&base_url)
        .await
        .expect("failed to connect to PostgreSQL");

    let temp_db = format!("neuroute_pm_{}", Uuid::new_v4().simple());
    sqlx::query(&format!(r#"CREATE DATABASE "{temp_db}""#))
        .execute(&admin_pool)
        .await
        .expect("failed to create temp database");

    let temp_url = replace_database_in_url(&base_url, &temp_db);
    let db = DatabasePool::connect(&temp_url, &PoolConfig::default())
        .await
        .expect("connect temp db");
    db.run_migrations().await.expect("run migrations");

    let provider_id = Uuid::new_v4();
    let provider = db
        .create_with_credential(
            &NewProviderRecord {
                id: provider_id,
                name: "OpenAI Primary".to_owned(),
                slug: "openai-primary".to_owned(),
                provider_type: ProviderType::Openai,
                base_url: "https://api.openai.com/v1".to_owned(),
                auth_type: AuthType::Bearer,
                timeout_ms: 30_000,
                status: ProviderStatus::Active,
            },
            Some(&NewEncryptedCredential {
                id: Uuid::new_v4(),
                provider_id,
                credential_name: "default".to_owned(),
                ciphertext: vec![1, 2, 3, 4, 5, 6],
                nonce: vec![9; 12],
                key_version: "v1".to_owned(),
                rotated_at: None,
            }),
        )
        .await
        .expect("create provider");

    assert!(provider.has_credential);
    assert_eq!(provider.credential_key_version.as_deref(), Some("v1"));

    let cred = db
        .get_active_credential(provider_id)
        .await
        .expect("get active cred")
        .expect("cred exists");
    assert_eq!(cred.key_version, "v1");
    assert_eq!(cred.nonce.len(), 12);

    // Record provider health event (FR-PROV-005).
    db.record_health_event(&NewProviderHealthEvent {
        id: Uuid::new_v4(),
        provider_id,
        status: ProviderHealthStatus::Healthy,
        latency_ms: Some(42),
        error_code: None,
        checked_at: Utc::now(),
    })
    .await
    .expect("record health event");

    // Register model with capabilities + initial pricing (FR-MOD-001/002/004).
    let model_id = Uuid::new_v4();
    let model = db
        .register(
            model_id,
            &RegisterModelCommand {
                provider_id,
                model_identifier: "gpt-4o-mini".to_owned(),
                display_name: "GPT-4o Mini".to_owned(),
                context_window: Some(128_000),
                capabilities: ModelCapabilities {
                    text_input: CapabilityState::Supported,
                    text_output: CapabilityState::Supported,
                    streaming: CapabilityState::Supported,
                    tool_calling: CapabilityState::Supported,
                    ..ModelCapabilities::default()
                },
                status: ModelStatus::Enabled,
                pricing: Some(ModelPricingInput {
                    currency: "USD".to_owned(),
                    input_price_per_million: Some(Decimal::new(15, 2)),
                    output_price_per_million: Some(Decimal::new(60, 2)),
                    effective_from: Some(Utc::now() - chrono::Duration::days(1)),
                    source: Some("official-2026".to_owned()),
                }),
            },
        )
        .await
        .expect("register model");
    assert_eq!(model.provider_slug, "openai-primary");
    assert!(model.capabilities.streaming.is_supported());
    assert!(!model.capabilities.structured_output.is_supported());

    // Update pricing without overwriting historical pricing rows (FR-MOD-004).
    db.update(
        model_id,
        &UpdateModelCommand {
            pricing: Some(ModelPricingInput {
                currency: "USD".to_owned(),
                input_price_per_million: Some(Decimal::new(12, 2)),
                output_price_per_million: Some(Decimal::new(50, 2)),
                effective_from: Some(Utc::now()),
                source: Some("official-updated".to_owned()),
            }),
            ..UpdateModelCommand::default()
        },
    )
    .await
    .expect("append pricing");

    let pricing_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM model_pricing WHERE model_id = $1")
            .bind(model_id)
            .fetch_one(db.inner())
            .await
            .expect("count model_pricing");
    assert_eq!(
        pricing_count, 2,
        "historical pricing must not be overwritten"
    );

    // Resolve model by both direct ID and `provider_slug/model_identifier`.
    let resolved_direct = db
        .resolve_for_chat("gpt-4o-mini")
        .await
        .expect("resolve direct")
        .expect("found");
    assert_eq!(resolved_direct.model.id, model_id);

    let resolved_scoped = db
        .resolve_for_chat("openai-primary/gpt-4o-mini")
        .await
        .expect("resolve scoped")
        .expect("found");
    assert_eq!(resolved_scoped.model.id, model_id);

    // Deleting a provider referenced by models safely disables it instead of deleting history (FR-PROV-003).
    let outcome = db
        .delete_or_disable(provider_id, false)
        .await
        .expect("safe disable referenced provider");
    assert_eq!(outcome, DeleteProviderOutcome::Disabled);

    // Disabled provider's models must not appear in public /v1/models listing.
    let public_models = db.list_public_enabled().await.expect("list public models");
    assert!(public_models.is_empty());

    // Admin list still sees historical models.
    let all_models = ModelRepository::list(&db, &ModelFilter::default())
        .await
        .expect("list admin models");
    assert_eq!(all_models.len(), 1);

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
