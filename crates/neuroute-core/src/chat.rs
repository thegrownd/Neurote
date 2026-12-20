use std::pin::Pin;

use futures_core::Stream;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::CoreError;
use crate::model::ModelCapabilities;

/// Boxed incremental SSE chunk stream yielded by providers and forwarded by the gateway.
pub type ChatChunkStream =
    Pin<Box<dyn Stream<Item = Result<ChatCompletionChunk, CoreError>> + Send>>;

/// OpenAI-compatible chat completion request (`FR-API-001`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatCompletionRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_completion_tokens: Option<u32>,
    #[serde(default)]
    pub stream: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<StopCondition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<ToolDefinition>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_format: Option<ResponseFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
}

impl ChatCompletionRequest {
    /// Validates incoming request fields before provider execution (`FR-API-005`).
    ///
    /// # Errors
    /// Returns [`CoreError::InvalidRequest`] when required fields or ranges are invalid.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.model.trim().is_empty() {
            return Err(CoreError::InvalidRequest(
                "Field 'model' must not be empty.".to_owned(),
            ));
        }

        if self.messages.is_empty() {
            return Err(CoreError::InvalidRequest(
                "Field 'messages' must contain at least one message.".to_owned(),
            ));
        }

        if let Some(temp) = self.temperature {
            if !temp.is_finite() || !(0.0..=2.0).contains(&temp) {
                return Err(CoreError::InvalidRequest(
                    "Field 'temperature' must be a finite number between 0.0 and 2.0.".to_owned(),
                ));
            }
        }

        if let Some(top_p) = self.top_p {
            if !top_p.is_finite() || !(0.0..=1.0).contains(&top_p) {
                return Err(CoreError::InvalidRequest(
                    "Field 'top_p' must be a finite number between 0.0 and 1.0.".to_owned(),
                ));
            }
        }

        if let Some(max_tokens) = self.max_tokens {
            if max_tokens == 0 {
                return Err(CoreError::InvalidRequest(
                    "Field 'max_tokens' must be greater than 0.".to_owned(),
                ));
            }
        }

        if let Some(max_completion_tokens) = self.max_completion_tokens {
            if max_completion_tokens == 0 {
                return Err(CoreError::InvalidRequest(
                    "Field 'max_completion_tokens' must be greater than 0.".to_owned(),
                ));
            }
        }

        Ok(())
    }

    /// Resolves effective max output tokens requested by the client.
    #[must_use]
    pub const fn effective_max_tokens(&self) -> Option<u32> {
        match self.max_completion_tokens {
            Some(v) => Some(v),
            None => self.max_tokens,
        }
    }

    /// Checks whether the request requires image input capability.
    #[must_use]
    pub fn requires_image_input(&self) -> bool {
        self.messages.iter().any(|msg| match &msg.content {
            Some(MessageContent::Parts(parts)) => parts
                .iter()
                .any(|p| matches!(p, ContentPart::ImageUrl { .. })),
            _ => false,
        })
    }

    /// Checks whether the request requires tool calling capability.
    #[must_use]
    pub fn requires_tool_calling(&self) -> bool {
        self.tools.as_ref().is_some_and(|tools| !tools.is_empty())
    }

    /// Indicates whether re-sending this request after an ambiguous upstream failure carries
    /// external side-effect risk (e.g. tool calling; `FR-FAIL-004`).
    #[must_use]
    pub fn has_side_effect_risk(&self) -> bool {
        self.requires_tool_calling()
            || self.messages.iter().any(|msg| {
                msg.role == MessageRole::Tool
                    || msg
                        .tool_calls
                        .as_ref()
                        .is_some_and(|calls| !calls.is_empty())
            })
    }

    /// Checks whether the request requires structured output capability.
    #[must_use]
    pub fn requires_structured_output(&self) -> bool {
        self.response_format
            .as_ref()
            .is_some_and(|fmt| matches!(fmt.format_type.as_str(), "json_schema" | "json_object"))
    }

    /// Enforces strict capability matching against a registered model (`FR-MOD-002`).
    ///
    /// `CapabilityState::Unknown` is NEVER treated as supported.
    ///
    /// # Errors
    /// Returns [`CoreError::InvalidRequest`] if a required capability is `Unsupported` or `Unknown`.
    pub fn verify_capabilities(
        &self,
        model_identifier: &str,
        capabilities: &ModelCapabilities,
    ) -> Result<(), CoreError> {
        if self.stream && !capabilities.streaming.is_supported() {
            return Err(CoreError::InvalidRequest(format!(
                "Model '{model_identifier}' does not declare streaming as supported (state: {:?}).",
                capabilities.streaming
            )));
        }

        if self.requires_tool_calling() && !capabilities.tool_calling.is_supported() {
            return Err(CoreError::InvalidRequest(format!(
                "Model '{model_identifier}' does not declare tool_calling as supported (state: {:?}).",
                capabilities.tool_calling
            )));
        }

        if self.requires_structured_output() && !capabilities.structured_output.is_supported() {
            return Err(CoreError::InvalidRequest(format!(
                "Model '{model_identifier}' does not declare structured_output as supported (state: {:?}).",
                capabilities.structured_output
            )));
        }

        if self.requires_image_input() && !capabilities.image_input.is_supported() {
            return Err(CoreError::InvalidRequest(format!(
                "Model '{model_identifier}' does not declare image_input as supported (state: {:?}).",
                capabilities.image_input
            )));
        }

        Ok(())
    }
}

/// Single chat message in OpenAI-compatible format.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: MessageRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<MessageContent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

impl ChatMessage {
    /// Flattens text content parts into a single string for adapters expecting plain text.
    #[must_use]
    pub fn text_content(&self) -> String {
        match &self.content {
            Some(MessageContent::Text(text)) => text.clone(),
            Some(MessageContent::Parts(parts)) => parts
                .iter()
                .filter_map(|part| match part {
                    ContentPart::Text { text } => Some(text.as_str()),
                    ContentPart::ImageUrl { .. } => None,
                })
                .collect::<Vec<_>>()
                .join("\n"),
            None => String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    System,
    Developer,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MessageContent {
    Text(String),
    Parts(Vec<ContentPart>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentPart {
    Text { text: String },
    ImageUrl { image_url: ImageUrlPart },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageUrlPart {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StopCondition {
    Single(String),
    Multiple(Vec<String>),
}

impl StopCondition {
    #[must_use]
    pub fn into_vec(self) -> Vec<String> {
        match self {
            Self::Single(s) => vec![s],
            Self::Multiple(v) => v,
        }
    }

    #[must_use]
    pub fn as_vec(&self) -> Vec<String> {
        match self {
            Self::Single(s) => vec![s.clone()],
            Self::Multiple(v) => v.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDefinition {
    #[serde(rename = "type")]
    pub tool_type: String,
    pub function: FunctionDefinition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionDefinition {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub call_type: String,
    pub function: FunctionCall,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionCall {
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseFormat {
    #[serde(rename = "type")]
    pub format_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_schema: Option<Value>,
}

/// Token usage reported by the upstream provider (never fabricated when absent; FR-USAGE-007).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
}

/// OpenAI-compatible non-streaming chat completion response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatCompletionResponse {
    pub id: String,
    pub object: String,
    pub created: i64,
    pub model: String,
    pub choices: Vec<ChatChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatChoice {
    pub index: u32,
    pub message: ChatMessage,
    pub finish_reason: Option<String>,
}

/// OpenAI-compatible incremental SSE streaming chunk (`chat.completion.chunk`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatCompletionChunk {
    pub id: String,
    pub object: String,
    pub created: i64,
    pub model: String,
    pub choices: Vec<ChatChunkChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatChunkChoice {
    pub index: u32,
    pub delta: ChatChunkDelta,
    pub finish_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatChunkDelta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<MessageRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCallDelta>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallDelta {
    pub index: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub call_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function: Option<FunctionCallDelta>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionCallDelta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<String>,
}

/// Non-streaming chat completion response paired with safe routing metadata for response headers.
#[derive(Debug, Clone)]
pub struct RoutedChatResponse {
    pub response: ChatCompletionResponse,
    pub provider_slug: String,
    pub model_identifier: String,
    pub model_substituted: bool,
}

/// Incremental SSE stream paired with safe routing metadata for response headers.
pub struct RoutedChatStream {
    pub stream: ChatChunkStream,
    pub provider_slug: String,
    pub model_identifier: String,
    pub model_substituted: bool,
}

impl std::fmt::Debug for RoutedChatStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RoutedChatStream")
            .field("provider_slug", &self.provider_slug)
            .field("model_identifier", &self.model_identifier)
            .field("model_substituted", &self.model_substituted)
            .finish()
    }
}
