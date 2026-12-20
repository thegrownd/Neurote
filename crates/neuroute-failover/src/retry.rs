use neuroute_core::failover::{FailureClass, RetryPolicy};

/// Decision produced by the safe retry evaluator (`FR-FAIL-001`, `FR-FAIL-004`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryDecision {
    RetryAfter { backoff_ms: u64 },
    DoNotRetry { reason: &'static str },
}

/// Computes bounded exponential backoff in milliseconds for a 1-indexed failed attempt.
#[must_use]
pub fn compute_exponential_backoff_ms(policy: &RetryPolicy, failed_attempt: u32) -> u64 {
    let shift = failed_attempt.saturating_sub(1).min(16);
    let factor = 1u64.checked_shl(shift).unwrap_or(u64::MAX);
    policy
        .initial_backoff_ms
        .saturating_mul(factor)
        .min(policy.max_backoff_ms)
}

/// Evaluates whether retrying the same provider is safe and permitted (`FR-FAIL-004`, `AC-022`).
///
/// Never retries requests that may already have been processed upstream without idempotency
/// guarantees or explicit unsafe-retry override.
#[must_use]
pub fn evaluate_retry(
    failure_class: FailureClass,
    has_side_effect_risk: bool,
    has_idempotency_key: bool,
    policy: &RetryPolicy,
    failed_attempt: u32,
) -> RetryDecision {
    if failed_attempt >= policy.max_attempts {
        return RetryDecision::DoNotRetry {
            reason: "maximum retry attempts reached",
        };
    }

    if !failure_class.is_retryable_on_same_provider() {
        return RetryDecision::DoNotRetry {
            reason: "failure class is not retryable on the same provider",
        };
    }

    if failure_class.may_have_been_processed_upstream()
        && !has_idempotency_key
        && !policy.allow_unsafe_retry
    {
        if has_side_effect_risk {
            return RetryDecision::DoNotRetry {
                reason: "aborted retry: request carries side-effect risk without idempotency key after ambiguous upstream failure",
            };
        }
        return RetryDecision::DoNotRetry {
            reason: "aborted same-provider retry: request may already have been processed upstream without idempotency key",
        };
    }

    RetryDecision::RetryAfter {
        backoff_ms: compute_exponential_backoff_ms(policy, failed_attempt),
    }
}

/// Evaluates whether failing over to a different authorized provider/model is safe (`FR-FAIL-004`).
#[must_use]
pub fn is_safe_to_failover(
    failure_class: FailureClass,
    has_side_effect_risk: bool,
    has_idempotency_key: bool,
    policy: &RetryPolicy,
) -> bool {
    if !failure_class.allows_provider_fallback() {
        return false;
    }

    if has_side_effect_risk
        && failure_class.may_have_been_processed_upstream()
        && !has_idempotency_key
        && !policy.allow_unsafe_retry
    {
        return false;
    }

    true
}
