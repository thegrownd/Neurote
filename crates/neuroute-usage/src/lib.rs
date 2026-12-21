pub mod calculator;
pub mod export;
pub mod service;

pub use calculator::{build_request_record, compute_usage_record};
pub use export::render_usage_csv;
pub use service::UsageService;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::str::FromStr;

    use chrono::Utc;
    use neuroute_core::chat::TokenUsage;
    use neuroute_core::usage::{
        CompletedRequestEvent, CostStatus, ModelPricingRecord, RequestStatus, UsageRecordView,
        UsageStatus,
    };
    use rust_decimal::Decimal;
    use uuid::Uuid;

    use super::*;

    fn sample_event(
        usage: Option<TokenUsage>,
        reported_cost: Option<(Decimal, String)>,
        stream_interrupted: bool,
    ) -> CompletedRequestEvent {
        let now = Utc::now();
        CompletedRequestEvent {
            request_id: "req_usage_unit".to_owned(),
            project_id: Uuid::new_v4(),
            api_key_id: Some(Uuid::new_v4()),
            requested_model: Some("gpt-4o-mini".to_owned()),
            selected_model_id: Some(Uuid::new_v4()),
            provider_id: Some(Uuid::new_v4()),
            status: RequestStatus::Succeeded,
            error_code: None,
            duration_ms: Some(120),
            started_at: now,
            completed_at: now,
            token_usage: usage,
            provider_reported_cost: reported_cost,
            stream_interrupted,
        }
    }

    #[test]
    fn calculates_exact_decimal_cost_from_provider_usage() {
        let event = sample_event(
            Some(TokenUsage {
                prompt_tokens: 2_000,
                completion_tokens: 1_000,
                total_tokens: 3_000,
            }),
            None,
            false,
        );
        let pricing = ModelPricingRecord {
            id: Uuid::new_v4(),
            model_id: event.selected_model_id.unwrap(),
            currency: "usd".to_owned(),
            input_price_per_million: Some(Decimal::from_str("0.15").unwrap()),
            output_price_per_million: Some(Decimal::from_str("0.60").unwrap()),
            effective_from: event.started_at,
            effective_until: None,
            source: Some("official".to_owned()),
        };

        let rec = compute_usage_record(Uuid::new_v4(), &event, Some(&pricing)).unwrap();
        assert_eq!(rec.usage_status, UsageStatus::Complete);
        assert_eq!(rec.cost_status, CostStatus::CalculatedFromProviderUsage);
        assert_eq!(rec.input_tokens, Some(2_000));
        assert_eq!(rec.output_tokens, Some(1_000));
        assert_eq!(rec.total_tokens, Some(3_000));
        assert_eq!(rec.currency.as_deref(), Some("USD"));
        // (2000 * 0.15 + 1000 * 0.60) / 1_000_000 = 0.00090000
        assert_eq!(rec.cost_amount, Some(Decimal::from_str("0.0009").unwrap()));
    }

    #[test]
    fn missing_usage_is_never_fabricated_and_cost_is_unavailable() {
        let event = sample_event(None, None, false);
        let pricing = ModelPricingRecord {
            id: Uuid::new_v4(),
            model_id: event.selected_model_id.unwrap(),
            currency: "USD".to_owned(),
            input_price_per_million: Some(Decimal::from_str("1.00").unwrap()),
            output_price_per_million: Some(Decimal::from_str("2.00").unwrap()),
            effective_from: event.started_at,
            effective_until: None,
            source: None,
        };

        let rec = compute_usage_record(Uuid::new_v4(), &event, Some(&pricing)).unwrap();
        assert_eq!(rec.usage_status, UsageStatus::Missing);
        assert_eq!(rec.cost_status, CostStatus::Unavailable);
        assert_eq!(rec.input_tokens, None);
        assert_eq!(rec.output_tokens, None);
        assert_eq!(rec.total_tokens, None);
        assert_eq!(rec.cost_amount, None);
        assert_eq!(rec.currency, None);
    }

    #[test]
    fn supports_provider_reported_estimated_and_partial_stream_interrupt() {
        // 1. Provider reported cost takes precedence
        let reported_event = sample_event(
            Some(TokenUsage {
                prompt_tokens: 100,
                completion_tokens: 50,
                total_tokens: 150,
            }),
            Some((Decimal::from_str("0.0042").unwrap(), "EUR".to_owned())),
            false,
        );
        let rep = compute_usage_record(Uuid::new_v4(), &reported_event, None).unwrap();
        assert_eq!(rep.cost_status, CostStatus::ProviderReported);
        assert_eq!(rep.currency.as_deref(), Some("EUR"));
        assert_eq!(rep.cost_amount, Some(Decimal::from_str("0.0042").unwrap()));

        // 2. Partial tariff -> Estimated (not mislabeled as exact)
        let partial_tariff_event = sample_event(
            Some(TokenUsage {
                prompt_tokens: 1_000,
                completion_tokens: 500,
                total_tokens: 1_500,
            }),
            None,
            false,
        );
        let input_only_pricing = ModelPricingRecord {
            id: Uuid::new_v4(),
            model_id: partial_tariff_event.selected_model_id.unwrap(),
            currency: "USD".to_owned(),
            input_price_per_million: Some(Decimal::from_str("2.00").unwrap()),
            output_price_per_million: None,
            effective_from: partial_tariff_event.started_at,
            effective_until: None,
            source: None,
        };
        let est = compute_usage_record(
            Uuid::new_v4(),
            &partial_tariff_event,
            Some(&input_only_pricing),
        )
        .unwrap();
        assert_eq!(est.usage_status, UsageStatus::Complete);
        assert_eq!(est.cost_status, CostStatus::Estimated);
        assert_eq!(est.cost_amount, Some(Decimal::from_str("0.002").unwrap()));

        // 3. Interrupted stream without usage -> Partial + Unavailable
        let interrupted = sample_event(None, None, true);
        let part = compute_usage_record(Uuid::new_v4(), &interrupted, None).unwrap();
        assert_eq!(part.usage_status, UsageStatus::Partial);
        assert_eq!(part.cost_status, CostStatus::Unavailable);
        assert_eq!(part.input_tokens, None);
    }

    #[test]
    fn csv_export_formats_headers_and_escapes_fields() {
        let now = Utc::now();
        let rows = vec![UsageRecordView {
            id: Uuid::new_v4(),
            request_record_id: Uuid::new_v4(),
            request_id: "req_csv_1".to_owned(),
            organization_id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            api_key_id: None,
            provider_id: Uuid::new_v4(),
            provider_slug: "openai-primary".to_owned(),
            model_id: Uuid::new_v4(),
            model_identifier: "gpt-4o,mini".to_owned(),
            input_tokens: Some(100),
            output_tokens: Some(25),
            total_tokens: Some(125),
            cost_amount: Some(Decimal::from_str("0.00003").unwrap()),
            currency: Some("USD".to_owned()),
            cost_status: CostStatus::CalculatedFromProviderUsage,
            usage_status: UsageStatus::Complete,
            recorded_at: now,
        }];

        let csv = render_usage_csv(&rows);
        assert!(csv.starts_with("id,request_id,organization_id,project_id"));
        assert!(csv.contains("\"gpt-4o,mini\""));
        assert!(csv.contains("calculated_from_provider_usage,complete"));
    }
}
