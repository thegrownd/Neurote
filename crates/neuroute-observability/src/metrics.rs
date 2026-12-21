use neuroute_core::error::ErrorCode;
use neuroute_core::observability::MetricsRecorder;
use prometheus::{
    CounterVec, Encoder, HistogramOpts, HistogramVec, IntCounterVec, IntGauge, Opts, Registry,
    TextEncoder,
};

use crate::redaction::redact_sensitive_text;
use crate::ObservabilityError;

/// Default Prometheus text exposition MIME type (`text/plain; version=0.0.4; charset=utf-8`).
pub const PROMETHEUS_CONTENT_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";

const HTTP_DURATION_BUCKETS: &[f64] = &[
    0.001, 0.0025, 0.005, 0.01, 0.02, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0,
];

const PROVIDER_LATENCY_BUCKETS: &[f64] =
    &[0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0];

/// Instance-scoped Prometheus metrics registry (`FR-OBS-002`, `FR-OBS-005`, `AC-042`).
///
/// Uses an isolated [`Registry`] (zero global mutable state per `NR-SRS-001 §3.5`) and strictly
/// sanitizes all metric labels to prevent cardinality explosion and credential/prompt leakage.
#[derive(Debug, Clone)]
pub struct PrometheusMetrics {
    registry: Registry,
    http_requests_total: IntCounterVec,
    http_errors_total: IntCounterVec,
    http_request_duration_seconds: HistogramVec,
    provider_latency_seconds: HistogramVec,
    routing_decisions_total: IntCounterVec,
    failover_events_total: IntCounterVec,
    active_requests: IntGauge,
    active_streams: IntGauge,
    usage_tokens_total: IntCounterVec,
    usage_cost_usd_total: CounterVec,
}

impl PrometheusMetrics {
    /// Creates and registers all canonical NEUROUTE Prometheus metric families (`FR-OBS-002`).
    ///
    /// # Errors
    /// Returns [`ObservabilityError::MetricsRegistration`] if any collector fails to register.
    pub fn try_new() -> Result<Self, ObservabilityError> {
        let registry = Registry::new();

        let http_requests_total = IntCounterVec::new(
            Opts::new(
                "neuroute_http_requests_total",
                "Total HTTP requests handled by the NEUROUTE gateway.",
            ),
            &["method", "route", "status"],
        )?;
        registry.register(Box::new(http_requests_total.clone()))?;

        let http_errors_total = IntCounterVec::new(
            Opts::new(
                "neuroute_http_errors_total",
                "Total HTTP error responses classified by route and canonical error code.",
            ),
            &["route", "error_code"],
        )?;
        registry.register(Box::new(http_errors_total.clone()))?;

        let http_request_duration_seconds = HistogramVec::new(
            HistogramOpts::new(
                "neuroute_http_request_duration_seconds",
                "End-to-end HTTP request latency observed by the NEUROUTE gateway in seconds.",
            )
            .buckets(HTTP_DURATION_BUCKETS.to_vec()),
            &["method", "route", "status"],
        )?;
        registry.register(Box::new(http_request_duration_seconds.clone()))?;

        let provider_latency_seconds = HistogramVec::new(
            HistogramOpts::new(
                "neuroute_provider_latency_seconds",
                "Upstream AI provider execution latency in seconds.",
            )
            .buckets(PROVIDER_LATENCY_BUCKETS.to_vec()),
            &["provider", "model", "outcome"],
        )?;
        registry.register(Box::new(provider_latency_seconds.clone()))?;

        let routing_decisions_total = IntCounterVec::new(
            Opts::new(
                "neuroute_routing_decisions_total",
                "Total deterministic routing engine evaluations by strategy and outcome.",
            ),
            &["strategy", "outcome"],
        )?;
        registry.register(Box::new(routing_decisions_total.clone()))?;

        let failover_events_total = IntCounterVec::new(
            Opts::new(
                "neuroute_failover_events_total",
                "Total safe-retry, fallback, circuit-breaker, and abort events.",
            ),
            &["action", "failure_class"],
        )?;
        registry.register(Box::new(failover_events_total.clone()))?;

        let active_requests = IntGauge::new(
            "neuroute_active_requests",
            "Current number of in-flight HTTP requests.",
        )?;
        registry.register(Box::new(active_requests.clone()))?;

        let active_streams = IntGauge::new(
            "neuroute_active_streams",
            "Current number of open SSE streaming responses.",
        )?;
        registry.register(Box::new(active_streams.clone()))?;

        let usage_tokens_total = IntCounterVec::new(
            Opts::new(
                "neuroute_usage_tokens_total",
                "Cumulative provider-reported prompt and completion token volume.",
            ),
            &["token_type"],
        )?;
        registry.register(Box::new(usage_tokens_total.clone()))?;

        let usage_cost_usd_total = CounterVec::new(
            Opts::new(
                "neuroute_usage_cost_usd_total",
                "Cumulative recorded request cost in USD grouped by honest cost_status.",
            ),
            &["cost_status"],
        )?;
        registry.register(Box::new(usage_cost_usd_total.clone()))?;

        Ok(Self {
            registry,
            http_requests_total,
            http_errors_total,
            http_request_duration_seconds,
            provider_latency_seconds,
            routing_decisions_total,
            failover_events_total,
            active_requests,
            active_streams,
            usage_tokens_total,
            usage_cost_usd_total,
        })
    }

    /// Returns the current value of `neuroute_active_requests`.
    #[must_use]
    pub fn active_requests(&self) -> i64 {
        self.active_requests.get()
    }

    /// Returns the current value of `neuroute_active_streams`.
    #[must_use]
    pub fn active_streams(&self) -> i64 {
        self.active_streams.get()
    }
}

impl MetricsRecorder for PrometheusMetrics {
    fn record_http_request(&self, method: &str, route: &str, status: u16, duration_secs: f64) {
        let method_lbl = sanitize_label(method, 16);
        let route_lbl = sanitize_label(route, 64);
        let status_lbl = status.to_string();

        self.http_requests_total
            .with_label_values(&[&method_lbl, &route_lbl, &status_lbl])
            .inc();
        self.http_request_duration_seconds
            .with_label_values(&[&method_lbl, &route_lbl, &status_lbl])
            .observe(duration_secs.max(0.0));
    }

    fn record_http_error(&self, route: &str, error_code: ErrorCode) {
        let route_lbl = sanitize_label(route, 64);
        let code_lbl = error_code.as_str();
        self.http_errors_total
            .with_label_values(&[&route_lbl, code_lbl])
            .inc();
    }

    fn inc_active_requests(&self) {
        self.active_requests.inc();
    }

    fn dec_active_requests(&self) {
        self.active_requests.dec();
    }

    fn inc_active_streams(&self) {
        self.active_streams.inc();
    }

    fn dec_active_streams(&self) {
        self.active_streams.dec();
    }

    fn record_provider_call(&self, provider: &str, model: &str, outcome: &str, duration_secs: f64) {
        let provider_lbl = sanitize_label(provider, 64);
        let model_lbl = sanitize_label(model, 64);
        let outcome_lbl = sanitize_label(outcome, 16);
        self.provider_latency_seconds
            .with_label_values(&[&provider_lbl, &model_lbl, &outcome_lbl])
            .observe(duration_secs.max(0.0));
    }

    fn record_routing_decision(&self, strategy: &str, outcome: &str) {
        let strategy_lbl = sanitize_label(strategy, 32);
        let outcome_lbl = sanitize_label(outcome, 32);
        self.routing_decisions_total
            .with_label_values(&[&strategy_lbl, &outcome_lbl])
            .inc();
    }

    fn record_failover_event(&self, action: &str, failure_class: &str) {
        let action_lbl = sanitize_label(action, 32);
        let class_lbl = sanitize_label(failure_class, 48);
        self.failover_events_total
            .with_label_values(&[&action_lbl, &class_lbl])
            .inc();
    }

    fn record_usage(
        &self,
        prompt_tokens: u64,
        completion_tokens: u64,
        cost_status: &str,
        cost_usd: f64,
    ) {
        if prompt_tokens > 0 {
            self.usage_tokens_total
                .with_label_values(&["prompt"])
                .inc_by(prompt_tokens);
        }
        if completion_tokens > 0 {
            self.usage_tokens_total
                .with_label_values(&["completion"])
                .inc_by(completion_tokens);
        }
        let status_lbl = sanitize_label(cost_status, 40);
        if cost_usd.is_finite() && cost_usd > 0.0 {
            self.usage_cost_usd_total
                .with_label_values(&[&status_lbl])
                .inc_by(cost_usd);
        } else {
            // Ensure the cost_status series is initialized for honest `unavailable` tracking.
            let _ = self.usage_cost_usd_total.with_label_values(&[&status_lbl]);
        }
    }

    fn render_prometheus(&self) -> String {
        let families = self.registry.gather();
        let encoder = TextEncoder::new();
        let mut buf = Vec::new();
        if let Err(err) = encoder.encode(&families, &mut buf) {
            tracing::error!(error = %err, "failed to encode Prometheus metrics");
            return String::new();
        }
        String::from_utf8(buf).unwrap_or_default()
    }
}

fn sanitize_label(raw: &str, max_len: usize) -> String {
    let scrubbed = redact_sensitive_text(raw.trim());
    let cleaned: String = scrubbed
        .chars()
        .filter(|c| !c.is_control())
        .take(max_len)
        .collect();
    if cleaned.is_empty() {
        "unknown".to_owned()
    } else {
        cleaned
    }
}
