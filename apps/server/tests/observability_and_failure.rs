#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Phase 6 Integration, Observability & Failure Testing (`AC-037`, `AC-042`, `SRS §11.2`, `§11.4`).

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt;
use neuroute_auth::{AuthService, AuthServiceConfig, RateLimiter};
use neuroute_core::failover::{CircuitBreakerConfig, RetryPolicy};
use neuroute_core::types::SecretString;
use neuroute_failover::{CircuitBreakerRegistry, RoutedExecutionService};
use neuroute_gateway::{build_router, GatewaySecurityOptions, GatewayState, ShutdownCoordinator};
use neuroute_load_balancer::{LatencyTracker, LoadBalancer};
use neuroute_observability::PrometheusMetrics;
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

async fn response_text(resp: axum::response::Response) -> String {
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn observability_metrics_and_failure_scenarios_end_to_end() {
    let base_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => url,
        _ => {
            if std::env::var("NEUROUTE_REQUIRE_DB_TESTS").as_deref() == Ok("1") {
                panic!("NEUROUTE_REQUIRE_DB_TESTS=1 is set but DATABASE_URL is missing");
            }
            eprintln!("Skipping observability_and_failure test (DATABASE_URL not set)");
            return;
        }
    };

    let admin_pool = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&base_url)
        .await
        .expect("connect admin postgres");

    let temp_db = format!("neuroute_obs_{}", Uuid::new_v4().simple());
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

    let metrics = Arc::new(PrometheusMetrics::try_new().unwrap());
    let shutdown = ShutdownCoordinator::new(metrics.clone());
    let admin_token = "obs-phase6-bootstrap-token-0123456789";
    let metrics_token = "obs-metrics-scrape-secret-token-9999";

    let key_ring = Arc::new(MasterKeyRing::from_bytes(&[77u8; 32], "v1").unwrap());
    let provider_svc = Arc::new(ProviderRuntimeService::new(
        db.clone(),
        db.clone(),
        key_ring,
        SsrfPolicy::allow_loopback_for_tests(),
        Arc::new(ProviderRegistry::default_p0()),
    ));
    let usage_svc = Arc::new(UsageService::new(db.clone()).with_metrics(metrics.clone()));
    let auth_svc = Arc::new(AuthService::new(
        db.clone(),
        db.clone(),
        db.clone(),
        Arc::new(RateLimiter::with_system_clock()),
        AuthServiceConfig {
            bootstrap_token: Some(SecretString::new(admin_token)),
            allow_unauthenticated_dev_admin: false,
            default_api_key_rpm: 120,
            login_rate_limit_rpm: 10,
            session_ttl_hours: 24,
        },
    ));
    let routed_svc = Arc::new(
        RoutedExecutionService::new(
            provider_svc.clone(),
            db.clone(),
            db.clone(),
            Arc::new(LoadBalancer::default()),
            Arc::new(LatencyTracker::new()),
            Arc::new(CircuitBreakerRegistry::with_system_clock(
                CircuitBreakerConfig {
                    failure_threshold: 2,
                    open_duration_secs: 30,
                    half_open_max_probes: 1,
                    success_threshold: 1,
                },
            )),
            RetryPolicy {
                max_attempts: 2,
                initial_backoff_ms: 10,
                max_backoff_ms: 30,
                allow_unsafe_retry: false,
            },
        )
        .with_usage_recorder(usage_svc.clone())
        .with_metrics(metrics.clone()),
    );

    let app = build_router(
        GatewayState {
            service_version: "0.8.0".to_owned(),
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
            metrics: metrics.clone(),
            shutdown: shutdown.handle(),
            security: GatewaySecurityOptions {
                require_api_key: true,
                session_cookie_secure: false,
                metrics_enabled: true,
                metrics_bearer_token: Some(SecretString::new(metrics_token)),
                dashboard_dir: None,
            },
        },
        2 * 1024 * 1024,
    );

    // Mount two upstreams: one failing (503) to produce failover metrics, one healthy with usage + SSE.
    let failing_upstream = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(503).set_body_json(json!({"error": {"message": "down"}})),
        )
        .mount(&failing_upstream)
        .await;

    let healthy_upstream = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "chatcmpl-obs-1",
            "object": "chat.completion",
            "created": 1734705000,
            "model": "gpt-4o-mini",
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "SECRET_COMPLETION_MUST_NOT_BE_IN_METRICS"},
                "finish_reason": "stop"
            }],
            "usage": {"prompt_tokens": 20, "completion_tokens": 10, "total_tokens": 30}
        })))
        .mount(&healthy_upstream)
        .await;

    // Seed providers, models with pricing, routing policy, and Virtual API Key
    let p_fail: Value = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/providers")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "name": "Primary Flaky",
                            "slug": "obs-primary-flaky",
                            "provider_type": "openai",
                            "base_url": format!("{}/v1", failing_upstream.uri()),
                            "api_key": "sk-obs-primary-secret-never-leak"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let p_ok: Value = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/providers")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "name": "Backup Healthy",
                            "slug": "obs-backup-healthy",
                            "provider_type": "openai",
                            "base_url": format!("{}/v1", healthy_upstream.uri()),
                            "api_key": "sk-obs-backup-secret-never-leak"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;

    for pid in [p_fail["id"].as_str().unwrap(), p_ok["id"].as_str().unwrap()] {
        let reg = app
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
                            "model_identifier": "gpt-4o-mini",
                            "display_name": "GPT-4o Mini",
                            "capabilities": {
                                "text_input": "supported",
                                "text_output": "supported",
                                "streaming": "supported"
                            },
                            "pricing": {
                                "currency": "USD",
                                "input_price_per_million": "0.15",
                                "output_price_per_million": "0.60"
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(reg.status(), StatusCode::CREATED);
    }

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
                        "name": "obs-failover-policy",
                        "strategy": "priority",
                        "fallback_enabled": true,
                        "rules": [
                            {
                                "rule_type": "provider_priority",
                                "rule_config": { "providers": ["obs-primary-flaky", "obs-backup-healthy"] },
                                "priority": 1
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

    let key_json: Value = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/api-keys")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "name": "obs-client-key",
                            "scopes": ["chat:completions", "models:read"]
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let raw_key = key_json["key"].as_str().unwrap().to_owned();

    // Execute routed request with W3C traceparent header -> fails over primary->backup -> records all metrics!
    let chat_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", format!("Bearer {raw_key}"))
                .header("x-neuroute-policy", "obs-failover-policy")
                .header("x-request-id", "req_obs_e2e_01")
                .header(
                    "traceparent",
                    "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
                )
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "model": "gpt-4o-mini",
                        "messages": [{"role": "user", "content": "SECRET_PROMPT_NEVER_IN_METRICS"}]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(chat_resp.status(), StatusCode::OK);
    assert_eq!(
        chat_resp.headers().get("x-request-id").unwrap(),
        "req_obs_e2e_01"
    );
    assert_eq!(
        chat_resp.headers().get("x-neuroute-provider").unwrap(),
        "obs-backup-healthy"
    );

    // Trigger a 401 unauthorized error on /metrics (missing token) and verify /metrics with valid token.
    let unauth_metrics = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth_metrics.status(), StatusCode::UNAUTHORIZED);

    let metrics_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .header("authorization", format!("Bearer {metrics_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(metrics_resp.status(), StatusCode::OK);
    let prom_text = response_text(metrics_resp).await;

    for required_metric in [
        "neuroute_http_requests_total",
        "neuroute_http_errors_total",
        "neuroute_http_request_duration_seconds",
        "neuroute_provider_latency_seconds",
        "neuroute_routing_decisions_total",
        "neuroute_failover_events_total",
        "neuroute_active_requests",
        "neuroute_active_streams",
        "neuroute_usage_tokens_total",
        "neuroute_usage_cost_usd_total",
    ] {
        assert!(
            prom_text.contains(required_metric),
            "missing metric {required_metric} in /metrics output:\n{prom_text}"
        );
    }

    // Privacy & Cardinality invariants: zero prompts, zero secrets, zero raw request IDs or raw UUIDs in /metrics!
    assert!(!prom_text.contains("SECRET_PROMPT_NEVER_IN_METRICS"));
    assert!(!prom_text.contains("SECRET_COMPLETION_MUST_NOT_BE_IN_METRICS"));
    assert!(!prom_text.contains("sk-obs-primary-secret"));
    assert!(!prom_text.contains(&raw_key));
    assert!(!prom_text.contains("req_obs_e2e_01"));
    assert_eq!(metrics.active_requests(), 0);
    assert_eq!(metrics.active_streams(), 0);

    // Failure Scenario (SRS §11.4): Database unavailable -> /ready returns 503 safely, /health stays 200.
    db.close().await;

    let ready_down = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/ready")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ready_down.status(), StatusCode::SERVICE_UNAVAILABLE);
    let ready_body = response_json(ready_down).await;
    assert_eq!(ready_body["status"], "not_ready");
    assert_eq!(ready_body["checks"]["database"]["status"], "down");
    assert!(!ready_body.to_string().contains("postgres://"));
    assert!(!ready_body.to_string().contains("postgresql://"));

    let health_up = app
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health_up.status(), StatusCode::OK);

    // Clean up temporary DB
    let _ = sqlx::query(&format!(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{temp_db}' AND pid <> pg_backend_pid()"
    ))
    .execute(&admin_pool)
    .await;
    sqlx::query(&format!(r#"DROP DATABASE IF EXISTS "{temp_db}""#))
        .execute(&admin_pool)
        .await
        .expect("drop temp db");
}
