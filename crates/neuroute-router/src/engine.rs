use std::collections::HashSet;

use chrono::Utc;
use neuroute_core::chat::ChatCompletionRequest;
use neuroute_core::error::CoreError;
use neuroute_core::model::{ModelCapabilities, ResolvedModelTarget};
use neuroute_core::routing::{
    CandidateSummary, ExcludedCandidate, ExclusionReason, RequestRoutingOptions, RoutingCandidate,
    RoutingDecisionOutcome, RoutingDecisionTrace, RoutingPolicyView, RoutingStrategy,
};
use neuroute_core::types::{ProviderHealthStatus, RequestId};
use neuroute_load_balancer::LoadBalancer;
use uuid::Uuid;

use crate::rules::CompiledPolicyRules;

/// Single executable route target selected by [`RoutingEngine`].
#[derive(Debug, Clone)]
pub struct PlannedTarget {
    pub target: ResolvedModelTarget,
    pub model_substituted: bool,
}

/// Ordered deterministic execution plan: primary target plus authorized fallbacks (if any).
#[derive(Debug, Clone)]
pub struct ExecutionPlan {
    pub primary: PlannedTarget,
    pub fallbacks: Vec<PlannedTarget>,
    pub strategy: RoutingStrategy,
    pub fallback_allowed: bool,
}

/// Complete result of a routing evaluation: either an [`ExecutionPlan`] or an explicit [`CoreError`],
/// ALWAYS paired with a prompt-free, secret-free [`RoutingDecisionTrace`] (`FR-ROUTE-006`).
#[derive(Debug)]
pub struct RoutingEvaluation {
    pub plan: Result<ExecutionPlan, CoreError>,
    pub trace: RoutingDecisionTrace,
}

/// Pure, deterministic routing engine (`NR-SRS-001 §13`, zero HTTP/DB dependencies).
#[derive(Debug, Default, Clone, Copy)]
pub struct RoutingEngine;

impl RoutingEngine {
    /// Evaluates candidates in the exact 10-step deterministic order specified in `NR-SRS-001 §13.2`.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate(
        &self,
        request_id: &RequestId,
        request: &ChatCompletionRequest,
        options: &RequestRoutingOptions,
        policy: Option<&RoutingPolicyView>,
        candidates: Vec<RoutingCandidate>,
        open_circuits: &HashSet<Uuid>,
        load_balancer: &LoadBalancer,
    ) -> RoutingEvaluation {
        let requested_model = request.model.trim().to_owned();
        let strategy = policy.map_or(RoutingStrategy::Direct, |p| p.strategy);
        let policy_allows_fallback = policy.is_some_and(|p| p.fallback_enabled);
        let fallback_allowed = policy_allows_fallback && options.allow_fallback != Some(false);

        let compiled_rules = policy
            .map(|p| CompiledPolicyRules::from_policy(p, &requested_model))
            .unwrap_or_default();

        // Step 1: Validate requested model name.
        if requested_model.is_empty() {
            let err = CoreError::InvalidRequest("Field 'model' must not be empty.".to_owned());
            return RoutingEvaluation {
                trace: build_failed_trace(
                    request_id,
                    options.project_id,
                    policy,
                    strategy,
                    &requested_model,
                    Vec::new(),
                    Vec::new(),
                    &err,
                ),
                plan: Err(err),
            };
        }

        // Step 2: Partition registry candidates into exact primary matches and explicitly authorized
        // fallback models (ZERO silent model substitution: FR-ROUTE-007, §13.4).
        let mut primary_pool = Vec::new();
        let mut fallback_pool: Vec<(usize, RoutingCandidate)> = Vec::new();

        for mut cand in candidates {
            apply_rule_overrides(&mut cand, &compiled_rules);

            if matches_model_ref(&cand.target, &requested_model) {
                primary_pool.push(cand);
            } else if fallback_allowed {
                if let Some(rank) = compiled_rules
                    .authorized_fallback_models
                    .iter()
                    .position(|fb_ref| matches_model_ref(&cand.target, fb_ref))
                {
                    fallback_pool.push((rank, cand));
                }
            }
        }

        let mut all_candidates_summary: Vec<CandidateSummary> = primary_pool
            .iter()
            .map(RoutingCandidate::summary)
            .chain(fallback_pool.iter().map(|(_, c)| c.summary()))
            .collect();
        all_candidates_summary.sort_by_key(|a| (a.provider_id, a.model_id));

        let mut excluded = Vec::new();

        // Steps 3–7: Deterministic filtering on primary candidates and authorized fallbacks.
        let mut eligible_primary = filter_candidates(
            primary_pool,
            request,
            options,
            &compiled_rules,
            open_circuits,
            load_balancer,
            &mut excluded,
        );

        let mut eligible_fallbacks: Vec<(usize, RoutingCandidate)> = Vec::new();
        for (rank, cand) in fallback_pool {
            let mut single = filter_candidates(
                vec![cand],
                request,
                options,
                &compiled_rules,
                open_circuits,
                load_balancer,
                &mut excluded,
            );
            if let Some(valid) = single.pop() {
                eligible_fallbacks.push((rank, valid));
            }
        }

        // Step 8: Apply deterministic routing strategy to eligible primary candidates.
        let rr_key = format!(
            "{}:{}",
            policy.map_or("default", |p| p.name.as_str()),
            requested_model
        );
        order_candidates_by_strategy(&mut eligible_primary, strategy, &rr_key, load_balancer);

        // Order explicitly authorized fallback models by declared rule order, then strategy tie-break.
        eligible_fallbacks.sort_by(|(rank_a, a), (rank_b, b)| {
            rank_a
                .cmp(rank_b)
                .then_with(|| a.priority.cmp(&b.priority))
                .then_with(|| a.target.model.id.cmp(&b.target.model.id))
        });

        // Step 9: Build execution plan (primary + fallbacks only if authorized).
        let (primary_opt, fallback_list) = if !eligible_primary.is_empty() {
            let mut iter = eligible_primary.into_iter();
            let first = iter.next().map(|c| PlannedTarget {
                target: c.target,
                model_substituted: false,
            });
            let mut fallbacks = Vec::new();
            if fallback_allowed {
                // Same-model alternate healthy providers first (zero model substitution).
                for alt in iter {
                    fallbacks.push(PlannedTarget {
                        target: alt.target,
                        model_substituted: false,
                    });
                }
                // Then explicitly authorized fallback models (traceably marked substituted).
                for (_, fb) in eligible_fallbacks {
                    fallbacks.push(PlannedTarget {
                        target: fb.target,
                        model_substituted: true,
                    });
                }
            }
            (first, fallbacks)
        } else if fallback_allowed && !eligible_fallbacks.is_empty() {
            let mut iter = eligible_fallbacks.into_iter();
            let first = iter.next().map(|(_, c)| PlannedTarget {
                target: c.target,
                model_substituted: true,
            });
            let fallbacks = iter
                .map(|(_, c)| PlannedTarget {
                    target: c.target,
                    model_substituted: true,
                })
                .collect();
            (first, fallbacks)
        } else {
            (None, Vec::new())
        };

        // Step 10: Construct prompt-free, secret-free RoutingDecisionTrace.
        match primary_opt {
            Some(primary) => {
                let trace = RoutingDecisionTrace {
                    id: Uuid::new_v4(),
                    request_id: request_id.as_str().to_owned(),
                    project_id: options.project_id.or_else(|| policy.map(|p| p.project_id)),
                    policy_id: policy.map(|p| p.id),
                    policy_name: policy.map(|p| p.name.clone()),
                    strategy,
                    requested_model,
                    candidate_models: all_candidates_summary,
                    excluded_candidates: excluded,
                    selected_provider_id: Some(primary.target.model.provider_id),
                    selected_model_id: Some(primary.target.model.id),
                    model_substituted: primary.model_substituted,
                    outcome: RoutingDecisionOutcome::Selected,
                    error_code: None,
                    decided_at: Utc::now(),
                };

                RoutingEvaluation {
                    plan: Ok(ExecutionPlan {
                        primary,
                        fallbacks: fallback_list,
                        strategy,
                        fallback_allowed,
                    }),
                    trace,
                }
            }
            None => {
                let err =
                    select_failure_error(&requested_model, &all_candidates_summary, &excluded);
                let trace = build_failed_trace(
                    request_id,
                    options.project_id,
                    policy,
                    strategy,
                    &requested_model,
                    all_candidates_summary,
                    excluded,
                    &err,
                );
                RoutingEvaluation {
                    plan: Err(err),
                    trace,
                }
            }
        }
    }
}

fn matches_model_ref(target: &ResolvedModelTarget, model_ref: &str) -> bool {
    let trimmed = model_ref.trim();
    if target.model.model_identifier == trimmed {
        return true;
    }
    if let Some((slug, ident)) = trimmed.split_once('/') {
        return target.model.provider_slug == slug && target.model.model_identifier == ident;
    }
    false
}

fn apply_rule_overrides(cand: &mut RoutingCandidate, rules: &CompiledPolicyRules) {
    let id_key = cand
        .target
        .model
        .provider_id
        .to_string()
        .to_ascii_lowercase();
    let slug_key = cand.target.model.provider_slug.to_ascii_lowercase();

    if let Some(&prio) = rules
        .provider_priorities
        .get(&id_key)
        .or_else(|| rules.provider_priorities.get(&slug_key))
    {
        cand.priority = prio;
    }

    if let Some(&weight) = rules
        .provider_weights
        .get(&id_key)
        .or_else(|| rules.provider_weights.get(&slug_key))
    {
        cand.weight = weight.max(1);
    }
}

fn filter_candidates(
    candidates: Vec<RoutingCandidate>,
    request: &ChatCompletionRequest,
    options: &RequestRoutingOptions,
    rules: &CompiledPolicyRules,
    open_circuits: &HashSet<Uuid>,
    load_balancer: &LoadBalancer,
    excluded: &mut Vec<ExcludedCandidate>,
) -> Vec<RoutingCandidate> {
    let mut eligible = Vec::new();

    for cand in candidates {
        let provider_id = cand.target.model.provider_id;
        let provider_slug = cand.target.model.provider_slug.clone();
        let model_id = cand.target.model.id;
        let model_identifier = cand.target.model.model_identifier.clone();

        let push_excluded =
            |list: &mut Vec<ExcludedCandidate>, reason: ExclusionReason, detail: String| {
                list.push(ExcludedCandidate {
                    provider_id,
                    provider_slug: provider_slug.clone(),
                    model_id,
                    model_identifier: model_identifier.clone(),
                    reason,
                    detail,
                });
            };

        // Step 3: Remove disabled providers and disabled models.
        if !cand.target.provider_status.is_active() {
            push_excluded(
                excluded,
                ExclusionReason::ProviderDisabled,
                "provider status is disabled".to_owned(),
            );
            continue;
        }
        if !cand.target.model.status.is_enabled() {
            push_excluded(
                excluded,
                ExclusionReason::ModelDisabled,
                "model status is disabled".to_owned(),
            );
            continue;
        }

        // Step 4: Remove unhealthy providers and open circuit breakers.
        if open_circuits.contains(&provider_id) {
            push_excluded(
                excluded,
                ExclusionReason::CircuitOpen,
                "provider circuit breaker is open".to_owned(),
            );
            continue;
        }
        if matches!(
            cand.latest_health,
            ProviderHealthStatus::Unavailable | ProviderHealthStatus::Disabled
        ) {
            push_excluded(
                excluded,
                ExclusionReason::ProviderUnhealthy,
                format!("provider health status is {:?}", cand.latest_health),
            );
            continue;
        }

        // Step 5: Strict capability check (Unknown is NEVER Supported; FR-MOD-002).
        if let Err(err) =
            request.verify_capabilities(&model_identifier, &cand.target.model.capabilities)
        {
            push_excluded(
                excluded,
                ExclusionReason::UnsupportedCapability,
                err.to_string(),
            );
            continue;
        }

        // Step 6: Organization / API key permission checks.
        if let Some(allowed_models) = &options.allowed_models {
            let scoped = format!("{provider_slug}/{model_identifier}");
            let ok = allowed_models
                .iter()
                .any(|m| m == &model_identifier || m == &scoped);
            if !ok {
                push_excluded(
                    excluded,
                    ExclusionReason::PermissionDenied,
                    "model is not permitted by caller scope".to_owned(),
                );
                continue;
            }
        }
        if let Some(allowed_provs) = &options.allowed_providers {
            if !allowed_provs.contains(&provider_id) {
                push_excluded(
                    excluded,
                    ExclusionReason::PermissionDenied,
                    "provider is not permitted by caller scope".to_owned(),
                );
                continue;
            }
        }

        // Step 7: Explicit provider restrictions (policy & request) + concurrency capacity.
        let id_lower = provider_id.to_string().to_ascii_lowercase();
        let slug_lower = provider_slug.to_ascii_lowercase();

        if let Some(policy_allowed) = &rules.allowed_providers {
            if !policy_allowed.contains(&id_lower) && !policy_allowed.contains(&slug_lower) {
                push_excluded(
                    excluded,
                    ExclusionReason::ProviderRestricted,
                    "provider not in policy allowed_providers".to_owned(),
                );
                continue;
            }
        }
        if rules.excluded_providers.contains(&id_lower)
            || rules.excluded_providers.contains(&slug_lower)
        {
            push_excluded(
                excluded,
                ExclusionReason::ProviderRestricted,
                "provider excluded by routing policy".to_owned(),
            );
            continue;
        }
        if options
            .excluded_providers
            .as_ref()
            .is_some_and(|list| list.contains(&provider_id))
        {
            push_excluded(
                excluded,
                ExclusionReason::ProviderRestricted,
                "provider excluded by request restriction".to_owned(),
            );
            continue;
        }
        if load_balancer.is_at_capacity(provider_id) {
            push_excluded(
                excluded,
                ExclusionReason::ConcurrencyLimitReached,
                "provider concurrency limit reached".to_owned(),
            );
            continue;
        }

        eligible.push(cand);
    }

    eligible
}

fn health_rank(status: ProviderHealthStatus) -> u8 {
    match status {
        ProviderHealthStatus::Healthy => 0,
        ProviderHealthStatus::Unknown => 1,
        ProviderHealthStatus::Degraded => 2,
        ProviderHealthStatus::Unavailable | ProviderHealthStatus::Disabled => 3,
    }
}

fn supported_capability_count(caps: &ModelCapabilities) -> usize {
    [
        caps.text_input,
        caps.text_output,
        caps.image_input,
        caps.audio_input,
        caps.audio_output,
        caps.streaming,
        caps.tool_calling,
        caps.structured_output,
    ]
    .into_iter()
    .filter(|c| c.is_supported())
    .count()
}

fn order_candidates_by_strategy(
    candidates: &mut [RoutingCandidate],
    strategy: RoutingStrategy,
    lb_key: &str,
    load_balancer: &LoadBalancer,
) {
    if candidates.len() <= 1 {
        return;
    }

    match strategy {
        RoutingStrategy::Direct | RoutingStrategy::Priority => {
            candidates.sort_by(|a, b| {
                a.priority
                    .cmp(&b.priority)
                    .then_with(|| a.target.model.created_at.cmp(&b.target.model.created_at))
                    .then_with(|| a.target.model.id.cmp(&b.target.model.id))
            });
        }
        RoutingStrategy::LowestCost => {
            candidates.sort_by(|a, b| {
                let price_a = a.combined_price_per_million();
                let price_b = b.combined_price_per_million();
                price_a
                    .is_none()
                    .cmp(&price_b.is_none())
                    .then_with(|| price_a.cmp(&price_b))
                    .then_with(|| a.priority.cmp(&b.priority))
                    .then_with(|| a.target.model.id.cmp(&b.target.model.id))
            });
        }
        RoutingStrategy::LowestLatency => {
            candidates.sort_by(|a, b| {
                a.observed_latency_ms
                    .is_none()
                    .cmp(&b.observed_latency_ms.is_none())
                    .then_with(|| a.observed_latency_ms.cmp(&b.observed_latency_ms))
                    .then_with(|| a.priority.cmp(&b.priority))
                    .then_with(|| a.target.model.id.cmp(&b.target.model.id))
            });
        }
        RoutingStrategy::Weighted => {
            candidates.sort_by(|a, b| {
                a.priority
                    .cmp(&b.priority)
                    .then_with(|| a.target.model.id.cmp(&b.target.model.id))
            });
            let weights: Vec<u32> = candidates.iter().map(|c| c.weight.max(1)).collect();
            if let Some(selected_idx) = load_balancer.select_weighted_index(lb_key, &weights) {
                candidates.rotate_left(selected_idx);
            }
        }
        RoutingStrategy::RoundRobin => {
            candidates.sort_by(|a, b| {
                a.priority
                    .cmp(&b.priority)
                    .then_with(|| a.target.model.id.cmp(&b.target.model.id))
            });
            if let Some(selected_idx) =
                load_balancer.select_round_robin_index(lb_key, candidates.len())
            {
                candidates.rotate_left(selected_idx);
            }
        }
        RoutingStrategy::AvailabilityFirst => {
            candidates.sort_by(|a, b| {
                health_rank(a.latest_health)
                    .cmp(&health_rank(b.latest_health))
                    .then_with(|| {
                        a.observed_latency_ms
                            .is_none()
                            .cmp(&b.observed_latency_ms.is_none())
                    })
                    .then_with(|| a.observed_latency_ms.cmp(&b.observed_latency_ms))
                    .then_with(|| a.priority.cmp(&b.priority))
                    .then_with(|| a.target.model.id.cmp(&b.target.model.id))
            });
        }
        RoutingStrategy::CapabilityMatch => {
            candidates.sort_by(|a, b| {
                let count_a = supported_capability_count(&a.target.model.capabilities);
                let count_b = supported_capability_count(&b.target.model.capabilities);
                count_b
                    .cmp(&count_a)
                    .then_with(|| {
                        b.target
                            .model
                            .context_window
                            .cmp(&a.target.model.context_window)
                    })
                    .then_with(|| a.priority.cmp(&b.priority))
                    .then_with(|| a.target.model.id.cmp(&b.target.model.id))
            });
        }
    }
}

fn select_failure_error(
    requested_model: &str,
    candidates: &[CandidateSummary],
    excluded: &[ExcludedCandidate],
) -> CoreError {
    if candidates.is_empty() {
        return CoreError::ModelNotFound(format!(
            "Model '{requested_model}' is not registered in the Model Registry."
        ));
    }

    if !excluded.is_empty()
        && excluded
            .iter()
            .all(|e| e.reason == ExclusionReason::PermissionDenied)
    {
        return CoreError::Forbidden(format!(
            "Caller is not permitted to access model '{requested_model}'."
        ));
    }

    if !excluded.is_empty()
        && excluded
            .iter()
            .all(|e| e.reason == ExclusionReason::UnsupportedCapability)
    {
        return CoreError::InvalidRequest(excluded[0].detail.clone());
    }

    if !excluded.is_empty()
        && excluded.iter().all(|e| {
            matches!(
                e.reason,
                ExclusionReason::ModelDisabled | ExclusionReason::ProviderDisabled
            )
        })
    {
        return CoreError::ModelUnavailable(format!(
            "Model '{requested_model}' is currently disabled or unavailable."
        ));
    }

    CoreError::RoutingFailed(format!(
        "No eligible provider candidate is available to serve model '{requested_model}'."
    ))
}

#[allow(clippy::too_many_arguments)]
fn build_failed_trace(
    request_id: &RequestId,
    project_id: Option<Uuid>,
    policy: Option<&RoutingPolicyView>,
    strategy: RoutingStrategy,
    requested_model: &str,
    candidate_models: Vec<CandidateSummary>,
    excluded_candidates: Vec<ExcludedCandidate>,
    err: &CoreError,
) -> RoutingDecisionTrace {
    RoutingDecisionTrace {
        id: Uuid::new_v4(),
        request_id: request_id.as_str().to_owned(),
        project_id: project_id.or_else(|| policy.map(|p| p.project_id)),
        policy_id: policy.map(|p| p.id),
        policy_name: policy.map(|p| p.name.clone()),
        strategy,
        requested_model: requested_model.to_owned(),
        candidate_models,
        excluded_candidates,
        selected_provider_id: None,
        selected_model_id: None,
        model_substituted: false,
        outcome: RoutingDecisionOutcome::Failed,
        error_code: Some(err.error_code()),
        decided_at: Utc::now(),
    }
}
