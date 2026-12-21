pub mod audit;
pub mod auth;
pub mod chat;
pub mod error;
pub mod failover;
pub mod health;
pub mod model;
pub mod observability;
pub mod provider;
pub mod routing;
pub mod services;
pub mod settings;
pub mod types;
pub mod usage;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::chat::{ChatCompletionRequest, ChatMessage, MessageContent, MessageRole};
    use super::error::{CoreError, ErrorCode, ErrorEnvelope};
    use super::health::{DependencyCheck, DependencyState, ReadinessReport};
    use super::model::ModelCapabilities;
    use super::provider::{AuthType, ProviderType};
    use super::types::{CapabilityState, Environment, RequestId, SecretString};
    use std::str::FromStr;

    #[test]
    fn capability_unknown_is_never_supported() {
        assert!(CapabilityState::Supported.is_supported());
        assert!(!CapabilityState::Unsupported.is_supported());
        assert!(!CapabilityState::Unknown.is_supported());

        let defaults = ModelCapabilities::default();
        assert!(!defaults.streaming.is_supported());
        assert!(!defaults.tool_calling.is_supported());
        assert!(!defaults.structured_output.is_supported());
    }

    #[test]
    fn chat_request_rejects_unknown_streaming_capability() {
        let req = ChatCompletionRequest {
            model: "gpt-4o-mini".to_owned(),
            messages: vec![ChatMessage {
                role: MessageRole::User,
                content: Some(MessageContent::Text("hello".to_owned())),
                name: None,
                tool_calls: None,
                tool_call_id: None,
            }],
            temperature: Some(0.7),
            top_p: None,
            max_tokens: Some(128),
            max_completion_tokens: None,
            stream: true,
            stop: None,
            tools: None,
            tool_choice: None,
            response_format: None,
            user: None,
        };

        assert!(req.validate().is_ok());

        let caps_unknown = ModelCapabilities::default();
        let err = req
            .verify_capabilities("gpt-4o-mini", &caps_unknown)
            .unwrap_err();
        assert_eq!(err.error_code(), ErrorCode::InvalidRequest);

        let caps_supported = ModelCapabilities {
            streaming: CapabilityState::Supported,
            ..ModelCapabilities::default()
        };
        assert!(req
            .verify_capabilities("gpt-4o-mini", &caps_supported)
            .is_ok());
    }

    #[test]
    fn request_id_generation_and_header_validation() {
        let generated = RequestId::generate();
        assert!(generated.as_str().starts_with("req_"));
        assert!(RequestId::parse_header(generated.as_str()).is_some());

        assert_eq!(
            RequestId::parse_header("  client-req_123.abc  ").map(|id| id.as_str().to_owned()),
            Some("client-req_123.abc".to_owned())
        );

        assert!(RequestId::parse_header("").is_none());
        assert!(RequestId::parse_header("   ").is_none());
        assert!(RequestId::parse_header("bad\nnewline").is_none());
        assert!(RequestId::parse_header("bad space").is_none());
        assert!(RequestId::parse_header(&"a".repeat(101)).is_none());
    }

    #[test]
    fn secret_string_redacts_in_debug_and_display() {
        let secret = SecretString::new("super-secret-db-password");
        let debug_repr = format!("{secret:?}");
        let display_repr = format!("{secret}");

        assert_eq!(debug_repr, "[REDACTED]");
        assert_eq!(display_repr, "[REDACTED]");
        assert!(!debug_repr.contains("super-secret"));
        assert_eq!(secret.expose_secret(), "super-secret-db-password");
    }

    #[test]
    fn error_envelope_matches_srs_contract_and_hides_internal_details() {
        let req_id = RequestId::parse_header("req_example").unwrap();
        let internal = CoreError::Internal("postgres password leaked detail".to_owned());
        let envelope: ErrorEnvelope = internal.to_error_envelope(&req_id);
        let json = serde_json::to_value(&envelope).unwrap();

        assert_eq!(json["error"]["code"], "INTERNAL_ERROR");
        assert_eq!(json["error"]["request_id"], "req_example");
        assert_eq!(json["error"]["details"], serde_json::Value::Null);
        assert!(!json["error"]["message"]
            .as_str()
            .unwrap()
            .contains("postgres"));
    }

    #[test]
    fn error_code_status_and_retryability() {
        assert_eq!(ErrorCode::InvalidRequest.http_status_code(), 400);
        assert_eq!(ErrorCode::Unauthorized.http_status_code(), 401);
        assert_eq!(ErrorCode::Forbidden.http_status_code(), 403);
        assert_eq!(ErrorCode::ModelNotFound.http_status_code(), 404);
        assert_eq!(ErrorCode::RateLimited.http_status_code(), 429);
        assert_eq!(ErrorCode::InternalError.http_status_code(), 500);
        assert_eq!(ErrorCode::UpstreamError.http_status_code(), 502);
        assert_eq!(ErrorCode::ProviderUnavailable.http_status_code(), 503);
        assert_eq!(ErrorCode::ProviderTimeout.http_status_code(), 504);

        assert!(ErrorCode::ProviderUnavailable.is_retryable());
        assert!(ErrorCode::ProviderTimeout.is_retryable());
        assert!(ErrorCode::RateLimited.is_retryable());
        assert!(!ErrorCode::InvalidRequest.is_retryable());
        assert!(!ErrorCode::Unauthorized.is_retryable());
    }

    #[test]
    fn environment_and_provider_type_parsing() {
        assert_eq!(
            Environment::from_str("development").unwrap(),
            Environment::Development
        );
        assert_eq!(
            Environment::from_str("PRODUCTION").unwrap(),
            Environment::Production
        );
        assert!(Environment::from_str("prod").is_err());

        assert_eq!(
            ProviderType::from_str("openai").unwrap(),
            ProviderType::Openai
        );
        assert_eq!(
            ProviderType::from_str("anthropic").unwrap(),
            ProviderType::Anthropic
        );
        assert_eq!(
            ProviderType::from_str("gemini").unwrap(),
            ProviderType::Gemini
        );
        assert_eq!(
            ProviderType::from_str("openai_compatible").unwrap(),
            ProviderType::OpenaiCompatible
        );
        assert_eq!(
            ProviderType::Gemini.default_auth_type(),
            AuthType::ApiKeyHeader
        );
    }

    #[test]
    fn readiness_report_reflects_database_status() {
        let up = ReadinessReport::from_database(DependencyCheck::up(3));
        assert!(up.ready);
        assert_eq!(up.database.status, DependencyState::Up);

        let down = ReadinessReport::from_database(DependencyCheck::down("database_unavailable"));
        assert!(!down.ready);
        assert_eq!(down.database.status, DependencyState::Down);
    }
}
