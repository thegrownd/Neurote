use async_trait::async_trait;
use chrono::{DateTime, Utc};
use neuroute_core::error::CoreError;
use neuroute_core::settings::{
    RuntimeSettings, RuntimeSettingsRepository, GATEWAY_SETTINGS_SINGLETON_ID,
};
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

use crate::DatabasePool;

fn map_db_err(context: &str, err: sqlx::Error) -> CoreError {
    if let sqlx::Error::Database(db_err) = &err {
        if db_err.code().as_deref() == Some("23503") {
            return CoreError::InvalidRequest(format!(
                "Referenced resource does not exist while {context}."
            ));
        }
        if db_err.code().as_deref() == Some("23514") {
            return CoreError::InvalidRequest(format!(
                "Setting value violates safe operational bounds while {context}."
            ));
        }
    }
    tracing::error!(error = %err, context = context, "PostgreSQL runtime settings error");
    CoreError::Internal(format!("Database error while {context}."))
}

fn row_to_settings(row: &PgRow) -> Result<RuntimeSettings, CoreError> {
    let default_api_key_rpm: i32 = row
        .try_get("default_api_key_rpm")
        .map_err(|e| map_db_err("read default_api_key_rpm", e))?;
    let login_rate_limit_rpm: i32 = row
        .try_get("login_rate_limit_rpm")
        .map_err(|e| map_db_err("read login_rate_limit_rpm", e))?;
    let retry_max_attempts: i32 = row
        .try_get("retry_max_attempts")
        .map_err(|e| map_db_err("read retry_max_attempts", e))?;
    let retry_initial_backoff_ms: i64 = row
        .try_get("retry_initial_backoff_ms")
        .map_err(|e| map_db_err("read retry_initial_backoff_ms", e))?;
    let retry_max_backoff_ms: i64 = row
        .try_get("retry_max_backoff_ms")
        .map_err(|e| map_db_err("read retry_max_backoff_ms", e))?;
    let cb_failure_threshold: i32 = row
        .try_get("cb_failure_threshold")
        .map_err(|e| map_db_err("read cb_failure_threshold", e))?;
    let cb_open_duration_secs: i64 = row
        .try_get("cb_open_duration_secs")
        .map_err(|e| map_db_err("read cb_open_duration_secs", e))?;
    let cb_half_open_max_probes: i32 = row
        .try_get("cb_half_open_max_probes")
        .map_err(|e| map_db_err("read cb_half_open_max_probes", e))?;
    let provider_max_concurrency: Option<i32> = row
        .try_get("provider_max_concurrency")
        .map_err(|e| map_db_err("read provider_max_concurrency", e))?;

    Ok(RuntimeSettings {
        gateway_display_name: row
            .try_get("gateway_display_name")
            .map_err(|e| map_db_err("read gateway_display_name", e))?,
        public_base_url: row
            .try_get("public_base_url")
            .map_err(|e| map_db_err("read public_base_url", e))?,
        default_routing_policy_id: row
            .try_get("default_routing_policy_id")
            .map_err(|e| map_db_err("read default_routing_policy_id", e))?,
        default_api_key_rpm: u32::try_from(default_api_key_rpm.max(1)).unwrap_or(60),
        login_rate_limit_rpm: u32::try_from(login_rate_limit_rpm.max(1)).unwrap_or(10),
        retry_max_attempts: u32::try_from(retry_max_attempts.max(1)).unwrap_or(2),
        retry_initial_backoff_ms: u64::try_from(retry_initial_backoff_ms.max(10)).unwrap_or(200),
        retry_max_backoff_ms: u64::try_from(retry_max_backoff_ms.max(10)).unwrap_or(2_000),
        cb_failure_threshold: u32::try_from(cb_failure_threshold.max(1)).unwrap_or(5),
        cb_open_duration_secs: u64::try_from(cb_open_duration_secs.max(1)).unwrap_or(30),
        cb_half_open_max_probes: u32::try_from(cb_half_open_max_probes.max(1)).unwrap_or(1),
        provider_max_concurrency: provider_max_concurrency
            .and_then(|v| usize::try_from(v).ok())
            .filter(|&v| v > 0),
        updated_by_user_id: row
            .try_get::<Option<Uuid>, _>("updated_by_user_id")
            .map_err(|e| map_db_err("read updated_by_user_id", e))?,
        updated_at: row
            .try_get::<DateTime<Utc>, _>("updated_at")
            .map_err(|e| map_db_err("read updated_at", e))?,
    })
}

#[async_trait]
impl RuntimeSettingsRepository for DatabasePool {
    async fn ensure_initialized(
        &self,
        defaults: &RuntimeSettings,
    ) -> Result<RuntimeSettings, CoreError> {
        defaults.validate()?;

        let default_rpm = i32::try_from(defaults.default_api_key_rpm).unwrap_or(60);
        let login_rpm = i32::try_from(defaults.login_rate_limit_rpm).unwrap_or(10);
        let retry_attempts = i32::try_from(defaults.retry_max_attempts).unwrap_or(2);
        let retry_initial = i64::try_from(defaults.retry_initial_backoff_ms).unwrap_or(200);
        let retry_max = i64::try_from(defaults.retry_max_backoff_ms).unwrap_or(2_000);
        let cb_threshold = i32::try_from(defaults.cb_failure_threshold).unwrap_or(5);
        let cb_open = i64::try_from(defaults.cb_open_duration_secs).unwrap_or(30);
        let cb_probes = i32::try_from(defaults.cb_half_open_max_probes).unwrap_or(1);
        let max_conc = defaults
            .provider_max_concurrency
            .and_then(|v| i32::try_from(v).ok());

        sqlx::query(
            r"
            INSERT INTO gateway_settings (
                id,
                gateway_display_name,
                public_base_url,
                default_routing_policy_id,
                default_api_key_rpm,
                login_rate_limit_rpm,
                retry_max_attempts,
                retry_initial_backoff_ms,
                retry_max_backoff_ms,
                cb_failure_threshold,
                cb_open_duration_secs,
                cb_half_open_max_probes,
                provider_max_concurrency,
                updated_by_user_id
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
            ON CONFLICT (id) DO NOTHING
            ",
        )
        .bind(GATEWAY_SETTINGS_SINGLETON_ID)
        .bind(defaults.gateway_display_name.trim())
        .bind(defaults.public_base_url.as_deref())
        .bind(defaults.default_routing_policy_id)
        .bind(default_rpm)
        .bind(login_rpm)
        .bind(retry_attempts)
        .bind(retry_initial)
        .bind(retry_max)
        .bind(cb_threshold)
        .bind(cb_open)
        .bind(cb_probes)
        .bind(max_conc)
        .bind(defaults.updated_by_user_id)
        .execute(self.inner())
        .await
        .map_err(|e| map_db_err("initialize gateway settings", e))?;

        self.get_settings().await?.ok_or_else(|| {
            CoreError::Internal("Gateway settings singleton row missing after init.".to_owned())
        })
    }

    async fn get_settings(&self) -> Result<Option<RuntimeSettings>, CoreError> {
        let row = sqlx::query(
            r"
            SELECT
                gateway_display_name,
                public_base_url,
                default_routing_policy_id,
                default_api_key_rpm,
                login_rate_limit_rpm,
                retry_max_attempts,
                retry_initial_backoff_ms,
                retry_max_backoff_ms,
                cb_failure_threshold,
                cb_open_duration_secs,
                cb_half_open_max_probes,
                provider_max_concurrency,
                updated_by_user_id,
                updated_at
            FROM gateway_settings
            WHERE id = $1
            LIMIT 1
            ",
        )
        .bind(GATEWAY_SETTINGS_SINGLETON_ID)
        .fetch_optional(self.inner())
        .await
        .map_err(|e| map_db_err("get gateway settings", e))?;

        row.as_ref().map(row_to_settings).transpose()
    }

    async fn save_settings(
        &self,
        settings: &RuntimeSettings,
    ) -> Result<RuntimeSettings, CoreError> {
        settings.validate()?;

        let default_rpm = i32::try_from(settings.default_api_key_rpm).unwrap_or(60);
        let login_rpm = i32::try_from(settings.login_rate_limit_rpm).unwrap_or(10);
        let retry_attempts = i32::try_from(settings.retry_max_attempts).unwrap_or(2);
        let retry_initial = i64::try_from(settings.retry_initial_backoff_ms).unwrap_or(200);
        let retry_max = i64::try_from(settings.retry_max_backoff_ms).unwrap_or(2_000);
        let cb_threshold = i32::try_from(settings.cb_failure_threshold).unwrap_or(5);
        let cb_open = i64::try_from(settings.cb_open_duration_secs).unwrap_or(30);
        let cb_probes = i32::try_from(settings.cb_half_open_max_probes).unwrap_or(1);
        let max_conc = settings
            .provider_max_concurrency
            .and_then(|v| i32::try_from(v).ok());

        let row = sqlx::query(
            r"
            INSERT INTO gateway_settings (
                id,
                gateway_display_name,
                public_base_url,
                default_routing_policy_id,
                default_api_key_rpm,
                login_rate_limit_rpm,
                retry_max_attempts,
                retry_initial_backoff_ms,
                retry_max_backoff_ms,
                cb_failure_threshold,
                cb_open_duration_secs,
                cb_half_open_max_probes,
                provider_max_concurrency,
                updated_by_user_id,
                updated_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, NOW())
            ON CONFLICT (id) DO UPDATE SET
                gateway_display_name = EXCLUDED.gateway_display_name,
                public_base_url = EXCLUDED.public_base_url,
                default_routing_policy_id = EXCLUDED.default_routing_policy_id,
                default_api_key_rpm = EXCLUDED.default_api_key_rpm,
                login_rate_limit_rpm = EXCLUDED.login_rate_limit_rpm,
                retry_max_attempts = EXCLUDED.retry_max_attempts,
                retry_initial_backoff_ms = EXCLUDED.retry_initial_backoff_ms,
                retry_max_backoff_ms = EXCLUDED.retry_max_backoff_ms,
                cb_failure_threshold = EXCLUDED.cb_failure_threshold,
                cb_open_duration_secs = EXCLUDED.cb_open_duration_secs,
                cb_half_open_max_probes = EXCLUDED.cb_half_open_max_probes,
                provider_max_concurrency = EXCLUDED.provider_max_concurrency,
                updated_by_user_id = EXCLUDED.updated_by_user_id,
                updated_at = NOW()
            RETURNING
                gateway_display_name,
                public_base_url,
                default_routing_policy_id,
                default_api_key_rpm,
                login_rate_limit_rpm,
                retry_max_attempts,
                retry_initial_backoff_ms,
                retry_max_backoff_ms,
                cb_failure_threshold,
                cb_open_duration_secs,
                cb_half_open_max_probes,
                provider_max_concurrency,
                updated_by_user_id,
                updated_at
            ",
        )
        .bind(GATEWAY_SETTINGS_SINGLETON_ID)
        .bind(settings.gateway_display_name.trim())
        .bind(settings.public_base_url.as_deref())
        .bind(settings.default_routing_policy_id)
        .bind(default_rpm)
        .bind(login_rpm)
        .bind(retry_attempts)
        .bind(retry_initial)
        .bind(retry_max)
        .bind(cb_threshold)
        .bind(cb_open)
        .bind(cb_probes)
        .bind(max_conc)
        .bind(settings.updated_by_user_id)
        .fetch_one(self.inner())
        .await
        .map_err(|e| map_db_err("save gateway settings", e))?;

        row_to_settings(&row)
    }
}
