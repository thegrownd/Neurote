pub mod redaction;

use neuroute_core::types::Environment;
use thiserror::Error;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{fmt, EnvFilter};

/// Configuration for initializing NEUROUTE structured logging.
#[derive(Debug, Clone)]
pub struct TracingConfig {
    pub env: Environment,
    pub level: String,
}

/// Errors encountered while configuring observability.
#[derive(Debug, Error)]
pub enum ObservabilityError {
    #[error("invalid log filter directive '{directive}': {source}")]
    InvalidFilter {
        directive: String,
        #[source]
        source: tracing_subscriber::filter::ParseError,
    },
}

/// Initializes structured tracing with JSON formatting for staging/production and compact human
/// output for development (FR-OBS-001).
///
/// Repeated calls after the global subscriber is already initialized are safely ignored.
///
/// # Errors
/// Returns [`ObservabilityError::InvalidFilter`] if the filter directive cannot be parsed.
pub fn init_tracing(config: &TracingConfig) -> Result<(), ObservabilityError> {
    let directive = format!("{},sqlx::query=warn", config.level);
    let filter =
        EnvFilter::try_new(&directive).map_err(|source| ObservabilityError::InvalidFilter {
            directive: directive.clone(),
            source,
        })?;

    if matches!(config.env, Environment::Production | Environment::Staging) {
        let _ = tracing_subscriber::registry()
            .with(filter)
            .with(
                fmt::layer()
                    .json()
                    .with_current_span(true)
                    .with_span_list(true)
                    .with_target(true),
            )
            .try_init();
    } else {
        let _ = tracing_subscriber::registry()
            .with(filter)
            .with(fmt::layer().compact().with_target(true))
            .try_init();
    }

    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::redaction::{
        is_sensitive_header, redact_header_value, redact_url_credentials, REDACTED,
    };

    #[test]
    fn redacts_database_and_redis_passwords() {
        let pg =
            redact_url_credentials("postgresql://neuroute:top_secret_pw@127.0.0.1:5432/neuroute");
        assert!(!pg.contains("top_secret_pw"));
        assert!(pg.contains("127.0.0.1:5432/neuroute"));

        let redis = redact_url_credentials("rediss://:redis_secret@cache.local:6379/0");
        assert!(!redis.contains("redis_secret"));

        let malformed = redact_url_credentials("not a valid url with secret123");
        assert!(!malformed.contains("secret123"));
        assert_eq!(malformed, "[INVALID_URL_REDACTED]");
    }

    #[test]
    fn redacts_sensitive_http_headers() {
        assert!(is_sensitive_header("Authorization"));
        assert!(is_sensitive_header("x-api-key"));
        assert!(is_sensitive_header("X-Custom-Secret"));
        assert!(!is_sensitive_header("x-request-id"));
        assert!(!is_sensitive_header("content-type"));

        assert_eq!(
            redact_header_value("Authorization", "Bearer sk-123456"),
            REDACTED
        );
        assert_eq!(
            redact_header_value("x-request-id", "req_abc123"),
            "req_abc123"
        );
    }
}
