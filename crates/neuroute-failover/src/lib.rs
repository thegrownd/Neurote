pub mod circuit_breaker;
pub mod classifier;
pub mod orchestrator;
pub mod retry;

pub use circuit_breaker::{CircuitBreakerRegistry, Clock, SystemClock};
pub use classifier::classify_error;
pub use orchestrator::RoutedExecutionService;
pub use retry::{
    compute_exponential_backoff_ms, evaluate_retry, is_safe_to_failover, RetryDecision,
};

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use neuroute_core::error::CoreError;
    use neuroute_core::failover::{CircuitBreakerConfig, CircuitState, FailureClass, RetryPolicy};
    use uuid::Uuid;

    use crate::circuit_breaker::{CircuitBreakerRegistry, Clock};
    use crate::classifier::classify_error;
    use crate::retry::{
        compute_exponential_backoff_ms, evaluate_retry, is_safe_to_failover, RetryDecision,
    };

    #[derive(Debug)]
    struct MockClock {
        now: Mutex<Instant>,
    }

    impl MockClock {
        fn new() -> Self {
            Self {
                now: Mutex::new(Instant::now()),
            }
        }

        fn advance(&self, delta: Duration) {
            let mut guard = self.now.lock().unwrap();
            *guard += delta;
        }
    }

    impl Clock for MockClock {
        fn now(&self) -> Instant {
            *self.now.lock().unwrap()
        }
    }

    #[test]
    fn classifies_all_nine_canonical_failure_classes() {
        assert_eq!(
            classify_error(&CoreError::Unauthorized("x".into())),
            FailureClass::AuthenticationError
        );
        assert_eq!(
            classify_error(&CoreError::Forbidden("x".into())),
            FailureClass::AuthorizationError
        );
        assert_eq!(
            classify_error(&CoreError::RateLimited("x".into())),
            FailureClass::RateLimitError
        );
        assert_eq!(
            classify_error(&CoreError::ProviderUnavailable("x".into())),
            FailureClass::ProviderUnavailable
        );
        assert_eq!(
            classify_error(&CoreError::ProviderTimeout("x".into())),
            FailureClass::Timeout
        );
        assert_eq!(
            classify_error(&CoreError::InvalidRequest("x".into())),
            FailureClass::InvalidRequest
        );
        assert_eq!(
            classify_error(&CoreError::ContextLimit("x".into())),
            FailureClass::ContextLimit
        );
        assert_eq!(
            classify_error(&CoreError::NetworkError("x".into())),
            FailureClass::NetworkError
        );
        assert_eq!(
            classify_error(&CoreError::UpstreamError("x".into())),
            FailureClass::UnknownProviderError
        );
    }

    #[test]
    fn safe_retry_blocks_duplicate_tool_calling_on_timeout_without_idempotency_key() {
        let policy = RetryPolicy {
            max_attempts: 3,
            initial_backoff_ms: 100,
            max_backoff_ms: 500,
            allow_unsafe_retry: false,
        };

        // Tool-calling timeout WITHOUT idempotency key -> MUST NOT retry or blindly failover (AC-022)
        let denied = evaluate_retry(FailureClass::Timeout, true, false, &policy, 1);
        assert!(matches!(denied, RetryDecision::DoNotRetry { .. }));
        assert!(!is_safe_to_failover(
            FailureClass::Timeout,
            true,
            false,
            &policy
        ));

        // Tool-calling timeout WITH idempotency key -> SAFE to retry with exponential backoff!
        let allowed_1 = evaluate_retry(FailureClass::Timeout, true, true, &policy, 1);
        assert_eq!(allowed_1, RetryDecision::RetryAfter { backoff_ms: 100 });
        let allowed_2 = evaluate_retry(FailureClass::Timeout, true, true, &policy, 2);
        assert_eq!(allowed_2, RetryDecision::RetryAfter { backoff_ms: 200 });
        assert!(is_safe_to_failover(
            FailureClass::Timeout,
            true,
            true,
            &policy
        ));

        // Pre-execution 503 / network connect errors ARE safe to retry and bounded by max_backoff_ms.
        assert_eq!(
            evaluate_retry(FailureClass::NetworkError, true, false, &policy, 1),
            RetryDecision::RetryAfter { backoff_ms: 100 }
        );
        assert_eq!(compute_exponential_backoff_ms(&policy, 5), 500);

        // Client 400 InvalidRequest & ContextLimit are NEVER retried.
        assert!(matches!(
            evaluate_retry(FailureClass::InvalidRequest, false, true, &policy, 1),
            RetryDecision::DoNotRetry { .. }
        ));
        assert!(matches!(
            evaluate_retry(FailureClass::ContextLimit, false, true, &policy, 1),
            RetryDecision::DoNotRetry { .. }
        ));
    }

    #[test]
    fn circuit_breaker_transitions_closed_open_half_open_and_ignores_client_errors() {
        let clock = Arc::new(MockClock::new());
        let cb = CircuitBreakerRegistry::new(
            CircuitBreakerConfig {
                failure_threshold: 2,
                open_duration_secs: 30,
                half_open_max_probes: 1,
                success_threshold: 1,
            },
            clock.clone(),
        );
        let provider_id = Uuid::new_v4();

        assert_eq!(cb.state(provider_id), CircuitState::Closed);
        assert!(cb.try_allow(provider_id));

        // Client InvalidRequest & ContextLimit must NEVER open the circuit.
        cb.record_failure(provider_id, FailureClass::InvalidRequest);
        cb.record_failure(provider_id, FailureClass::ContextLimit);
        cb.record_failure(provider_id, FailureClass::InvalidRequest);
        assert_eq!(cb.state(provider_id), CircuitState::Closed);

        // 2 consecutive infrastructure failures trip Closed -> Open.
        cb.record_failure(provider_id, FailureClass::ProviderUnavailable);
        assert_eq!(cb.state(provider_id), CircuitState::Closed);
        cb.record_failure(provider_id, FailureClass::Timeout);
        assert_eq!(cb.state(provider_id), CircuitState::Open);
        assert!(!cb.try_allow(provider_id));
        assert!(cb.open_providers().contains(&provider_id));

        // Advance clock past open_duration -> Open -> HalfOpen, allows 1 probe, blocks 2nd concurrent.
        clock.advance(Duration::from_secs(31));
        assert!(cb.try_allow(provider_id));
        assert_eq!(cb.state(provider_id), CircuitState::HalfOpen);
        assert!(
            !cb.try_allow(provider_id),
            "max 1 concurrent half-open probe"
        );

        // Failed probe re-opens the circuit immediately!
        cb.record_failure(provider_id, FailureClass::ProviderUnavailable);
        assert_eq!(cb.state(provider_id), CircuitState::Open);
        assert!(!cb.try_allow(provider_id));

        // Advance clock again -> HalfOpen -> successful probe closes circuit!
        clock.advance(Duration::from_secs(31));
        assert!(cb.try_allow(provider_id));
        cb.record_success(provider_id);
        assert_eq!(cb.state(provider_id), CircuitState::Closed);
        assert!(cb.open_providers().is_empty());
    }
}
