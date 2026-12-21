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
use neuroute_providers::{
    MasterKeyRing, ProviderRegistry, ProviderRuntimeService, SsrfPolicy, UPSTREAM_REQUEST_ID_HEADER,
};
use neuroute_storage::{DatabasePool, PoolConfig};
use neuroute_usage::UsageService;
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{header, method, path};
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
async fn end_to_end_provider_encryption_model_registry_and_streaming() {
    let base_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => url,
        _ => {
            if std::env::var("NEUROUTE_REQUIRE_DB_TESTS").as_deref() == Ok("1") {
                panic!("NEUROUTE_REQUIRE_DB_TESTS=1 is set but DATABASE_URL is missing");
            }
            eprintln!("Skipping Phase 2 E2E test (DATABASE_URL not set)");
            return;
        }
    };

    let admin_pool = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&base_url)
        .await
        .expect("connect admin postgres");

    let temp_db = format!("neuroute_e2e2_{}", Uuid::new_v4().simple());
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

    let key_ring = Arc::new(MasterKeyRing::from_bytes(&[99u8; 32], "v1").unwrap());
    let admin_token = "e2e-admin-bootstrap-token-99999";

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

    // Strict SSRF router check (blocks cloud metadata endpoint).
    let strict_svc = Arc::new(ProviderRuntimeService::new(
        db.clone(),
        db.clone(),
        key_ring.clone(),
        SsrfPolicy::strict(),
        Arc::new(ProviderRegistry::default_p0()),
    ));
    let strict_routed = Arc::new(
        RoutedExecutionService::new(
            strict_svc.clone(),
            db.clone(),
            db.clone(),
            Arc::new(LoadBalancer::default()),
            Arc::new(LatencyTracker::new()),
            Arc::new(CircuitBreakerRegistry::with_system_clock(
                CircuitBreakerConfig::default(),
            )),
            RetryPolicy::default(),
        )
        .with_usage_recorder(usage_svc.clone()),
    );
    let strict_app = build_router(
        GatewayState {
            service_version: "0.4.0".to_owned(),
            readiness: db.clone(),
            providers: strict_svc.clone(),
            models: strict_svc,
            routing_policies: strict_routed.clone(),
            chat: strict_routed,
            auth: auth_svc.clone(),
            api_keys: auth_svc.clone(),
            usage: usage_svc.clone(),
            audit_logs: auth_svc.clone(),
            identity: auth_svc.clone(),
            settings: Arc::new(neuroute_core::settings::InMemorySettingsService::default()),
            metrics: Arc::new(NoopMetricsRecorder),
            shutdown: ShutdownCoordinator::default().handle(),
            security: GatewaySecurityOptions::default(),
        },
        2 * 1024 * 1024,
    );

    let ssrf_resp = strict_app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/providers")
                .header("authorization", format!("Bearer {admin_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "name": "Evil SSRF",
                        "slug": "evil-ssrf",
                        "provider_type": "openai_compatible",
                        "base_url": "http://169.254.169.254/latest/meta-data",
                        "api_key": "sk-dummy"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ssrf_resp.status(), StatusCode::BAD_REQUEST);
    let ssrf_err = response_json(ssrf_resp).await;
    assert_eq!(ssrf_err["error"]["code"], "INVALID_REQUEST");

    // Mount wiremock upstream server for full OpenAI E2E flow.
    let upstream = MockServer::start().await;
    let raw_secret = "sk-e2e-live-secret-never-store-plaintext";

    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header("authorization", format!("Bearer {raw_secret}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": []})))
        .mount(&upstream)
        .await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("authorization", format!("Bearer {raw_secret}")))
        .and(header(UPSTREAM_REQUEST_ID_HEADER, "req_e2e_stream_01"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(concat!(
                    "data: {\"id\":\"chatcmpl-e2e\",\"object\":\"chat.completion.chunk\",\"created\":1734700500,\"model\":\"gpt-4o-mini\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Neuroute \"},\"finish_reason\":null}]}\n\n",
                    "data: {\"id\":\"chatcmpl-e2e\",\"object\":\"chat.completion.chunk\",\"created\":1734700500,\"model\":\"gpt-4o-mini\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"live!\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":8,\"completion_tokens\":2,\"total_tokens\":10}}\n\n",
                    "data: [DONE]\n\n"
                )),
        )
        .mount(&upstream)
        .await;

    let loopback_svc = Arc::new(ProviderRuntimeService::new(
        db.clone(),
        db.clone(),
        key_ring,
        SsrfPolicy::allow_loopback_for_tests(),
        Arc::new(ProviderRegistry::default_p0()),
    ));
    let loopback_routed = Arc::new(
        RoutedExecutionService::new(
            loopback_svc.clone(),
            db.clone(),
            db.clone(),
            Arc::new(LoadBalancer::default()),
            Arc::new(LatencyTracker::new()),
            Arc::new(CircuitBreakerRegistry::with_system_clock(
                CircuitBreakerConfig::default(),
            )),
            RetryPolicy::default(),
        )
        .with_usage_recorder(usage_svc.clone()),
    );
    let app = build_router(
        GatewayState {
            service_version: "0.4.0".to_owned(),
            readiness: db.clone(),
            providers: loopback_svc.clone(),
            models: loopback_svc,
            routing_policies: loopback_routed.clone(),
            chat: loopback_routed,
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

    // 1. Create provider via Admin API (AC-012)
    let create_prov = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/providers")
                .header("authorization", format!("Bearer {admin_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "name": "OpenAI E2E",
                        "slug": "openai-e2e",
                        "provider_type": "openai",
                        "base_url": format!("{}/v1", upstream.uri()),
                        "api_key": raw_secret
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create_prov.status(), StatusCode::CREATED);
    let prov_bytes = create_prov.into_body().collect().await.unwrap().to_bytes();
    let prov_text = String::from_utf8(prov_bytes.to_vec()).unwrap();
    assert!(!prov_text.contains(raw_secret));
    let prov_json: Value = serde_json::from_str(&prov_text).unwrap();
    let provider_id = Uuid::parse_str(prov_json["id"].as_str().unwrap()).unwrap();

    // Verify PostgreSQL stored ciphertext + nonce + key_version and NO plaintext secret!
    let (ciphertext, nonce, key_version): (Vec<u8>, Vec<u8>, String) = sqlx::query_as(
        "SELECT ciphertext, nonce, key_version FROM provider_credentials WHERE provider_id = $1",
    )
    .bind(provider_id)
    .fetch_one(db.inner())
    .await
    .unwrap();
    assert_eq!(key_version, "v1");
    assert_eq!(nonce.len(), 12);
    assert!(
        !ciphertext
            .windows(raw_secret.len())
            .any(|w| w == raw_secret.as_bytes()),
        "database ciphertext must never contain plaintext secret"
    );

    // 2. Test provider connection (AC-013) & verify provider_health_events row
    let test_conn = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/admin/providers/{provider_id}/test"))
                .header("authorization", format!("Bearer {admin_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(test_conn.status(), StatusCode::OK);
    let test_json = response_json(test_conn).await;
    assert_eq!(test_json["success"], true);
    assert_eq!(test_json["status"], "healthy");

    let health_events: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM provider_health_events WHERE provider_id = $1")
            .bind(provider_id)
            .fetch_one(db.inner())
            .await
            .unwrap();
    assert_eq!(health_events, 1);

    // 3. Register model with streaming=unknown first, then verify strict capability rejection (FR-MOD-002)
    let reg_model = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/models")
                .header("authorization", format!("Bearer {admin_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "provider_id": provider_id,
                        "model_identifier": "gpt-4o-mini",
                        "display_name": "GPT-4o Mini",
                        "context_window": 128000,
                        "capabilities": {
                            "text_input": "supported",
                            "text_output": "supported"
                        }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(reg_model.status(), StatusCode::CREATED);
    let model_json = response_json(reg_model).await;
    let model_id = model_json["id"].as_str().unwrap().to_owned();

    // Streaming must be rejected while capability is Unknown!
    let rejected_stream = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "model": "gpt-4o-mini",
                        "messages": [{"role": "user", "content": "Hi"}],
                        "stream": true
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rejected_stream.status(), StatusCode::BAD_REQUEST);
    let rejected_json = response_json(rejected_stream).await;
    assert_eq!(rejected_json["error"]["code"], "INVALID_REQUEST");

    // 4. Enable streaming capability on model (AC-014) and verify GET /v1/models
    let patch_model = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/admin/models/{model_id}"))
                .header("authorization", format!("Bearer {admin_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "capabilities": {
                            "text_input": "supported",
                            "text_output": "supported",
                            "streaming": "supported"
                        }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(patch_model.status(), StatusCode::OK);

    let pub_models = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/models")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(pub_models.status(), StatusCode::OK);
    let pub_models_json = response_json(pub_models).await;
    assert_eq!(pub_models_json["data"].as_array().unwrap().len(), 1);
    assert_eq!(pub_models_json["data"][0]["id"], "gpt-4o-mini");

    // 5. Execute live incremental SSE streaming chat completion (AC-015)
    let stream_resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("content-type", "application/json")
                .header("x-request-id", "req_e2e_stream_01")
                .body(Body::from(
                    json!({
                        "model": "openai-e2e/gpt-4o-mini",
                        "messages": [{"role": "user", "content": "Say live"}],
                        "stream": true
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stream_resp.status(), StatusCode::OK);
    assert_eq!(
        stream_resp.headers().get("x-request-id").unwrap(),
        "req_e2e_stream_01"
    );
    let sse_bytes = stream_resp.into_body().collect().await.unwrap().to_bytes();
    let sse_text = String::from_utf8(sse_bytes.to_vec()).unwrap();
    assert!(sse_text.contains("Neuroute "));
    assert!(sse_text.contains("live!"));
    assert!(sse_text.contains("data: [DONE]"));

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
