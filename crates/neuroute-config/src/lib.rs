use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use base64::engine::general_purpose::{STANDARD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use neuroute_core::types::{Environment, SecretString};
use serde::Deserialize;
use thiserror::Error;
use url::Url;

const DEFAULT_HOST: &str = "127.0.0.1";
const DEFAULT_PORT: u16 = 8080;
const DEFAULT_REQUEST_BODY_LIMIT_BYTES: usize = 2 * 1024 * 1024; // 2 MiB
const DEFAULT_SHUTDOWN_TIMEOUT_SECS: u64 = 30;
const DEFAULT_SHUTDOWN_STREAM_GRACE_SECS: u64 = 5;
const DEFAULT_READINESS_TIMEOUT_MS: u64 = 2_000;
const DEFAULT_METRICS_ENABLED: bool = true;
const MIN_METRICS_TOKEN_LEN: usize = 16;
const DEFAULT_OTEL_ENABLED: bool = false;
const DEFAULT_OTEL_SERVICE_NAME: &str = "neuroute-gateway";
const DEFAULT_OTEL_SAMPLE_RATIO: f64 = 1.0;
const DEFAULT_DB_MAX_CONNECTIONS: u32 = 10;
const DEFAULT_DB_ACQUIRE_TIMEOUT_MS: u64 = 5_000;
const DEFAULT_DB_RUN_MIGRATIONS: bool = true;
const DEFAULT_MASTER_KEY_VERSION: &str = "v1";
const MIN_MASTER_KEY_BYTES: usize = 32;
const MIN_ADMIN_BOOTSTRAP_TOKEN_LEN: usize = 16;
const DEFAULT_RETRY_MAX_ATTEMPTS: u32 = 2;
const DEFAULT_RETRY_INITIAL_BACKOFF_MS: u64 = 200;
const DEFAULT_RETRY_MAX_BACKOFF_MS: u64 = 2_000;
const DEFAULT_CB_FAILURE_THRESHOLD: u32 = 5;
const DEFAULT_CB_OPEN_SECS: u64 = 30;
const DEFAULT_CB_HALF_OPEN_MAX_PROBES: u32 = 1;
const DEFAULT_RATE_LIMIT_RPM: u32 = 60;
const DEFAULT_LOGIN_RATE_LIMIT_RPM: u32 = 10;
const DEFAULT_SESSION_TTL_HOURS: u64 = 24;

/// Validated logging level (`NEUROUTE_LOG_LEVEL`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for LogLevel {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "trace" => Ok(Self::Trace),
            "debug" => Ok(Self::Debug),
            "info" => Ok(Self::Info),
            "warn" => Ok(Self::Warn),
            "error" => Ok(Self::Error),
            other => Err(format!(
                "invalid NEUROUTE_LOG_LEVEL '{other}': expected one of trace, debug, info, warn, error"
            )),
        }
    }
}

/// Errors produced when loading or validating startup configuration.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read configuration file '{path}': {source}")]
    FileRead {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("unsupported configuration file extension for '{0}': expected .toml, .yaml, or .yml")]
    UnsupportedFormat(PathBuf),

    #[error("failed to parse TOML configuration file '{path}': {source}")]
    TomlParse {
        path: PathBuf,
        #[source]
        source: Box<toml::de::Error>,
    },

    #[error("failed to parse YAML configuration file '{path}': {source}")]
    YamlParse {
        path: PathBuf,
        #[source]
        source: Box<serde_yaml_ng::Error>,
    },

    #[error("configuration validation failed:\n - {}", .0.join("\n - "))]
    Validation(Vec<String>),
}

/// Validated root configuration for NEUROUTE.
#[derive(Debug, Clone)]
pub struct AppConfig {
    pub env: Environment,
    pub server: ServerConfig,
    pub database: DatabaseConfig,
    pub redis: RedisConfig,
    pub logging: LoggingConfig,
    pub observability: ObservabilityConfig,
    pub security: SecurityConfig,
    pub failover: FailoverConfig,
}

impl AppConfig {
    /// Loads configuration from optional `NEUROUTE_CONFIG_FILE` (YAML/TOML) overlaid with
    /// process environment variables, then validates all settings before startup.
    ///
    /// # Errors
    /// Returns [`ConfigError`] if the file cannot be read/parsed or validation fails.
    pub fn load() -> Result<Self, ConfigError> {
        let env_map: HashMap<String, String> = std::env::vars().collect();
        Self::load_from_sources(None, &env_map)
    }

    /// Loads and validates configuration from an explicit optional config file path and an
    /// injected environment variable map (deterministic and safe for parallel unit tests).
    ///
    /// Precedence: Safe Defaults < Config File (YAML/TOML) < Environment Variables.
    ///
    /// # Errors
    /// Returns [`ConfigError`] if parsing or startup validation fails.
    pub fn load_from_sources(
        explicit_config_path: Option<&Path>,
        env_map: &HashMap<String, String>,
    ) -> Result<Self, ConfigError> {
        let config_path = explicit_config_path.map(Path::to_path_buf).or_else(|| {
            env_map
                .get("NEUROUTE_CONFIG_FILE")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        });

        let file_cfg = match config_path {
            Some(ref path) => load_file_config(path)?,
            None => FileConfig::default(),
        };

        let mut errors = Vec::new();

        // 1. NEUROUTE_ENV
        let env = resolve_env(&file_cfg, env_map, &mut errors);

        // 2. Server settings
        let host = env_non_empty(env_map, "NEUROUTE_HOST")
            .or_else(|| file_cfg.server.as_ref().and_then(|s| s.host.clone()))
            .unwrap_or_else(|| DEFAULT_HOST.to_owned());
        validate_host(&host, &mut errors);

        let port = resolve_port(&file_cfg, env_map, &mut errors);

        let request_body_limit_bytes = resolve_usize(
            env_map,
            "NEUROUTE_REQUEST_BODY_LIMIT_BYTES",
            file_cfg
                .server
                .as_ref()
                .and_then(|s| s.request_body_limit_bytes),
            DEFAULT_REQUEST_BODY_LIMIT_BYTES,
            &mut errors,
        );
        if request_body_limit_bytes == 0 {
            errors.push("server.request_body_limit_bytes must be greater than 0".to_owned());
        }

        let shutdown_timeout_secs = resolve_u64(
            env_map,
            "NEUROUTE_SHUTDOWN_TIMEOUT_SECS",
            file_cfg
                .server
                .as_ref()
                .and_then(|s| s.shutdown_timeout_secs),
            DEFAULT_SHUTDOWN_TIMEOUT_SECS,
            &mut errors,
        );
        if shutdown_timeout_secs == 0 {
            errors.push("server.shutdown_timeout_secs must be greater than 0".to_owned());
        }

        let default_stream_grace =
            DEFAULT_SHUTDOWN_STREAM_GRACE_SECS.min(shutdown_timeout_secs.max(1));
        let shutdown_stream_grace_secs = resolve_u64(
            env_map,
            "NEUROUTE_SHUTDOWN_STREAM_GRACE_SECS",
            file_cfg
                .server
                .as_ref()
                .and_then(|s| s.shutdown_stream_grace_secs),
            default_stream_grace,
            &mut errors,
        );
        if shutdown_stream_grace_secs == 0 {
            errors.push("server.shutdown_stream_grace_secs must be greater than 0".to_owned());
        } else if shutdown_timeout_secs > 0 && shutdown_stream_grace_secs > shutdown_timeout_secs {
            errors.push(
                "server.shutdown_stream_grace_secs must be <= server.shutdown_timeout_secs"
                    .to_owned(),
            );
        }

        let readiness_timeout_ms = resolve_u64(
            env_map,
            "NEUROUTE_READINESS_TIMEOUT_MS",
            file_cfg
                .server
                .as_ref()
                .and_then(|s| s.readiness_timeout_ms),
            DEFAULT_READINESS_TIMEOUT_MS,
            &mut errors,
        );
        if readiness_timeout_ms == 0 {
            errors.push("server.readiness_timeout_ms must be greater than 0".to_owned());
        }

        let dashboard_dir = env_non_empty(env_map, "NEUROUTE_DASHBOARD_DIR")
            .or_else(|| {
                file_cfg
                    .server
                    .as_ref()
                    .and_then(|s| s.dashboard_dir.clone())
            })
            .map(PathBuf::from);
        if let Some(ref dir) = dashboard_dir {
            if !dir.is_dir() || !dir.join("index.html").is_file() {
                errors.push(format!(
                    "NEUROUTE_DASHBOARD_DIR '{}' must be an existing directory containing index.html",
                    dir.display()
                ));
            }
        }

        // 3. Database settings
        let db_url_raw = env_non_empty(env_map, "DATABASE_URL")
            .or_else(|| file_cfg.database.as_ref().and_then(|d| d.url.clone()));
        let db_url = match db_url_raw {
            Some(url_str) => {
                validate_url_scheme(
                    &url_str,
                    "DATABASE_URL",
                    &["postgres", "postgresql"],
                    &mut errors,
                );
                SecretString::new(url_str)
            }
            None => {
                errors
                    .push("DATABASE_URL is required and must be a valid PostgreSQL URL".to_owned());
                SecretString::new(String::new())
            }
        };

        let max_connections = resolve_u32(
            env_map,
            "NEUROUTE_DB_MAX_CONNECTIONS",
            file_cfg.database.as_ref().and_then(|d| d.max_connections),
            DEFAULT_DB_MAX_CONNECTIONS,
            &mut errors,
        );
        if max_connections == 0 {
            errors.push("database.max_connections must be at least 1".to_owned());
        }

        let acquire_timeout_ms = resolve_u64(
            env_map,
            "NEUROUTE_DB_ACQUIRE_TIMEOUT_MS",
            file_cfg
                .database
                .as_ref()
                .and_then(|d| d.acquire_timeout_ms),
            DEFAULT_DB_ACQUIRE_TIMEOUT_MS,
            &mut errors,
        );
        if acquire_timeout_ms == 0 {
            errors.push("database.acquire_timeout_ms must be greater than 0".to_owned());
        }

        let run_migrations = resolve_bool(
            env_map,
            "NEUROUTE_DB_RUN_MIGRATIONS",
            file_cfg.database.as_ref().and_then(|d| d.run_migrations),
            DEFAULT_DB_RUN_MIGRATIONS,
            &mut errors,
        );

        // 4. Optional Redis URL
        let redis_url = env_non_empty(env_map, "REDIS_URL")
            .or_else(|| file_cfg.redis.as_ref().and_then(|r| r.url.clone()))
            .map(|url_str| {
                validate_url_scheme(&url_str, "REDIS_URL", &["redis", "rediss"], &mut errors);
                SecretString::new(url_str)
            });

        // 5. Logging & Observability (Prometheus /metrics & OpenTelemetry OTLP)
        let log_level = resolve_log_level(&file_cfg, env_map, &mut errors);

        let metrics_enabled = resolve_bool(
            env_map,
            "NEUROUTE_METRICS_ENABLED",
            file_cfg
                .observability
                .as_ref()
                .and_then(|o| o.metrics_enabled),
            DEFAULT_METRICS_ENABLED,
            &mut errors,
        );
        let metrics_bearer_token = env_non_empty(env_map, "NEUROUTE_METRICS_TOKEN")
            .or_else(|| {
                file_cfg
                    .observability
                    .as_ref()
                    .and_then(|o| o.metrics_bearer_token.clone())
            })
            .map(SecretString::new);
        if let Some(token) = &metrics_bearer_token {
            if token.expose_secret().len() < MIN_METRICS_TOKEN_LEN {
                errors.push(format!(
                    "NEUROUTE_METRICS_TOKEN must be at least {MIN_METRICS_TOKEN_LEN} characters when configured"
                ));
            }
        }

        let otel_enabled = resolve_bool(
            env_map,
            "NEUROUTE_OTEL_ENABLED",
            file_cfg.observability.as_ref().and_then(|o| o.otel_enabled),
            DEFAULT_OTEL_ENABLED,
            &mut errors,
        );
        let otel_exporter_otlp_endpoint =
            env_non_empty(env_map, "NEUROUTE_OTEL_EXPORTER_OTLP_ENDPOINT").or_else(|| {
                file_cfg
                    .observability
                    .as_ref()
                    .and_then(|o| o.otel_exporter_otlp_endpoint.clone())
            });
        if let Some(ref endpoint) = otel_exporter_otlp_endpoint {
            validate_url_scheme(
                endpoint,
                "NEUROUTE_OTEL_EXPORTER_OTLP_ENDPOINT",
                &["http", "https"],
                &mut errors,
            );
        } else if otel_enabled {
            errors.push(
                "NEUROUTE_OTEL_EXPORTER_OTLP_ENDPOINT is required when NEUROUTE_OTEL_ENABLED=true"
                    .to_owned(),
            );
        }

        let otel_service_name = env_non_empty(env_map, "NEUROUTE_OTEL_SERVICE_NAME")
            .or_else(|| {
                file_cfg
                    .observability
                    .as_ref()
                    .and_then(|o| o.otel_service_name.clone())
            })
            .unwrap_or_else(|| DEFAULT_OTEL_SERVICE_NAME.to_owned());
        if otel_service_name.trim().is_empty() || otel_service_name.len() > 128 {
            errors
                .push("NEUROUTE_OTEL_SERVICE_NAME must be between 1 and 128 characters".to_owned());
        }

        let otel_sample_ratio = resolve_f64(
            env_map,
            "NEUROUTE_OTEL_SAMPLE_RATIO",
            file_cfg
                .observability
                .as_ref()
                .and_then(|o| o.otel_sample_ratio),
            DEFAULT_OTEL_SAMPLE_RATIO,
            &mut errors,
        );
        if !otel_sample_ratio.is_finite() || !(0.0..=1.0).contains(&otel_sample_ratio) {
            errors.push("NEUROUTE_OTEL_SAMPLE_RATIO must be between 0.0 and 1.0".to_owned());
        }

        // 6. Security settings (Master key, SSRF policy, Admin bootstrap guard)
        let master_key_file_raw =
            env_non_empty(env_map, "NEUROUTE_MASTER_KEY_FILE").or_else(|| {
                file_cfg
                    .security
                    .as_ref()
                    .and_then(|s| s.master_key_file.clone())
            });
        let master_key_file = match master_key_file_raw {
            Some(path_str) => {
                let path = PathBuf::from(path_str);
                validate_master_key_file(&path, &mut errors);
                path
            }
            None => {
                errors.push(
                    "NEUROUTE_MASTER_KEY_FILE is required and must point to a readable key file containing at least 32 bytes"
                        .to_owned(),
                );
                PathBuf::new()
            }
        };

        let master_key_version = env_non_empty(env_map, "NEUROUTE_MASTER_KEY_VERSION")
            .or_else(|| {
                file_cfg
                    .security
                    .as_ref()
                    .and_then(|s| s.master_key_version.clone())
            })
            .unwrap_or_else(|| DEFAULT_MASTER_KEY_VERSION.to_owned());
        if master_key_version.trim().is_empty() || master_key_version.len() > 50 {
            errors
                .push("NEUROUTE_MASTER_KEY_VERSION must be between 1 and 50 characters".to_owned());
        }

        let ssrf_allow_http = resolve_bool(
            env_map,
            "NEUROUTE_SSRF_ALLOW_HTTP",
            file_cfg.security.as_ref().and_then(|s| s.ssrf_allow_http),
            false,
            &mut errors,
        );
        if env.is_production() && ssrf_allow_http {
            errors.push(
                "NEUROUTE_SSRF_ALLOW_HTTP=true is forbidden when NEUROUTE_ENV=production (NFR-SEC-001)"
                    .to_owned(),
            );
        }

        let ssrf_allow_private_networks = resolve_bool(
            env_map,
            "NEUROUTE_SSRF_ALLOW_PRIVATE_NETWORKS",
            file_cfg
                .security
                .as_ref()
                .and_then(|s| s.ssrf_allow_private_networks),
            false,
            &mut errors,
        );

        let ssrf_allowed_hosts = resolve_string_list(
            env_map,
            "NEUROUTE_SSRF_ALLOWED_HOSTS",
            file_cfg
                .security
                .as_ref()
                .and_then(|s| s.ssrf_allowed_hosts.clone()),
        );

        let admin_bootstrap_token = env_non_empty(env_map, "NEUROUTE_ADMIN_BOOTSTRAP_TOKEN")
            .or_else(|| {
                file_cfg
                    .security
                    .as_ref()
                    .and_then(|s| s.admin_bootstrap_token.clone())
            })
            .map(SecretString::new);

        if matches!(env, Environment::Staging | Environment::Production) {
            match &admin_bootstrap_token {
                Some(token) if token.expose_secret().len() >= MIN_ADMIN_BOOTSTRAP_TOKEN_LEN => {}
                Some(_) => {
                    errors.push(format!(
                        "NEUROUTE_ADMIN_BOOTSTRAP_TOKEN must be at least {MIN_ADMIN_BOOTSTRAP_TOKEN_LEN} characters in {env}"
                    ));
                }
                None => {
                    errors.push(format!(
                        "NEUROUTE_ADMIN_BOOTSTRAP_TOKEN is required when NEUROUTE_ENV={env} (NFR-SEC-007)"
                    ));
                }
            }
        } else if let Some(token) = &admin_bootstrap_token {
            if token.expose_secret().len() < MIN_ADMIN_BOOTSTRAP_TOKEN_LEN {
                errors.push(format!(
                    "NEUROUTE_ADMIN_BOOTSTRAP_TOKEN must be at least {MIN_ADMIN_BOOTSTRAP_TOKEN_LEN} characters when configured"
                ));
            }
        }

        let default_require_api_key = matches!(env, Environment::Staging | Environment::Production);
        let require_api_key = resolve_bool(
            env_map,
            "NEUROUTE_REQUIRE_API_KEY",
            file_cfg.security.as_ref().and_then(|s| s.require_api_key),
            default_require_api_key,
            &mut errors,
        );
        if matches!(env, Environment::Staging | Environment::Production) && !require_api_key {
            errors.push(format!(
                "NEUROUTE_REQUIRE_API_KEY=false is forbidden when NEUROUTE_ENV={env} (NFR-SEC-004)"
            ));
        }

        let rate_limit_default_rpm = resolve_u32(
            env_map,
            "NEUROUTE_RATE_LIMIT_DEFAULT_RPM",
            file_cfg
                .security
                .as_ref()
                .and_then(|s| s.rate_limit_default_rpm),
            DEFAULT_RATE_LIMIT_RPM,
            &mut errors,
        );
        if rate_limit_default_rpm == 0 {
            errors.push("NEUROUTE_RATE_LIMIT_DEFAULT_RPM must be at least 1".to_owned());
        }

        let login_rate_limit_rpm = resolve_u32(
            env_map,
            "NEUROUTE_LOGIN_RATE_LIMIT_RPM",
            file_cfg
                .security
                .as_ref()
                .and_then(|s| s.login_rate_limit_rpm),
            DEFAULT_LOGIN_RATE_LIMIT_RPM,
            &mut errors,
        );
        if login_rate_limit_rpm == 0 {
            errors.push("NEUROUTE_LOGIN_RATE_LIMIT_RPM must be at least 1".to_owned());
        }

        let session_ttl_hours = resolve_u64(
            env_map,
            "NEUROUTE_SESSION_TTL_HOURS",
            file_cfg.security.as_ref().and_then(|s| s.session_ttl_hours),
            DEFAULT_SESSION_TTL_HOURS,
            &mut errors,
        );
        if session_ttl_hours == 0 {
            errors.push("NEUROUTE_SESSION_TTL_HOURS must be at least 1".to_owned());
        }

        let default_cookie_secure = matches!(env, Environment::Staging | Environment::Production);
        let session_cookie_secure = resolve_bool(
            env_map,
            "NEUROUTE_SESSION_COOKIE_SECURE",
            file_cfg
                .security
                .as_ref()
                .and_then(|s| s.session_cookie_secure),
            default_cookie_secure,
            &mut errors,
        );
        if env.is_production() && !session_cookie_secure {
            errors.push(
                "NEUROUTE_SESSION_COOKIE_SECURE=false is forbidden when NEUROUTE_ENV=production (NFR-SEC-010)"
                    .to_owned(),
            );
        }

        let bootstrap_admin_email = env_non_empty(env_map, "NEUROUTE_BOOTSTRAP_ADMIN_EMAIL")
            .or_else(|| {
                file_cfg
                    .security
                    .as_ref()
                    .and_then(|s| s.bootstrap_admin_email.clone())
            });
        let bootstrap_admin_password = env_non_empty(env_map, "NEUROUTE_BOOTSTRAP_ADMIN_PASSWORD")
            .or_else(|| {
                file_cfg
                    .security
                    .as_ref()
                    .and_then(|s| s.bootstrap_admin_password.clone())
            })
            .map(SecretString::new);

        match (&bootstrap_admin_email, &bootstrap_admin_password) {
            (Some(email), Some(pw)) => {
                if !email.contains('@') || email.len() > 255 {
                    errors.push(
                        "NEUROUTE_BOOTSTRAP_ADMIN_EMAIL must be a valid email address".to_owned(),
                    );
                }
                if pw.expose_secret().len() < 8 {
                    errors.push(
                        "NEUROUTE_BOOTSTRAP_ADMIN_PASSWORD must be at least 8 characters"
                            .to_owned(),
                    );
                }
            }
            (Some(_), None) | (None, Some(_)) => {
                errors.push(
                    "NEUROUTE_BOOTSTRAP_ADMIN_EMAIL and NEUROUTE_BOOTSTRAP_ADMIN_PASSWORD must both be configured together"
                        .to_owned(),
                );
            }
            (None, None) => {}
        }

        // 7. Failover, safe retry, circuit breaker, and concurrency limits
        let retry_max_attempts = resolve_u32(
            env_map,
            "NEUROUTE_RETRY_MAX_ATTEMPTS",
            file_cfg.failover.as_ref().and_then(|f| f.max_attempts),
            DEFAULT_RETRY_MAX_ATTEMPTS,
            &mut errors,
        );
        if !(1..=10).contains(&retry_max_attempts) {
            errors.push("NEUROUTE_RETRY_MAX_ATTEMPTS must be between 1 and 10".to_owned());
        }

        let retry_initial_backoff_ms = resolve_u64(
            env_map,
            "NEUROUTE_RETRY_INITIAL_BACKOFF_MS",
            file_cfg
                .failover
                .as_ref()
                .and_then(|f| f.initial_backoff_ms),
            DEFAULT_RETRY_INITIAL_BACKOFF_MS,
            &mut errors,
        );
        if retry_initial_backoff_ms < 10 {
            errors.push("NEUROUTE_RETRY_INITIAL_BACKOFF_MS must be at least 10".to_owned());
        }

        let retry_max_backoff_ms = resolve_u64(
            env_map,
            "NEUROUTE_RETRY_MAX_BACKOFF_MS",
            file_cfg.failover.as_ref().and_then(|f| f.max_backoff_ms),
            DEFAULT_RETRY_MAX_BACKOFF_MS,
            &mut errors,
        );
        if retry_max_backoff_ms < retry_initial_backoff_ms {
            errors.push(
                "NEUROUTE_RETRY_MAX_BACKOFF_MS must be >= NEUROUTE_RETRY_INITIAL_BACKOFF_MS"
                    .to_owned(),
            );
        }

        let allow_unsafe_retry = resolve_bool(
            env_map,
            "NEUROUTE_ALLOW_UNSAFE_RETRY",
            file_cfg
                .failover
                .as_ref()
                .and_then(|f| f.allow_unsafe_retry),
            false,
            &mut errors,
        );

        let cb_failure_threshold = resolve_u32(
            env_map,
            "NEUROUTE_CB_FAILURE_THRESHOLD",
            file_cfg
                .failover
                .as_ref()
                .and_then(|f| f.cb_failure_threshold),
            DEFAULT_CB_FAILURE_THRESHOLD,
            &mut errors,
        );
        if cb_failure_threshold == 0 {
            errors.push("NEUROUTE_CB_FAILURE_THRESHOLD must be at least 1".to_owned());
        }

        let cb_open_secs = resolve_u64(
            env_map,
            "NEUROUTE_CB_OPEN_SECS",
            file_cfg.failover.as_ref().and_then(|f| f.cb_open_secs),
            DEFAULT_CB_OPEN_SECS,
            &mut errors,
        );
        if cb_open_secs == 0 {
            errors.push("NEUROUTE_CB_OPEN_SECS must be at least 1".to_owned());
        }

        let cb_half_open_max_probes = resolve_u32(
            env_map,
            "NEUROUTE_CB_HALF_OPEN_MAX_PROBES",
            file_cfg
                .failover
                .as_ref()
                .and_then(|f| f.cb_half_open_max_probes),
            DEFAULT_CB_HALF_OPEN_MAX_PROBES,
            &mut errors,
        );
        if cb_half_open_max_probes == 0 {
            errors.push("NEUROUTE_CB_HALF_OPEN_MAX_PROBES must be at least 1".to_owned());
        }

        let provider_max_concurrency = match env_non_empty(
            env_map,
            "NEUROUTE_PROVIDER_MAX_CONCURRENCY",
        ) {
            Some(raw) => match raw.parse::<usize>() {
                Ok(0) => {
                    errors.push(
                        "NEUROUTE_PROVIDER_MAX_CONCURRENCY must be at least 1 when configured"
                            .to_owned(),
                    );
                    None
                }
                Ok(v) => Some(v),
                Err(_) => {
                    errors.push(format!(
                        "invalid NEUROUTE_PROVIDER_MAX_CONCURRENCY '{raw}': expected a positive integer"
                    ));
                    None
                }
            },
            None => {
                let file_val = file_cfg
                    .failover
                    .as_ref()
                    .and_then(|f| f.provider_max_concurrency);
                if file_val == Some(0) {
                    errors.push(
                        "failover.provider_max_concurrency must be at least 1 when configured"
                            .to_owned(),
                    );
                }
                file_val
            }
        };

        if !errors.is_empty() {
            return Err(ConfigError::Validation(errors));
        }

        Ok(Self {
            env,
            server: ServerConfig {
                host,
                port,
                request_body_limit_bytes,
                shutdown_timeout_secs,
                shutdown_stream_grace_secs,
                readiness_timeout_ms,
                dashboard_dir,
            },
            database: DatabaseConfig {
                url: db_url,
                max_connections,
                acquire_timeout_ms,
                run_migrations,
            },
            redis: RedisConfig { url: redis_url },
            logging: LoggingConfig { level: log_level },
            observability: ObservabilityConfig {
                metrics_enabled,
                metrics_bearer_token,
                otel_enabled,
                otel_exporter_otlp_endpoint,
                otel_service_name,
                otel_sample_ratio,
            },
            security: SecurityConfig {
                master_key_file,
                master_key_version,
                ssrf_allow_http,
                ssrf_allow_private_networks,
                ssrf_allowed_hosts,
                admin_bootstrap_token,
                require_api_key,
                rate_limit_default_rpm,
                login_rate_limit_rpm,
                session_ttl_hours,
                session_cookie_secure,
                bootstrap_admin_email,
                bootstrap_admin_password,
            },
            failover: FailoverConfig {
                max_attempts: retry_max_attempts,
                initial_backoff_ms: retry_initial_backoff_ms,
                max_backoff_ms: retry_max_backoff_ms,
                allow_unsafe_retry,
                cb_failure_threshold,
                cb_open_secs,
                cb_half_open_max_probes,
                provider_max_concurrency,
            },
        })
    }

    #[must_use]
    pub fn bind_address(&self) -> String {
        format!("{}:{}", self.server.host, self.server.port)
    }
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub request_body_limit_bytes: usize,
    pub shutdown_timeout_secs: u64,
    pub shutdown_stream_grace_secs: u64,
    pub readiness_timeout_ms: u64,
    pub dashboard_dir: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct DatabaseConfig {
    pub url: SecretString,
    pub max_connections: u32,
    pub acquire_timeout_ms: u64,
    pub run_migrations: bool,
}

#[derive(Debug, Clone)]
pub struct RedisConfig {
    pub url: Option<SecretString>,
}

#[derive(Debug, Clone)]
pub struct LoggingConfig {
    pub level: LogLevel,
}

#[derive(Debug, Clone)]
pub struct ObservabilityConfig {
    pub metrics_enabled: bool,
    pub metrics_bearer_token: Option<SecretString>,
    pub otel_enabled: bool,
    pub otel_exporter_otlp_endpoint: Option<String>,
    pub otel_service_name: String,
    pub otel_sample_ratio: f64,
}

#[derive(Debug, Clone)]
pub struct SecurityConfig {
    pub master_key_file: PathBuf,
    pub master_key_version: String,
    pub ssrf_allow_http: bool,
    pub ssrf_allow_private_networks: bool,
    pub ssrf_allowed_hosts: Vec<String>,
    pub admin_bootstrap_token: Option<SecretString>,
    pub require_api_key: bool,
    pub rate_limit_default_rpm: u32,
    pub login_rate_limit_rpm: u32,
    pub session_ttl_hours: u64,
    pub session_cookie_secure: bool,
    pub bootstrap_admin_email: Option<String>,
    pub bootstrap_admin_password: Option<SecretString>,
}

#[derive(Debug, Clone)]
pub struct FailoverConfig {
    pub max_attempts: u32,
    pub initial_backoff_ms: u64,
    pub max_backoff_ms: u64,
    pub allow_unsafe_retry: bool,
    pub cb_failure_threshold: u32,
    pub cb_open_secs: u64,
    pub cb_half_open_max_probes: u32,
    pub provider_max_concurrency: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileConfig {
    env: Option<String>,
    server: Option<FileServerConfig>,
    database: Option<FileDatabaseConfig>,
    redis: Option<FileRedisConfig>,
    logging: Option<FileLoggingConfig>,
    observability: Option<FileObservabilityConfig>,
    security: Option<FileSecurityConfig>,
    failover: Option<FileFailoverConfig>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileServerConfig {
    host: Option<String>,
    port: Option<u16>,
    request_body_limit_bytes: Option<usize>,
    shutdown_timeout_secs: Option<u64>,
    shutdown_stream_grace_secs: Option<u64>,
    readiness_timeout_ms: Option<u64>,
    dashboard_dir: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileDatabaseConfig {
    url: Option<String>,
    max_connections: Option<u32>,
    acquire_timeout_ms: Option<u64>,
    run_migrations: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileRedisConfig {
    url: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileLoggingConfig {
    level: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileObservabilityConfig {
    metrics_enabled: Option<bool>,
    metrics_bearer_token: Option<String>,
    otel_enabled: Option<bool>,
    otel_exporter_otlp_endpoint: Option<String>,
    otel_service_name: Option<String>,
    otel_sample_ratio: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileSecurityConfig {
    master_key_file: Option<String>,
    master_key_version: Option<String>,
    ssrf_allow_http: Option<bool>,
    ssrf_allow_private_networks: Option<bool>,
    ssrf_allowed_hosts: Option<Vec<String>>,
    admin_bootstrap_token: Option<String>,
    require_api_key: Option<bool>,
    rate_limit_default_rpm: Option<u32>,
    login_rate_limit_rpm: Option<u32>,
    session_ttl_hours: Option<u64>,
    session_cookie_secure: Option<bool>,
    bootstrap_admin_email: Option<String>,
    bootstrap_admin_password: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileFailoverConfig {
    max_attempts: Option<u32>,
    initial_backoff_ms: Option<u64>,
    max_backoff_ms: Option<u64>,
    allow_unsafe_retry: Option<bool>,
    cb_failure_threshold: Option<u32>,
    cb_open_secs: Option<u64>,
    cb_half_open_max_probes: Option<u32>,
    provider_max_concurrency: Option<usize>,
}

fn load_file_config(path: &Path) -> Result<FileConfig, ConfigError> {
    let content = fs::read_to_string(path).map_err(|source| ConfigError::FileRead {
        path: path.to_path_buf(),
        source,
    })?;

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);

    match ext.as_deref() {
        Some("toml") => toml::from_str(&content).map_err(|source| ConfigError::TomlParse {
            path: path.to_path_buf(),
            source: Box::new(source),
        }),
        Some("yaml" | "yml") => {
            serde_yaml_ng::from_str(&content).map_err(|source| ConfigError::YamlParse {
                path: path.to_path_buf(),
                source: Box::new(source),
            })
        }
        _ => Err(ConfigError::UnsupportedFormat(path.to_path_buf())),
    }
}

fn env_non_empty(env_map: &HashMap<String, String>, key: &str) -> Option<String> {
    env_map
        .get(key)
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

fn resolve_env(
    file_cfg: &FileConfig,
    env_map: &HashMap<String, String>,
    errors: &mut Vec<String>,
) -> Environment {
    let raw = env_non_empty(env_map, "NEUROUTE_ENV").or_else(|| file_cfg.env.clone());
    match raw {
        Some(value) => match Environment::from_str(&value) {
            Ok(env) => env,
            Err(err) => {
                errors.push(err);
                Environment::Development
            }
        },
        None => Environment::Development,
    }
}

fn resolve_port(
    file_cfg: &FileConfig,
    env_map: &HashMap<String, String>,
    errors: &mut Vec<String>,
) -> u16 {
    if let Some(raw) = env_non_empty(env_map, "NEUROUTE_PORT") {
        match raw.parse::<u16>() {
            Ok(0) => {
                errors.push("NEUROUTE_PORT must be between 1 and 65535 (got 0)".to_owned());
                DEFAULT_PORT
            }
            Ok(port) => port,
            Err(_) => {
                errors.push(format!(
                    "invalid NEUROUTE_PORT '{raw}': expected an integer between 1 and 65535"
                ));
                DEFAULT_PORT
            }
        }
    } else if let Some(port) = file_cfg.server.as_ref().and_then(|s| s.port) {
        if port == 0 {
            errors.push("server.port must be between 1 and 65535 (got 0)".to_owned());
            DEFAULT_PORT
        } else {
            port
        }
    } else {
        DEFAULT_PORT
    }
}

fn resolve_log_level(
    file_cfg: &FileConfig,
    env_map: &HashMap<String, String>,
    errors: &mut Vec<String>,
) -> LogLevel {
    let raw = env_non_empty(env_map, "NEUROUTE_LOG_LEVEL")
        .or_else(|| file_cfg.logging.as_ref().and_then(|l| l.level.clone()));
    match raw {
        Some(value) => match LogLevel::from_str(&value) {
            Ok(level) => level,
            Err(err) => {
                errors.push(err);
                LogLevel::Info
            }
        },
        None => LogLevel::Info,
    }
}

fn resolve_u32(
    env_map: &HashMap<String, String>,
    env_key: &str,
    file_val: Option<u32>,
    default: u32,
    errors: &mut Vec<String>,
) -> u32 {
    if let Some(raw) = env_non_empty(env_map, env_key) {
        match raw.parse::<u32>() {
            Ok(v) => v,
            Err(_) => {
                errors.push(format!(
                    "invalid {env_key} '{raw}': expected a positive integer"
                ));
                default
            }
        }
    } else {
        file_val.unwrap_or(default)
    }
}

fn resolve_u64(
    env_map: &HashMap<String, String>,
    env_key: &str,
    file_val: Option<u64>,
    default: u64,
    errors: &mut Vec<String>,
) -> u64 {
    if let Some(raw) = env_non_empty(env_map, env_key) {
        match raw.parse::<u64>() {
            Ok(v) => v,
            Err(_) => {
                errors.push(format!(
                    "invalid {env_key} '{raw}': expected a positive integer"
                ));
                default
            }
        }
    } else {
        file_val.unwrap_or(default)
    }
}

fn resolve_usize(
    env_map: &HashMap<String, String>,
    env_key: &str,
    file_val: Option<usize>,
    default: usize,
    errors: &mut Vec<String>,
) -> usize {
    if let Some(raw) = env_non_empty(env_map, env_key) {
        match raw.parse::<usize>() {
            Ok(v) => v,
            Err(_) => {
                errors.push(format!(
                    "invalid {env_key} '{raw}': expected a positive integer"
                ));
                default
            }
        }
    } else {
        file_val.unwrap_or(default)
    }
}

fn resolve_f64(
    env_map: &HashMap<String, String>,
    env_key: &str,
    file_val: Option<f64>,
    default: f64,
    errors: &mut Vec<String>,
) -> f64 {
    if let Some(raw) = env_non_empty(env_map, env_key) {
        match raw.parse::<f64>() {
            Ok(v) => v,
            Err(_) => {
                errors.push(format!("invalid {env_key} '{raw}': expected a number"));
                default
            }
        }
    } else {
        file_val.unwrap_or(default)
    }
}

fn resolve_bool(
    env_map: &HashMap<String, String>,
    env_key: &str,
    file_val: Option<bool>,
    default: bool,
    errors: &mut Vec<String>,
) -> bool {
    if let Some(raw) = env_non_empty(env_map, env_key) {
        match raw.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => true,
            "false" | "0" | "no" => false,
            _ => {
                errors.push(format!("invalid {env_key} '{raw}': expected true or false"));
                default
            }
        }
    } else {
        file_val.unwrap_or(default)
    }
}

fn resolve_string_list(
    env_map: &HashMap<String, String>,
    env_key: &str,
    file_val: Option<Vec<String>>,
) -> Vec<String> {
    if let Some(raw) = env_non_empty(env_map, env_key) {
        raw.split(',')
            .map(|item| item.trim().to_ascii_lowercase())
            .filter(|item| !item.is_empty())
            .collect()
    } else {
        file_val
            .unwrap_or_default()
            .into_iter()
            .map(|item| item.trim().to_ascii_lowercase())
            .filter(|item| !item.is_empty())
            .collect()
    }
}

fn validate_host(host: &str, errors: &mut Vec<String>) {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        errors.push("NEUROUTE_HOST must not be empty".to_owned());
        return;
    }
    if trimmed.parse::<IpAddr>().is_ok() {
        return;
    }
    let valid_hostname = trimmed.len() <= 253
        && trimmed.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    if !valid_hostname {
        errors.push(format!(
            "invalid NEUROUTE_HOST '{trimmed}': expected a valid IP address or hostname"
        ));
    }
}

fn validate_url_scheme(
    raw: &str,
    field_name: &str,
    allowed_schemes: &[&str],
    errors: &mut Vec<String>,
) {
    match Url::parse(raw) {
        Ok(parsed) => {
            if !allowed_schemes.contains(&parsed.scheme()) {
                errors.push(format!(
                    "invalid {field_name}: scheme '{}' is not allowed (expected one of {})",
                    parsed.scheme(),
                    allowed_schemes.join(", ")
                ));
            }
            if parsed.host_str().is_none() {
                errors.push(format!("invalid {field_name}: missing host component"));
            }
        }
        Err(_) => {
            // Never echo raw URL back in case it contains credentials.
            errors.push(format!(
                "invalid {field_name}: failed to parse as a valid URL"
            ));
        }
    }
}

fn validate_master_key_file(path: &Path, errors: &mut Vec<String>) {
    let metadata = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(err) => {
            errors.push(format!(
                "NEUROUTE_MASTER_KEY_FILE '{}' is not accessible: {err}",
                path.display()
            ));
            return;
        }
    };

    if !metadata.is_file() {
        errors.push(format!(
            "NEUROUTE_MASTER_KEY_FILE '{}' must point to a regular file",
            path.display()
        ));
        return;
    }

    let raw_bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) => {
            errors.push(format!(
                "NEUROUTE_MASTER_KEY_FILE '{}' could not be read: {err}",
                path.display()
            ));
            return;
        }
    };

    if decode_master_key_length(&raw_bytes) < MIN_MASTER_KEY_BYTES {
        errors.push(format!(
            "NEUROUTE_MASTER_KEY_FILE '{}' must contain at least {MIN_MASTER_KEY_BYTES} bytes of key material (raw, hex, or base64)",
            path.display()
        ));
    }
}

/// Computes the effective key byte length without exposing key material.
/// Supports both single-key files (raw binary, hex, base64) and multi-version keyring files (`v2:<key>` per line).
fn decode_master_key_length(raw: &[u8]) -> usize {
    let is_text_key = raw
        .iter()
        .all(|&b| (0x20..=0x7E).contains(&b) || matches!(b, b'\n' | b'\r' | b'\t'));

    if is_text_key {
        if let Ok(text) = std::str::from_utf8(raw) {
            let lines: Vec<&str> = text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .collect();
            if lines.is_empty() {
                return 0;
            }
            // Multi-version keyring format: `version:encoded_key` on each line.
            if lines.iter().all(|line| line.contains(':')) {
                return lines
                    .iter()
                    .map(|line| {
                        line.split_once(':').map_or(0, |(ver, val)| {
                            if ver.trim().is_empty() {
                                0
                            } else {
                                decode_single_text_key_len(val.trim())
                            }
                        })
                    })
                    .min()
                    .unwrap_or(0);
            }
            return decode_single_text_key_len(text.trim());
        }
    }
    raw.len()
}

fn decode_single_text_key_len(trimmed: &str) -> usize {
    if trimmed.is_empty() {
        return 0;
    }
    if let Ok(decoded) = hex::decode(trimmed) {
        if decoded.len() >= MIN_MASTER_KEY_BYTES {
            return decoded.len();
        }
    }
    if let Ok(decoded) = STANDARD
        .decode(trimmed)
        .or_else(|_| URL_SAFE.decode(trimmed))
        .or_else(|_| URL_SAFE_NO_PAD.decode(trimmed))
    {
        if decoded.len() >= MIN_MASTER_KEY_BYTES {
            return decoded.len();
        }
    }
    trimmed.len()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    fn write_temp_key(content: &[u8]) -> NamedTempFile {
        let mut file = NamedTempFile::new().unwrap();
        file.write_all(content).unwrap();
        file.flush().unwrap();
        file
    }

    fn base_valid_env(key_path: &Path) -> HashMap<String, String> {
        HashMap::from([
            ("NEUROUTE_ENV".to_owned(), "development".to_owned()),
            ("NEUROUTE_HOST".to_owned(), "127.0.0.1".to_owned()),
            ("NEUROUTE_PORT".to_owned(), "8080".to_owned()),
            (
                "DATABASE_URL".to_owned(),
                "postgresql://user:super_secret_pw@127.0.0.1:5432/neuroute".to_owned(),
            ),
            ("NEUROUTE_LOG_LEVEL".to_owned(), "debug".to_owned()),
            (
                "NEUROUTE_MASTER_KEY_FILE".to_owned(),
                key_path.display().to_string(),
            ),
        ])
    }

    #[test]
    fn loads_valid_env_and_redacts_secrets_in_debug() {
        let key_file = write_temp_key(&"a".repeat(64).into_bytes());
        let env = base_valid_env(key_file.path());

        let cfg = AppConfig::load_from_sources(None, &env).unwrap();
        assert_eq!(cfg.env, Environment::Development);
        assert_eq!(cfg.bind_address(), "127.0.0.1:8080");
        assert_eq!(cfg.logging.level, LogLevel::Debug);
        assert!(cfg.redis.url.is_none());

        let debug_str = format!("{cfg:?}");
        assert!(!debug_str.contains("super_secret_pw"));
        assert!(debug_str.contains("[REDACTED]"));
    }

    #[test]
    fn loads_toml_and_allows_env_override() {
        let key_file = write_temp_key(&[7u8; 32]);
        let mut toml_file = tempfile::Builder::new().suffix(".toml").tempfile().unwrap();
        writeln!(
            toml_file,
            r#"
env = "staging"

[server]
host = "0.0.0.0"
port = 9000

[database]
url = "postgresql://neuroute:file_pw@127.0.0.1:5432/neuroute"
max_connections = 25

[logging]
level = "warn"

[security]
master_key_file = "{}"
admin_bootstrap_token = "staging-bootstrap-token-0123456789"
"#,
            key_file.path().display().to_string().replace('\\', "\\\\")
        )
        .unwrap();

        let env = HashMap::from([("NEUROUTE_PORT".to_owned(), "8181".to_owned())]);
        let cfg = AppConfig::load_from_sources(Some(toml_file.path()), &env).unwrap();

        assert_eq!(cfg.env, Environment::Staging);
        assert_eq!(cfg.server.host, "0.0.0.0");
        assert_eq!(cfg.server.port, 8181);
        assert_eq!(cfg.database.max_connections, 25);
        assert_eq!(cfg.logging.level, LogLevel::Warn);
        assert!(cfg.security.admin_bootstrap_token.is_some());
    }

    #[test]
    fn loads_yaml_configuration() {
        let key_file = write_temp_key(STANDARD.encode([42u8; 32]).as_bytes());
        let mut yaml_file = tempfile::Builder::new().suffix(".yaml").tempfile().unwrap();
        writeln!(
            yaml_file,
            "env: production\nserver:\n  host: 127.0.0.1\n  port: 8443\ndatabase:\n  url: postgres://neuroute:pw@db.internal:5432/neuroute\nredis:\n  url: rediss://cache.internal:6379\nlogging:\n  level: info\nsecurity:\n  master_key_file: '{}'\n  admin_bootstrap_token: 'prod-bootstrap-token-0123456789'",
            key_file.path().display()
        )
        .unwrap();

        let cfg = AppConfig::load_from_sources(Some(yaml_file.path()), &HashMap::new()).unwrap();
        assert_eq!(cfg.env, Environment::Production);
        assert_eq!(cfg.server.port, 8443);
        assert!(cfg.redis.url.is_some());
        assert!(!cfg.security.ssrf_allow_http);
        assert!(!cfg.security.ssrf_allow_private_networks);
    }

    #[test]
    fn production_rejects_insecure_ssrf_http_and_missing_admin_token() {
        let key_file = write_temp_key(&"a".repeat(64).into_bytes());
        let mut env = base_valid_env(key_file.path());
        env.insert("NEUROUTE_ENV".to_owned(), "production".to_owned());
        env.insert("NEUROUTE_SSRF_ALLOW_HTTP".to_owned(), "true".to_owned());
        env.insert("NEUROUTE_REQUIRE_API_KEY".to_owned(), "false".to_owned());
        env.insert(
            "NEUROUTE_SESSION_COOKIE_SECURE".to_owned(),
            "false".to_owned(),
        );

        let err = AppConfig::load_from_sources(None, &env).unwrap_err();
        match err {
            ConfigError::Validation(issues) => {
                assert!(issues
                    .iter()
                    .any(|m| m.contains("NEUROUTE_SSRF_ALLOW_HTTP")));
                assert!(issues
                    .iter()
                    .any(|m| m.contains("NEUROUTE_ADMIN_BOOTSTRAP_TOKEN")));
                assert!(issues
                    .iter()
                    .any(|m| m.contains("NEUROUTE_REQUIRE_API_KEY")));
                assert!(issues
                    .iter()
                    .any(|m| m.contains("NEUROUTE_SESSION_COOKIE_SECURE")));
            }
            other => panic!("expected validation error, got {other:?}"),
        }
    }

    #[test]
    fn rejects_invalid_startup_configuration_fields() {
        let short_key_file = write_temp_key(b"too-short");
        let env = HashMap::from([
            ("NEUROUTE_ENV".to_owned(), "invalid-env".to_owned()),
            ("NEUROUTE_HOST".to_owned(), "bad host!!".to_owned()),
            ("NEUROUTE_PORT".to_owned(), "0".to_owned()),
            (
                "DATABASE_URL".to_owned(),
                "http://not-postgres.example.com".to_owned(),
            ),
            ("REDIS_URL".to_owned(), "mysql://wrong".to_owned()),
            ("NEUROUTE_LOG_LEVEL".to_owned(), "verbose".to_owned()),
            (
                "NEUROUTE_MASTER_KEY_FILE".to_owned(),
                short_key_file.path().display().to_string(),
            ),
        ]);

        let err = AppConfig::load_from_sources(None, &env).unwrap_err();
        match err {
            ConfigError::Validation(issues) => {
                assert!(issues.len() >= 7, "expected >= 7 issues, got {issues:?}");
            }
            other => panic!("expected validation error, got {other:?}"),
        }
    }

    #[test]
    fn rejects_missing_master_key_file() {
        let env = HashMap::from([
            (
                "DATABASE_URL".to_owned(),
                "postgresql://user:pw@127.0.0.1:5432/neuroute".to_owned(),
            ),
            (
                "NEUROUTE_MASTER_KEY_FILE".to_owned(),
                "nonexistent_master_key_12345.key".to_owned(),
            ),
        ]);

        let err = AppConfig::load_from_sources(None, &env).unwrap_err();
        assert!(matches!(err, ConfigError::Validation(_)));
    }

    #[test]
    fn validates_observability_and_graceful_shutdown_settings() {
        let key_file = write_temp_key(&"a".repeat(64).into_bytes());
        let mut env = base_valid_env(key_file.path());
        env.insert("NEUROUTE_OTEL_ENABLED".to_owned(), "true".to_owned());
        env.insert("NEUROUTE_OTEL_SAMPLE_RATIO".to_owned(), "1.5".to_owned());
        env.insert("NEUROUTE_METRICS_TOKEN".to_owned(), "short".to_owned());
        env.insert("NEUROUTE_SHUTDOWN_TIMEOUT_SECS".to_owned(), "10".to_owned());
        env.insert(
            "NEUROUTE_SHUTDOWN_STREAM_GRACE_SECS".to_owned(),
            "20".to_owned(),
        );

        let err = AppConfig::load_from_sources(None, &env).unwrap_err();
        match err {
            ConfigError::Validation(issues) => {
                assert!(issues
                    .iter()
                    .any(|m| m.contains("NEUROUTE_OTEL_EXPORTER_OTLP_ENDPOINT")));
                assert!(issues
                    .iter()
                    .any(|m| m.contains("NEUROUTE_OTEL_SAMPLE_RATIO")));
                assert!(issues.iter().any(|m| m.contains("NEUROUTE_METRICS_TOKEN")));
                assert!(issues
                    .iter()
                    .any(|m| m.contains("shutdown_stream_grace_secs")));
            }
            other => panic!("expected validation error, got {other:?}"),
        }

        // Valid OTel + metrics bearer token + shutdown grace
        env.insert(
            "NEUROUTE_OTEL_EXPORTER_OTLP_ENDPOINT".to_owned(),
            "http://127.0.0.1:4318/v1/traces".to_owned(),
        );
        env.insert("NEUROUTE_OTEL_SAMPLE_RATIO".to_owned(), "0.5".to_owned());
        env.insert(
            "NEUROUTE_METRICS_TOKEN".to_owned(),
            "metrics-scrape-secret-token-12345".to_owned(),
        );
        env.insert(
            "NEUROUTE_SHUTDOWN_STREAM_GRACE_SECS".to_owned(),
            "4".to_owned(),
        );

        let cfg = AppConfig::load_from_sources(None, &env).unwrap();
        assert!(cfg.observability.metrics_enabled);
        assert!(cfg.observability.otel_enabled);
        assert_eq!(cfg.server.shutdown_stream_grace_secs, 4);
        assert!(!format!("{cfg:?}").contains("metrics-scrape-secret-token"));
    }
}
