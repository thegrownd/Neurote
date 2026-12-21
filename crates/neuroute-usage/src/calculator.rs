use neuroute_core::usage::{
    CompletedRequestEvent, CostStatus, ModelPricingRecord, RequestRecordInput, UsageRecordInput,
    UsageStatus,
};
use rust_decimal::Decimal;
use uuid::Uuid;

const ONE_MILLION: Decimal = Decimal::from_parts(1_000_000, 0, 0, false, 0);

/// Builds the metadata-only `request_records` row (never stores prompts or response bodies).
#[must_use]
pub fn build_request_record(id: Uuid, event: &CompletedRequestEvent) -> RequestRecordInput {
    let error_code = event
        .error_code
        .and_then(|c| serde_json::to_value(c).ok())
        .and_then(|v| v.as_str().map(ToOwned::to_owned));

    RequestRecordInput {
        id,
        request_id: event.request_id.clone(),
        project_id: event.project_id,
        api_key_id: event.api_key_id,
        requested_model: event.requested_model.clone(),
        selected_model_id: event.selected_model_id,
        provider_id: event.provider_id,
        status: event.status,
        error_code,
        duration_ms: event.duration_ms,
        started_at: event.started_at,
        completed_at: Some(event.completed_at),
    }
}

/// Computes an honest, append-oriented `usage_records` entry using exact [`Decimal`] arithmetic
/// and historical pricing (`FR-USAGE-003`, `FR-USAGE-007`, `FR-MOD-004`).
///
/// Invariants:
/// - Never fabricates token counts when upstream omitted `usage`.
/// - Marks interrupted streams honestly as [`UsageStatus::Partial`].
/// - Always tags costs with one of the 4 canonical [`CostStatus`] states.
#[must_use]
pub fn compute_usage_record(
    request_record_id: Uuid,
    event: &CompletedRequestEvent,
    pricing: Option<&ModelPricingRecord>,
) -> Option<UsageRecordInput> {
    let provider_id = event.provider_id?;
    let model_id = event.selected_model_id?;

    let usage_status = if event.stream_interrupted {
        UsageStatus::Partial
    } else if event.token_usage.is_some() {
        UsageStatus::Complete
    } else {
        UsageStatus::Missing
    };

    let (input_tokens, output_tokens, total_tokens) = match &event.token_usage {
        Some(u) => (
            i64::try_from(u.prompt_tokens).ok(),
            i64::try_from(u.completion_tokens).ok(),
            i64::try_from(u.total_tokens).ok(),
        ),
        None => (None, None, None),
    };

    let (cost_amount, currency, cost_status) = compute_cost(event, usage_status, pricing);

    Some(UsageRecordInput {
        id: Uuid::new_v4(),
        request_record_id,
        project_id: event.project_id,
        api_key_id: event.api_key_id,
        provider_id,
        model_id,
        input_tokens,
        output_tokens,
        total_tokens,
        cost_amount,
        currency,
        cost_status,
        usage_status,
        recorded_at: event.completed_at,
    })
}

fn compute_cost(
    event: &CompletedRequestEvent,
    usage_status: UsageStatus,
    pricing: Option<&ModelPricingRecord>,
) -> (Option<Decimal>, Option<String>, CostStatus) {
    if let Some((reported_amount, reported_currency)) = &event.provider_reported_cost {
        if !reported_amount.is_sign_negative() {
            return (
                Some(reported_amount.round_dp(8)),
                Some(reported_currency.trim().to_ascii_uppercase()),
                CostStatus::ProviderReported,
            );
        }
    }

    let (Some(usage), Some(price)) = (&event.token_usage, pricing) else {
        return (None, None, CostStatus::Unavailable);
    };

    let currency = price.currency.trim().to_ascii_uppercase();
    match (
        price.input_price_per_million,
        price.output_price_per_million,
    ) {
        (Some(p_in), Some(p_out)) => {
            let input_cost = Decimal::from(usage.prompt_tokens) * p_in / ONE_MILLION;
            let output_cost = Decimal::from(usage.completion_tokens) * p_out / ONE_MILLION;
            let total = (input_cost + output_cost).round_dp(8);
            let status = if usage_status == UsageStatus::Partial {
                CostStatus::Estimated
            } else {
                CostStatus::CalculatedFromProviderUsage
            };
            (Some(total), Some(currency), status)
        }
        (Some(p_in), None) => {
            let input_cost = (Decimal::from(usage.prompt_tokens) * p_in / ONE_MILLION).round_dp(8);
            let status = if usage.completion_tokens == 0 && usage_status == UsageStatus::Complete {
                CostStatus::CalculatedFromProviderUsage
            } else {
                CostStatus::Estimated
            };
            (Some(input_cost), Some(currency), status)
        }
        (None, Some(p_out)) => {
            let output_cost =
                (Decimal::from(usage.completion_tokens) * p_out / ONE_MILLION).round_dp(8);
            let status = if usage.prompt_tokens == 0 && usage_status == UsageStatus::Complete {
                CostStatus::CalculatedFromProviderUsage
            } else {
                CostStatus::Estimated
            };
            (Some(output_cost), Some(currency), status)
        }
        (None, None) => (None, None, CostStatus::Unavailable),
    }
}
