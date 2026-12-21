#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashSet;

use chrono::Utc;
use criterion::{black_box, criterion_group, criterion_main, BenchmarkId, Criterion};
use neuroute_core::chat::{ChatCompletionRequest, ChatMessage, MessageContent, MessageRole};
use neuroute_core::model::{ModelCapabilities, ModelStatus, ModelView, ResolvedModelTarget};
use neuroute_core::provider::{AuthType, ProviderStatus, ProviderType};
use neuroute_core::routing::{
    RequestRoutingOptions, RoutingCandidate, RoutingPolicyStatus, RoutingPolicyView,
    RoutingStrategy, DEFAULT_ORG_ID, DEFAULT_PROJECT_ID,
};
use neuroute_core::types::{CapabilityState, ProviderHealthStatus, RequestId};
use neuroute_load_balancer::LoadBalancer;
use neuroute_router::RoutingEngine;
use rust_decimal::Decimal;
use uuid::Uuid;

fn build_request() -> ChatCompletionRequest {
    ChatCompletionRequest {
        model: "gpt-4o-mini".to_owned(),
        messages: vec![ChatMessage {
            role: MessageRole::User,
            content: Some(MessageContent::Text(
                "benchmark routing decision".to_owned(),
            )),
            name: None,
            tool_calls: None,
            tool_call_id: None,
        }],
        temperature: Some(0.2),
        top_p: None,
        max_tokens: Some(64),
        max_completion_tokens: None,
        stream: false,
        stop: None,
        tools: None,
        tool_choice: None,
        response_format: None,
        user: None,
    }
}

fn build_candidates(count: usize) -> Vec<RoutingCandidate> {
    let now = Utc::now();
    (0..count)
        .map(|i| {
            let latency = 15 + ((i * 7) % 120) as u64;
            let price = Decimal::new(10 + ((i * 3) % 50) as i64, 2);
            RoutingCandidate {
                target: ResolvedModelTarget {
                    model: ModelView {
                        id: Uuid::new_v4(),
                        provider_id: Uuid::new_v4(),
                        provider_slug: format!("provider-{i:02}"),
                        provider_type: ProviderType::Openai,
                        model_identifier: "gpt-4o-mini".to_owned(),
                        display_name: "GPT-4o Mini".to_owned(),
                        context_window: Some(128_000),
                        capabilities: ModelCapabilities {
                            text_input: CapabilityState::Supported,
                            text_output: CapabilityState::Supported,
                            streaming: CapabilityState::Supported,
                            tool_calling: CapabilityState::Supported,
                            structured_output: CapabilityState::Supported,
                            ..ModelCapabilities::default()
                        },
                        status: ModelStatus::Enabled,
                        active_pricing: None,
                        created_at: now,
                        updated_at: now,
                    },
                    provider_base_url: "https://api.openai.com/v1".to_owned(),
                    provider_auth_type: AuthType::Bearer,
                    provider_timeout_ms: 30_000,
                    provider_status: ProviderStatus::Active,
                },
                input_price_per_million: Some(price),
                output_price_per_million: Some(price),
                latest_health: if i % 7 == 0 {
                    ProviderHealthStatus::Degraded
                } else {
                    ProviderHealthStatus::Healthy
                },
                observed_latency_ms: Some(latency),
                priority: i32::try_from(i % 10).unwrap_or(10),
                weight: u32::try_from((i % 5) + 1).unwrap_or(1),
            }
        })
        .collect()
}

fn build_policy(strategy: RoutingStrategy) -> RoutingPolicyView {
    let now = Utc::now();
    RoutingPolicyView {
        id: Uuid::new_v4(),
        organization_id: DEFAULT_ORG_ID,
        project_id: DEFAULT_PROJECT_ID,
        name: format!("bench-{}", strategy.as_str()),
        strategy,
        fallback_enabled: true,
        status: RoutingPolicyStatus::Active,
        version: 1,
        rules: vec![],
        created_at: now,
        updated_at: now,
    }
}

fn bench_routing_engine(c: &mut Criterion) {
    let engine = RoutingEngine;
    let lb = LoadBalancer::default();
    let req = build_request();
    let req_id = RequestId::generate();
    let opts = RequestRoutingOptions::default();
    let open_circuits = HashSet::new();

    let mut group = c.benchmark_group("routing_engine_evaluate");

    for candidate_count in [10usize, 50usize] {
        let base_candidates = build_candidates(candidate_count);
        for strategy in [
            RoutingStrategy::Direct,
            RoutingStrategy::LowestCost,
            RoutingStrategy::LowestLatency,
            RoutingStrategy::Weighted,
            RoutingStrategy::RoundRobin,
            RoutingStrategy::AvailabilityFirst,
        ] {
            let policy = build_policy(strategy);
            group.bench_with_input(
                BenchmarkId::new(strategy.as_str(), candidate_count),
                &candidate_count,
                |b, _| {
                    b.iter(|| {
                        let eval = engine.evaluate(
                            black_box(&req_id),
                            black_box(&req),
                            black_box(&opts),
                            Some(black_box(&policy)),
                            base_candidates.clone(),
                            black_box(&open_circuits),
                            black_box(&lb),
                        );
                        black_box(eval.plan.is_ok())
                    });
                },
            );
        }
    }

    group.finish();
}

criterion_group!(benches, bench_routing_engine);
criterion_main!(benches);
