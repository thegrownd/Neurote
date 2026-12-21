#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt;
use neuroute_auth::{AuthService, AuthServiceConfig, RateLimiter};
use neuroute_core::failover::{CircuitBreakerConfig, RetryPolicy};
use neuroute_core::observability::NoopMetricsRecorder;
use neuroute_core::types::SecretString;
use neuroute_failover::{CircuitBreakerRegistry, RoutedExecutionService};
use neuroute_gateway::{build_router, GatewaySecurityOptions, GatewayState, ShutdownCoordinator};
use neuroute_load_balancer::{LatencyTracker, LoadBalancer};
use neuroute_providers::{MasterKeyRing, ProviderRegistry, ProviderRuntimeService, SsrfPolicy};
use neuroute_storage::{DatabasePool, PoolConfig};
use neuroute_usage::UsageService;
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn replace_database_in_url(base_url: &str, db_name: &str) -> String {
    let mut parsed = Url::parse(base_url).expect("valid DATABASE_URL");
    parsed.set_path(&format!("/{db_name}"));
    parsed.into()
}

async fn response_json(resp: axum::response::Response) -> Value {
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn end_to_end_routing_failover_safe_retry_and_circuit_breaker() {
    let base_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => url,
        _ => {
            if std::env::var("NEUROUTE_REQUIRE_DB_TESTS").as_deref() == Ok("1") {
                panic!("NEUROUTE_REQUIRE_DB_TESTS=1 is set but DATABASE_URL is missing");
            }
            eprintln!("Skipping Phase 3 E2E test (DATABASE_URL not set)");
            return;
        }
    };

    let admin_pool = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&base_url)
        .await
        .expect("connect admin postgres");

    let temp_db = format!("neuroute_e2e3_{}", Uuid::new_v4().simple());
    sqlx::query(&format!(r#"CREATE DATABASE "{temp_db}""#))
        .execute(&admin_pool)
        .await
        .expect("create temp db");

    let temp_url = replace_database_in_url(&base_url, &temp_db);
    let db = Arc::new(
        DatabasePool::connect(&temp_url, &PoolConfig::default())
            .await
            .expect("connect temp db"),
    );
    db.run_migrations().await.expect("run migrations");

    let key_ring = Arc::new(MasterKeyRing::from_bytes(&[77u8; 32], "v1").unwrap());
    let admin_token = "e2e3-admin-bootstrap-token-99999";

    let provider_svc = Arc::new(ProviderRuntimeService::new(
        db.clone(),
        db.clone(),
        key_ring,
        SsrfPolicy::allow_loopback_for_tests(),
        Arc::new(ProviderRegistry::default_p0()),
    ));

    // Fast retry backoff + low circuit threshold (2 failures) for crisp deterministic E2E testing.
    let cb = Arc::new(CircuitBreakerRegistry::with_system_clock(
        CircuitBreakerConfig {
            failure_threshold: 2,
            open_duration_secs: 60,
            half_open_max_probes: 1,
            success_threshold: 1,
        },
    ));
    let auth_svc = Arc::new(AuthService::new(
        db.clone(),
        db.clone(),
        db.clone(),
        Arc::new(RateLimiter::with_system_clock()),
        AuthServiceConfig {
            bootstrap_token: Some(SecretString::new(admin_token)),
            allow_unauthenticated_dev_admin: false,
            default_api_key_rpm: 120,
            login_rate_limit_rpm: 20,
            session_ttl_hours: 24,
        },
    ));
    let usage_svc = Arc::new(UsageService::new(db.clone()));

    let routed_svc = Arc::new(
        RoutedExecutionService::new(
            provider_svc.clone(),
            db.clone(),
            db.clone(),
            Arc::new(LoadBalancer::default()),
            Arc::new(LatencyTracker::new()),
            cb,
            RetryPolicy {
                max_attempts: 2,
                initial_backoff_ms: 15,
                max_backoff_ms: 50,
                allow_unsafe_retry: false,
            },
        )
        .with_usage_recorder(usage_svc.clone()),
    );

    let app = build_router(
        GatewayState {
            service_version: "0.4.0".to_owned(),
            readiness: db.clone(),
            providers: provider_svc.clone(),
            models: provider_svc,
            routing_policies: routed_svc.clone(),
            chat: routed_svc,
            auth: auth_svc.clone(),
            api_keys: auth_svc.clone(),
            usage: usage_svc,
            audit_logs: auth_svc.clone(),
            identity: auth_svc,
            settings: Arc::new(neuroute_core::settings::InMemorySettingsService::default()),
            metrics: Arc::new(NoopMetricsRecorder),
            shutdown: ShutdownCoordinator::default().handle(),
            security: GatewaySecurityOptions::default(),
        },
        2 * 1024 * 1024,
    );

    // Mount 3 mock upstreams:
    // 1. primary_down: always returns 503 (triggers retry, authorized fallback, and opens circuit breaker!)
    // 2. backup_healthy: serves fallback model cleanly
    // 3. slow_tool_upstream: times out on attempt 1, succeeds on attempt 2 (tests safe retry anti-duplication!)
    let primary_down = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(503).set_body_json(json!({
            "error": { "message": "primary overloaded" }
        })))
        .mount(&primary_down)
        .await;

    let backup_healthy = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "chatcmpl-backup-ok",
            "object": "chat.completion",
            "created": 1734700900,
            "model": "gpt-4o-mini",
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": "Served by authorized backup!" },
                "finish_reason": "stop"
            }],
            "usage": { "prompt_tokens": 5, "completion_tokens": 4, "total_tokens": 9 }
        })))
        .mount(&backup_healthy)
        .await;

    let slow_tool_upstream = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(350)))
        .mount(&slow_tool_upstream)
        .await;

    let idem_tool_upstream = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(350)))
        .up_to_n_times(1)
        .mount(&idem_tool_upstream)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "chatcmpl-tool-retry-ok",
            "object": "chat.completion",
            "created": 1734700901,
            "model": "tool-model-idem",
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": "Idempotent retry succeeded!" },
                "finish_reason": "stop"
            }]
        })))
        .mount(&idem_tool_upstream)
        .await;

    // Register 3 providers via Admin API
    let create_provider = |slug: &str, uri: String, timeout_ms: i32| {
        let app_c = app.clone();
        let slug = slug.to_owned();
        async move {
            let resp = app_c
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/admin/providers")
                        .header("authorization", format!("Bearer {admin_token}"))
                        .header("content-type", "application/json")
                        .body(Body::from(
                            json!({
                                "name": slug,
                                "slug": slug,
                                "provider_type": "openai",
                                "base_url": format!("{uri}/v1"),
                                "timeout_ms": timeout_ms,
                                "api_key": "sk-e2e3-secret-key"
                            })
                            .to_string(),
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::CREATED);
            Uuid::parse_str(response_json(resp).await["id"].as_str().unwrap()).unwrap()
        }
    };

    let p_primary_id = create_provider("primary-down", primary_down.uri(), 5_000).await;
    let p_backup_id = create_provider("backup-healthy", backup_healthy.uri(), 5_000).await;
    let p_tool_id = create_provider("tool-timeout", slow_tool_upstream.uri(), 120).await;
    let p_tool_idem_id = create_provider("tool-idem", idem_tool_upstream.uri(), 120).await;

    // Register models
    for (pid, ident, tools) in [
        (p_primary_id, "gpt-4o", "supported"),
        (p_backup_id, "gpt-4o-mini", "supported"),
        (p_tool_id, "tool-model", "supported"),
        (p_tool_idem_id, "tool-model-idem", "supported"),
    ] {
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/models")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "provider_id": pid,
                            "model_identifier": ident,
                            "display_name": ident,
                            "capabilities": {
                                "text_input": "supported",
                                "text_output": "supported",
                                "streaming": "supported",
                                "tool_calling": tools
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::CREATED);
    }

    // Create routing policy authorizing gpt-4o -> gpt-4o-mini fallback (AC-018, AC-020)
    let policy_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/routing-policies")
                .header("authorization", format!("Bearer {admin_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "name": "ha-with-fallback",
                        "strategy": "priority",
                        "fallback_enabled": true,
                        "rules": [
                            {
                                "priority": 1,
                                "rule_type": "fallback_models",
                                "conditions": { "requested_model": "gpt-4o" },
                                "actions": { "fallback_models": ["gpt-4o-mini"] },
                                "enabled": true
                            }
                        ]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(policy_resp.status(), StatusCode::CREATED);

    // SCENARIO 1 (AC-020): Client explicitly disables fallback -> primary 503 MUST NOT silently substitute!
    let no_fb_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("content-type", "application/json")
                .header("x-neuroute-policy", "ha-with-fallback")
                .header("x-neuroute-allow-fallback", "false")
                .header("x-request-id", "req_e2e3_no_fb")
                .body(Body::from(
                    json!({
                        "model": "gpt-4o",
                        "messages": [{"role": "user", "content": "SECRET_PROMPT_DO_NOT_LOG"}]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(no_fb_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        backup_healthy.received_requests().await.unwrap().len(),
        0,
        "backup must NOT be invoked when client disallows fallback"
    );

    // Primary now hit 2 consecutive 503 failures (attempt 1 + retry attempt 2) -> Circuit Breaker is OPEN (AC-021)!
    let primary_calls_before = primary_down.received_requests().await.unwrap().len();
    assert_eq!(primary_calls_before, 2);

    // SCENARIO 2 (AC-019, AC-020, AC-021): Next request with policy ha-with-fallback bypasses OPEN primary
    // circuit directly to authorized fallback gpt-4o-mini!
    let fb_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("content-type", "application/json")
                .header("x-neuroute-policy", "ha-with-fallback")
                .header("x-request-id", "req_e2e3_cb_fb")
                .body(Body::from(
                    json!({
                        "model": "gpt-4o",
                        "messages": [{"role": "user", "content": "SECRET_PROMPT_DO_NOT_LOG"}]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(fb_resp.status(), StatusCode::OK);
    assert_eq!(
        fb_resp.headers().get("x-neuroute-provider").unwrap(),
        "backup-healthy"
    );
    assert_eq!(
        fb_resp.headers().get("x-neuroute-model").unwrap(),
        "gpt-4o-mini"
    );
    assert_eq!(
        fb_resp
            .headers()
            .get("x-neuroute-model-substituted")
            .unwrap(),
        "true"
    );

    // Primary was NOT called again because its circuit breaker was Open!
    assert_eq!(
        primary_down.received_requests().await.unwrap().len(),
        primary_calls_before
    );

    // Verify routing decision trace recorded circuit_open exclusion and ZERO prompt/secret leakage (AC-019)!
    let trace_excluded: Value = sqlx::query_scalar(
        "SELECT excluded_candidates FROM request_routing_decisions WHERE request_id = 'req_e2e3_cb_fb'",
    )
    .fetch_one(db.inner())
    .await
    .unwrap();
    let trace_str = trace_excluded.to_string();
    assert!(trace_str.contains("circuit_open"));
    assert!(!trace_str.contains("SECRET_PROMPT_DO_NOT_LOG"));
    assert!(!trace_str.contains("sk-e2e3-secret-key"));

    let failover_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM failover_events WHERE request_id = 'req_e2e3_no_fb'",
    )
    .fetch_one(db.inner())
    .await
    .unwrap();
    assert!(failover_count >= 1);

    // SCENARIO 3 (AC-022): Safe retry on tool-calling timeout!
    // Without idempotency key -> MUST NOT retry (upstream receives exactly 1 call, returns 504).
    let tool_payload = json!({
        "model": "tool-model",
        "messages": [{"role": "user", "content": "Execute wire transfer"}],
        "tools": [{
            "type": "function",
            "function": { "name": "transfer_funds", "parameters": {"type": "object"} }
        }]
    })
    .to_string();

    let unsafe_timeout = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("content-type", "application/json")
                .header("x-request-id", "req_e2e3_tool_no_idem")
                .body(Body::from(tool_payload.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unsafe_timeout.status(), StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(
        slow_tool_upstream.received_requests().await.unwrap().len(),
        1,
        "tool-calling timeout WITHOUT idempotency key must NOT be retried"
    );

    // With idempotency key -> retries safely (attempt 1 times out, attempt 2 succeeds)!
    let idem_payload = json!({
        "model": "tool-model-idem",
        "messages": [{"role": "user", "content": "Execute idempotent wire transfer"}],
        "tools": [{
            "type": "function",
            "function": { "name": "transfer_funds", "parameters": {"type": "object"} }
        }]
    })
    .to_string();

    let safe_retry = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("content-type", "application/json")
                .header("idempotency-key", "idem-transfer-001")
                .header("x-request-id", "req_e2e3_tool_with_idem")
                .body(Body::from(idem_payload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(safe_retry.status(), StatusCode::OK);
    let safe_body = response_json(safe_retry).await;
    assert_eq!(
        safe_body["choices"][0]["message"]["content"],
        "Idempotent retry succeeded!"
    );
    assert_eq!(
        idem_tool_upstream.received_requests().await.unwrap().len(),
        2,
        "attempt 1 timed out + attempt 2 succeeded = 2 total"
    );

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
