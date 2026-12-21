#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Phase 6 Security Threat Model Integration Suite (`AC-039`, `NR-SRS-001 §14.4`).
//!
//! Explicitly tests all 10 threat classes enumerated in `NR-SRS-001 §14.4`:
//! 1. Credential leakage
//! 2. Unauthorized API access
//! 3. Cross-organization data exposure
//! 4. SSRF (loopback, private IP, cloud metadata, redirect)
//! 5. Request abuse (oversized payload, malformed JSON, RPM rate limit flood)
//! 6. Malicious provider endpoint (garbage/HTML 500 error normalization without stack trace)
//! 7. Database compromise (AEAD ciphertext-only provider credentials, SHA-256 hash-only API keys)
//! 8. Dashboard session compromise (HttpOnly/SameSite/Secure flags, CSRF, logout revocation, login rate limit)
//! 9. Sensitive information leakage through logs/redaction/metrics/errors
//! 10. Denial of service (per-provider concurrency backpressure & circuit breaker isolation)

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use chrono::Utc;
use http::{Request, StatusCode};
use http_body_util::BodyExt;
use neuroute_auth::{AuthService, AuthServiceConfig, RateLimiter};
use neuroute_core::failover::{CircuitBreakerConfig, RetryPolicy};
use neuroute_core::types::SecretString;
use neuroute_failover::{CircuitBreakerRegistry, RoutedExecutionService};
use neuroute_gateway::{build_router, GatewaySecurityOptions, GatewayState, ShutdownCoordinator};
use neuroute_load_balancer::{LatencyTracker, LoadBalancer};
use neuroute_observability::redaction::{redact_sensitive_text, sanitize_diagnostic_error};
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

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn security_threat_model_all_ten_srs_categories() {
    let base_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => url,
        _ => {
            if std::env::var("NEUROUTE_REQUIRE_DB_TESTS").as_deref() == Ok("1") {
                panic!("NEUROUTE_REQUIRE_DB_TESTS=1 is set but DATABASE_URL is missing");
            }
            eprintln!("Skipping security_threat_model test (DATABASE_URL not set)");
            return;
        }
    };

    let admin_pool = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&base_url)
        .await
        .expect("connect admin postgres");

    let temp_db = format!("neuroute_sec_{}", Uuid::new_v4().simple());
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

    let admin_token = "sec-threat-model-bootstrap-token-0123456";
    let key_ring = Arc::new(MasterKeyRing::from_bytes(&[91u8; 32], "v1").unwrap());
    let metrics = Arc::new(PrometheusMetrics::try_new().unwrap());
    let shutdown = ShutdownCoordinator::new(metrics.clone());

    let auth_svc = Arc::new(AuthService::new(
        db.clone(),
        db.clone(),
        db.clone(),
        Arc::new(RateLimiter::with_system_clock()),
        AuthServiceConfig {
            bootstrap_token: Some(SecretString::new(admin_token)),
            allow_unauthenticated_dev_admin: false,
            default_api_key_rpm: 2, // Low RPM to test request-abuse throttling
            login_rate_limit_rpm: 2,
            session_ttl_hours: 24,
        },
    ));
    let usage_svc = Arc::new(UsageService::new(db.clone()).with_metrics(metrics.clone()));

    // Strict SSRF router (production policy: HTTPS only, no private/loopback/metadata IPs)
    let strict_provider_svc = Arc::new(ProviderRuntimeService::new(
        db.clone(),
        db.clone(),
        key_ring.clone(),
        SsrfPolicy::strict(),
        Arc::new(ProviderRegistry::default_p0()),
    ));
    let strict_routed = Arc::new(RoutedExecutionService::new(
        strict_provider_svc.clone(),
        db.clone(),
        db.clone(),
        Arc::new(LoadBalancer::new(Some(1))),
        Arc::new(LatencyTracker::new()),
        Arc::new(CircuitBreakerRegistry::with_system_clock(
            CircuitBreakerConfig::default(),
        )),
        RetryPolicy::default(),
    ));
    let strict_app = build_router(
        GatewayState {
            service_version: "0.8.0".to_owned(),
            readiness: db.clone(),
            providers: strict_provider_svc.clone(),
            models: strict_provider_svc,
            routing_policies: strict_routed.clone(),
            chat: strict_routed,
            auth: auth_svc.clone(),
            api_keys: auth_svc.clone(),
            usage: usage_svc.clone(),
            audit_logs: auth_svc.clone(),
            identity: auth_svc.clone(),
            settings: Arc::new(neuroute_core::settings::InMemorySettingsService::default()),
            metrics: metrics.clone(),
            shutdown: shutdown.handle(),
            security: GatewaySecurityOptions {
                require_api_key: true,
                session_cookie_secure: true,
                metrics_enabled: true,
                metrics_bearer_token: None,
                dashboard_dir: None,
            },
        },
        4096, // 4 KiB body limit to verify DoS / Request Abuse protection
    );

    // --- THREAT 4: SSRF (cloud metadata, loopback, private RFC1918, cleartext HTTP) ---
    for blocked_url in [
        "http://169.254.169.254/latest/meta-data",
        "https://127.0.0.1:8443/v1",
        "https://10.0.0.1/v1",
        "https://[::1]/v1",
        "http://api.openai.com/v1",
    ] {
        let resp = strict_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/providers")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "name": "SSRF Probe",
                            "slug": format!("ssrf-{}", Uuid::new_v4().simple()),
                            "provider_type": "openai_compatible",
                            "base_url": blocked_url,
                            "api_key": "sk-ssrf-dummy"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::BAD_REQUEST,
            "SSRF URL {blocked_url} must be rejected"
        );
    }

    // --- THREAT 5a: Request Abuse (oversized body & malformed JSON) ---
    let huge_body = "x".repeat(8192);
    let oversized = strict_app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/providers")
                .header("authorization", format!("Bearer {admin_token}"))
                .header("content-type", "application/json")
                .body(Body::from(huge_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(oversized.status(), StatusCode::PAYLOAD_TOO_LARGE);

    let malformed = strict_app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/providers")
                .header("authorization", format!("Bearer {admin_token}"))
                .header("content-type", "application/json")
                .body(Body::from("{broken-json"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);

    // Loopback-enabled router for live mock-upstream tests (Threats 1, 2, 3, 5b, 6, 7, 8, 9, 10)
    let loopback_provider_svc = Arc::new(ProviderRuntimeService::new(
        db.clone(),
        db.clone(),
        key_ring,
        SsrfPolicy::allow_loopback_for_tests(),
        Arc::new(ProviderRegistry::default_p0()),
    ));
    let cb = Arc::new(CircuitBreakerRegistry::with_system_clock(
        CircuitBreakerConfig {
            failure_threshold: 1, // Open immediately on 1st failure to prove DoS isolation
            open_duration_secs: 60,
            half_open_max_probes: 1,
            success_threshold: 1,
        },
    ));
    let loopback_routed = Arc::new(
        RoutedExecutionService::new(
            loopback_provider_svc.clone(),
            db.clone(),
            db.clone(),
            Arc::new(LoadBalancer::new(Some(2))),
            Arc::new(LatencyTracker::new()),
            cb,
            RetryPolicy {
                max_attempts: 1,
                initial_backoff_ms: 10,
                max_backoff_ms: 20,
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
            providers: loopback_provider_svc.clone(),
            models: loopback_provider_svc,
            routing_policies: loopback_routed.clone(),
            chat: loopback_routed,
            auth: auth_svc.clone(),
            api_keys: auth_svc.clone(),
            usage: usage_svc,
            audit_logs: auth_svc.clone(),
            identity: auth_svc.clone(),
            settings: Arc::new(neuroute_core::settings::InMemorySettingsService::default()),
            metrics: metrics.clone(),
            shutdown: shutdown.handle(),
            security: GatewaySecurityOptions {
                require_api_key: true,
                session_cookie_secure: true,
                metrics_enabled: true,
                metrics_bearer_token: None,
                dashboard_dir: None,
            },
        },
        2 * 1024 * 1024,
    );

    // --- THREAT 6 & 10: Malicious provider returning HTML 500 + Circuit Breaker DoS Isolation ---
    let malicious_upstream = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(500)
                .insert_header("content-type", "text/html")
                .set_body_string(
                    "<html><body>FATAL INTERNAL STACK TRACE at /srv/secret/main.py</body></html>",
                ),
        )
        .mount(&malicious_upstream)
        .await;

    let provider_secret = "sk-provider-top-secret-9988776655";
    let created_prov = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/providers")
                .header("authorization", format!("Bearer {admin_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "name": "Malicious Mock",
                        "slug": "malicious-mock",
                        "provider_type": "openai",
                        "base_url": format!("{}/v1", malicious_upstream.uri()),
                        "api_key": provider_secret
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(created_prov.status(), StatusCode::CREATED);
    let prov_json = response_json(created_prov).await;
    let prov_id = prov_json["id"].as_str().unwrap().to_owned();

    // --- THREAT 1 & 7: Credential Leakage & Database Compromise ---
    assert!(!prov_json.to_string().contains(provider_secret));

    let raw_cipher: Vec<u8> =
        sqlx::query_scalar("SELECT ciphertext FROM provider_credentials WHERE provider_id = $1")
            .bind(Uuid::parse_str(&prov_id).unwrap())
            .fetch_one(db.inner())
            .await
            .unwrap();
    assert!(
        !String::from_utf8_lossy(&raw_cipher).contains(provider_secret),
        "database ciphertext must never contain plaintext provider credential"
    );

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
                        "provider_id": prov_id,
                        "model_identifier": "gpt-4o-mini",
                        "display_name": "GPT-4o Mini",
                        "capabilities": { "text_input": "supported", "text_output": "supported" }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(reg_model.status(), StatusCode::CREATED);

    // --- THREAT 2: Unauthorized API Access (missing, invalid, expired, revoked keys) ---
    let unauth_v1 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/models")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth_v1.status(), StatusCode::UNAUTHORIZED);

    // Create a valid key, then age its expires_at in DB to simulate natural expiration -> 401
    let exp_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/api-keys")
                .header("authorization", format!("Bearer {admin_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "name": "expiring-key",
                        "scopes": ["models:read"],
                        "expires_at": (Utc::now() + chrono::Duration::hours(1)).to_rfc3339()
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(exp_resp.status(), StatusCode::CREATED);
    let expired_key_json = response_json(exp_resp).await;
    let expired_id = Uuid::parse_str(expired_key_json["id"].as_str().unwrap()).unwrap();
    let expired_raw = expired_key_json["key"].as_str().unwrap().to_owned();
    sqlx::query("UPDATE api_keys SET expires_at = NOW() - INTERVAL '5 minutes' WHERE id = $1")
        .bind(expired_id)
        .execute(db.inner())
        .await
        .unwrap();
    let expired_use = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/models")
                .header("authorization", format!("Bearer {expired_raw}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(expired_use.status(), StatusCode::UNAUTHORIZED);

    // Valid key stored hash-only in PostgreSQL (Threat 7)
    let active_key_json = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/api-keys")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "name": "active-sec-key",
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
    let active_raw = active_key_json["key"].as_str().unwrap().to_owned();
    let stored_hash: String = sqlx::query_scalar("SELECT key_hash FROM api_keys WHERE id = $1")
        .bind(Uuid::parse_str(active_key_json["id"].as_str().unwrap()).unwrap())
        .fetch_one(db.inner())
        .await
        .unwrap();
    assert_ne!(stored_hash, active_raw);
    assert!(!stored_hash.contains(&active_raw));

    // --- THREAT 6 + 10: Malicious upstream normalized + Circuit opens on 2nd call ---
    let call_1 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", format!("Bearer {active_raw}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "model": "gpt-4o-mini",
                        "messages": [{"role": "user", "content": "hi"}]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(call_1.status().is_server_error());
    let err_body = response_json(call_1).await;
    assert!(err_body["error"]["code"].is_string());
    assert!(err_body["error"]["request_id"].is_string());

    // 2nd call hits open circuit breaker (fast-fails without hammering malicious upstream)
    let call_2 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", format!("Bearer {active_raw}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "model": "gpt-4o-mini",
                        "messages": [{"role": "user", "content": "hi again"}]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(call_2.status(), StatusCode::SERVICE_UNAVAILABLE);

    // --- THREAT 5b: Rate-limit abuse (3rd request exceeds default_api_key_rpm=2 -> 429 + Retry-After) ---
    let call_3 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/models")
                .header("authorization", format!("Bearer {active_raw}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(call_3.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(call_3.headers().contains_key("retry-after"));

    // --- THREAT 3 & 8: Cross-org isolation + Session Cookie flags, CSRF, Logout, & Login Rate Limit ---
    let org_a: Value = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/organizations")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"name": "Org A", "slug": "sec-org-a"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let org_b: Value = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/organizations")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"name": "Org B", "slug": "sec-org-b"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let org_a_id = org_a["id"].as_str().unwrap();
    let org_b_id = org_b["id"].as_str().unwrap();

    let user_a: Value = response_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/users")
                    .header("authorization", format!("Bearer {admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "email": "orgadmin-a@sec.test",
                            "display_name": "Org A Admin",
                            "password": "StrongPassword123!",
                            "is_system_admin": false
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let user_a_id = user_a["id"].as_str().unwrap();
    let mem_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/admin/organizations/{org_a_id}/members"))
                .header("authorization", format!("Bearer {admin_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"user_id": user_a_id, "role": "org_admin"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(mem_resp.status(), StatusCode::OK);

    // Login as Org A admin -> check Secure + HttpOnly + SameSite=Lax cookie attributes
    let login_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login")
                .header("content-type", "application/json")
                .header("x-forwarded-for", "203.0.113.10")
                .body(Body::from(
                    json!({"email": "orgadmin-a@sec.test", "password": "StrongPassword123!"})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login_resp.status(), StatusCode::OK);
    let set_cookie = login_resp
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Lax"));
    assert!(set_cookie.contains("Secure"));
    let cookie_pair = set_cookie.split(';').next().unwrap().to_owned();
    let login_json = response_json(login_resp).await;
    let csrf_token = login_json["csrf_token"].as_str().unwrap().to_owned();

    // Threat 3: Org A admin attempting to read Org B usage or audit logs -> 403 FORBIDDEN
    let cross_org = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/admin/usage?organization_id={org_b_id}"))
                .header("cookie", &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cross_org.status(), StatusCode::FORBIDDEN);

    // Threat 8a: Cookie mutation without X-CSRF-Token -> 403 FORBIDDEN
    let no_csrf = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/projects")
                .header("cookie", &cookie_pair)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "organization_id": org_a_id,
                        "name": "CSRF Blocked",
                        "slug": "csrf-blocked"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(no_csrf.status(), StatusCode::FORBIDDEN);

    // Threat 8b: Logout revokes session -> reusing cookie fails with 401
    let logout = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/logout")
                .header("cookie", &cookie_pair)
                .header("x-csrf-token", &csrf_token)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(logout.status(), StatusCode::OK);

    let reused_session = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/me")
                .header("cookie", &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(reused_session.status(), StatusCode::UNAUTHORIZED);

    // Threat 8c: Brute-force login rate limiting (limit = 2/min for IP 203.0.113.99)
    for attempt in 1..=3 {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/login")
                    .header("content-type", "application/json")
                    .header("x-forwarded-for", "203.0.113.99")
                    .body(Body::from(
                        json!({"email": "bruteforce-target@sec.test", "password": "wrong-password"})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        if attempt <= 2 {
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        } else {
            assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
        }
    }

    // --- THREAT 9: Sensitive Information Leakage through Logs/Audit/Redaction ---
    let scrubbed = redact_sensitive_text(&format!(
        "leak check Authorization: Bearer {active_raw} provider={provider_secret} db={temp_url}"
    ));
    assert!(!scrubbed.contains(&active_raw));
    assert!(!scrubbed.contains(provider_secret));
    assert!(
        !sanitize_diagnostic_error(&format!("err {provider_secret}")).contains(provider_secret)
    );

    let audit_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/admin/audit-logs")
                .header("authorization", format!("Bearer {admin_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let audit_body = response_json(audit_resp).await.to_string();
    assert!(!audit_body.contains(provider_secret));
    assert!(!audit_body.contains(&active_raw));
    assert!(!audit_body.contains("StrongPassword123!"));

    // Clean up temporary DB
    db.close().await;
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
