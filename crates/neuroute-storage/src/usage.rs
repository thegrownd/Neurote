use std::str::FromStr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use neuroute_core::error::CoreError;
use neuroute_core::usage::{
    CostStatus, CurrencyCostTotal, FailoverEventSummary, ModelPricingRecord, MonitoringSnapshot,
    ProviderHealthSummary, RequestLogFilter, RequestLogView, RequestRecordInput,
    RoutingDecisionSummary, UsageFilter, UsageRecordInput, UsageRecordView, UsageReport,
    UsageRepository, UsageStatus, UsageSummary,
};
use rust_decimal::Decimal;
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

use crate::DatabasePool;

fn map_db_err(context: &str, err: sqlx::Error) -> CoreError {
    tracing::error!(error = %err, context = context, "PostgreSQL usage operation failed");
    CoreError::Internal(format!("{context} failed"))
}

fn row_to_usage_view(row: &PgRow) -> Result<UsageRecordView, CoreError> {
    let cost_status_raw: String = row
        .try_get("cost_status")
        .map_err(|e| map_db_err("read usage cost_status", e))?;
    let usage_status_raw: String = row
        .try_get("usage_status")
        .map_err(|e| map_db_err("read usage usage_status", e))?;
    let currency: Option<String> = row
        .try_get("currency")
        .map_err(|e| map_db_err("read usage currency", e))?;

    Ok(UsageRecordView {
        id: row
            .try_get("id")
            .map_err(|e| map_db_err("read usage id", e))?,
        request_record_id: row
            .try_get("request_record_id")
            .map_err(|e| map_db_err("read usage request_record_id", e))?,
        request_id: row
            .try_get("request_id")
            .map_err(|e| map_db_err("read usage request_id", e))?,
        organization_id: row
            .try_get("organization_id")
            .map_err(|e| map_db_err("read usage organization_id", e))?,
        project_id: row
            .try_get("project_id")
            .map_err(|e| map_db_err("read usage project_id", e))?,
        api_key_id: row
            .try_get("api_key_id")
            .map_err(|e| map_db_err("read usage api_key_id", e))?,
        provider_id: row
            .try_get("provider_id")
            .map_err(|e| map_db_err("read usage provider_id", e))?,
        provider_slug: row
            .try_get("provider_slug")
            .map_err(|e| map_db_err("read usage provider_slug", e))?,
        model_id: row
            .try_get("model_id")
            .map_err(|e| map_db_err("read usage model_id", e))?,
        model_identifier: row
            .try_get("model_identifier")
            .map_err(|e| map_db_err("read usage model_identifier", e))?,
        input_tokens: row
            .try_get("input_tokens")
            .map_err(|e| map_db_err("read usage input_tokens", e))?,
        output_tokens: row
            .try_get("output_tokens")
            .map_err(|e| map_db_err("read usage output_tokens", e))?,
        total_tokens: row
            .try_get("total_tokens")
            .map_err(|e| map_db_err("read usage total_tokens", e))?,
        cost_amount: row
            .try_get("cost_amount")
            .map_err(|e| map_db_err("read usage cost_amount", e))?,
        currency: currency.map(|c| c.trim().to_owned()),
        cost_status: CostStatus::from_str(&cost_status_raw).map_err(CoreError::Internal)?,
        usage_status: UsageStatus::from_str(&usage_status_raw).map_err(CoreError::Internal)?,
        recorded_at: row
            .try_get("recorded_at")
            .map_err(|e| map_db_err("read usage recorded_at", e))?,
    })
}

#[async_trait]
impl UsageRepository for DatabasePool {
    async fn find_pricing_at(
        &self,
        model_id: Uuid,
        at: DateTime<Utc>,
    ) -> Result<Option<ModelPricingRecord>, CoreError> {
        let row = sqlx::query(
            r"
            SELECT
                id,
                model_id,
                TRIM(currency) AS currency,
                input_price_per_million,
                output_price_per_million,
                effective_from,
                effective_until,
                source
            FROM model_pricing
            WHERE model_id = $1
              AND effective_from <= $2
              AND (effective_until IS NULL OR effective_until > $2)
            ORDER BY effective_from DESC, created_at DESC
            LIMIT 1
            ",
        )
        .bind(model_id)
        .bind(at)
        .fetch_optional(self.inner())
        .await
        .map_err(|e| map_db_err("find historical model pricing", e))?;

        match row {
            Some(row) => Ok(Some(ModelPricingRecord {
                id: row
                    .try_get("id")
                    .map_err(|e| map_db_err("read pricing id", e))?,
                model_id: row
                    .try_get("model_id")
                    .map_err(|e| map_db_err("read pricing model_id", e))?,
                currency: row
                    .try_get("currency")
                    .map_err(|e| map_db_err("read pricing currency", e))?,
                input_price_per_million: row
                    .try_get("input_price_per_million")
                    .map_err(|e| map_db_err("read input_price_per_million", e))?,
                output_price_per_million: row
                    .try_get("output_price_per_million")
                    .map_err(|e| map_db_err("read output_price_per_million", e))?,
                effective_from: row
                    .try_get("effective_from")
                    .map_err(|e| map_db_err("read effective_from", e))?,
                effective_until: row
                    .try_get("effective_until")
                    .map_err(|e| map_db_err("read effective_until", e))?,
                source: row
                    .try_get("source")
                    .map_err(|e| map_db_err("read pricing source", e))?,
            })),
            None => Ok(None),
        }
    }

    async fn insert_request_and_usage(
        &self,
        request: &RequestRecordInput,
        usage: Option<&UsageRecordInput>,
    ) -> Result<(), CoreError> {
        let mut tx = self
            .inner()
            .begin()
            .await
            .map_err(|e| map_db_err("begin request/usage transaction", e))?;

        let request_record_id: Uuid = sqlx::query_scalar(
            r"
            INSERT INTO request_records (
                id, request_id, project_id, api_key_id, requested_model, selected_model_id,
                provider_id, status, error_code, duration_ms, started_at, completed_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
            ON CONFLICT (request_id) DO UPDATE SET
                selected_model_id = COALESCE(EXCLUDED.selected_model_id, request_records.selected_model_id),
                provider_id = COALESCE(EXCLUDED.provider_id, request_records.provider_id),
                status = EXCLUDED.status,
                error_code = EXCLUDED.error_code,
                duration_ms = EXCLUDED.duration_ms,
                completed_at = EXCLUDED.completed_at
            RETURNING id
            ",
        )
        .bind(request.id)
        .bind(&request.request_id)
        .bind(request.project_id)
        .bind(request.api_key_id)
        .bind(request.requested_model.as_deref())
        .bind(request.selected_model_id)
        .bind(request.provider_id)
        .bind(request.status.as_str())
        .bind(request.error_code.as_deref())
        .bind(request.duration_ms)
        .bind(request.started_at)
        .bind(request.completed_at)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| map_db_err("insert request_record", e))?;

        if let Some(usage) = usage {
            sqlx::query(
                r"
                INSERT INTO usage_records (
                    id, request_record_id, project_id, api_key_id, provider_id, model_id,
                    input_tokens, output_tokens, total_tokens, cost_amount, currency,
                    cost_status, usage_status, recorded_at
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
                ",
            )
            .bind(usage.id)
            .bind(request_record_id)
            .bind(usage.project_id)
            .bind(usage.api_key_id)
            .bind(usage.provider_id)
            .bind(usage.model_id)
            .bind(usage.input_tokens)
            .bind(usage.output_tokens)
            .bind(usage.total_tokens)
            .bind(usage.cost_amount)
            .bind(usage.currency.as_deref())
            .bind(usage.cost_status.as_str())
            .bind(usage.usage_status.as_str())
            .bind(usage.recorded_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| map_db_err("insert usage_record", e))?;
        }

        tx.commit()
            .await
            .map_err(|e| map_db_err("commit request/usage transaction", e))?;

        Ok(())
    }

    async fn query_usage(&self, filter: &UsageFilter) -> Result<UsageReport, CoreError> {
        let limit = if filter.limit <= 0 {
            100
        } else {
            filter.limit.min(1000)
        };
        let offset = filter.offset.max(0);

        let summary_row = sqlx::query(
            r"
            SELECT
                COUNT(*)::bigint AS total_records,
                COALESCE(SUM(u.input_tokens), 0)::bigint AS total_input_tokens,
                COALESCE(SUM(u.output_tokens), 0)::bigint AS total_output_tokens,
                COALESCE(SUM(u.total_tokens), 0)::bigint AS total_tokens,
                COUNT(*) FILTER (WHERE u.usage_status = 'complete')::bigint AS complete_usage_records,
                COUNT(*) FILTER (WHERE u.usage_status = 'partial')::bigint AS partial_usage_records,
                COUNT(*) FILTER (WHERE u.usage_status = 'missing')::bigint AS missing_usage_records,
                COUNT(*) FILTER (WHERE u.cost_status = 'calculated_from_provider_usage')::bigint AS calculated_cost_records,
                COUNT(*) FILTER (WHERE u.cost_status = 'provider_reported')::bigint AS provider_reported_cost_records,
                COUNT(*) FILTER (WHERE u.cost_status = 'estimated')::bigint AS estimated_cost_records,
                COUNT(*) FILTER (WHERE u.cost_status = 'unavailable')::bigint AS unavailable_cost_records
            FROM usage_records u
            INNER JOIN projects pj ON pj.id = u.project_id
            WHERE ($1::uuid IS NULL OR pj.organization_id = $1)
              AND ($2::uuid IS NULL OR u.project_id = $2)
              AND ($3::uuid IS NULL OR u.api_key_id = $3)
              AND ($4::uuid IS NULL OR u.provider_id = $4)
              AND ($5::uuid IS NULL OR u.model_id = $5)
              AND ($6::timestamptz IS NULL OR u.recorded_at >= $6)
              AND ($7::timestamptz IS NULL OR u.recorded_at <= $7)
            ",
        )
        .bind(filter.organization_id)
        .bind(filter.project_id)
        .bind(filter.api_key_id)
        .bind(filter.provider_id)
        .bind(filter.model_id)
        .bind(filter.from)
        .bind(filter.to)
        .fetch_one(self.inner())
        .await
        .map_err(|e| map_db_err("aggregate usage summary", e))?;

        let currency_rows = sqlx::query(
            r"
            SELECT
                TRIM(u.currency) AS currency,
                SUM(u.cost_amount) AS amount
            FROM usage_records u
            INNER JOIN projects pj ON pj.id = u.project_id
            WHERE u.cost_amount IS NOT NULL
              AND u.currency IS NOT NULL
              AND ($1::uuid IS NULL OR pj.organization_id = $1)
              AND ($2::uuid IS NULL OR u.project_id = $2)
              AND ($3::uuid IS NULL OR u.api_key_id = $3)
              AND ($4::uuid IS NULL OR u.provider_id = $4)
              AND ($5::uuid IS NULL OR u.model_id = $5)
              AND ($6::timestamptz IS NULL OR u.recorded_at >= $6)
              AND ($7::timestamptz IS NULL OR u.recorded_at <= $7)
            GROUP BY TRIM(u.currency)
            ORDER BY TRIM(u.currency) ASC
            ",
        )
        .bind(filter.organization_id)
        .bind(filter.project_id)
        .bind(filter.api_key_id)
        .bind(filter.provider_id)
        .bind(filter.model_id)
        .bind(filter.from)
        .bind(filter.to)
        .fetch_all(self.inner())
        .await
        .map_err(|e| map_db_err("aggregate usage currency totals", e))?;

        let mut total_cost_by_currency = Vec::with_capacity(currency_rows.len());
        for row in &currency_rows {
            let currency: String = row
                .try_get("currency")
                .map_err(|e| map_db_err("read grouped currency", e))?;
            let amount: Decimal = row
                .try_get("amount")
                .map_err(|e| map_db_err("read grouped cost amount", e))?;
            total_cost_by_currency.push(CurrencyCostTotal { currency, amount });
        }

        let summary =
            UsageSummary {
                total_records: summary_row
                    .try_get("total_records")
                    .map_err(|e| map_db_err("read total_records", e))?,
                total_input_tokens: summary_row
                    .try_get("total_input_tokens")
                    .map_err(|e| map_db_err("read total_input_tokens", e))?,
                total_output_tokens: summary_row
                    .try_get("total_output_tokens")
                    .map_err(|e| map_db_err("read total_output_tokens", e))?,
                total_tokens: summary_row
                    .try_get("total_tokens")
                    .map_err(|e| map_db_err("read total_tokens", e))?,
                complete_usage_records: summary_row
                    .try_get("complete_usage_records")
                    .map_err(|e| map_db_err("read complete_usage_records", e))?,
                partial_usage_records: summary_row
                    .try_get("partial_usage_records")
                    .map_err(|e| map_db_err("read partial_usage_records", e))?,
                missing_usage_records: summary_row
                    .try_get("missing_usage_records")
                    .map_err(|e| map_db_err("read missing_usage_records", e))?,
                calculated_cost_records: summary_row
                    .try_get("calculated_cost_records")
                    .map_err(|e| map_db_err("read calculated_cost_records", e))?,
                provider_reported_cost_records: summary_row
                    .try_get("provider_reported_cost_records")
                    .map_err(|e| map_db_err("read provider_reported_cost_records", e))?,
                estimated_cost_records: summary_row
                    .try_get("estimated_cost_records")
                    .map_err(|e| map_db_err("read estimated_cost_records", e))?,
                unavailable_cost_records: summary_row
                    .try_get("unavailable_cost_records")
                    .map_err(|e| map_db_err("read unavailable_cost_records", e))?,
                total_cost_by_currency,
            };

        let rows = sqlx::query(
            r"
            SELECT
                u.id,
                u.request_record_id,
                rr.request_id,
                pj.organization_id,
                u.project_id,
                u.api_key_id,
                u.provider_id,
                pr.slug AS provider_slug,
                u.model_id,
                m.model_identifier,
                u.input_tokens,
                u.output_tokens,
                u.total_tokens,
                u.cost_amount,
                u.currency,
                u.cost_status,
                u.usage_status,
                u.recorded_at
            FROM usage_records u
            INNER JOIN request_records rr ON rr.id = u.request_record_id
            INNER JOIN projects pj ON pj.id = u.project_id
            INNER JOIN providers pr ON pr.id = u.provider_id
            INNER JOIN models m ON m.id = u.model_id
            WHERE ($1::uuid IS NULL OR pj.organization_id = $1)
              AND ($2::uuid IS NULL OR u.project_id = $2)
              AND ($3::uuid IS NULL OR u.api_key_id = $3)
              AND ($4::uuid IS NULL OR u.provider_id = $4)
              AND ($5::uuid IS NULL OR u.model_id = $5)
              AND ($6::timestamptz IS NULL OR u.recorded_at >= $6)
              AND ($7::timestamptz IS NULL OR u.recorded_at <= $7)
            ORDER BY u.recorded_at DESC, u.id DESC
            LIMIT $8 OFFSET $9
            ",
        )
        .bind(filter.organization_id)
        .bind(filter.project_id)
        .bind(filter.api_key_id)
        .bind(filter.provider_id)
        .bind(filter.model_id)
        .bind(filter.from)
        .bind(filter.to)
        .bind(limit)
        .bind(offset)
        .fetch_all(self.inner())
        .await
        .map_err(|e| map_db_err("list usage records", e))?;

        let data = rows
            .iter()
            .map(row_to_usage_view)
            .collect::<Result<Vec<_>, _>>()?;

        Ok(UsageReport { summary, data })
    }

    async fn list_request_logs(
        &self,
        filter: &RequestLogFilter,
    ) -> Result<Vec<RequestLogView>, CoreError> {
        let limit = if filter.limit <= 0 {
            100
        } else {
            filter.limit.min(500)
        };
        let offset = filter.offset.max(0);

        let rows = sqlx::query(
            r"
            SELECT
                rr.id,
                rr.request_id,
                pj.organization_id,
                rr.project_id,
                rr.api_key_id,
                rr.requested_model,
                rr.provider_id,
                pr.slug AS provider_slug,
                rr.selected_model_id,
                m.model_identifier,
                rr.status,
                rr.error_code,
                rr.duration_ms,
                u.input_tokens,
                u.output_tokens,
                u.total_tokens,
                u.cost_amount,
                TRIM(u.currency) AS currency,
                u.cost_status,
                u.usage_status,
                rr.started_at,
                rr.completed_at
            FROM request_records rr
            INNER JOIN projects pj ON pj.id = rr.project_id
            LEFT JOIN providers pr ON pr.id = rr.provider_id
            LEFT JOIN models m ON m.id = rr.selected_model_id
            LEFT JOIN LATERAL (
                SELECT input_tokens, output_tokens, total_tokens, cost_amount, currency, cost_status, usage_status
                FROM usage_records
                WHERE request_record_id = rr.id
                ORDER BY recorded_at DESC
                LIMIT 1
            ) u ON TRUE
            WHERE ($1::uuid IS NULL OR pj.organization_id = $1)
              AND ($2::uuid IS NULL OR rr.project_id = $2)
              AND ($3::uuid IS NULL OR rr.provider_id = $3)
              AND ($4::text IS NULL OR rr.status = $4)
              AND ($5::text IS NULL OR rr.request_id = $5)
            ORDER BY rr.started_at DESC, rr.id DESC
            LIMIT $6 OFFSET $7
            ",
        )
        .bind(filter.organization_id)
        .bind(filter.project_id)
        .bind(filter.provider_id)
        .bind(filter.status.as_deref())
        .bind(filter.request_id.as_deref())
        .bind(limit)
        .bind(offset)
        .fetch_all(self.inner())
        .await
        .map_err(|e| map_db_err("list request logs", e))?;

        let mut logs = Vec::with_capacity(rows.len());
        for row in &rows {
            let cost_status_raw: Option<String> = row
                .try_get("cost_status")
                .map_err(|e| map_db_err("read req cost_status", e))?;
            let usage_status_raw: Option<String> = row
                .try_get("usage_status")
                .map_err(|e| map_db_err("read req usage_status", e))?;

            let cost_status = cost_status_raw
                .as_deref()
                .map(CostStatus::from_str)
                .transpose()
                .map_err(CoreError::Internal)?;
            let usage_status = usage_status_raw
                .as_deref()
                .map(UsageStatus::from_str)
                .transpose()
                .map_err(CoreError::Internal)?;

            logs.push(RequestLogView {
                id: row
                    .try_get("id")
                    .map_err(|e| map_db_err("read req id", e))?,
                request_id: row
                    .try_get("request_id")
                    .map_err(|e| map_db_err("read req request_id", e))?,
                organization_id: row
                    .try_get("organization_id")
                    .map_err(|e| map_db_err("read req organization_id", e))?,
                project_id: row
                    .try_get("project_id")
                    .map_err(|e| map_db_err("read req project_id", e))?,
                api_key_id: row
                    .try_get("api_key_id")
                    .map_err(|e| map_db_err("read req api_key_id", e))?,
                requested_model: row
                    .try_get("requested_model")
                    .map_err(|e| map_db_err("read req requested_model", e))?,
                provider_id: row
                    .try_get("provider_id")
                    .map_err(|e| map_db_err("read req provider_id", e))?,
                provider_slug: row
                    .try_get("provider_slug")
                    .map_err(|e| map_db_err("read req provider_slug", e))?,
                selected_model_id: row
                    .try_get("selected_model_id")
                    .map_err(|e| map_db_err("read req selected_model_id", e))?,
                model_identifier: row
                    .try_get("model_identifier")
                    .map_err(|e| map_db_err("read req model_identifier", e))?,
                status: row
                    .try_get("status")
                    .map_err(|e| map_db_err("read req status", e))?,
                error_code: row
                    .try_get("error_code")
                    .map_err(|e| map_db_err("read req error_code", e))?,
                duration_ms: row
                    .try_get("duration_ms")
                    .map_err(|e| map_db_err("read req duration_ms", e))?,
                input_tokens: row
                    .try_get("input_tokens")
                    .map_err(|e| map_db_err("read req input_tokens", e))?,
                output_tokens: row
                    .try_get("output_tokens")
                    .map_err(|e| map_db_err("read req output_tokens", e))?,
                total_tokens: row
                    .try_get("total_tokens")
                    .map_err(|e| map_db_err("read req total_tokens", e))?,
                cost_amount: row
                    .try_get("cost_amount")
                    .map_err(|e| map_db_err("read req cost_amount", e))?,
                currency: row
                    .try_get("currency")
                    .map_err(|e| map_db_err("read req currency", e))?,
                cost_status,
                usage_status,
                started_at: row
                    .try_get("started_at")
                    .map_err(|e| map_db_err("read req started_at", e))?,
                completed_at: row
                    .try_get("completed_at")
                    .map_err(|e| map_db_err("read req completed_at", e))?,
            });
        }

        Ok(logs)
    }

    async fn get_monitoring_snapshot(
        &self,
        org_scope: Option<Uuid>,
        limit: i64,
    ) -> Result<MonitoringSnapshot, CoreError> {
        let clamped_limit = if limit <= 0 { 25 } else { limit.min(200) };

        let health_rows = sqlx::query(
            r"
            SELECT
                p.id AS provider_id,
                p.name,
                p.slug,
                p.provider_type,
                p.status AS provider_status,
                COALESCE(he.status, 'unknown') AS health_status,
                he.latency_ms,
                he.error_code,
                he.checked_at
            FROM providers p
            LEFT JOIN LATERAL (
                SELECT status, latency_ms, error_code, checked_at
                FROM provider_health_events
                WHERE provider_id = p.id
                ORDER BY checked_at DESC
                LIMIT 1
            ) he ON TRUE
            ORDER BY p.created_at ASC, p.id ASC
            ",
        )
        .fetch_all(self.inner())
        .await
        .map_err(|e| map_db_err("list provider health summary", e))?;

        let mut provider_health = Vec::with_capacity(health_rows.len());
        for row in &health_rows {
            provider_health.push(ProviderHealthSummary {
                provider_id: row
                    .try_get("provider_id")
                    .map_err(|e| map_db_err("read health provider_id", e))?,
                name: row
                    .try_get("name")
                    .map_err(|e| map_db_err("read health name", e))?,
                slug: row
                    .try_get("slug")
                    .map_err(|e| map_db_err("read health slug", e))?,
                provider_type: row
                    .try_get("provider_type")
                    .map_err(|e| map_db_err("read health provider_type", e))?,
                provider_status: row
                    .try_get("provider_status")
                    .map_err(|e| map_db_err("read health provider_status", e))?,
                health_status: row
                    .try_get("health_status")
                    .map_err(|e| map_db_err("read health_status", e))?,
                latency_ms: row
                    .try_get("latency_ms")
                    .map_err(|e| map_db_err("read health latency_ms", e))?,
                error_code: row
                    .try_get("error_code")
                    .map_err(|e| map_db_err("read health error_code", e))?,
                checked_at: row
                    .try_get("checked_at")
                    .map_err(|e| map_db_err("read health checked_at", e))?,
            });
        }

        let decision_rows = sqlx::query(
            r"
            SELECT
                d.id,
                d.request_id,
                d.project_id,
                d.policy_name,
                d.strategy,
                d.requested_model,
                p.slug AS selected_provider_slug,
                m.model_identifier AS selected_model_identifier,
                d.model_substituted,
                d.outcome,
                d.error_code,
                d.decided_at
            FROM request_routing_decisions d
            LEFT JOIN projects pj ON pj.id = d.project_id
            LEFT JOIN providers p ON p.id = d.selected_provider_id
            LEFT JOIN models m ON m.id = d.selected_model_id
            WHERE ($1::uuid IS NULL OR pj.organization_id = $1)
            ORDER BY d.decided_at DESC, d.id DESC
            LIMIT $2
            ",
        )
        .bind(org_scope)
        .bind(clamped_limit)
        .fetch_all(self.inner())
        .await
        .map_err(|e| map_db_err("list recent routing decisions", e))?;

        let mut recent_routing_decisions = Vec::with_capacity(decision_rows.len());
        for row in &decision_rows {
            recent_routing_decisions.push(RoutingDecisionSummary {
                id: row
                    .try_get("id")
                    .map_err(|e| map_db_err("read decision id", e))?,
                request_id: row
                    .try_get("request_id")
                    .map_err(|e| map_db_err("read decision request_id", e))?,
                project_id: row
                    .try_get("project_id")
                    .map_err(|e| map_db_err("read decision project_id", e))?,
                policy_name: row
                    .try_get("policy_name")
                    .map_err(|e| map_db_err("read decision policy_name", e))?,
                strategy: row
                    .try_get("strategy")
                    .map_err(|e| map_db_err("read decision strategy", e))?,
                requested_model: row
                    .try_get("requested_model")
                    .map_err(|e| map_db_err("read decision requested_model", e))?,
                selected_provider_slug: row
                    .try_get("selected_provider_slug")
                    .map_err(|e| map_db_err("read decision provider_slug", e))?,
                selected_model_identifier: row
                    .try_get("selected_model_identifier")
                    .map_err(|e| map_db_err("read decision model_identifier", e))?,
                model_substituted: row
                    .try_get("model_substituted")
                    .map_err(|e| map_db_err("read decision model_substituted", e))?,
                outcome: row
                    .try_get("outcome")
                    .map_err(|e| map_db_err("read decision outcome", e))?,
                error_code: row
                    .try_get("error_code")
                    .map_err(|e| map_db_err("read decision error_code", e))?,
                decided_at: row
                    .try_get("decided_at")
                    .map_err(|e| map_db_err("read decision decided_at", e))?,
            });
        }

        let failover_rows = sqlx::query(
            r"
            SELECT
                f.id,
                f.request_id,
                f.attempt_number,
                fp.slug AS from_provider_slug,
                tp.slug AS to_provider_slug,
                f.failure_class,
                f.action,
                f.reason,
                f.backoff_ms,
                f.occurred_at
            FROM failover_events f
            LEFT JOIN request_records rr ON rr.request_id = f.request_id
            LEFT JOIN projects pj ON pj.id = rr.project_id
            LEFT JOIN providers fp ON fp.id = f.from_provider_id
            LEFT JOIN providers tp ON tp.id = f.to_provider_id
            WHERE ($1::uuid IS NULL OR pj.organization_id = $1)
            ORDER BY f.occurred_at DESC, f.id DESC
            LIMIT $2
            ",
        )
        .bind(org_scope)
        .bind(clamped_limit)
        .fetch_all(self.inner())
        .await
        .map_err(|e| map_db_err("list recent failover events", e))?;

        let mut recent_failovers = Vec::with_capacity(failover_rows.len());
        for row in &failover_rows {
            recent_failovers.push(FailoverEventSummary {
                id: row
                    .try_get("id")
                    .map_err(|e| map_db_err("read failover id", e))?,
                request_id: row
                    .try_get("request_id")
                    .map_err(|e| map_db_err("read failover request_id", e))?,
                attempt_number: row
                    .try_get("attempt_number")
                    .map_err(|e| map_db_err("read failover attempt_number", e))?,
                from_provider_slug: row
                    .try_get("from_provider_slug")
                    .map_err(|e| map_db_err("read failover from_provider_slug", e))?,
                to_provider_slug: row
                    .try_get("to_provider_slug")
                    .map_err(|e| map_db_err("read failover to_provider_slug", e))?,
                failure_class: row
                    .try_get("failure_class")
                    .map_err(|e| map_db_err("read failover failure_class", e))?,
                action: row
                    .try_get("action")
                    .map_err(|e| map_db_err("read failover action", e))?,
                reason: row
                    .try_get("reason")
                    .map_err(|e| map_db_err("read failover reason", e))?,
                backoff_ms: row
                    .try_get("backoff_ms")
                    .map_err(|e| map_db_err("read failover backoff_ms", e))?,
                occurred_at: row
                    .try_get("occurred_at")
                    .map_err(|e| map_db_err("read failover occurred_at", e))?,
            });
        }

        Ok(MonitoringSnapshot {
            provider_health,
            recent_routing_decisions,
            recent_failovers,
        })
    }
}
