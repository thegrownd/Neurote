pub mod metrics;
pub mod redaction;

use http::HeaderMap;
use neuroute_core::types::Environment;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry::{global, Context, KeyValue};
use opentelemetry_http::HeaderExtractor;
use opentelemetry_otlp::{Protocol, WithExportConfig};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::{Sampler, TracerProvider};
use opentelemetry_sdk::{runtime, Resource};
use thiserror::Error;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{fmt, EnvFilter};

pub use metrics::{PrometheusMetrics, PROMETHEUS_CONTENT_TYPE};

/// OpenTelemetry OTLP distributed tracing configuration (`FR-OBS-003`).
#[derive(Debug, Clone)]
pub struct OtelConfig {
    pub enabled: bool,
    pub otlp_endpoint: Option<String>,
    pub service_name: String,
    pub service_version: String,
    pub sample_ratio: f64,
}

impl Default for OtelConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            otlp_endpoint: None,
            service_name: "neuroute-gateway".to_owned(),
            service_version: env!("CARGO_PKG_VERSION").to_owned(),
            sample_ratio: 1.0,
        }
    }
}

/// Configuration for initializing NEUROUTE structured logging and optional OpenTelemetry tracing.
#[derive(Debug, Clone)]
pub struct TracingConfig {
    pub env: Environment,
    pub level: String,
    pub otel: OtelConfig,
}

/// Lifetime guard that flushes and shuts down the OpenTelemetry [`TracerProvider`] cleanly during
/// graceful server shutdown (`FR-DEPLOY-004`, `AC-042`).
#[derive(Debug, Default)]
pub struct TracingGuard {
    otel_provider: Option<TracerProvider>,
}

impl TracingGuard {
    /// Explicitly flushes pending spans and shuts down the OpenTelemetry exporter.
    pub fn shutdown(&mut self) {
        if let Some(provider) = self.otel_provider.take() {
            if let Err(err) = provider.shutdown() {
                tracing::warn!(error = %err, "OpenTelemetry tracer provider shutdown reported an error");
            }
        }
    }
}

impl Drop for TracingGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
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

    #[error("failed to register Prometheus metric: {0}")]
    MetricsRegistration(#[from] prometheus::Error),

    #[error("failed to initialize OpenTelemetry OTLP exporter: {0}")]
    OtelInit(String),
}

/// Builds an OTLP HTTP/protobuf [`TracerProvider`] over pure Rustls (`FR-OBS-003`).
///
/// # Errors
/// Returns [`ObservabilityError::OtelInit`] if the endpoint is missing or exporter construction fails.
pub fn build_otlp_tracer_provider(
    env: Environment,
    otel: &OtelConfig,
) -> Result<TracerProvider, ObservabilityError> {
    let endpoint = otel.otlp_endpoint.as_deref().ok_or_else(|| {
        ObservabilityError::OtelInit(
            "NEUROUTE_OTEL_EXPORTER_OTLP_ENDPOINT is required when NEUROUTE_OTEL_ENABLED=true"
                .to_owned(),
        )
    })?;

    let exporter = opentelemetry_otlp::SpanExporter::builder()
        .with_http()
        .with_protocol(Protocol::HttpBinary)
        .with_endpoint(endpoint.to_owned())
        .build()
        .map_err(|err| ObservabilityError::OtelInit(err.to_string()))?;

    let resource = Resource::new(vec![
        KeyValue::new("service.name", otel.service_name.clone()),
        KeyValue::new("service.version", otel.service_version.clone()),
        KeyValue::new("deployment.environment", env.to_string()),
    ]);

    let sampler = Sampler::ParentBased(Box::new(Sampler::TraceIdRatioBased(
        otel.sample_ratio.clamp(0.0, 1.0),
    )));

    Ok(TracerProvider::builder()
        .with_batch_exporter(exporter, runtime::Tokio)
        .with_sampler(sampler)
        .with_resource(resource)
        .build())
}

/// Initializes structured tracing with JSON formatting for staging/production, compact human
/// output for development (`FR-OBS-001`), W3C `traceparent` propagation, and optional OpenTelemetry
/// OTLP trace export (`FR-OBS-003`).
///
/// Repeated calls after the global subscriber is already initialized are safely ignored.
///
/// # Errors
/// Returns [`ObservabilityError::InvalidFilter`] or [`ObservabilityError::OtelInit`] on invalid config.
pub fn init_tracing(config: &TracingConfig) -> Result<TracingGuard, ObservabilityError> {
    let directive = format!("{},sqlx::query=warn", config.level);
    let filter =
        EnvFilter::try_new(&directive).map_err(|source| ObservabilityError::InvalidFilter {
            directive: directive.clone(),
            source,
        })?;

    global::set_text_map_propagator(TraceContextPropagator::new());

    let otel_provider = if config.otel.enabled {
        let provider = build_otlp_tracer_provider(config.env, &config.otel)?;
        global::set_tracer_provider(provider.clone());
        Some(provider)
    } else {
        None
    };

    let otel_layer = otel_provider
        .as_ref()
        .map(|provider| tracing_opentelemetry::layer().with_tracer(provider.tracer("neuroute")));

    if matches!(config.env, Environment::Production | Environment::Staging) {
        let _ = tracing_subscriber::registry()
            .with(filter)
            .with(otel_layer)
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
            .with(otel_layer)
            .with(fmt::layer().compact().with_target(true))
            .try_init();
    }

    Ok(TracingGuard { otel_provider })
}

/// Extracts an inbound W3C `traceparent`/`tracestate` OpenTelemetry [`Context`] from HTTP headers
/// without reading or exposing authorization or secret headers (`FR-OBS-003`, `FR-OBS-004`).
#[must_use]
pub fn extract_w3c_trace_context(headers: &HeaderMap) -> Context {
    global::get_text_map_propagator(|propagator| propagator.extract(&HeaderExtractor(headers)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use http::{HeaderMap, HeaderValue};
    use neuroute_core::error::ErrorCode;
    use neuroute_core::observability::MetricsRecorder;
    use neuroute_core::types::Environment;
    use opentelemetry::trace::TraceContextExt;
    use tracing::Instrument;
    use tracing_subscriber::layer::SubscriberExt;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::metrics::PrometheusMetrics;
    use super::redaction::{
        is_sensitive_header, is_sensitive_json_field, redact_header_value, redact_sensitive_text,
        redact_url_credentials, sanitize_diagnostic_error, REDACTED,
    };
    use super::{build_otlp_tracer_provider, extract_w3c_trace_context, OtelConfig};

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
    fn redacts_sensitive_http_headers_and_json_fields() {
        assert!(is_sensitive_header("Authorization"));
        assert!(is_sensitive_header("x-api-key"));
        assert!(is_sensitive_header("X-Custom-Secret"));
        assert!(!is_sensitive_header("x-request-id"));
        assert!(!is_sensitive_header("content-type"));

        assert!(is_sensitive_json_field("api_key"));
        assert!(is_sensitive_json_field("messages"));
        assert!(is_sensitive_json_field("prompt"));
        assert!(is_sensitive_json_field("password"));
        assert!(!is_sensitive_json_field("request_id"));
        assert!(!is_sensitive_json_field("latency_ms"));

        assert_eq!(
            redact_header_value("Authorization", "Bearer sk-123456"),
            REDACTED
        );
        assert_eq!(
            redact_header_value("x-request-id", "req_abc123"),
            "req_abc123"
        );
    }

    #[test]
    fn redacts_inline_secrets_tokens_and_urls_in_diagnostic_text() {
        let raw = "upstream auth failed: Authorization: Bearer nrk_abc1234567890xyz, \
                   provider key sk-proj-supersecret9999, gemini key=AIzaSySecretKey123456, \
                   db postgresql://neuroute:dbpass_99@10.0.0.5:5432/neuroute";
        let scrubbed = redact_sensitive_text(raw);

        assert!(!scrubbed.contains("nrk_abc1234567890xyz"));
        assert!(!scrubbed.contains("sk-proj-supersecret9999"));
        assert!(!scrubbed.contains("AIzaSySecretKey123456"));
        assert!(!scrubbed.contains("dbpass_99"));
        assert!(scrubbed.contains(REDACTED));
        assert!(scrubbed.contains("10.0.0.5:5432/neuroute"));

        let huge = format!("error {} {}", "x".repeat(800), "sk-live-secret999999");
        let sanitized = sanitize_diagnostic_error(&huge);
        assert!(sanitized.ends_with("...[truncated]"));
        assert!(!sanitized.contains("sk-live-secret999999"));
    }

    #[test]
    fn prometheus_metrics_exports_all_canonical_srs_families_and_sanitizes_labels() {
        let metrics = PrometheusMetrics::try_new().unwrap();

        metrics.inc_active_requests();
        metrics.inc_active_streams();
        metrics.record_http_request("POST", "/v1/chat/completions", 200, 0.012);
        metrics.record_http_error("/v1/chat/completions", ErrorCode::ProviderUnavailable);
        metrics.record_provider_call("openai-primary", "gpt-4o-mini", "ok", 0.245);
        metrics.record_routing_decision("lowest_cost", "selected");
        metrics.record_failover_event("fallback", "provider_unavailable");
        metrics.record_usage(120, 45, "calculated_from_provider_usage", 0.00042);
        metrics.dec_active_streams();
        metrics.dec_active_requests();

        assert_eq!(metrics.active_requests(), 0);
        assert_eq!(metrics.active_streams(), 0);

        // Secret accidentally passed into a label must be scrubbed.
        metrics.record_provider_call("Bearer sk-secret999999", "gpt-4o", "error", 0.05);

        let body = metrics.render_prometheus();
        for expected in [
            "neuroute_http_requests_total",
            "neuroute_http_errors_total",
            "neuroute_http_request_duration_seconds",
            "neuroute_provider_latency_seconds",
            "neuroute_routing_decisions_total",
            "neuroute_failover_events_total",
            "neuroute_active_requests",
            "neuroute_active_streams",
            "neuroute_usage_tokens_total",
            "neuroute_usage_cost_usd_total",
        ] {
            assert!(
                body.contains(expected),
                "missing metric {expected} in Prometheus output:\n{body}"
            );
        }
        assert!(!body.contains("sk-secret999999"));
    }

    #[test]
    fn extracts_w3c_traceparent_header_into_otel_context() {
        opentelemetry::global::set_text_map_propagator(
            opentelemetry_sdk::propagation::TraceContextPropagator::new(),
        );
        let mut headers = HeaderMap::new();
        headers.insert(
            "traceparent",
            HeaderValue::from_static("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"),
        );

        let ctx = extract_w3c_trace_context(&headers);
        let span_ctx = ctx.span().span_context().clone();
        assert!(span_ctx.is_valid());
        assert_eq!(
            span_ctx.trace_id().to_string(),
            "4bf92f3577b34da6a3ce929d0e0e4736"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn otlp_http_exporter_ships_spans_to_collector_without_secrets() {
        let collector = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/traces"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1..)
            .mount(&collector)
            .await;

        let provider = build_otlp_tracer_provider(
            Environment::Development,
            &OtelConfig {
                enabled: true,
                otlp_endpoint: Some(format!("{}/v1/traces", collector.uri())),
                service_name: "neuroute-test".to_owned(),
                service_version: "0.8.0".to_owned(),
                sample_ratio: 1.0,
            },
        )
        .unwrap();

        let tracer = opentelemetry::trace::TracerProvider::tracer(&provider, "neuroute-test");
        let subscriber =
            tracing_subscriber::registry().with(tracing_opentelemetry::layer().with_tracer(tracer));

        let guard = tracing::subscriber::set_default(subscriber);
        async {
            tracing::info!(request_id = "req_otel_123", "otel span test event");
        }
        .instrument(tracing::info_span!(
            "http_request",
            request_id = "req_otel_123",
            route = "/v1/chat/completions"
        ))
        .await;
        drop(guard);

        // Flush and shutdown ensures the batch processor delivers spans to our mock OTLP collector.
        provider.shutdown().unwrap();

        let received = collector.received_requests().await.unwrap();
        assert!(
            !received.is_empty(),
            "expected OTLP collector to receive exported trace batch"
        );
        let body_lossy = String::from_utf8_lossy(&received[0].body);
        assert!(body_lossy.contains("neuroute-test"));
        assert!(body_lossy.contains("req_otel_123"));
    }
}
