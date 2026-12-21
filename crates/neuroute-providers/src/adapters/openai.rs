use async_trait::async_trait;
use neuroute_core::chat::{ChatChunkStream, ChatCompletionRequest, ChatCompletionResponse};
use neuroute_core::error::CoreError;
use neuroute_core::provider::{
    ConnectionTestResult, DiscoveredModel, ProviderCallContext, ProviderType,
};
use reqwest::Client;

use crate::adapter::ProviderAdapter;
use crate::adapters::openai_shared;

/// Official OpenAI Chat Completions provider adapter (`AC-009`).
#[derive(Debug, Default, Clone, Copy)]
pub struct OpenAiAdapter;

#[async_trait]
impl ProviderAdapter for OpenAiAdapter {
    fn provider_type(&self) -> ProviderType {
        ProviderType::Openai
    }

    async fn chat_completion(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
        request: &ChatCompletionRequest,
    ) -> Result<ChatCompletionResponse, CoreError> {
        openai_shared::execute_chat_completion(client, ctx, request, "openai", false).await
    }

    async fn chat_completion_stream(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
        request: &ChatCompletionRequest,
    ) -> Result<ChatChunkStream, CoreError> {
        openai_shared::execute_chat_completion_stream(client, ctx, request, "openai", false, true)
            .await
    }

    async fn test_connection(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
    ) -> ConnectionTestResult {
        openai_shared::execute_connection_test(client, ctx, "openai", false).await
    }

    async fn discover_models(
        &self,
        client: &Client,
        ctx: &ProviderCallContext,
    ) -> Result<Vec<DiscoveredModel>, CoreError> {
        openai_shared::execute_discover_models(client, ctx, "openai", false).await
    }
}
