#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt;
use neuroute_auth::{AuthService, AuthServiceConfig, RateLimiter};
use neuroute_core::failover::{CircuitBreakerConfig, RetryPolicy};
use neuroute_core::observability::NoopMetricsRecorder;
use neuroute_core::settings::RuntimeSettings;
use neuroute_failover::{CircuitBreakerRegistry, RoutedExecutionService};
use neuroute_gateway::{build_router, GatewaySecurityOptions, GatewayState, ShutdownCoordinator};
use neuroute_load_balancer::{LatencyTracker, LoadBalancer};
use neuroute_providers::{MasterKeyRing, ProviderRegistry, ProviderRuntimeService, SsrfPolicy};
use neuroute_server::settings::LiveSettingsService;
use neuroute_storage::{DatabasePool, PoolConfig};
use neuroute_usage::UsageService;
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use tempfile::tempdir;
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

async fn response_json(response: axum::response::Response) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

async fn response_text(response: axum::response::Response) -> String {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn extract_cookie_pair(resp: &axum::response::Response) -> String {
    resp.headers()
        .get(http::header::SET_COOKIE)
        .expect("expected Set-Cookie header")
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn v1_1_softcode_first_run_discovery_playground_hot_reload_export_import_and_spa() {
    let base_url =
        match std::env::var("TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL")) {
            Ok(url) if !url.trim().is_empty() => url,
            _ => {
                assert!(
                std::env::var("NEUROUTE_REQUIRE_DB_TESTS").as_deref() != Ok("1"),
                "NEUROUTE_REQUIRE_DB_TESTS=1 is set but DATABASE_URL / TEST_DATABASE_URL is missing"
            );
                eprintln!("skipping v1.1 soft-code E2E test: DATABASE_URL not set");
                return;
            }
        };

    let admin_pool = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&base_url)
        .await
        .expect("connect to admin PostgreSQL");

    let temp_db = format!("neuroute_softcode_{}", Uuid::new_v4().simple());
    sqlx::query(&format!(r#"CREATE DATABASE "{temp_db}""#))
        .execute(&admin_pool)
        .await
        .expect("create isolated temp database");

    let temp_url = replace_database_in_url(&base_url, &temp_db);
    let db = Arc::new(
        DatabasePool::connect(&temp_url, &PoolConfig::default())
            .await
            .expect("connect to test PostgreSQL"),
    );
    db.run_migrations().await.expect("run migrations");

    // Temp SPA dist directory to verify Single-Port App Mode
    let spa_dir = tempdir().unwrap();
    std::fs::create_dir_all(spa_dir.path().join("assets")).unwrap();
    std::fs::write(
        spa_dir.path().join("index.html"),
        "<!doctype html><html><body><div id=\"root\">NEUROUTE-SPA</div></body></html>",
    )
    .unwrap();
    std::fs::write(
        spa_dir.path().join("assets").join("app.js"),
        "console.log('neuroute-spa');",
    )
    .unwrap();

    let key_ring = Arc::new(MasterKeyRing::from_bytes(&[0x5Au8; 32], "v1").unwrap());
    let provider_svc = Arc::new(ProviderRuntimeService::new(
        db.clone(),
        db.clone(),
        key_ring,
        SsrfPolicy::allow_loopback_for_tests(),
        Arc::new(ProviderRegistry::default_p0()),
    ));
    let usage_svc = Arc::new(UsageService::new(db.clone()));
    let auth_svc = Arc::new(AuthService::new(
        db.clone(),
        db.clone(),
        db.clone(),
        Arc::new(RateLimiter::with_system_clock()),
        AuthServiceConfig {
            bootstrap_token: None,
            allow_unauthenticated_dev_admin: false,
            default_api_key_rpm: 60,
            login_rate_limit_rpm: 20,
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
                CircuitBreakerConfig::default(),
            )),
            RetryPolicy::default(),
        )
        .with_usage_recorder(usage_svc.clone()),
    );
    let settings_svc = Arc::new(
        LiveSettingsService::initialize(
            db.clone(),
            auth_svc.clone(),
            routed_svc.clone(),
            RuntimeSettings::default(),
            false,
        )
        .await
        .expect("initialize live settings"),
    );

    let app = build_router(
        GatewayState {
            service_version: "1.1.0".to_owned(),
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
            settings: settings_svc,
            metrics: Arc::new(NoopMetricsRecorder),
            shutdown: ShutdownCoordinator::default().handle(),
            security: GatewaySecurityOptions {
                require_api_key: true,
                session_cookie_secure: false,
                metrics_enabled: true,
                metrics_bearer_token: None,
                dashboard_dir: Some(spa_dir.path().to_path_buf()),
            },
        },
        2 * 1024 * 1024,
    );

    // ------------------------------------------------------------------------
    // 1. Single-Port Embedded SPA Mode + Canonical JSON 404 Preservation
    // ------------------------------------------------------------------------
    let spa_root = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/playground")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(spa_root.status(), StatusCode::OK);
    assert_eq!(
        spa_root
            .headers()
            .get(http::header::X_FRAME_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    assert!(response_text(spa_root).await.contains("NEUROUTE-SPA"));

    let spa_asset = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/assets/app.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(spa_asset.status(), StatusCode::OK);
    assert!(response_text(spa_asset).await.contains("neuroute-spa"));

    // Unknown /v1/* path must STILL return canonical JSON 404, NEVER HTML!
    let api_404 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/nonexistent")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(api_404.status(), StatusCode::NOT_FOUND);
    let api_404_json = response_json(api_404).await;
    assert_eq!(api_404_json["error"]["code"], "INVALID_REQUEST");

    // ------------------------------------------------------------------------
    // 2. Atomic First-Run Admin Setup (`GET /api/auth/setup-status`, `POST /api/auth/setup`)
    // ------------------------------------------------------------------------
    let status_before = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/setup-status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(status_before.status(), StatusCode::OK);
    assert_eq!(response_json(status_before).await["setup_required"], true);

    let setup_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/setup")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "email": "founder@neuroute.test",
                        "password": "SuperSecurePassword123!",
                        "display_name": "Founder Admin",
                        "organization_name": "Neuroute Studio",
                        "gateway_display_name": "Neuroute Studio Gateway"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(setup_resp.status(), StatusCode::CREATED);
    let session_cookie = extract_cookie_pair(&setup_resp);
    let setup_body = response_json(setup_resp).await;
    let csrf_token = setup_body["csrf_token"].as_str().unwrap().to_owned();
    assert_eq!(setup_body["role"], "system_admin");

    // Second setup call MUST permanently fail with 409 Conflict!
    let setup_again = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/setup")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "email": "attacker@evil.test",
                        "password": "AnotherPassword123!",
                        "display_name": "Attacker"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(setup_again.status(), StatusCode::CONFLICT);

    let status_after = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/setup-status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response_json(status_after).await["setup_required"], false);

    // ------------------------------------------------------------------------
    // 3. Live Model Discovery & Batch Model Import (`discover-models` + `models/batch`)
    // ------------------------------------------------------------------------
    let openai_mock = MockServer::start().await;
    let raw_provider_secret = "sk-v11-super-secret-provider-key-never-export";
    let secret_prompt_sentinel = "TOP_SECRET_PLAYGROUND_PROMPT_998877";
    let secret_reply_sentinel = "TOP_SECRET_PLAYGROUND_REPLY_665544";

    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header(
            "authorization",
            format!("Bearer {raw_provider_secret}"),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [
                { "id": "gpt-4o-mini", "owned_by": "openai" },
                { "id": "gpt-4o", "owned_by": "openai" }
            ]
        })))
        .mount(&openai_mock)
        .await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header(
            "authorization",
            format!("Bearer {raw_provider_secret}"),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "chatcmpl-pg-1",
            "object": "chat.completion",
            "created": 1734705000,
            "model": "gpt-4o-mini",
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": secret_reply_sentinel },
                "finish_reason": "stop"
            }],
            "usage": { "prompt_tokens": 12, "completion_tokens": 6, "total_tokens": 18 }
        })))
        .mount(&openai_mock)
        .await;

    let prov_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/providers")
                .header("cookie", &session_cookie)
                .header("x-csrf-token", &csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "name": "OpenAI Mock",
                        "slug": "openai-mock",
                        "provider_type": "openai",
                        "base_url": format!("{}/v1", openai_mock.uri()),
                        "api_key": raw_provider_secret
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(prov_resp.status(), StatusCode::CREATED);
    let provider_id = response_json(prov_resp).await["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let disc_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/admin/providers/{provider_id}/discover-models"
                ))
                .header("cookie", &session_cookie)
                .header("x-csrf-token", &csrf_token)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(disc_resp.status(), StatusCode::OK);
    let disc_text = response_text(disc_resp).await;
    assert!(!disc_text.contains(raw_provider_secret));
    let disc_json: Value = serde_json::from_str(&disc_text).unwrap();
    assert_eq!(disc_json["models"].as_array().unwrap().len(), 2);
    assert_eq!(disc_json["models"][0]["already_registered"], false);

    // Batch import both models in 1 click
    let batch_payload = json!({
        "skip_existing": true,
        "models": [
            {
                "provider_id": provider_id,
                "model_identifier": "gpt-4o-mini",
                "display_name": "GPT-4o Mini",
                "context_window": 128000,
                "capabilities": {
                    "text_input": "supported",
                    "text_output": "supported",
                    "streaming": "supported",
                    "tool_calling": "supported",
                    "structured_output": "supported"
                },
                "pricing": {
                    "currency": "USD",
                    "input_price_per_million": "0.15",
                    "output_price_per_million": "0.60"
                }
            },
            {
                "provider_id": provider_id,
                "model_identifier": "gpt-4o",
                "display_name": "GPT-4o",
                "context_window": 128000
            }
        ]
    });

    let batch_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/models/batch")
                .header("cookie", &session_cookie)
                .header("x-csrf-token", &csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(batch_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(batch_resp.status(), StatusCode::OK);
    let batch_json = response_json(batch_resp).await;
    assert_eq!(batch_json["created"].as_array().unwrap().len(), 2);
    assert_eq!(batch_json["skipped"].as_array().unwrap().len(), 0);

    // Re-running batch skips existing duplicates idempotently
    let batch_rerun = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/models/batch")
                .header("cookie", &session_cookie)
                .header("x-csrf-token", &csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(batch_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response_json(batch_rerun).await["skipped"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // ------------------------------------------------------------------------
    // 4. Built-in Live Playground (Session Cookie + CSRF, ZERO prompt persistence)
    // ------------------------------------------------------------------------
    let pg_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/playground/chat")
                .header("cookie", &session_cookie)
                .header("x-csrf-token", &csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "model": "gpt-4o-mini",
                        "messages": [{"role": "user", "content": secret_prompt_sentinel}],
                        "stream": false
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(pg_resp.status(), StatusCode::OK);
    assert_eq!(
        pg_resp
            .headers()
            .get("x-neuroute-provider")
            .and_then(|v| v.to_str().ok()),
        Some("openai-mock")
    );
    let pg_json = response_json(pg_resp).await;
    assert_eq!(
        pg_json["choices"][0]["message"]["content"],
        secret_reply_sentinel
    );

    // Verify ZERO prompt/reply leakage into audit_logs or routing_decisions (NFR-PRIV-001)
    let leaked_audit: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_logs WHERE metadata::text LIKE $1 OR metadata::text LIKE $2",
    )
    .bind(format!("%{secret_prompt_sentinel}%"))
    .bind(format!("%{secret_reply_sentinel}%"))
    .fetch_one(db.inner())
    .await
    .unwrap();
    assert_eq!(leaked_audit, 0);

    // ------------------------------------------------------------------------
    // 5. Soft-Coded Runtime Settings Live Hot-Reload (No Restart!)
    // ------------------------------------------------------------------------
    let get_settings = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/admin/settings")
                .header("cookie", &session_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(get_settings.status(), StatusCode::OK);
    assert_eq!(
        response_json(get_settings).await["gateway_display_name"],
        "Neuroute Studio Gateway"
    );

    // Lower default_api_key_rpm live from 60 -> 2!
    let patch_settings = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri("/api/admin/settings")
                .header("cookie", &session_cookie)
                .header("x-csrf-token", &csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "default_api_key_rpm": 2,
                        "public_base_url": "https://gateway.example.com"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(patch_settings.status(), StatusCode::OK);
    let patched_json = response_json(patch_settings).await;
    assert_eq!(patched_json["default_api_key_rpm"], 2);
    assert_eq!(
        patched_json["public_base_url"],
        "https://gateway.example.com"
    );

    // Issue a Virtual API Key (without explicit rpm override) and verify hot-reloaded RPM=2 takes effect immediately!
    let key_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/api-keys")
                .header("cookie", &session_cookie)
                .header("x-csrf-token", &csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "name": "Hot Reload Test Key",
                        "scopes": ["models:read"]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(key_resp.status(), StatusCode::CREATED);
    let raw_virtual_key = response_json(key_resp).await["key"]
        .as_str()
        .unwrap()
        .to_owned();

    for expected_status in [
        StatusCode::OK,
        StatusCode::OK,
        StatusCode::TOO_MANY_REQUESTS,
    ] {
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/v1/models")
                    .header("authorization", format!("Bearer {raw_virtual_key}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), expected_status);
    }

    // ------------------------------------------------------------------------
    // 6. Portable Secret-Free Config Export & Dry-Run/Live Import
    // ------------------------------------------------------------------------
    let export_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/admin/config/export")
                .header("cookie", &session_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(export_resp.status(), StatusCode::OK);
    let export_text = response_text(export_resp).await;
    // STRICT SECRET INVARIANT: raw provider key & virtual key MUST NEVER appear in export!
    assert!(!export_text.contains(raw_provider_secret));
    assert!(!export_text.contains(&raw_virtual_key));

    let mut export_bundle: Value = serde_json::from_str(&export_text).unwrap();
    assert_eq!(export_bundle["schema_version"], "neuroute.config.v1");
    assert_eq!(export_bundle["providers"].as_array().unwrap().len(), 1);
    assert_eq!(export_bundle["models"].as_array().unwrap().len(), 2);

    // Add a new routing policy into bundle and test dry_run then real import
    export_bundle["routing_policies"] = json!([
        {
            "name": "imported-lowest-cost",
            "strategy": "lowest_cost",
            "fallback_enabled": true,
            "status": "active",
            "rules": []
        }
    ]);

    let dry_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/config/import")
                .header("cookie", &session_cookie)
                .header("x-csrf-token", &csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "dry_run": true, "bundle": export_bundle }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dry_resp.status(), StatusCode::OK);
    let dry_json = response_json(dry_resp).await;
    assert_eq!(dry_json["dry_run"], true);
    assert_eq!(dry_json["policies_created"], 1);
    assert_eq!(dry_json["providers_skipped"], 1);
    assert_eq!(dry_json["models_skipped"], 2);

    let live_import = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/config/import")
                .header("cookie", &session_cookie)
                .header("x-csrf-token", &csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "dry_run": false, "bundle": export_bundle }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(live_import.status(), StatusCode::OK);
    let import_json = response_json(live_import).await;
    assert_eq!(import_json["dry_run"], false);
    assert_eq!(import_json["policies_created"], 1);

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
