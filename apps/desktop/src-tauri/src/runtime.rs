use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use neuroute_auth::{AuthService, AuthServiceConfig, RateLimiter};
use neuroute_core::failover::{CircuitBreakerConfig, RetryPolicy};
use neuroute_core::settings::RuntimeSettings;
use neuroute_failover::{CircuitBreakerRegistry, RoutedExecutionService};
use neuroute_gateway::{build_router, GatewaySecurityOptions, GatewayState, ShutdownCoordinator};
use neuroute_load_balancer::{LatencyTracker, LoadBalancer};
use neuroute_observability::PrometheusMetrics;
use neuroute_providers::{MasterKeyRing, ProviderRegistry, ProviderRuntimeService, SsrfPolicy};
use neuroute_server::settings::LiveSettingsService;
use neuroute_storage::{DatabasePool, PoolConfig};
use neuroute_usage::UsageService;
use tokio::net::TcpListener;
use tokio::sync::{oneshot, Mutex};

use crate::config::{
    ensure_local_pg_password, ensure_local_session_secret, ensure_master_key_file,
    find_available_port, DesktopConfig, DesktopDbMode,
};
use crate::desktop_agent::DesktopAgentManager;
use crate::desktop_api::{build_desktop_api_router, DesktopApiState};
use crate::postgres::ManagedPostgres;

/// Running in-process NEUROUTE Desktop engine (Axum gateway + DB pool + optional managed Postgres).
pub struct DesktopEngineHandle {
    pub gateway_url: String,
    pub data_dir: PathBuf,
    pub config: Arc<RwLock<DesktopConfig>>,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    shutdown_coordinator: Arc<ShutdownCoordinator>,
    db_pool: Arc<DatabasePool>,
    managed_pg: Mutex<Option<ManagedPostgres>>,
    server_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl DesktopEngineHandle {
    /// Gracefully drains active HTTP/SSE connections, closes the SQLx pool, and stops the
    /// managed local PostgreSQL instance cleanly.
    pub async fn shutdown(&self) {
        self.shutdown_coordinator.begin_drain();
        if let Some(tx) = self.shutdown_tx.lock().await.take() {
            let _ = tx.send(());
        }
        let _ = self
            .shutdown_coordinator
            .wait_for_streams_zero(Duration::from_secs(3))
            .await;
        self.shutdown_coordinator.signal_streams_stop();

        if let Some(handle) = self.server_task.lock().await.take() {
            let _ = tokio::time::timeout(Duration::from_secs(5), handle).await;
        }

        self.db_pool.close().await;

        if let Some(pg) = self.managed_pg.lock().await.take() {
            pg.stop().await;
        }
    }
}

/// Starts the full in-process NEUROUTE engine inside the Desktop application.
pub async fn start_desktop_engine<F>(
    app_handle: tauri::AppHandle,
    data_dir: PathBuf,
    dashboard_dir: PathBuf,
    mut on_progress: F,
) -> Result<DesktopEngineHandle, String>
where
    F: FnMut(u8, &str, &str),
{
    on_progress(
        12,
        "Menyiapkan ruang kerja & kunci enkripsi lokal...",
        "Membuat kunci enkripsi AES-256-GCM privat di folder komputer Anda.",
    );

    let config = DesktopConfig::load_or_create(&data_dir)?;
    let master_key_path = ensure_master_key_file(&data_dir)?;
    let local_session_secret = ensure_local_session_secret(&data_dir)?;
    let key_ring = Arc::new(
        MasterKeyRing::load_from_file(&master_key_path, "v1")
            .map_err(|e| format!("Gagal memuat kunci enkripsi lokal: {e}"))?,
    );

    let (database_url, managed_pg) = match config.db_mode {
        DesktopDbMode::External => {
            let url = config
                .external_database_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    "Mode Database Eksternal aktif, tetapi DATABASE_URL belum diisi.".to_owned()
                })?
                .to_owned();
            on_progress(
                55,
                "Menghubungkan ke PostgreSQL eksternal...",
                "Memverifikasi koneksi database sesuai konfigurasi Anda.",
            );
            (url, None)
        }
        DesktopDbMode::Embedded => {
            let pg_password = ensure_local_pg_password(&data_dir)?;
            let pg = ManagedPostgres::start(&data_dir, pg_password, &mut on_progress).await?;
            let url = pg.database_url().to_owned();
            (url, Some(pg))
        }
    };

    on_progress(
        72,
        "Menyiapkan tabel & migrasi database...",
        "Menyinkronkan skema PostgreSQL NEUROUTE secara aman.",
    );

    let db_pool = Arc::new(
        DatabasePool::connect(
            &database_url,
            &PoolConfig {
                max_connections: 10,
                acquire_timeout: Duration::from_secs(5),
                readiness_timeout: Duration::from_secs(2),
            },
        )
        .await
        .map_err(|e| format!("Gagal terhubung ke PostgreSQL: {e}"))?,
    );

    db_pool
        .run_migrations()
        .await
        .map_err(|e| format!("Gagal menjalankan migrasi database: {e}"))?;

    on_progress(
        86,
        "Menyalakan AI Router & Gateway lokal...",
        "Mengaktifkan adapter OpenAI, Anthropic, Gemini, dan OpenAI-Compatible.",
    );

    let port = find_available_port(config.preferred_port)?;
    let bind_addr = format!("127.0.0.1:{port}");
    let gateway_url = format!("http://{bind_addr}");

    let metrics = Arc::new(
        PrometheusMetrics::try_new()
            .map_err(|e| format!("Gagal inisialisasi metrik lokal: {e}"))?,
    );

    // Local desktop mode permits Ollama / LM Studio / local endpoints safely alongside cloud HTTPS.
    let ssrf_policy = SsrfPolicy::new(true, true, vec![]);
    let provider_service = Arc::new(ProviderRuntimeService::new(
        db_pool.clone(),
        db_pool.clone(),
        key_ring,
        ssrf_policy,
        Arc::new(ProviderRegistry::default_p0()),
    ));
    let usage_service = Arc::new(UsageService::new(db_pool.clone()).with_metrics(metrics.clone()));
    let auth_service = Arc::new(AuthService::new(
        db_pool.clone(),
        db_pool.clone(),
        db_pool.clone(),
        Arc::new(RateLimiter::with_system_clock()),
        AuthServiceConfig {
            bootstrap_token: None,
            allow_unauthenticated_dev_admin: false,
            default_api_key_rpm: 120,
            login_rate_limit_rpm: 30,
            session_ttl_hours: 24 * 14, // 14-day convenient desktop session
        },
    ));
    let routed_service = Arc::new(
        RoutedExecutionService::new(
            provider_service.clone(),
            db_pool.clone(),
            db_pool.clone(),
            Arc::new(LoadBalancer::new(None)),
            Arc::new(LatencyTracker::new()),
            Arc::new(CircuitBreakerRegistry::with_system_clock(
                CircuitBreakerConfig::default(),
            )),
            RetryPolicy::default(),
        )
        .with_usage_recorder(usage_service.clone())
        .with_metrics(metrics.clone()),
    );

    let settings_service = Arc::new(
        LiveSettingsService::initialize(
            db_pool.clone(),
            auth_service.clone(),
            routed_service.clone(),
            RuntimeSettings {
                gateway_display_name: "NEUROUTE Desktop".to_owned(),
                public_base_url: Some(gateway_url.clone()),
                default_api_key_rpm: 120,
                ..RuntimeSettings::default()
            },
            false,
        )
        .await
        .map_err(|e| format!("Gagal memuat pengaturan runtime: {e}"))?,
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
        identity: auth_service.clone(),
        settings: settings_service,
        metrics,
        shutdown: shutdown_coordinator.handle(),
        security: GatewaySecurityOptions {
            require_api_key: false,
            session_cookie_secure: false,
            metrics_enabled: true,
            metrics_bearer_token: None,
            dashboard_dir: Some(dashboard_dir),
        },
    };

    let shared_config = Arc::new(RwLock::new(config));
    let agent_manager = Arc::new(DesktopAgentManager::new(gateway_url.clone()));
    let desktop_routes = build_desktop_api_router(DesktopApiState {
        app_handle,
        data_dir: data_dir.clone(),
        gateway_url: gateway_url.clone(),
        local_session_secret,
        config: shared_config.clone(),
        auth_service,
        agent_manager,
    });

    // Desktop routes sit inside the same-origin gateway server on 127.0.0.1.
    let router = desktop_routes.merge(build_router(state, 4 * 1024 * 1024));

    let listener = TcpListener::bind(&bind_addr)
        .await
        .map_err(|e| format!("Gagal membuka port lokal {bind_addr}: {e}"))?;

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let server_task = tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await;
    });

    on_progress(
        100,
        "NEUROUTE siap digunakan!",
        "Membuka ruang kerja aplikasi Anda...",
    );

    Ok(DesktopEngineHandle {
        gateway_url,
        data_dir,
        config: shared_config,
        shutdown_tx: Mutex::new(Some(shutdown_tx)),
        shutdown_coordinator,
        db_pool,
        managed_pg: Mutex::new(managed_pg),
        server_task: Mutex::new(Some(server_task)),
    })
}
