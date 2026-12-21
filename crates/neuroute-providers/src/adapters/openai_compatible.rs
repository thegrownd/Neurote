use async_trait::async_trait;
use neuroute_core::chat::{ChatChunkStream, ChatCompletionRequest, ChatCompletionResponse};
use neuroute_core::error::CoreError;
use neuroute_core::provider::{
    ConnectionTestResult, DiscoveredModel, ProviderCallContext, ProviderType,
};
use reqwest::Client;

use crate::adapter::ProviderAdapter;
use crate::adapters::openai_shared;

/// OpenAI-compatible HTTP endpoint adapter (P0: vLLM, custom gateways, etc.).
#[derive(Debug, Default, Clone, Copy)]
pub struct OpenAiCompatibleAdapter;

#[async_trait]
impl ProviderAdapter for OpenAiCompatibleAdapter {
    fn provider_type(&self) -> ProviderType {
        ProviderType::OpenaiCompatible
    }

    async fn chat_completion(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
        request: &ChatCompletionRequest,
    ) -> Result<ChatCompletionResponse, CoreError> {
        openai_shared::execute_chat_completion(client, ctx, request, "openai_compatible", true)
            .await
    }

    async fn chat_completion_stream(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
        request: &ChatCompletionRequest,
    ) -> Result<ChatChunkStream, CoreError> {
        openai_shared::execute_chat_completion_stream(
            client,
            ctx,
            request,
            "openai_compatible",
            true,
            false,
        )
        .await
    }

    async fn test_connection(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
    ) -> ConnectionTestResult {
        openai_shared::execute_connection_test(client, ctx, "openai_compatible", true).await
    }

    async fn discover_models(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
    ) -> Result<Vec<DiscoveredModel>, CoreError> {
        openai_shared::execute_discover_models(client, ctx, "openai_compatible", true).await
    }
}
