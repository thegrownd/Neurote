use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use neuroute_auth::{AuthService, AuthServiceConfig, RateLimiter};
use neuroute_config::AppConfig;
use neuroute_core::failover::{CircuitBreakerConfig, RetryPolicy};
use neuroute_core::settings::RuntimeSettings;
use neuroute_core::types::Environment;
use neuroute_failover::{CircuitBreakerRegistry, RoutedExecutionService};
use neuroute_gateway::{build_router, GatewaySecurityOptions, GatewayState, ShutdownCoordinator};
use neuroute_load_balancer::{LatencyTracker, LoadBalancer};
use neuroute_observability::redaction::redact_url_credentials;
use neuroute_observability::{init_tracing, OtelConfig, PrometheusMetrics, TracingConfig};
use neuroute_providers::{MasterKeyRing, ProviderRegistry, ProviderRuntimeService, SsrfPolicy};
use neuroute_server::settings::LiveSettingsService;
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

    let mut tracing_guard = init_tracing(&TracingConfig {
        env: config.env,
        level: config.logging.level.as_str().to_owned(),
        otel: OtelConfig {
            enabled: config.observability.otel_enabled,
            otlp_endpoint: config.observability.otel_exporter_otlp_endpoint.clone(),
            service_name: config.observability.otel_service_name.clone(),
            service_version: env!("CARGO_PKG_VERSION").to_owned(),
            sample_ratio: config.observability.otel_sample_ratio,
        },
    })
    .map_err(|err| err.to_string())?;

    let metrics = Arc::new(
        PrometheusMetrics::try_new()
            .map_err(|err| format!("failed to initialize Prometheus metrics registry: {err}"))?,
    );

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
        metrics_enabled = config.observability.metrics_enabled,
        metrics_protected = config.observability.metrics_bearer_token.is_some(),
        otel_enabled = config.observability.otel_enabled,
        shutdown_timeout_secs = config.server.shutdown_timeout_secs,
        shutdown_stream_grace_secs = config.server.shutdown_stream_grace_secs,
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

    let usage_service = Arc::new(UsageService::new(db_pool.clone()).with_metrics(metrics.clone()));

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

    if let (Some(email), Some(password)) = (
        config.security.bootstrap_admin_email.as_deref(),
        config.security.bootstrap_admin_password.as_ref(),
    ) {
        match auth_service.ensure_bootstrap_admin(email, password).await {
            Ok(true) => {
                tracing::info!(
                    email = %email,
                    "seeded bootstrap System Administrator account"
                );
            }
            Ok(false) => {
                tracing::debug!(
                    email = %email,
                    "bootstrap System Administrator account already exists"
                );
            }
            Err(err) => {
                tracing::error!(error = %err, "failed to seed bootstrap admin user");
                return Err(format!("bootstrap admin seeding failed: {err}"));
            }
        }
    }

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
        .with_usage_recorder(usage_service.clone())
        .with_metrics(metrics.clone()),
    );

    let startup_runtime_settings = RuntimeSettings {
        default_api_key_rpm: config.security.rate_limit_default_rpm,
        login_rate_limit_rpm: config.security.login_rate_limit_rpm,
        retry_max_attempts: config.failover.max_attempts,
        retry_initial_backoff_ms: config.failover.initial_backoff_ms,
        retry_max_backoff_ms: config.failover.max_backoff_ms,
        cb_failure_threshold: config.failover.cb_failure_threshold,
        cb_open_duration_secs: config.failover.cb_open_secs,
        cb_half_open_max_probes: config.failover.cb_half_open_max_probes,
        provider_max_concurrency: config.failover.provider_max_concurrency,
        ..RuntimeSettings::default()
    };

    let settings_service = Arc::new(
        LiveSettingsService::initialize(
            db_pool.clone(),
            auth_service.clone(),
            routed_service.clone(),
            startup_runtime_settings,
            config.failover.allow_unsafe_retry,
        )
        .await
        .map_err(|err| format!("failed to initialize runtime settings: {err}"))?,
    );

    let shutdown_coordinator = Arc::new(ShutdownCoordinator::new(metrics.clone()));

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
        settings: settings_service,
        metrics,
        shutdown: shutdown_coordinator.handle(),
        security: GatewaySecurityOptions {
            require_api_key: config.security.require_api_key,
            session_cookie_secure: config.security.session_cookie_secure,
            metrics_enabled: config.observability.metrics_enabled,
            metrics_bearer_token: config.observability.metrics_bearer_token.clone(),
            dashboard_dir: config.server.dashboard_dir.clone(),
        },
    };

    let router = build_router(state, config.server.request_body_limit_bytes);

    let listener = TcpListener::bind(&bind_addr).await.map_err(|err| {
        tracing::error!(bind_addr = %bind_addr, error = %err, "failed to bind TCP listener");
        format!("failed to bind to {bind_addr}: {err}")
    })?;

    tracing::info!(bind_addr = %bind_addr, "NEUROUTE HTTP gateway listening");

    let shutdown_timeout = Duration::from_secs(config.server.shutdown_timeout_secs);
    let stream_grace = Duration::from_secs(config.server.shutdown_stream_grace_secs);
    let (drain_started_tx, drain_started_rx) = tokio::sync::oneshot::channel::<()>();

    let coord_for_signal = shutdown_coordinator.clone();
    let graceful_trigger = async move {
        shutdown_signal().await;
        coord_for_signal.begin_drain();
        let _ = drain_started_tx.send(());

        // Spawn stream-drain monitor so axum::serve immediately stops accepting new TCP connections
        // while allowing active SSE streams up to `stream_grace` to complete naturally.
        tokio::spawn(async move {
            let active = coord_for_signal.active_streams();
            if active > 0 {
                tracing::info!(
                    active_streams = active,
                    stream_grace_secs = stream_grace.as_secs(),
                    "waiting for active SSE streams to drain before signaling termination"
                );
                let drained = coord_for_signal.wait_for_streams_zero(stream_grace).await;
                if !drained {
                    tracing::warn!(
                        remaining_streams = coord_for_signal.active_streams(),
                        "stream grace window elapsed; terminating remaining active SSE streams cleanly"
                    );
                    coord_for_signal.signal_streams_stop();
                }
            }
        });
    };

    let mut serve_fut = std::pin::pin!(std::future::IntoFuture::into_future(
        axum::serve(listener, router).with_graceful_shutdown(graceful_trigger)
    ));

    let serve_result = tokio::select! {
        res = &mut serve_fut => res.map_err(|err| format!("HTTP server error: {err}")),
        _ = drain_started_rx => {
            tracing::info!(
                shutdown_timeout_secs = shutdown_timeout.as_secs(),
                "draining in-flight HTTP requests and streaming connections"
            );
            match tokio::time::timeout(shutdown_timeout, serve_fut).await {
                Ok(res) => res.map_err(|err| format!("HTTP server error during drain: {err}")),
                Err(_) => {
                    shutdown_coordinator.signal_streams_stop();
                    tracing::warn!(
                        shutdown_timeout_secs = shutdown_timeout.as_secs(),
                        remaining_streams = shutdown_coordinator.active_streams(),
                        "graceful shutdown deadline reached; forcing remaining connections closed"
                    );
                    Ok(())
                }
            }
        }
    };

    tracing::info!("flushing OpenTelemetry spans and closing PostgreSQL connection pool");
    tracing_guard.shutdown();
    db_pool.close().await;

    serve_result?;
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
