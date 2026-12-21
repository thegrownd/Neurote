#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use chrono::Utc;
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
#[allow(clippy::too_many_lines)]
async fn end_to_end_phase4_api_keys_rbac_isolation_rate_limits_usage_and_audit() {
    let base_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => url,
        _ => {
            if std::env::var("NEUROUTE_REQUIRE_DB_TESTS").as_deref() == Ok("1") {
                panic!("NEUROUTE_REQUIRE_DB_TESTS=1 is set but DATABASE_URL is missing");
            }
            eprintln!("Skipping Phase 4 E2E test (DATABASE_URL not set)");
            return;
        }
    };

    let admin_pool = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&base_url)
        .await
        .expect("connect admin postgres");

    let temp_db = format!("neuroute_e2e4_{}", Uuid::new_v4().simple());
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

    let key_ring = Arc::new(MasterKeyRing::from_bytes(&[55u8; 32], "v1").unwrap());
    let admin_token = "e2e4-sysadmin-bootstrap-token-99999";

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
            bootstrap_token: Some(SecretString::new(admin_token)),
            allow_unauthenticated_dev_admin: false,
            default_api_key_rpm: 100,
            login_rate_limit_rpm: 3,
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
            security: GatewaySecurityOptions {
                require_api_key: true,
                session_cookie_secure: false,
                metrics_enabled: true,
                metrics_bearer_token: None,
                dashboard_dir: None,
            },
        },
        2 * 1024 * 1024,
    );

    // Mount two mock upstreams: one returning accurate token usage + SSE, one omitting usage.
    let metered_upstream = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "chatcmpl-metered",
            "object": "chat.completion",
            "created": 1734702000,
            "model": "gpt-4o-mini",
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": "Metered ok!" },
                "finish_reason": "stop"
            }],
            "usage": { "prompt_tokens": 1000, "completion_tokens": 500, "total_tokens": 1500 }
        })))
        .mount(&metered_upstream)
        .await;

    let unmetered_upstream = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "chatcmpl-no-usage",
            "object": "chat.completion",
            "created": 1734702001,
            "model": "no-usage-model",
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": "No usage reported" },
                "finish_reason": "stop"
            }]
        })))
        .mount(&unmetered_upstream)
        .await;

    let provider_secret = "sk-provider-secret-must-never-leak-to-audit";
    let user_password = "SuperStrongPassword123!";
    let secret_prompt = "TOP_SECRET_P4_USER_PROMPT_DO_NOT_STORE";

    // =========================================================================
    // 1. Setup Providers, Models (with v1 pricing), and Two Isolated Tenants
    // =========================================================================
    let p_metered = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/providers")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "name": "Metered OpenAI",
                            "slug": "metered-openai",
                            "provider_type": "openai",
                            "base_url": format!("{}/v1", metered_upstream.uri()),
                            "api_key": provider_secret
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let p_metered_id = p_metered["id"].as_str().unwrap().to_owned();

    let p_unmetered = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/providers")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "name": "Unmetered OpenAI",
                            "slug": "unmetered-openai",
                            "provider_type": "openai",
                            "base_url": format!("{}/v1", unmetered_upstream.uri()),
                            "api_key": provider_secret
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let p_unmetered_id = p_unmetered["id"].as_str().unwrap().to_owned();

    let t_v1 = (Utc::now() - chrono::Duration::minutes(30)).to_rfc3339();
    let m_metered = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/models")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "provider_id": p_metered_id,
                            "model_identifier": "gpt-4o-mini",
                            "display_name": "GPT-4o Mini",
                            "capabilities": { "text_input": "supported", "text_output": "supported", "streaming": "supported" },
                            "pricing": {
                                "currency": "USD",
                                "input_price_per_million": "1.00",
                                "output_price_per_million": "2.00",
                                "effective_from": t_v1,
                                "source": "tariff-v1"
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let m_metered_id = m_metered["id"].as_str().unwrap().to_owned();

    let _m_unmetered = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/models")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "provider_id": p_unmetered_id,
                            "model_identifier": "no-usage-model",
                            "display_name": "No Usage Model",
                            "capabilities": { "text_input": "supported", "text_output": "supported" }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;

    // Create Org A & Project A, Org B & Project B
    let org_a = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/organizations")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"name": "Org Alpha", "slug": "org-alpha"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let org_a_id = org_a["id"].as_str().unwrap().to_owned();

    let org_b = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/organizations")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"name": "Org Beta", "slug": "org-beta"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let org_b_id = org_b["id"].as_str().unwrap().to_owned();

    let proj_a = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/projects")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"organization_id": org_a_id, "name": "Alpha App", "slug": "alpha-app"})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let proj_a_id = proj_a["id"].as_str().unwrap().to_owned();

    let proj_b = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/projects")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"organization_id": org_b_id, "name": "Beta App", "slug": "beta-app"})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let proj_b_id = proj_b["id"].as_str().unwrap().to_owned();

    // Create OrgAdmin A, Developer A, Viewer A, OrgAdmin B
    for (email, name, org_id, role) in [
        ("admin-a@alpha.test", "Admin A", &org_a_id, "org_admin"),
        ("dev-a@alpha.test", "Dev A", &org_a_id, "developer"),
        ("viewer-a@alpha.test", "Viewer A", &org_a_id, "viewer"),
        ("admin-b@beta.test", "Admin B", &org_b_id, "org_admin"),
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/users")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "email": email,
                            "password": user_password,
                            "display_name": name,
                            "organization_id": org_id,
                            "role": role
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CREATED);
    }

    // =========================================================================
    // 2. Session Login + Cookie Security + CSRF Protection + RBAC Isolation (AC-025)
    // =========================================================================
    let login_admin_a = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login")
                .header("content-type", "application/json")
                .header("x-forwarded-for", "203.0.113.10")
                .body(Body::from(
                    json!({"email": "admin-a@alpha.test", "password": user_password}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login_admin_a.status(), StatusCode::OK);
    let set_cookie = login_admin_a
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Lax"));
    let cookie_pair = set_cookie.split(';').next().unwrap().to_owned();
    let admin_a_session = response_json(login_admin_a).await;
    let admin_a_csrf = admin_a_session["csrf_token"].as_str().unwrap().to_owned();
    let admin_a_bearer = admin_a_session["session_token"]
        .as_str()
        .unwrap()
        .to_owned();

    // Cookie-authenticated mutation WITHOUT X-CSRF-Token MUST be rejected (403)
    let no_csrf = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/api-keys")
                .header("cookie", &cookie_pair)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"project_id": proj_a_id, "name": "blocked-csrf"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(no_csrf.status(), StatusCode::FORBIDDEN);

    // Cookie-authenticated mutation WITH valid X-CSRF-Token succeeds & returns raw key ONCE (AC-023)
    let created_key_a_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/api-keys")
                .header("cookie", &cookie_pair)
                .header("x-csrf-token", &admin_a_csrf)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "project_id": proj_a_id,
                        "name": "Alpha Scoped Key",
                        "scopes": ["chat:completions", "models:read", "model:gpt-4o-mini", "model:no-usage-model"]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(created_key_a_resp.status(), StatusCode::CREATED);
    let created_key_a = response_json(created_key_a_resp).await;
    let key_a_id = created_key_a["id"].as_str().unwrap().to_owned();
    let raw_key_a = created_key_a["key"].as_str().unwrap().to_owned();
    assert!(raw_key_a.starts_with("nrk_"));

    // Verify DB stores ONLY hash (never raw key)
    let stored_hash: String = sqlx::query_scalar("SELECT key_hash FROM api_keys WHERE id = $1")
        .bind(Uuid::parse_str(&key_a_id).unwrap())
        .fetch_one(db.inner())
        .await
        .unwrap();
    assert_ne!(stored_hash, raw_key_a);
    assert!(!stored_hash.contains(&raw_key_a));

    // GET /api/admin/api-keys NEVER exposes raw key or key_hash
    let list_keys_a = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/admin/api-keys")
                    .header("authorization", format!("Bearer {admin_a_bearer}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let list_keys_str = list_keys_a.to_string();
    assert!(!list_keys_str.contains(&raw_key_a));
    assert!(!list_keys_str.contains(&stored_hash));
    assert_eq!(list_keys_a["data"].as_array().unwrap().len(), 1);

    // OrgAdmin A CANNOT create API key inside Org B's project (403)
    let cross_org_create = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/api-keys")
                .header("authorization", format!("Bearer {admin_a_bearer}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"project_id": proj_b_id, "name": "cross-org-key"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cross_org_create.status(), StatusCode::FORBIDDEN);

    // OrgAdmin B creates a key in Org B; OrgAdmin A CANNOT list or revoke Org B's key
    let login_admin_b = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/login")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"email": "admin-b@beta.test", "password": user_password})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let admin_b_bearer = login_admin_b["session_token"].as_str().unwrap().to_owned();

    let created_key_b = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/api-keys")
                    .header("authorization", format!("Bearer {admin_b_bearer}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "project_id": proj_b_id,
                            "name": "Beta RPM2 Key",
                            "scopes": ["chat:completions", "models:read", "rpm:2"]
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let key_b_id = created_key_b["id"].as_str().unwrap().to_owned();
    let raw_key_b = created_key_b["key"].as_str().unwrap().to_owned();

    let cross_org_revoke = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/admin/api-keys/{key_b_id}"))
                .header("authorization", format!("Bearer {admin_a_bearer}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cross_org_revoke.status(), StatusCode::FORBIDDEN);

    // Viewer A cannot mutate anything; Developer A cannot create providers or read audit logs
    let viewer_a_bearer = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/login")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"email": "viewer-a@alpha.test", "password": user_password})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await["session_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let viewer_mut = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/api-keys")
                .header("authorization", format!("Bearer {viewer_a_bearer}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"project_id": proj_a_id, "name": "viewer-cant"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(viewer_mut.status(), StatusCode::FORBIDDEN);

    let dev_a_bearer = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/login")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"email": "dev-a@alpha.test", "password": user_password}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await["session_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let dev_audit = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/admin/audit-logs")
                .header("authorization", format!("Bearer {dev_a_bearer}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dev_audit.status(), StatusCode::FORBIDDEN);

    // =========================================================================
    // 3. Virtual API Key Enforcement, Rate Limit, Honest Usage & Historical Cost (AC-024, AC-026..028)
    // =========================================================================
    // Missing API key -> 401
    let no_key_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"model": "gpt-4o-mini", "messages": [{"role": "user", "content": secret_prompt}]})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(no_key_resp.status(), StatusCode::UNAUTHORIZED);

    // Request 1 with key A at v1 tariff ($1/M in, $2/M out -> 1000*1 + 500*2 / 1e6 = $0.002)
    let r1 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", format!("Bearer {raw_key_a}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"model": "gpt-4o-mini", "messages": [{"role": "user", "content": secret_prompt}]})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);

    // Update model pricing to v2 ($10/M in, $20/M out -> 10x higher) via PATCH /api/admin/models/{id}
    tokio::time::sleep(Duration::from_millis(50)).await;
    let patch_price = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/admin/models/{m_metered_id}"))
                .header("authorization", format!("Bearer {admin_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "pricing": {
                            "currency": "USD",
                            "input_price_per_million": "10.00",
                            "output_price_per_million": "20.00",
                            "source": "tariff-v2"
                        }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(patch_price.status(), StatusCode::OK);
    tokio::time::sleep(Duration::from_millis(50)).await;

    // Request 2 with key A at v2 tariff -> $0.020
    let r2 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", format!("Bearer {raw_key_a}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"model": "gpt-4o-mini", "messages": [{"role": "user", "content": secret_prompt}]})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);

    // Request 3 to unmetered provider (omits usage) -> usage_status=missing, cost_status=unavailable
    let r3 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", format!("Bearer {raw_key_a}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"model": "no-usage-model", "messages": [{"role": "user", "content": secret_prompt}]})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r3.status(), StatusCode::OK);

    // Check Usage JSON + CSV for Org A (total cost = 0.002 + 0.020 = 0.022 USD, 2 complete + 1 missing)
    let usage_a = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/admin/usage")
                    .header("authorization", format!("Bearer {viewer_a_bearer}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(usage_a["summary"]["total_records"], 3);
    assert_eq!(usage_a["summary"]["complete_usage_records"], 2);
    assert_eq!(usage_a["summary"]["missing_usage_records"], 1);
    assert_eq!(usage_a["summary"]["calculated_cost_records"], 2);
    assert_eq!(usage_a["summary"]["unavailable_cost_records"], 1);
    assert_eq!(usage_a["summary"]["total_tokens"], 3000);
    assert_eq!(
        usage_a["summary"]["total_cost_by_currency"][0]["currency"],
        "USD"
    );
    let total_cost_str = usage_a["summary"]["total_cost_by_currency"][0]["amount"]
        .as_str()
        .unwrap();
    let total_cost: rust_decimal::Decimal = total_cost_str.parse().unwrap();
    assert_eq!(
        total_cost,
        "0.022".parse::<rust_decimal::Decimal>().unwrap()
    );
    assert!(!usage_a.to_string().contains(secret_prompt));

    // CSV Export for Org A
    let csv_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/admin/usage?format=csv")
                .header("authorization", format!("Bearer {viewer_a_bearer}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(csv_resp.status(), StatusCode::OK);
    let csv_text = String::from_utf8(
        csv_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(csv_text.contains("calculated_from_provider_usage,complete"));
    assert!(csv_text.contains("unavailable,missing"));
    assert!(!csv_text.contains(secret_prompt));

    // Org B sees ZERO usage from Org A (cross-org isolation)
    let usage_b = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/admin/usage")
                    .header("authorization", format!("Bearer {admin_b_bearer}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(usage_b["summary"]["total_records"], 0);

    // Rate limit enforcement on Key B (rpm:2 -> 3rd call hits 429 RATE_LIMITED; AC-026)
    for _ in 0..2 {
        let ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/v1/models")
                    .header("authorization", format!("Bearer {raw_key_b}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
    }
    let rl_hit = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/models")
                .header("authorization", format!("Bearer {raw_key_b}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rl_hit.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(rl_hit.headers().contains_key("retry-after"));

    // Revoke Key A -> immediately rejected with 401 UNAUTHORIZED
    let revoke_a = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/admin/api-keys/{key_a_id}"))
                .header("authorization", format!("Bearer {admin_a_bearer}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(revoke_a.status(), StatusCode::OK);

    let after_revoke = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/models")
                .header("authorization", format!("Bearer {raw_key_a}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after_revoke.status(), StatusCode::UNAUTHORIZED);

    // Login brute-force rate limit (limit=3 -> 4th attempt returns 429 RATE_LIMITED; NFR-SEC-011)
    for attempt in 1..=4 {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/login")
                    .header("content-type", "application/json")
                    .header("x-forwarded-for", "198.51.100.77")
                    .body(Body::from(
                        json!({"email": "brute@alpha.test", "password": "wrong-password"})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        if attempt <= 3 {
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        } else {
            assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
        }
    }

    // =========================================================================
    // 4. Audit Trail Verification (AC-029 — all mutations logged, zero secrets)
    // =========================================================================
    let audits = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/admin/audit-logs?limit=200")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let audit_items = audits["data"].as_array().unwrap();
    let actions: Vec<&str> = audit_items
        .iter()
        .filter_map(|item| item["action"].as_str())
        .collect();
    for expected in [
        "provider.create",
        "model.register",
        "model.update",
        "organization.create",
        "project.create",
        "user.create",
        "api_key.create",
        "api_key.revoke",
        "auth.login.succeeded",
        "auth.login.failed",
    ] {
        assert!(
            actions.contains(&expected),
            "expected audit action '{expected}' in {actions:?}"
        );
    }

    let audits_serialized = audits.to_string();
    assert!(!audits_serialized.contains(provider_secret));
    assert!(!audits_serialized.contains(user_password));
    assert!(!audits_serialized.contains(&raw_key_a));
    assert!(!audits_serialized.contains(&raw_key_b));
    assert!(!audits_serialized.contains(secret_prompt));

    // =========================================================================
    // 5. Phase 5 Dashboard Support Verification (/api/auth/me, /requests, /monitoring)
    // =========================================================================
    let me_cookie = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/auth/me")
                    .header("cookie", &cookie_pair)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(me_cookie["role"], "org_admin");
    assert_eq!(me_cookie["csrf_token"], admin_a_csrf);

    let reqs_a = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/admin/requests")
                    .header("authorization", format!("Bearer {viewer_a_bearer}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(reqs_a["data"].as_array().unwrap().len(), 3);
    assert!(!reqs_a.to_string().contains(secret_prompt));

    let reqs_b = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/admin/requests")
                    .header("authorization", format!("Bearer {admin_b_bearer}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(reqs_b["data"].as_array().unwrap().len(), 0);

    let mon_a = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/admin/monitoring")
                    .header("authorization", format!("Bearer {admin_a_bearer}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(mon_a["ready"], true);
    assert_eq!(mon_a["provider_health"].as_array().unwrap().len(), 2);
    assert_eq!(
        mon_a["recent_routing_decisions"].as_array().unwrap().len(),
        3
    );
    assert!(!mon_a.to_string().contains(secret_prompt));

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
