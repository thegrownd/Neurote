use std::fmt::Debug;

use async_trait::async_trait;
use uuid::Uuid;

use crate::chat::{ChatCompletionRequest, RoutedChatResponse, RoutedChatStream};
use crate::error::CoreError;
use crate::model::{ModelFilter, ModelView, RegisterModelCommand, UpdateModelCommand};
use crate::provider::{
    ConnectionTestResult, CreateProviderCommand, DeleteProviderOutcome, ProviderView,
    UpdateProviderCommand,
};
use crate::routing::{
    CreateRoutingPolicyCommand, RequestRoutingOptions, RoutingPolicyView,
    UpdateRoutingPolicyCommand,
};
use crate::types::RequestId;

/// Administrative service trait for Provider Management (`FR-PROV-001`..`005`, `AC-012`, `AC-013`).
#[async_trait]
pub trait ProviderAdminService: Send + Sync + Debug {
    async fn list_providers(&self) -> Result<Vec<ProviderView>, CoreError>;

    async fn get_provider(&self, id: Uuid) -> Result<ProviderView, CoreError>;

    async fn create_provider(
        &self,
        command: CreateProviderCommand,
    ) -> Result<ProviderView, CoreError>;

    async fn update_provider(
        &self,
        id: Uuid,
        command: UpdateProviderCommand,
    ) -> Result<ProviderView, CoreError>;

    async fn delete_provider(
        &self,
        id: Uuid,
        disable_only: bool,
    ) -> Result<DeleteProviderOutcome, CoreError>;

    async fn test_provider_connection(
        &self,
        id: Uuid,
        request_id: &RequestId,
    ) -> Result<ConnectionTestResult, CoreError>;
}

/// Administrative service trait for Model Registry management (`FR-MOD-001`..`004`, `AC-014`).
#[async_trait]
pub trait ModelAdminService: Send + Sync + Debug {
    async fn list_models(&self, filter: &ModelFilter) -> Result<Vec<ModelView>, CoreError>;

    async fn register_model(&self, command: RegisterModelCommand) -> Result<ModelView, CoreError>;

    async fn update_model(
        &self,
        id: Uuid,
        command: UpdateModelCommand,
    ) -> Result<ModelView, CoreError>;
}

/// Administrative service trait for Routing Policy management (`NR-SRS-001 §8.3`, `AC-018`).
#[async_trait]
pub trait RoutingPolicyAdminService: Send + Sync + Debug {
    async fn list_policies(&self) -> Result<Vec<RoutingPolicyView>, CoreError>;

    async fn create_policy(
        &self,
        command: CreateRoutingPolicyCommand,
    ) -> Result<RoutingPolicyView, CoreError>;

    async fn update_policy(
        &self,
        id: Uuid,
        command: UpdateRoutingPolicyCommand,
    ) -> Result<RoutingPolicyView, CoreError>;
}

/// Public gateway execution trait consumed by `/v1/models` and `/v1/chat/completions`.
#[async_trait]
pub trait ChatGatewayService: Send + Sync + Debug {
    async fn list_public_models(&self) -> Result<Vec<ModelView>, CoreError>;

    async fn chat_completion(
        &self,
        request_id: &RequestId,
        request: ChatCompletionRequest,
        routing: RequestRoutingOptions,
    ) -> Result<RoutedChatResponse, CoreError>;

    async fn chat_completion_stream(
        &self,
        request_id: &RequestId,
        request: ChatCompletionRequest,
        routing: RequestRoutingOptions,
    ) -> Result<RoutedChatStream, CoreError>;
}
