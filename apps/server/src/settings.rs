use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use neuroute_auth::AuthService;
use neuroute_core::error::CoreError;
use neuroute_core::failover::{CircuitBreakerConfig, RetryPolicy};
use neuroute_core::services::SettingsAdminService;
use neuroute_core::settings::{
    RuntimeSettings, RuntimeSettingsRepository, UpdateRuntimeSettingsCommand,
};
use neuroute_failover::RoutedExecutionService;
use uuid::Uuid;

/// Live, PostgreSQL-backed implementation of [`SettingsAdminService`] that hot-reloads rate limits,
/// failover retry policy, circuit breaker thresholds, concurrency limits, and default routing
/// policy immediately upon save without restarting `neuroute-server` (`v1.1.0`).
#[derive(Debug)]
pub struct LiveSettingsService {
    repo: Arc<dyn RuntimeSettingsRepository>,
    auth_service: Arc<AuthService>,
    routed_service: Arc<RoutedExecutionService>,
    allow_unsafe_retry: bool,
    live: RwLock<RuntimeSettings>,
}

impl LiveSettingsService {
    /// Initializes persistent settings from startup defaults (seeding PostgreSQL on first boot)
    /// and immediately applies the persisted settings to all runtime subsystems.
    ///
    /// # Errors
    /// Returns [`CoreError`] if reading or seeding `gateway_settings` in PostgreSQL fails.
    pub async fn initialize(
        repo: Arc<dyn RuntimeSettingsRepository>,
        auth_service: Arc<AuthService>,
        routed_service: Arc<RoutedExecutionService>,
        startup_defaults: RuntimeSettings,
        allow_unsafe_retry: bool,
    ) -> Result<Self, CoreError> {
        let active = repo.ensure_initialized(&startup_defaults).await?;
        let service = Self {
            repo,
            auth_service,
            routed_service,
            allow_unsafe_retry,
            live: RwLock::new(active.clone()),
        };
        service.propagate_live(&active);
        Ok(service)
    }

    fn propagate_live(&self, settings: &RuntimeSettings) {
        self.auth_service
            .update_rate_limits(settings.default_api_key_rpm, settings.login_rate_limit_rpm);
        self.routed_service.apply_runtime_settings(
            RetryPolicy {
                max_attempts: settings.retry_max_attempts,
                initial_backoff_ms: settings.retry_initial_backoff_ms,
                max_backoff_ms: settings.retry_max_backoff_ms,
                allow_unsafe_retry: self.allow_unsafe_retry,
            },
            CircuitBreakerConfig {
                failure_threshold: settings.cb_failure_threshold,
                open_duration_secs: settings.cb_open_duration_secs,
                half_open_max_probes: settings.cb_half_open_max_probes,
                success_threshold: 1,
            },
            settings.provider_max_concurrency,
            settings.default_routing_policy_id,
        );
    }
}

#[async_trait]
impl SettingsAdminService for LiveSettingsService {
    fn get_live_settings(&self) -> RuntimeSettings {
        self.live
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    async fn update_settings(
        &self,
        command: UpdateRuntimeSettingsCommand,
        actor_user_id: Option<Uuid>,
    ) -> Result<RuntimeSettings, CoreError> {
        let current = self.get_live_settings();
        let next = current.apply_patch(&command, actor_user_id)?;
        let saved = self.repo.save_settings(&next).await?;
        {
            let mut guard = self
                .live
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *guard = saved.clone();
        }
        self.propagate_live(&saved);
        Ok(saved)
    }
}
