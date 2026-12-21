pub mod engine;
pub mod rules;

pub use engine::{ExecutionPlan, PlannedTarget, RoutingEngine, RoutingEvaluation};

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::collections::HashSet;

    use chrono::Utc;
    use neuroute_core::chat::{ChatCompletionRequest, ChatMessage, MessageContent, MessageRole};
    use neuroute_core::error::ErrorCode;
    use neuroute_core::model::{ModelCapabilities, ModelStatus, ModelView, ResolvedModelTarget};
    use neuroute_core::provider::{AuthType, ProviderStatus, ProviderType};
    use neuroute_core::routing::{
        ExclusionReason, RequestRoutingOptions, RoutingCandidate, RoutingDecisionOutcome,
        RoutingPolicyRuleView, RoutingPolicyStatus, RoutingPolicyView, RoutingStrategy,
        DEFAULT_ORG_ID, DEFAULT_PROJECT_ID,
    };
    use neuroute_core::types::{CapabilityState, ProviderHealthStatus, RequestId};
    use neuroute_load_balancer::LoadBalancer;
    use rust_decimal::Decimal;
    use serde_json::json;
    use uuid::Uuid;

    use crate::RoutingEngine;

    fn make_req(model: &str, stream: bool) -> ChatCompletionRequest {
        ChatCompletionRequest {
            model: model.to_owned(),
            messages: vec![ChatMessage {
                role: MessageRole::User,
                content: Some(MessageContent::Text(
                    "TOP_SECRET_USER_PROMPT_MUST_NEVER_APPEAR_IN_TRACE".to_owned(),
                )),
                name: None,
                tool_calls: None,
                tool_call_id: None,
            }],
            temperature: None,
            top_p: None,
            max_tokens: None,
            max_completion_tokens: None,
            stream,
            stop: None,
            tools: None,
            tool_choice: None,
            response_format: None,
            user: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn make_candidate(
        provider_slug: &str,
        model_id_str: &str,
        streaming: CapabilityState,
        health: ProviderHealthStatus,
        latency_ms: Option<u64>,
        price: Option<Decimal>,
        priority: i32,
        weight: u32,
    ) -> RoutingCandidate {
        let now = Utc::now();
        RoutingCandidate {
            target: ResolvedModelTarget {
                model: ModelView {
                    id: Uuid::new_v4(),
                    provider_id: Uuid::new_v4(),
                    provider_slug: provider_slug.to_owned(),
                    provider_type: ProviderType::Openai,
                    model_identifier: model_id_str.to_owned(),
                    display_name: model_id_str.to_owned(),
                    context_window: Some(128_000),
                    capabilities: ModelCapabilities {
                        text_input: CapabilityState::Supported,
                        text_output: CapabilityState::Supported,
                        streaming,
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
            input_price_per_million: price,
            output_price_per_million: price,
            latest_health: health,
            observed_latency_ms: latency_ms,
            priority,
            weight,
        }
    }

    fn make_policy(
        strategy: RoutingStrategy,
        fallback_enabled: bool,
        rules: Vec<RoutingPolicyRuleView>,
    ) -> RoutingPolicyView {
        let now = Utc::now();
        RoutingPolicyView {
            id: Uuid::new_v4(),
            organization_id: DEFAULT_ORG_ID,
            project_id: DEFAULT_PROJECT_ID,
            name: "test-policy".to_owned(),
            strategy,
            fallback_enabled,
            status: RoutingPolicyStatus::Active,
            version: 1,
            rules,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn direct_routing_and_trace_never_contains_prompt() {
        let engine = RoutingEngine;
        let lb = LoadBalancer::default();
        let req_id = RequestId::generate();
        let req = make_req("gpt-4o", false);

        let c1 = make_candidate(
            "openai-a",
            "gpt-4o",
            CapabilityState::Supported,
            ProviderHealthStatus::Healthy,
            Some(50),
            Some(Decimal::new(500, 2)),
            10,
            1,
        );
        let c2 = make_candidate(
            "openai-b",
            "gpt-4o-mini",
            CapabilityState::Supported,
            ProviderHealthStatus::Healthy,
            Some(10),
            Some(Decimal::new(15, 2)),
            1,
            1,
        );

        let eval = engine.evaluate(
            &req_id,
            &req,
            &RequestRoutingOptions::default(),
            None,
            vec![c1.clone(), c2],
            &HashSet::new(),
            &lb,
        );

        let plan = eval.plan.unwrap();
        assert_eq!(plan.primary.target.model.provider_slug, "openai-a");
        assert!(!plan.primary.model_substituted);
        assert!(plan.fallbacks.is_empty());
        assert_eq!(eval.trace.outcome, RoutingDecisionOutcome::Selected);

        let trace_json = serde_json::to_string(&eval.trace).unwrap();
        assert!(!trace_json.contains("TOP_SECRET_USER_PROMPT"));
    }

    #[test]
    fn capability_filter_rejects_unknown_streaming() {
        let engine = RoutingEngine;
        let lb = LoadBalancer::default();
        let req_id = RequestId::generate();
        let req = make_req("gpt-4o", true);

        let unknown_stream = make_candidate(
            "openai-a",
            "gpt-4o",
            CapabilityState::Unknown,
            ProviderHealthStatus::Healthy,
            Some(20),
            None,
            1,
            1,
        );

        let eval = engine.evaluate(
            &req_id,
            &req,
            &RequestRoutingOptions::default(),
            None,
            vec![unknown_stream],
            &HashSet::new(),
            &lb,
        );

        let err = eval.plan.unwrap_err();
        assert_eq!(err.error_code(), ErrorCode::InvalidRequest);
        assert_eq!(eval.trace.excluded_candidates.len(), 1);
        assert_eq!(
            eval.trace.excluded_candidates[0].reason,
            ExclusionReason::UnsupportedCapability
        );
    }

    #[test]
    fn lowest_cost_and_lowest_latency_and_availability_strategies_are_deterministic() {
        let engine = RoutingEngine;
        let lb = LoadBalancer::default();
        let req_id = RequestId::generate();
        let req = make_req("gpt-4o", false);

        let expensive_fast = make_candidate(
            "fast-expensive",
            "gpt-4o",
            CapabilityState::Supported,
            ProviderHealthStatus::Degraded,
            Some(15),
            Some(Decimal::new(1000, 2)),
            10,
            1,
        );
        let cheap_slow = make_candidate(
            "cheap-healthy",
            "gpt-4o",
            CapabilityState::Supported,
            ProviderHealthStatus::Healthy,
            Some(90),
            Some(Decimal::new(100, 2)),
            10,
            1,
        );
        let unpriced = make_candidate(
            "unpriced-unknown",
            "gpt-4o",
            CapabilityState::Supported,
            ProviderHealthStatus::Unknown,
            None,
            None,
            1,
            1,
        );
        let pool = vec![expensive_fast, cheap_slow, unpriced];

        // LowestCost picks cheap_slow (unpriced is never treated as $0)
        let p_cost = make_policy(RoutingStrategy::LowestCost, false, vec![]);
        let eval_cost = engine.evaluate(
            &req_id,
            &req,
            &RequestRoutingOptions::default(),
            Some(&p_cost),
            pool.clone(),
            &HashSet::new(),
            &lb,
        );
        assert_eq!(
            eval_cost.plan.unwrap().primary.target.model.provider_slug,
            "cheap-healthy"
        );

        // LowestLatency picks fast-expensive
        let p_lat = make_policy(RoutingStrategy::LowestLatency, false, vec![]);
        let eval_lat = engine.evaluate(
            &req_id,
            &req,
            &RequestRoutingOptions::default(),
            Some(&p_lat),
            pool.clone(),
            &HashSet::new(),
            &lb,
        );
        assert_eq!(
            eval_lat.plan.unwrap().primary.target.model.provider_slug,
            "fast-expensive"
        );

        // AvailabilityFirst picks Healthy over Unknown over Degraded
        let p_avail = make_policy(RoutingStrategy::AvailabilityFirst, false, vec![]);
        let eval_avail = engine.evaluate(
            &req_id,
            &req,
            &RequestRoutingOptions::default(),
            Some(&p_avail),
            pool,
            &HashSet::new(),
            &lb,
        );
        assert_eq!(
            eval_avail.plan.unwrap().primary.target.model.provider_slug,
            "cheap-healthy"
        );
    }

    #[test]
    fn round_robin_and_weighted_and_priority_and_capability_match_strategies() {
        let engine = RoutingEngine;
        let lb = LoadBalancer::default();
        let req_id = RequestId::generate();
        let req = make_req("gpt-4o", false);

        let mut c1 = make_candidate(
            "prov-a",
            "gpt-4o",
            CapabilityState::Supported,
            ProviderHealthStatus::Healthy,
            Some(50),
            None,
            20,
            1,
        );
        let mut c2 = make_candidate(
            "prov-b",
            "gpt-4o",
            CapabilityState::Supported,
            ProviderHealthStatus::Healthy,
            Some(50),
            None,
            10,
            1,
        );
        c1.target.model.capabilities.tool_calling = CapabilityState::Supported;
        c1.target.model.capabilities.structured_output = CapabilityState::Supported;
        c2.target.model.context_window = Some(32_000);

        // Priority picks prov-b (priority 10 < 20)
        let p_prio = make_policy(RoutingStrategy::Priority, false, vec![]);
        let res_prio = engine.evaluate(
            &req_id,
            &req,
            &RequestRoutingOptions::default(),
            Some(&p_prio),
            vec![c1.clone(), c2.clone()],
            &HashSet::new(),
            &lb,
        );
        assert_eq!(
            res_prio.plan.unwrap().primary.target.model.provider_slug,
            "prov-b"
        );

        // CapabilityMatch picks prov-a (more Supported capabilities)
        let p_cap = make_policy(RoutingStrategy::CapabilityMatch, false, vec![]);
        let res_cap = engine.evaluate(
            &req_id,
            &req,
            &RequestRoutingOptions::default(),
            Some(&p_cap),
            vec![c1.clone(), c2.clone()],
            &HashSet::new(),
            &lb,
        );
        assert_eq!(
            res_cap.plan.unwrap().primary.target.model.provider_slug,
            "prov-a"
        );

        // RoundRobin alternates deterministically
        let p_rr = make_policy(RoutingStrategy::RoundRobin, false, vec![]);
        let first = engine
            .evaluate(
                &req_id,
                &req,
                &RequestRoutingOptions::default(),
                Some(&p_rr),
                vec![c1.clone(), c2.clone()],
                &HashSet::new(),
                &lb,
            )
            .plan
            .unwrap()
            .primary
            .target
            .model
            .provider_slug;
        let second = engine
            .evaluate(
                &req_id,
                &req,
                &RequestRoutingOptions::default(),
                Some(&p_rr),
                vec![c1.clone(), c2.clone()],
                &HashSet::new(),
                &lb,
            )
            .plan
            .unwrap()
            .primary
            .target
            .model
            .provider_slug;
        assert_ne!(first, second);

        // Weighted respects policy weight rules (prov-a=3, prov-b=1)
        let policy_id = Uuid::new_v4();
        let p_weight = make_policy(
            RoutingStrategy::Weighted,
            false,
            vec![
                RoutingPolicyRuleView {
                    id: Uuid::new_v4(),
                    policy_id,
                    priority: 1,
                    rule_type: "provider_weight".to_owned(),
                    conditions: json!({}),
                    actions: json!({"provider_slug": "prov-a", "weight": 3}),
                    enabled: true,
                },
                RoutingPolicyRuleView {
                    id: Uuid::new_v4(),
                    policy_id,
                    priority: 2,
                    rule_type: "provider_weight".to_owned(),
                    conditions: json!({}),
                    actions: json!({"provider_slug": "prov-b", "weight": 1}),
                    enabled: true,
                },
            ],
        );
        let lb_w = LoadBalancer::default();
        let mut prov_a_hits = 0usize;
        for _ in 0..4 {
            let pick = engine
                .evaluate(
                    &req_id,
                    &req,
                    &RequestRoutingOptions::default(),
                    Some(&p_weight),
                    vec![c1.clone(), c2.clone()],
                    &HashSet::new(),
                    &lb_w,
                )
                .plan
                .unwrap()
                .primary
                .target
                .model
                .provider_slug;
            if pick == "prov-a" {
                prov_a_hits += 1;
            }
        }
        assert_eq!(prov_a_hits, 3);
    }

    #[test]
    fn no_silent_model_substitution_unless_explicitly_authorized_by_policy_and_request() {
        let engine = RoutingEngine;
        let lb = LoadBalancer::default();
        let req_id = RequestId::generate();
        let req = make_req("gpt-4o", false);

        let primary_open = make_candidate(
            "openai-primary",
            "gpt-4o",
            CapabilityState::Supported,
            ProviderHealthStatus::Healthy,
            Some(20),
            None,
            1,
            1,
        );
        let fallback_model = make_candidate(
            "anthropic-backup",
            "claude-sonnet-4-5",
            CapabilityState::Supported,
            ProviderHealthStatus::Healthy,
            Some(30),
            None,
            2,
            1,
        );

        let mut open_circuits = HashSet::new();
        open_circuits.insert(primary_open.target.model.provider_id);

        // 1. Policy has fallback_enabled=false -> MUST fail explicitly, NEVER silently substitute!
        let policy_no_fb = make_policy(RoutingStrategy::Direct, false, vec![]);
        let eval_no_fb = engine.evaluate(
            &req_id,
            &req,
            &RequestRoutingOptions::default(),
            Some(&policy_no_fb),
            vec![primary_open.clone(), fallback_model.clone()],
            &open_circuits,
            &lb,
        );
        assert_eq!(
            eval_no_fb.plan.unwrap_err().error_code(),
            ErrorCode::RoutingFailed
        );

        // 2. Policy enables fallback & lists claude-sonnet-4-5 -> authorized & marked model_substituted=true!
        let pid = Uuid::new_v4();
        let policy_with_fb = make_policy(
            RoutingStrategy::Direct,
            true,
            vec![RoutingPolicyRuleView {
                id: Uuid::new_v4(),
                policy_id: pid,
                priority: 1,
                rule_type: "fallback_models".to_owned(),
                conditions: json!({"requested_model": "gpt-4o"}),
                actions: json!({"fallback_models": ["claude-sonnet-4-5"]}),
                enabled: true,
            }],
        );
        let eval_with_fb = engine.evaluate(
            &req_id,
            &req,
            &RequestRoutingOptions::default(),
            Some(&policy_with_fb),
            vec![primary_open.clone(), fallback_model.clone()],
            &open_circuits,
            &lb,
        );
        let plan = eval_with_fb.plan.unwrap();
        assert_eq!(
            plan.primary.target.model.model_identifier,
            "claude-sonnet-4-5"
        );
        assert!(plan.primary.model_substituted);
        assert!(eval_with_fb.trace.model_substituted);

        // 3. Client sends allow_fallback=false -> overrides policy and blocks substitution!
        let eval_client_deny = engine.evaluate(
            &req_id,
            &req,
            &RequestRoutingOptions {
                allow_fallback: Some(false),
                ..RequestRoutingOptions::default()
            },
            Some(&policy_with_fb),
            vec![primary_open, fallback_model],
            &open_circuits,
            &lb,
        );
        assert_eq!(
            eval_client_deny.plan.unwrap_err().error_code(),
            ErrorCode::RoutingFailed
        );
    }
}
