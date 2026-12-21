use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use neuroute_auth::{AuthService, AuthServiceConfig, RateLimiter};
use neuroute_config::AppConfig;
use neuroute_core::failover::{CircuitBreakerConfig, RetryPolicy};
use neuroute_core::types::Environment;
use neuroute_failover::{CircuitBreakerRegistry, RoutedExecutionService};
use neuroute_gateway::{build_router, GatewaySecurityOptions, GatewayState};
use neuroute_load_balancer::{LatencyTracker, LoadBalancer};
use neuroute_observability::redaction::redact_url_credentials;
use neuroute_observability::{init_tracing, TracingConfig};
use neuroute_providers::{MasterKeyRing, ProviderRegistry, ProviderRuntimeService, SsrfPolicy};
use neuroute_storage::{DatabasePool, PoolConfig};
use neuroute_usage::UsageService;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("neuroute-server fatal error: {message}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    // Load local .env if present (never overrides already-set process environment variables).
    let _ = dotenvy::dotenv();

    let config = AppConfig::load().map_err(|err| err.to_string())?;

    init_tracing(&TracingConfig {
        env: config.env,
        level: config.logging.level.as_str().to_owned(),
    })
    .map_err(|err| err.to_string())?;

    let key_ring = Arc::new(
        MasterKeyRing::load_from_file(
            &config.security.master_key_file,
            &config.security.master_key_version,
        )
        .map_err(|err| format!("failed to load master encryption key ring: {err}"))?,
    );

    let ssrf_policy = SsrfPolicy::new(
        config.security.ssrf_allow_http,
        config.security.ssrf_allow_private_networks,
        config.security.ssrf_allowed_hosts.clone(),
    );

    let bind_addr = config.bind_address();
    let redacted_db_url = redact_url_credentials(config.database.url.expose_secret());
    let redacted_redis_url = config
        .redis
        .url
        .as_ref()
        .map(|url| redact_url_credentials(url.expose_secret()));

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        env = %config.env,
        bind_addr = %bind_addr,
        database_url = %redacted_db_url,
        redis_url = ?redacted_redis_url,
        master_key_file = %config.security.master_key_file.display(),
        master_key_version = %key_ring.active_version(),
        ssrf_allow_http = config.security.ssrf_allow_http,
        ssrf_allow_private_networks = config.security.ssrf_allow_private_networks,
        admin_bootstrap_guard = config.security.admin_bootstrap_token.is_some(),
        require_api_key = config.security.require_api_key,
        rate_limit_default_rpm = config.security.rate_limit_default_rpm,
        login_rate_limit_rpm = config.security.login_rate_limit_rpm,
        retry_max_attempts = config.failover.max_attempts,
        cb_failure_threshold = config.failover.cb_failure_threshold,
        "starting NEUROUTE server"
    );

    let pool_config = PoolConfig {
        max_connections: config.database.max_connections,
        acquire_timeout: Duration::from_millis(config.database.acquire_timeout_ms),
        readiness_timeout: Duration::from_millis(config.server.readiness_timeout_ms),
    };

    let db_pool = Arc::new(
        DatabasePool::connect(config.database.url.expose_secret(), &pool_config)
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "failed to connect to PostgreSQL");
                format!("database connection failed: {err}")
            })?,
    );

    tracing::info!("connected to PostgreSQL");

    if config.database.run_migrations {
        tracing::info!("running PostgreSQL database migrations");
        db_pool.run_migrations().await.map_err(|err| {
            tracing::error!(error = %err, "database migration failed");
            format!("database migration failed: {err}")
        })?;
        tracing::info!("database migrations completed");
    }

    let provider_service = Arc::new(ProviderRuntimeService::new(
        db_pool.clone(),
        db_pool.clone(),
        key_ring,
        ssrf_policy,
        Arc::new(ProviderRegistry::default_p0()),
    ));

    let usage_service = Arc::new(UsageService::new(db_pool.clone()));

    let rate_limiter = Arc::new(RateLimiter::with_system_clock());
    let auth_service = Arc::new(AuthService::new(
        db_pool.clone(),
        db_pool.clone(),
        db_pool.clone(),
        rate_limiter,
        AuthServiceConfig {
            bootstrap_token: config.security.admin_bootstrap_token.clone(),
            allow_unauthenticated_dev_admin: config.env == Environment::Development
                && config.security.admin_bootstrap_token.is_none(),
            default_api_key_rpm: config.security.rate_limit_default_rpm,
            login_rate_limit_rpm: config.security.login_rate_limit_rpm,
            session_ttl_hours: config.security.session_ttl_hours,
        },
    ));

    let load_balancer = Arc::new(LoadBalancer::new(config.failover.provider_max_concurrency));
    let latency_tracker = Arc::new(LatencyTracker::new());
    let circuit_breaker = Arc::new(CircuitBreakerRegistry::with_system_clock(
        CircuitBreakerConfig {
            failure_threshold: config.failover.cb_failure_threshold,
            open_duration_secs: config.failover.cb_open_secs,
            half_open_max_probes: config.failover.cb_half_open_max_probes,
            success_threshold: 1,
        },
    ));
    let retry_policy = RetryPolicy {
        max_attempts: config.failover.max_attempts,
        initial_backoff_ms: config.failover.initial_backoff_ms,
        max_backoff_ms: config.failover.max_backoff_ms,
        allow_unsafe_retry: config.failover.allow_unsafe_retry,
    };

    let routed_service = Arc::new(
        RoutedExecutionService::new(
            provider_service.clone(),
            db_pool.clone(),
            db_pool.clone(),
            load_balancer,
            latency_tracker,
            circuit_breaker,
            retry_policy,
        )
        .with_usage_recorder(usage_service.clone()),
    );

    let state = GatewayState {
        service_version: env!("CARGO_PKG_VERSION").to_owned(),
        readiness: db_pool.clone(),
        providers: provider_service.clone(),
        models: provider_service,
        routing_policies: routed_service.clone(),
        chat: routed_service,
        auth: auth_service.clone(),
        api_keys: auth_service.clone(),
        usage: usage_service,
        audit_logs: auth_service.clone(),
        identity: auth_service,
        security: GatewaySecurityOptions {
            require_api_key: config.security.require_api_key,
            session_cookie_secure: config.security.session_cookie_secure,
        },
    };

    let router = build_router(state, config.server.request_body_limit_bytes);

    let listener = TcpListener::bind(&bind_addr).await.map_err(|err| {
        tracing::error!(bind_addr = %bind_addr, error = %err, "failed to bind TCP listener");
        format!("failed to bind to {bind_addr}: {err}")
    })?;

    tracing::info!(bind_addr = %bind_addr, "NEUROUTE HTTP gateway listening");

    let serve_result = axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await;

    tracing::info!("shutting down NEUROUTE server and closing database pool");
    db_pool.close().await;

    serve_result.map_err(|err| format!("HTTP server error: {err}"))?;
    tracing::info!("NEUROUTE server stopped cleanly");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %err, "failed to install Ctrl+C shutdown handler");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut stream) => {
                let _ = stream.recv().await;
            }
            Err(err) => {
                tracing::error!(error = %err, "failed to install SIGTERM shutdown handler");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {
            tracing::info!("received Ctrl+C signal, initiating graceful shutdown");
        }
        () = terminate => {
            tracing::info!("received SIGTERM signal, initiating graceful shutdown");
        }
    }
}
