use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::Utc;
use futures_core::Stream;
use neuroute_core::chat::{
    ChatChunkStream, ChatCompletionChunk, ChatCompletionRequest, RoutedChatResponse,
    RoutedChatStream,
};
use neuroute_core::error::CoreError;
use neuroute_core::failover::{
    FailoverAction, FailoverEvent, FailureClass, RetryPolicy, UpstreamExecutor,
};
use neuroute_core::model::{ModelRepository, ModelView};
use neuroute_core::routing::{
    CreateRoutingPolicyCommand, RequestRoutingOptions, RoutingPolicyRepository, RoutingPolicyView,
    UpdateRoutingPolicyCommand,
};
use neuroute_core::services::{ChatGatewayService, RoutingPolicyAdminService};
use neuroute_core::types::RequestId;
use neuroute_load_balancer::{ConnectionLease, LatencyTracker, LoadBalancer};
use neuroute_router::{ExecutionPlan, PlannedTarget, RoutingEngine};
use uuid::Uuid;

use crate::circuit_breaker::CircuitBreakerRegistry;
use crate::classifier::classify_error;
use crate::retry::{evaluate_retry, is_safe_to_failover, RetryDecision};

/// Stream wrapper holding an active [`ConnectionLease`] for the entire lifetime of an SSE stream.
struct LeasedChunkStream {
    inner: ChatChunkStream,
    _lease: ConnectionLease,
}

impl Stream for LeasedChunkStream {
    type Item = Result<ChatCompletionChunk, CoreError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}

/// Complete request execution pipeline combining deterministic routing, load balancing, safe retry,
/// circuit breaker protection, and prompt/secret-free trace & failover logging.
#[derive(Debug, Clone)]
pub struct RoutedExecutionService {
    executor: Arc<dyn UpstreamExecutor>,
    model_repo: Arc<dyn ModelRepository>,
    routing_repo: Arc<dyn RoutingPolicyRepository>,
    load_balancer: Arc<LoadBalancer>,
    latency_tracker: Arc<LatencyTracker>,
    circuit_breaker: Arc<CircuitBreakerRegistry>,
    router: RoutingEngine,
    retry_policy: RetryPolicy,
}

impl RoutedExecutionService {
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        executor: Arc<dyn UpstreamExecutor>,
        model_repo: Arc<dyn ModelRepository>,
        routing_repo: Arc<dyn RoutingPolicyRepository>,
        load_balancer: Arc<LoadBalancer>,
        latency_tracker: Arc<LatencyTracker>,
        circuit_breaker: Arc<CircuitBreakerRegistry>,
        retry_policy: RetryPolicy,
    ) -> Self {
        Self {
            executor,
            model_repo,
            routing_repo,
            load_balancer,
            latency_tracker,
            circuit_breaker,
            router: RoutingEngine,
            retry_policy,
        }
    }

    async fn resolve_plan(
        &self,
        request_id: &RequestId,
        request: &ChatCompletionRequest,
        routing: &RequestRoutingOptions,
    ) -> Result<ExecutionPlan, CoreError> {
        request.validate()?;

        let policy = match &routing.policy_ref {
            Some(policy_ref) if !policy_ref.trim().is_empty() => {
                let found = self
                    .routing_repo
                    .find_active_policy(policy_ref)
                    .await?
                    .ok_or_else(|| {
                        CoreError::InvalidRequest(format!(
                            "Active routing policy '{}' was not found.",
                            policy_ref.trim()
                        ))
                    })?;
                Some(found)
            }
            _ => None,
        };

        let mut candidates = self.routing_repo.list_routing_candidates().await?;
        for cand in &mut candidates {
            if let Some(live_ms) = self
                .latency_tracker
                .observed_latency_ms(cand.target.model.provider_id)
            {
                cand.observed_latency_ms = Some(live_ms);
            }
        }

        let open_circuits = self.circuit_breaker.open_providers();
        let eval = self.router.evaluate(
            request_id,
            request,
            routing,
            policy.as_ref(),
            candidates,
            &open_circuits,
            &self.load_balancer,
        );

        // Always persist prompt-free, secret-free routing decision trace (FR-ROUTE-006, AC-019).
        if let Err(err) = self.routing_repo.record_routing_decision(&eval.trace).await {
            tracing::warn!(
                request_id = %request_id,
                error = %err,
                "failed to persist routing decision trace"
            );
        }

        eval.plan
    }

    async fn persist_failover_event(&self, event: FailoverEvent) {
        if let Err(err) = self.routing_repo.record_failover_event(&event).await {
            tracing::warn!(
                request_id = %event.request_id,
                error = %err,
                "failed to persist failover event"
            );
        }
    }

    fn build_target_sequence(plan: ExecutionPlan) -> Vec<PlannedTarget> {
        let mut targets = Vec::with_capacity(1 + plan.fallbacks.len());
        targets.push(plan.primary);
        targets.extend(plan.fallbacks);
        targets
    }
}

#[async_trait]
impl RoutingPolicyAdminService for RoutedExecutionService {
    async fn list_policies(&self) -> Result<Vec<RoutingPolicyView>, CoreError> {
        self.routing_repo.list_policies().await
    }

    async fn create_policy(
        &self,
        command: CreateRoutingPolicyCommand,
    ) -> Result<RoutingPolicyView, CoreError> {
        if command.name.trim().is_empty() || command.name.len() > 150 {
            return Err(CoreError::InvalidRequest(
                "Routing policy name must be between 1 and 150 characters.".to_owned(),
            ));
        }
        validate_rules(&command.rules)?;
        self.routing_repo
            .create_policy(Uuid::new_v4(), &command)
            .await
    }

    async fn update_policy(
        &self,
        id: Uuid,
        command: UpdateRoutingPolicyCommand,
    ) -> Result<RoutingPolicyView, CoreError> {
        if let Some(ref name) = command.name {
            if name.trim().is_empty() || name.len() > 150 {
                return Err(CoreError::InvalidRequest(
                    "Routing policy name must be between 1 and 150 characters.".to_owned(),
                ));
            }
        }
        if let Some(ref rules) = command.rules {
            validate_rules(rules)?;
        }
        self.routing_repo.update_policy(id, &command).await
    }
}

fn validate_rules(
    rules: &[neuroute_core::routing::RoutingPolicyRuleInput],
) -> Result<(), CoreError> {
    const ALLOWED_RULE_TYPES: &[&str] = &[
        "provider_priority",
        "provider_weight",
        "provider_restriction",
        "fallback_models",
    ];
    for rule in rules {
        let rtype = rule.rule_type.trim().to_ascii_lowercase();
        if !ALLOWED_RULE_TYPES.contains(&rtype.as_str()) {
            return Err(CoreError::InvalidRequest(format!(
                "Unsupported routing policy rule_type '{}': expected one of {}",
                rule.rule_type,
                ALLOWED_RULE_TYPES.join(", ")
            )));
        }
    }
    Ok(())
}

#[async_trait]
impl ChatGatewayService for RoutedExecutionService {
    async fn list_public_models(&self) -> Result<Vec<ModelView>, CoreError> {
        self.model_repo.list_public_enabled().await
    }

    async fn chat_completion(
        &self,
        request_id: &RequestId,
        request: ChatCompletionRequest,
        routing: RequestRoutingOptions,
    ) -> Result<RoutedChatResponse, CoreError> {
        let plan = self.resolve_plan(request_id, &request, &routing).await?;
        let has_side_effect_risk = request.has_side_effect_risk();
        let has_idempotency_key = routing
            .idempotency_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty());

        let targets = Self::build_target_sequence(plan);
        let mut last_error: Option<CoreError> = None;
        let mut global_attempt: i32 = 0;

        for (target_idx, planned) in targets.iter().enumerate() {
            let next_target = targets.get(target_idx + 1);
            let provider_id = planned.target.model.provider_id;
            let model_id = planned.target.model.id;

            for local_attempt in 1..=self.retry_policy.max_attempts {
                global_attempt += 1;

                if !self.circuit_breaker.try_allow(provider_id) {
                    let err = CoreError::ProviderUnavailable(format!(
                        "Circuit breaker is open for provider '{}'.",
                        planned.target.model.provider_slug
                    ));
                    self.persist_failover_event(FailoverEvent {
                        id: Uuid::new_v4(),
                        request_id: request_id.as_str().to_owned(),
                        attempt_number: global_attempt,
                        from_provider_id: Some(provider_id),
                        from_model_id: Some(model_id),
                        to_provider_id: next_target.map(|t| t.target.model.provider_id),
                        to_model_id: next_target.map(|t| t.target.model.id),
                        failure_class: FailureClass::ProviderUnavailable,
                        action: FailoverAction::CircuitOpen,
                        reason: "provider circuit breaker is open".to_owned(),
                        backoff_ms: None,
                        occurred_at: Utc::now(),
                    })
                    .await;
                    last_error = Some(err);
                    break;
                }

                let lease = match self.load_balancer.try_acquire_lease(provider_id) {
                    Ok(lease) => lease,
                    Err(err) => {
                        self.persist_failover_event(FailoverEvent {
                            id: Uuid::new_v4(),
                            request_id: request_id.as_str().to_owned(),
                            attempt_number: global_attempt,
                            from_provider_id: Some(provider_id),
                            from_model_id: Some(model_id),
                            to_provider_id: next_target.map(|t| t.target.model.provider_id),
                            to_model_id: next_target.map(|t| t.target.model.id),
                            failure_class: FailureClass::RateLimitError,
                            action: if next_target.is_some() {
                                FailoverAction::Fallback
                            } else {
                                FailoverAction::Aborted
                            },
                            reason: "provider concurrency limit reached".to_owned(),
                            backoff_ms: None,
                            occurred_at: Utc::now(),
                        })
                        .await;
                        last_error = Some(err);
                        break;
                    }
                };

                let start = Instant::now();
                let result = self
                    .executor
                    .execute_chat(&planned.target, request_id, request.clone())
                    .await;
                let elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
                drop(lease);

                match result {
                    Ok(response) => {
                        self.circuit_breaker.record_success(provider_id);
                        self.latency_tracker.record_sample(provider_id, elapsed_ms);
                        return Ok(RoutedChatResponse {
                            response,
                            provider_slug: planned.target.model.provider_slug.clone(),
                            model_identifier: planned.target.model.model_identifier.clone(),
                            model_substituted: planned.model_substituted,
                        });
                    }
                    Err(err) => {
                        let failure_class = classify_error(&err);
                        self.circuit_breaker
                            .record_failure(provider_id, failure_class);

                        match evaluate_retry(
                            failure_class,
                            has_side_effect_risk,
                            has_idempotency_key,
                            &self.retry_policy,
                            local_attempt,
                        ) {
                            RetryDecision::RetryAfter { backoff_ms } => {
                                self.persist_failover_event(FailoverEvent {
                                    id: Uuid::new_v4(),
                                    request_id: request_id.as_str().to_owned(),
                                    attempt_number: global_attempt,
                                    from_provider_id: Some(provider_id),
                                    from_model_id: Some(model_id),
                                    to_provider_id: Some(provider_id),
                                    to_model_id: Some(model_id),
                                    failure_class,
                                    action: FailoverAction::Retry,
                                    reason: format!("safe retry scheduled after {failure_class}"),
                                    backoff_ms: i64::try_from(backoff_ms).ok(),
                                    occurred_at: Utc::now(),
                                })
                                .await;
                                tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                            }
                            RetryDecision::DoNotRetry { reason } => {
                                if let Some(next) = next_target {
                                    if is_safe_to_failover(
                                        failure_class,
                                        has_side_effect_risk,
                                        has_idempotency_key,
                                        &self.retry_policy,
                                    ) {
                                        self.persist_failover_event(FailoverEvent {
                                            id: Uuid::new_v4(),
                                            request_id: request_id.as_str().to_owned(),
                                            attempt_number: global_attempt,
                                            from_provider_id: Some(provider_id),
                                            from_model_id: Some(model_id),
                                            to_provider_id: Some(next.target.model.provider_id),
                                            to_model_id: Some(next.target.model.id),
                                            failure_class,
                                            action: FailoverAction::Fallback,
                                            reason: format!(
                                                "failing over to authorized candidate after {failure_class} ({reason})"
                                            ),
                                            backoff_ms: None,
                                            occurred_at: Utc::now(),
                                        })
                                        .await;
                                        last_error = Some(err);
                                        break;
                                    }
                                }

                                self.persist_failover_event(FailoverEvent {
                                    id: Uuid::new_v4(),
                                    request_id: request_id.as_str().to_owned(),
                                    attempt_number: global_attempt,
                                    from_provider_id: Some(provider_id),
                                    from_model_id: Some(model_id),
                                    to_provider_id: None,
                                    to_model_id: None,
                                    failure_class,
                                    action: FailoverAction::Aborted,
                                    reason: reason.to_owned(),
                                    backoff_ms: None,
                                    occurred_at: Utc::now(),
                                })
                                .await;
                                return Err(err);
                            }
                        }
                    }
                }
            }
        }

        Err(last_error.unwrap_or_else(|| {
            CoreError::RoutingFailed("All eligible provider candidates failed.".to_owned())
        }))
    }

    async fn chat_completion_stream(
        &self,
        request_id: &RequestId,
        request: ChatCompletionRequest,
        routing: RequestRoutingOptions,
    ) -> Result<RoutedChatStream, CoreError> {
        let plan = self.resolve_plan(request_id, &request, &routing).await?;
        let has_side_effect_risk = request.has_side_effect_risk();
        let has_idempotency_key = routing
            .idempotency_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty());

        let targets = Self::build_target_sequence(plan);
        let mut last_error: Option<CoreError> = None;
        let mut global_attempt: i32 = 0;

        // Pre-stream safe retry & failover only; once the SSE stream opens, never retry mid-stream.
        for (target_idx, planned) in targets.iter().enumerate() {
            let next_target = targets.get(target_idx + 1);
            let provider_id = planned.target.model.provider_id;
            let model_id = planned.target.model.id;

            for local_attempt in 1..=self.retry_policy.max_attempts {
                global_attempt += 1;

                if !self.circuit_breaker.try_allow(provider_id) {
                    let err = CoreError::ProviderUnavailable(format!(
                        "Circuit breaker is open for provider '{}'.",
                        planned.target.model.provider_slug
                    ));
                    self.persist_failover_event(FailoverEvent {
                        id: Uuid::new_v4(),
                        request_id: request_id.as_str().to_owned(),
                        attempt_number: global_attempt,
                        from_provider_id: Some(provider_id),
                        from_model_id: Some(model_id),
                        to_provider_id: next_target.map(|t| t.target.model.provider_id),
                        to_model_id: next_target.map(|t| t.target.model.id),
                        failure_class: FailureClass::ProviderUnavailable,
                        action: FailoverAction::CircuitOpen,
                        reason: "provider circuit breaker is open".to_owned(),
                        backoff_ms: None,
                        occurred_at: Utc::now(),
                    })
                    .await;
                    last_error = Some(err);
                    break;
                }

                let lease = match self.load_balancer.try_acquire_lease(provider_id) {
                    Ok(lease) => lease,
                    Err(err) => {
                        last_error = Some(err);
                        break;
                    }
                };

                let start = Instant::now();
                let result = self
                    .executor
                    .execute_chat_stream(&planned.target, request_id, request.clone())
                    .await;
                let elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);

                match result {
                    Ok(stream) => {
                        self.circuit_breaker.record_success(provider_id);
                        self.latency_tracker.record_sample(provider_id, elapsed_ms);
                        let leased_stream: ChatChunkStream = Box::pin(LeasedChunkStream {
                            inner: stream,
                            _lease: lease,
                        });
                        return Ok(RoutedChatStream {
                            stream: leased_stream,
                            provider_slug: planned.target.model.provider_slug.clone(),
                            model_identifier: planned.target.model.model_identifier.clone(),
                            model_substituted: planned.model_substituted,
                        });
                    }
                    Err(err) => {
                        drop(lease);
                        let failure_class = classify_error(&err);
                        self.circuit_breaker
                            .record_failure(provider_id, failure_class);

                        match evaluate_retry(
                            failure_class,
                            has_side_effect_risk,
                            has_idempotency_key,
                            &self.retry_policy,
                            local_attempt,
                        ) {
                            RetryDecision::RetryAfter { backoff_ms } => {
                                self.persist_failover_event(FailoverEvent {
                                    id: Uuid::new_v4(),
                                    request_id: request_id.as_str().to_owned(),
                                    attempt_number: global_attempt,
                                    from_provider_id: Some(provider_id),
                                    from_model_id: Some(model_id),
                                    to_provider_id: Some(provider_id),
                                    to_model_id: Some(model_id),
                                    failure_class,
                                    action: FailoverAction::Retry,
                                    reason: format!("pre-stream safe retry after {failure_class}"),
                                    backoff_ms: i64::try_from(backoff_ms).ok(),
                                    occurred_at: Utc::now(),
                                })
                                .await;
                                tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                            }
                            RetryDecision::DoNotRetry { reason } => {
                                if let Some(next) = next_target {
                                    if is_safe_to_failover(
                                        failure_class,
                                        has_side_effect_risk,
                                        has_idempotency_key,
                                        &self.retry_policy,
                                    ) {
                                        self.persist_failover_event(FailoverEvent {
                                            id: Uuid::new_v4(),
                                            request_id: request_id.as_str().to_owned(),
                                            attempt_number: global_attempt,
                                            from_provider_id: Some(provider_id),
                                            from_model_id: Some(model_id),
                                            to_provider_id: Some(next.target.model.provider_id),
                                            to_model_id: Some(next.target.model.id),
                                            failure_class,
                                            action: FailoverAction::Fallback,
                                            reason: format!(
                                                "pre-stream failover to authorized candidate after {failure_class}"
                                            ),
                                            backoff_ms: None,
                                            occurred_at: Utc::now(),
                                        })
                                        .await;
                                        last_error = Some(err);
                                        break;
                                    }
                                }

                                self.persist_failover_event(FailoverEvent {
                                    id: Uuid::new_v4(),
                                    request_id: request_id.as_str().to_owned(),
                                    attempt_number: global_attempt,
                                    from_provider_id: Some(provider_id),
                                    from_model_id: Some(model_id),
                                    to_provider_id: None,
                                    to_model_id: None,
                                    failure_class,
                                    action: FailoverAction::Aborted,
                                    reason: reason.to_owned(),
                                    backoff_ms: None,
                                    occurred_at: Utc::now(),
                                })
                                .await;
                                return Err(err);
                            }
                        }
                    }
                }
            }
        }

        Err(last_error.unwrap_or_else(|| {
            CoreError::RoutingFailed("All eligible provider candidates failed.".to_owned())
        }))
    }
}
