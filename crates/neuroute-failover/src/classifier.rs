use neuroute_core::error::CoreError;
use neuroute_core::failover::FailureClass;

/// Maps any [`CoreError`] into one of the 9 canonical failure classes (`FR-FAIL-003`).
#[must_use]
pub fn classify_error(err: &CoreError) -> FailureClass {
    match err {
        CoreError::Unauthorized(_) => FailureClass::AuthenticationError,
        CoreError::Forbidden(_) => FailureClass::AuthorizationError,
        CoreError::RateLimited(_) => FailureClass::RateLimitError,
        CoreError::ProviderUnavailable(_) | CoreError::ModelUnavailable(_) => {
            FailureClass::ProviderUnavailable
        }
        CoreError::ProviderTimeout(_) => FailureClass::Timeout,
        CoreError::InvalidRequest(_)
        | CoreError::ModelNotFound(_)
        | CoreError::Conflict(_)
        | CoreError::NotFound(_) => FailureClass::InvalidRequest,
        CoreError::ContextLimit(_) => FailureClass::ContextLimit,
        CoreError::NetworkError(_) => FailureClass::NetworkError,
        CoreError::UpstreamError(_) | CoreError::RoutingFailed(_) | CoreError::Internal(_) => {
            FailureClass::UnknownProviderError
        }
    }
}
