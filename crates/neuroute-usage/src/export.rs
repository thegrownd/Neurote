use std::fmt::Write as _;

use neuroute_core::usage::UsageRecordView;

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        let escaped = field.replace('"', "\"\"");
        format!("\"{escaped}\"")
    } else {
        field.to_owned()
    }
}

/// Renders usage records as RFC-4180 CSV without any prompt or response content (`FR-USAGE-006`).
#[must_use]
pub fn render_usage_csv(records: &[UsageRecordView]) -> String {
    let mut out = String::from(
        "id,request_id,organization_id,project_id,api_key_id,provider_slug,model_identifier,input_tokens,output_tokens,total_tokens,cost_amount,currency,cost_status,usage_status,recorded_at\n",
    );

    for rec in records {
        let api_key = rec.api_key_id.map_or_else(String::new, |u| u.to_string());
        let input_tokens = rec.input_tokens.map_or_else(String::new, |v| v.to_string());
        let output_tokens = rec
            .output_tokens
            .map_or_else(String::new, |v| v.to_string());
        let total_tokens = rec.total_tokens.map_or_else(String::new, |v| v.to_string());
        let cost_amount = rec.cost_amount.map_or_else(String::new, |d| d.to_string());
        let currency = rec.currency.as_deref().unwrap_or("");

        let _ = writeln!(
            out,
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            rec.id,
            csv_escape(&rec.request_id),
            rec.organization_id,
            rec.project_id,
            api_key,
            csv_escape(&rec.provider_slug),
            csv_escape(&rec.model_identifier),
            input_tokens,
            output_tokens,
            total_tokens,
            cost_amount,
            csv_escape(currency),
            rec.cost_status.as_str(),
            rec.usage_status.as_str(),
            rec.recorded_at.to_rfc3339(),
        );
    }

    out
}
