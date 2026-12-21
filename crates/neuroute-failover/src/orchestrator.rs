use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures_core::Stream;
use neuroute_core::chat::{
    ChatChunkStream, ChatCompletionChunk, ChatCompletionRequest, RoutedChatResponse,
    RoutedChatStream, TokenUsage,
};
use neuroute_core::error::{CoreError, ErrorCode};
use neuroute_core::failover::{
    CircuitBreakerConfig, FailoverAction, FailoverEvent, FailureClass, RetryPolicy,
    UpstreamExecutor,
};
use neuroute_core::model::{ModelRepository, ModelView};
use neuroute_core::observability::{MetricsRecorder, NoopMetricsRecorder};
use neuroute_core::routing::{
    CreateRoutingPolicyCommand, RequestRoutingOptions, RoutingPolicyRepository, RoutingPolicyView,
    UpdateRoutingPolicyCommand, DEFAULT_PROJECT_ID,
};
use neuroute_core::services::{ChatGatewayService, RoutingPolicyAdminService};
use neuroute_core::types::RequestId;
use neuroute_core::usage::{CompletedRequestEvent, RequestStatus, UsageRecorder};
use neuroute_load_balancer::{ConnectionLease, LatencyTracker, LoadBalancer};
use neuroute_router::{ExecutionPlan, PlannedTarget, RoutingEngine};
use tracing::Instrument;
use uuid::Uuid;

use crate::circuit_breaker::CircuitBreakerRegistry;
use crate::classifier::classify_error;
use crate::retry::{evaluate_retry, is_safe_to_failover, RetryDecision};

/// Metadata captured at stream start for zero-buffering async usage recording (`SRS §3.5 #6`).
struct StreamUsageContext {
    request_id: String,
    project_id: Uuid,
    api_key_id: Option<Uuid>,
    requested_model: String,
    provider_id: Uuid,
    model_id: Uuid,
    started_at: DateTime<Utc>,
    start_instant: Instant,
}

/// Pass-through SSE stream wrapper holding an active [`ConnectionLease`] and emitting honest,
/// non-blocking usage accounting upon completion, error, or mid-stream client cancellation.
struct TrackedLeasedChunkStream {
    inner: ChatChunkStream,
    _lease: ConnectionLease,
    usage_recorder: Option<Arc<dyn UsageRecorder>>,
    context: StreamUsageContext,
    observed_usage: Option<TokenUsage>,
    recorded: bool,
}

impl TrackedLeasedChunkStream {
    fn merge_usage(&mut self, incoming: TokenUsage) {
        match &mut self.observed_usage {
            Some(existing) => {
                if incoming.prompt_tokens > 0 {
                    existing.prompt_tokens = incoming.prompt_tokens;
                }
                if incoming.completion_tokens > 0 {
                    existing.completion_tokens = incoming.completion_tokens;
                }
                existing.total_tokens = if incoming.total_tokens > 0 {
                    incoming.total_tokens
                } else {
                    existing
                        .prompt_tokens
                        .saturating_add(existing.completion_tokens)
                };
            }
            None => {
                self.observed_usage = Some(incoming);
            }
        }
    }

    fn emit_usage(
        &mut self,
        status: RequestStatus,
        error_code: Option<ErrorCode>,
        stream_interrupted: bool,
    ) {
        if self.recorded {
            return;
        }
        self.recorded = true;

        let Some(recorder) = self.usage_recorder.clone() else {
            return;
        };

        let duration_ms = i64::try_from(self.context.start_instant.elapsed().as_millis()).ok();
        let event = CompletedRequestEvent {
            request_id: self.context.request_id.clone(),
            project_id: self.context.project_id,
            api_key_id: self.context.api_key_id,
            requested_model: Some(self.context.requested_model.clone()),
            selected_model_id: Some(self.context.model_id),
            provider_id: Some(self.context.provider_id),
            status,
            error_code,
            duration_ms,
            started_at: self.context.started_at,
            completed_at: Utc::now(),
            token_usage: self.observed_usage.clone(),
            provider_reported_cost: None,
            stream_interrupted,
        };

        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                recorder.record_completed(event).await;
            });
        }
    }
}

impl Stream for TrackedLeasedChunkStream {
    type Item = Result<ChatCompletionChunk, CoreError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.as_mut().get_mut();
        match this.inner.as_mut().poll_next(cx) {
            Poll::Ready(Some(Ok(chunk))) => {
                if let Some(usage) = chunk.usage.clone() {
                    this.merge_usage(usage);
                }
                Poll::Ready(Some(Ok(chunk)))
            }
            Poll::Ready(Some(Err(err))) => {
                let code = err.error_code();
                this.emit_usage(RequestStatus::Failed, Some(code), true);
                Poll::Ready(Some(Err(err)))
            }
            Poll::Ready(None) => {
                this.emit_usage(RequestStatus::Succeeded, None, false);
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for TrackedLeasedChunkStream {
    fn drop(&mut self) {
        if !self.recorded {
            // Client dropped/cancelled SSE stream before EOF: mark honestly as Partial (`FR-USAGE-007`).
            self.emit_usage(RequestStatus::Cancelled, None, true);
        }
    }
}

/// Complete request execution pipeline combining deterministic routing, load balancing, safe retry,
/// circuit breaker protection, prompt/secret-free trace & failover logging, and honest usage
/// accounting (`AC-016`..`AC-022`, `AC-027`, `AC-028`).
#[derive(Debug, Clone)]
pub struct RoutedExecutionService {
    executor: Arc<dyn UpstreamExecutor>,
    model_repo: Arc<dyn ModelRepository>,
    routing_repo: Arc<dyn RoutingPolicyRepository>,
    load_balancer: Arc<LoadBalancer>,
    latency_tracker: Arc<LatencyTracker>,
    circuit_breaker: Arc<CircuitBreakerRegistry>,
    router: RoutingEngine,
    retry_policy: Arc<RwLock<RetryPolicy>>,
    default_routing_policy_id: Arc<RwLock<Option<Uuid>>>,
    usage_recorder: Option<Arc<dyn UsageRecorder>>,
    metrics: Arc<dyn MetricsRecorder>,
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
            retry_policy: Arc::new(RwLock::new(retry_policy)),
            default_routing_policy_id: Arc::new(RwLock::new(None)),
            usage_recorder: None,
            metrics: Arc::new(NoopMetricsRecorder),
        }
    }

    /// Hot-reloads retry, circuit breaker, concurrency, and default routing policy settings live (`v1.1.0`).
    pub fn apply_runtime_settings(
        &self,
        retry_policy: RetryPolicy,
        cb_config: CircuitBreakerConfig,
        provider_max_concurrency: Option<usize>,
        default_routing_policy_id: Option<Uuid>,
    ) {
        {
            let mut guard = self
                .retry_policy
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *guard = retry_policy;
        }
        {
            let mut guard = self
                .default_routing_policy_id
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *guard = default_routing_policy_id;
        }
        self.circuit_breaker.update_config(cb_config);
        self.load_balancer
            .set_max_concurrency(provider_max_concurrency);
    }

    fn current_retry_policy(&self) -> RetryPolicy {
        *self
            .retry_policy
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn current_default_policy_id(&self) -> Option<Uuid> {
        *self
            .default_routing_policy_id
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Attaches an asynchronous [`UsageRecorder`] without coupling `neuroute-failover` to concrete
    /// storage or pricing logic (`SRS §3.5`).
    #[must_use]
    pub fn with_usage_recorder(mut self, recorder: Arc<dyn UsageRecorder>) -> Self {
        self.usage_recorder = Some(recorder);
        self
    }

    /// Attaches a [`MetricsRecorder`] for routing, provider latency, and failover telemetry
    /// (`FR-OBS-002`, `SRS §3.5`).
    #[must_use]
    pub fn with_metrics(mut self, metrics: Arc<dyn MetricsRecorder>) -> Self {
        self.metrics = metrics;
        self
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
                    .find_active_policy(routing.project_id, policy_ref)
                    .await?
                    .ok_or_else(|| {
                        CoreError::InvalidRequest(format!(
                            "Active routing policy '{}' was not found.",
                            policy_ref.trim()
                        ))
                    })?;
                Some(found)
            }
            _ => match self.current_default_policy_id() {
                Some(default_id) => self
                    .routing_repo
                    .get_policy_by_id(default_id)
                    .await?
                    .filter(|p| p.status.is_active()),
                None => None,
            },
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
        let eval = {
            let route_span = tracing::info_span!(
                "routing.evaluate",
                request_id = %request_id,
                requested_model = %request.model.trim(),
                candidate_count = candidates.len(),
            );
            let _entered = route_span.enter();
            self.router.evaluate(
                request_id,
                request,
                routing,
                policy.as_ref(),
                candidates,
                &open_circuits,
                &self.load_balancer,
            )
        };

        self.metrics
            .record_routing_decision(eval.trace.strategy.as_str(), eval.trace.outcome.as_str());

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
        self.metrics
            .record_failover_event(event.action.as_str(), event.failure_class.as_str());
        if let Err(err) = self.routing_repo.record_failover_event(&event).await {
            tracing::warn!(
                request_id = %event.request_id,
                error = %err,
                "failed to persist failover event"
            );
        }
    }

    async fn record_completed_request(&self, event: CompletedRequestEvent) {
        if let Some(recorder) = &self.usage_recorder {
            recorder.record_completed(event).await;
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
    async fn list_policies(
        &self,
        org_scope: Option<Uuid>,
    ) -> Result<Vec<RoutingPolicyView>, CoreError> {
        self.routing_repo.list_policies(org_scope).await
    }

    async fn get_policy(&self, id: Uuid) -> Result<Option<RoutingPolicyView>, CoreError> {
        self.routing_repo.get_policy_by_id(id).await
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
        let started_at = Utc::now();
        let req_start = Instant::now();
        let project_id = routing.project_id.unwrap_or(DEFAULT_PROJECT_ID);
        let api_key_id = routing.api_key_id;
        let requested_model = request.model.trim().to_owned();

        let plan = match self.resolve_plan(request_id, &request, &routing).await {
            Ok(plan) => plan,
            Err(err) => {
                self.record_completed_request(CompletedRequestEvent {
                    request_id: request_id.as_str().to_owned(),
                    project_id,
                    api_key_id,
                    requested_model: Some(requested_model),
                    selected_model_id: None,
                    provider_id: None,
                    status: RequestStatus::Failed,
                    error_code: Some(err.error_code()),
                    duration_ms: i64::try_from(req_start.elapsed().as_millis()).ok(),
                    started_at,
                    completed_at: Utc::now(),
                    token_usage: None,
                    provider_reported_cost: None,
                    stream_interrupted: false,
                })
                .await;
                return Err(err);
            }
        };

        let has_side_effect_risk = request.has_side_effect_risk();
        let has_idempotency_key = routing
            .idempotency_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty());

        let retry_policy = self.current_retry_policy();
        let targets = Self::build_target_sequence(plan);
        let mut last_error: Option<CoreError> = None;
        let mut last_target_ids: Option<(Uuid, Uuid)> = None;
        let mut global_attempt: i32 = 0;

        for (target_idx, planned) in targets.iter().enumerate() {
            let next_target = targets.get(target_idx + 1);
            let provider_id = planned.target.model.provider_id;
            let model_id = planned.target.model.id;
            last_target_ids = Some((provider_id, model_id));

            for local_attempt in 1..=retry_policy.max_attempts {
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
                let provider_span = tracing::info_span!(
                    "provider.execute",
                    request_id = %request_id,
                    provider = %planned.target.model.provider_slug,
                    model = %planned.target.model.model_identifier,
                    attempt = global_attempt,
                    stream = false,
                );
                let result = self
                    .executor
                    .execute_chat(&planned.target, request_id, request.clone())
                    .instrument(provider_span)
                    .await;
                let elapsed = start.elapsed();
                let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
                drop(lease);

                let outcome = if result.is_ok() { "ok" } else { "error" };
                self.metrics.record_provider_call(
                    &planned.target.model.provider_slug,
                    &planned.target.model.model_identifier,
                    outcome,
                    elapsed.as_secs_f64(),
                );

                match result {
                    Ok(response) => {
                        self.circuit_breaker.record_success(provider_id);
                        self.latency_tracker.record_sample(provider_id, elapsed_ms);
                        self.record_completed_request(CompletedRequestEvent {
                            request_id: request_id.as_str().to_owned(),
                            project_id,
                            api_key_id,
                            requested_model: Some(requested_model),
                            selected_model_id: Some(model_id),
                            provider_id: Some(provider_id),
                            status: RequestStatus::Succeeded,
                            error_code: None,
                            duration_ms: i64::try_from(req_start.elapsed().as_millis()).ok(),
                            started_at,
                            completed_at: Utc::now(),
                            token_usage: response.usage.clone(),
                            provider_reported_cost: None,
                            stream_interrupted: false,
                        })
                        .await;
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
                            &retry_policy,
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
                                        &retry_policy,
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
                                self.record_completed_request(CompletedRequestEvent {
                                    request_id: request_id.as_str().to_owned(),
                                    project_id,
                                    api_key_id,
                                    requested_model: Some(requested_model),
                                    selected_model_id: Some(model_id),
                                    provider_id: Some(provider_id),
                                    status: RequestStatus::Failed,
                                    error_code: Some(err.error_code()),
                                    duration_ms: i64::try_from(req_start.elapsed().as_millis())
                                        .ok(),
                                    started_at,
                                    completed_at: Utc::now(),
                                    token_usage: None,
                                    provider_reported_cost: None,
                                    stream_interrupted: false,
                                })
                                .await;
                                return Err(err);
                            }
                        }
                    }
                }
            }
        }

        let final_err = last_error.unwrap_or_else(|| {
            CoreError::RoutingFailed("All eligible provider candidates failed.".to_owned())
        });
        self.record_completed_request(CompletedRequestEvent {
            request_id: request_id.as_str().to_owned(),
            project_id,
            api_key_id,
            requested_model: Some(requested_model),
            selected_model_id: last_target_ids.map(|(_, m)| m),
            provider_id: last_target_ids.map(|(p, _)| p),
            status: RequestStatus::Failed,
            error_code: Some(final_err.error_code()),
            duration_ms: i64::try_from(req_start.elapsed().as_millis()).ok(),
            started_at,
            completed_at: Utc::now(),
            token_usage: None,
            provider_reported_cost: None,
            stream_interrupted: false,
        })
        .await;
        Err(final_err)
    }

    async fn chat_completion_stream(
        &self,
        request_id: &RequestId,
        request: ChatCompletionRequest,
        routing: RequestRoutingOptions,
    ) -> Result<RoutedChatStream, CoreError> {
        let started_at = Utc::now();
        let req_start = Instant::now();
        let project_id = routing.project_id.unwrap_or(DEFAULT_PROJECT_ID);
        let api_key_id = routing.api_key_id;
        let requested_model = request.model.trim().to_owned();

        let plan = match self.resolve_plan(request_id, &request, &routing).await {
            Ok(plan) => plan,
            Err(err) => {
                self.record_completed_request(CompletedRequestEvent {
                    request_id: request_id.as_str().to_owned(),
                    project_id,
                    api_key_id,
                    requested_model: Some(requested_model),
                    selected_model_id: None,
                    provider_id: None,
                    status: RequestStatus::Failed,
                    error_code: Some(err.error_code()),
                    duration_ms: i64::try_from(req_start.elapsed().as_millis()).ok(),
                    started_at,
                    completed_at: Utc::now(),
                    token_usage: None,
                    provider_reported_cost: None,
                    stream_interrupted: false,
                })
                .await;
                return Err(err);
            }
        };

        let has_side_effect_risk = request.has_side_effect_risk();
        let has_idempotency_key = routing
            .idempotency_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty());

        let retry_policy = self.current_retry_policy();
        let targets = Self::build_target_sequence(plan);
        let mut last_error: Option<CoreError> = None;
        let mut last_target_ids: Option<(Uuid, Uuid)> = None;
        let mut global_attempt: i32 = 0;

        // Pre-stream safe retry & failover only; once the SSE stream opens, never retry mid-stream.
        for (target_idx, planned) in targets.iter().enumerate() {
            let next_target = targets.get(target_idx + 1);
            let provider_id = planned.target.model.provider_id;
            let model_id = planned.target.model.id;
            last_target_ids = Some((provider_id, model_id));

            for local_attempt in 1..=retry_policy.max_attempts {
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
                let provider_span = tracing::info_span!(
                    "provider.execute",
                    request_id = %request_id,
                    provider = %planned.target.model.provider_slug,
                    model = %planned.target.model.model_identifier,
                    attempt = global_attempt,
                    stream = true,
                );
                let result = self
                    .executor
                    .execute_chat_stream(&planned.target, request_id, request.clone())
                    .instrument(provider_span)
                    .await;
                let elapsed = start.elapsed();
                let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);

                let outcome = if result.is_ok() { "ok" } else { "error" };
                self.metrics.record_provider_call(
                    &planned.target.model.provider_slug,
                    &planned.target.model.model_identifier,
                    outcome,
                    elapsed.as_secs_f64(),
                );

                match result {
                    Ok(stream) => {
                        self.circuit_breaker.record_success(provider_id);
                        self.latency_tracker.record_sample(provider_id, elapsed_ms);
                        let tracked_stream: ChatChunkStream = Box::pin(TrackedLeasedChunkStream {
                            inner: stream,
                            _lease: lease,
                            usage_recorder: self.usage_recorder.clone(),
                            context: StreamUsageContext {
                                request_id: request_id.as_str().to_owned(),
                                project_id,
                                api_key_id,
                                requested_model,
                                provider_id,
                                model_id,
                                started_at,
                                start_instant: req_start,
                            },
                            observed_usage: None,
                            recorded: false,
                        });
                        return Ok(RoutedChatStream {
                            stream: tracked_stream,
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
                            &retry_policy,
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
                                        &retry_policy,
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
                                self.record_completed_request(CompletedRequestEvent {
                                    request_id: request_id.as_str().to_owned(),
                                    project_id,
                                    api_key_id,
                                    requested_model: Some(requested_model),
                                    selected_model_id: Some(model_id),
                                    provider_id: Some(provider_id),
                                    status: RequestStatus::Failed,
                                    error_code: Some(err.error_code()),
                                    duration_ms: i64::try_from(req_start.elapsed().as_millis())
                                        .ok(),
                                    started_at,
                                    completed_at: Utc::now(),
                                    token_usage: None,
                                    provider_reported_cost: None,
                                    stream_interrupted: false,
                                })
                                .await;
                                return Err(err);
                            }
                        }
                    }
                }
            }
        }

        let final_err = last_error.unwrap_or_else(|| {
            CoreError::RoutingFailed("All eligible provider candidates failed.".to_owned())
        });
        self.record_completed_request(CompletedRequestEvent {
            request_id: request_id.as_str().to_owned(),
            project_id,
            api_key_id,
            requested_model: Some(requested_model),
            selected_model_id: last_target_ids.map(|(_, m)| m),
            provider_id: last_target_ids.map(|(p, _)| p),
            status: RequestStatus::Failed,
            error_code: Some(final_err.error_code()),
            duration_ms: i64::try_from(req_start.elapsed().as_millis()).ok(),
            started_at,
            completed_at: Utc::now(),
            token_usage: None,
            provider_reported_cost: None,
            stream_interrupted: false,
        })
        .await;
        Err(final_err)
    }
}
