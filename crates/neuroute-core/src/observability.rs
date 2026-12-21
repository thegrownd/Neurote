use std::fmt::Debug;

use crate::error::ErrorCode;

/// Runtime-agnostic observability contract for recording Prometheus/OpenMetrics telemetry without
/// coupling core or domain crates to concrete metrics libraries (`NR-SRS-001 §3.5`, `FR-OBS-002`).
pub trait MetricsRecorder: Send + Sync + Debug {
    /// Records a completed HTTP request (count + latency histogram).
    fn record_http_request(&self, method: &str, route: &str, status: u16, duration_secs: f64);

    /// Records a canonical gateway error response (`FR-OBS-002`).
    fn record_http_error(&self, route: &str, error_code: ErrorCode);

    /// Increments the gauge of active in-flight HTTP requests.
    fn inc_active_requests(&self);

    /// Decrements the gauge of active in-flight HTTP requests.
    fn dec_active_requests(&self);

    /// Increments the gauge of active open SSE streaming responses.
    fn inc_active_streams(&self);

    /// Decrements the gauge of active open SSE streaming responses.
    fn dec_active_streams(&self);

    /// Records latency and outcome (`"ok"` or `"error"`) of an upstream provider attempt.
    fn record_provider_call(&self, provider: &str, model: &str, outcome: &str, duration_secs: f64);

    /// Records a deterministic routing engine decision (`strategy`, `outcome`).
    fn record_routing_decision(&self, strategy: &str, outcome: &str);

    /// Records a failover, safe-retry, circuit-breaker, or abort event.
    fn record_failover_event(&self, action: &str, failure_class: &str);

    /// Records non-blocking token usage and estimated/reported cost volume.
    fn record_usage(
        &self,
        prompt_tokens: u64,
        completion_tokens: u64,
        cost_status: &str,
        cost_usd: f64,
    );

    /// Renders the current metrics snapshot in Prometheus text exposition format (`0.0.4`).
    fn render_prometheus(&self) -> String;
}

/// No-op [`MetricsRecorder`] used by unit tests and callers that do not attach a metrics registry.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopMetricsRecorder;

impl MetricsRecorder for NoopMetricsRecorder {
    fn record_http_request(&self, _method: &str, _route: &str, _status: u16, _duration_secs: f64) {}

    fn record_http_error(&self, _route: &str, _error_code: ErrorCode) {}

    fn inc_active_requests(&self) {}

    fn dec_active_requests(&self) {}

    fn inc_active_streams(&self) {}

    fn dec_active_streams(&self) {}

    fn record_provider_call(
        &self,
        _provider: &str,
        _model: &str,
        _outcome: &str,
        _duration_secs: f64,
    ) {
    }

    fn record_routing_decision(&self, _strategy: &str, _outcome: &str) {}

    fn record_failover_event(&self, _action: &str, _failure_class: &str) {}

    fn record_usage(
        &self,
        _prompt_tokens: u64,
        _completion_tokens: u64,
        _cost_status: &str,
        _cost_usd: f64,
    ) {
    }

    fn render_prometheus(&self) -> String {
        String::new()
    }
}
