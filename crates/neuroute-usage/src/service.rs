use std::sync::Arc;

use async_trait::async_trait;
use neuroute_core::error::CoreError;
use neuroute_core::observability::{MetricsRecorder, NoopMetricsRecorder};
use neuroute_core::services::UsageAdminService;
use neuroute_core::usage::{
    CompletedRequestEvent, MonitoringSnapshot, RequestLogFilter, RequestLogView, UsageFilter,
    UsageRecorder, UsageReport, UsageRepository,
};
use uuid::Uuid;

use crate::calculator::{build_request_record, compute_usage_record};
use crate::export::render_usage_csv;

/// Usage recording and reporting service backed by [`UsageRepository`] (`AC-027`, `AC-028`).
#[derive(Debug, Clone)]
pub struct UsageService {
    repo: Arc<dyn UsageRepository>,
    metrics: Arc<dyn MetricsRecorder>,
}

impl UsageService {
    #[must_use]
    pub fn new(repo: Arc<dyn UsageRepository>) -> Self {
        Self {
            repo,
            metrics: Arc::new(NoopMetricsRecorder),
        }
    }

    /// Attaches a [`MetricsRecorder`] to track cumulative token and cost volume (`FR-OBS-002`).
    #[must_use]
    pub fn with_metrics(mut self, metrics: Arc<dyn MetricsRecorder>) -> Self {
        self.metrics = metrics;
        self
    }
}

#[async_trait]
impl UsageRecorder for UsageService {
    async fn record_completed(&self, event: CompletedRequestEvent) {
        let pricing = match event.selected_model_id {
            Some(model_id) => match self.repo.find_pricing_at(model_id, event.started_at).await {
                Ok(found) => found,
                Err(err) => {
                    tracing::warn!(
                        request_id = %event.request_id,
                        model_id = %model_id,
                        error = %err,
                        "failed to look up historical model pricing; marking cost unavailable"
                    );
                    None
                }
            },
            None => None,
        };

        let request_record_id = Uuid::new_v4();
        let req_row = build_request_record(request_record_id, &event);
        let usage_row = compute_usage_record(request_record_id, &event, pricing.as_ref());

        if let Some(ref usage) = usage_row {
            let prompt_tokens = usage
                .input_tokens
                .and_then(|v| u64::try_from(v).ok())
                .unwrap_or(0);
            let completion_tokens = usage
                .output_tokens
                .and_then(|v| u64::try_from(v).ok())
                .unwrap_or(0);
            let cost_usd = usage
                .cost_amount
                .and_then(|d| d.to_string().parse::<f64>().ok())
                .unwrap_or(0.0);
            self.metrics.record_usage(
                prompt_tokens,
                completion_tokens,
                usage.cost_status.as_str(),
                cost_usd,
            );
        }

        if let Err(err) = self
            .repo
            .insert_request_and_usage(&req_row, usage_row.as_ref())
            .await
        {
            tracing::warn!(
                request_id = %event.request_id,
                error = %err,
                "failed to persist request/usage record"
            );
        }
    }
}

#[async_trait]
impl UsageAdminService for UsageService {
    async fn query_usage(&self, filter: &UsageFilter) -> Result<UsageReport, CoreError> {
        self.repo.query_usage(filter).await
    }

    async fn export_usage_csv(&self, filter: &UsageFilter) -> Result<String, CoreError> {
        let report = self.repo.query_usage(filter).await?;
        Ok(render_usage_csv(&report.data))
    }

    async fn list_request_logs(
        &self,
        filter: &RequestLogFilter,
    ) -> Result<Vec<RequestLogView>, CoreError> {
        self.repo.list_request_logs(filter).await
    }

    async fn get_monitoring_snapshot(
        &self,
        org_scope: Option<Uuid>,
        limit: i64,
    ) -> Result<MonitoringSnapshot, CoreError> {
        self.repo.get_monitoring_snapshot(org_scope, limit).await
    }
}
