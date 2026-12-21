use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use neuroute_core::chat::{
    ChatChunkStream, ChatCompletionRequest, ChatCompletionResponse, RoutedChatResponse,
    RoutedChatStream,
};
use neuroute_core::error::CoreError;
use neuroute_core::failover::UpstreamExecutor;
use neuroute_core::model::{
    BatchModelFailure, BatchModelSkipped, BatchRegisterModelsCommand, BatchRegisterModelsResult,
    ModelFilter, ModelRepository, ModelView, RegisterModelCommand, ResolvedModelTarget,
    UpdateModelCommand,
};
use neuroute_core::provider::{
    AuthType, ConnectionTestResult, CreateProviderCommand, DeleteProviderOutcome,
    ModelDiscoveryResult, NewEncryptedCredential, NewProviderHealthEvent, NewProviderRecord,
    ProviderCallContext, ProviderPatch, ProviderRepository, ProviderType, ProviderView,
    UpdateProviderCommand,
};
use neuroute_core::routing::RequestRoutingOptions;
use neuroute_core::services::{ChatGatewayService, ModelAdminService, ProviderAdminService};
use neuroute_core::types::{RequestId, SecretString};
use neuroute_observability::redaction::redact_url_credentials;
use reqwest::Client;
use uuid::Uuid;

use crate::adapter::{ProviderAdapter, ProviderRegistry};
use crate::crypto::MasterKeyRing;
use crate::ssrf::SsrfPolicy;

const DEFAULT_PROVIDER_TIMEOUT_MS: i32 = 30_000;
const MIN_PROVIDER_TIMEOUT_MS: i32 = 100;
const MAX_PROVIDER_TIMEOUT_MS: i32 = 300_000;
const DEFAULT_CREDENTIAL_NAME: &str = "default";

/// Application-layer provider runtime service.
///
/// Centralizes provider credential encryption/decryption (`MasterKeyRing`), SSRF enforcement
/// (`SsrfPolicy`), Model Registry orchestration, and outbound adapter execution so decrypted
/// credentials NEVER escape the provider layer (`NR-SRS-001 §14.1`).
#[derive(Debug, Clone)]
pub struct ProviderRuntimeService {
    provider_repo: Arc<dyn ProviderRepository>,
    model_repo: Arc<dyn ModelRepository>,
    key_ring: Arc<MasterKeyRing>,
    ssrf_policy: SsrfPolicy,
    registry: Arc<ProviderRegistry>,
}

impl ProviderRuntimeService {
    #[must_use]
    pub fn new(
        provider_repo: Arc<dyn ProviderRepository>,
        model_repo: Arc<dyn ModelRepository>,
        key_ring: Arc<MasterKeyRing>,
        ssrf_policy: SsrfPolicy,
        registry: Arc<ProviderRegistry>,
    ) -> Self {
        Self {
            provider_repo,
            model_repo,
            key_ring,
            ssrf_policy,
            registry,
        }
    }

    async fn decrypt_provider_credential(
        &self,
        provider_id: Uuid,
        auth_type: AuthType,
    ) -> Result<Option<SecretString>, CoreError> {
        let encrypted = self
            .provider_repo
            .get_active_credential(provider_id)
            .await?;
        match encrypted {
            Some(cred) => {
                let secret = self
                    .key_ring
                    .decrypt(
                        cred.provider_id,
                        &cred.credential_name,
                        &cred.key_version,
                        &cred.ciphertext,
                        &cred.nonce,
                    )
                    .map_err(|err| {
                        tracing::error!(
                            provider_id = %provider_id,
                            key_version = %cred.key_version,
                            error = %err,
                            "failed to decrypt provider credential"
                        );
                        CoreError::Internal("failed to decrypt provider credential".to_owned())
                    })?;
                Ok(Some(secret))
            }
            None if auth_type == AuthType::None => Ok(None),
            None => Err(CoreError::Unauthorized(
                "Configured provider has no active credential stored.".to_owned(),
            )),
        }
    }

    async fn build_target_execution(
        &self,
        target: &ResolvedModelTarget,
        request_id: &RequestId,
        mut request: ChatCompletionRequest,
    ) -> Result<
        (
            Arc<dyn ProviderAdapter>,
            Client,
            ProviderCallContext,
            ChatCompletionRequest,
        ),
        CoreError,
    > {
        let endpoint = self
            .ssrf_policy
            .validate_and_resolve(&target.provider_base_url)
            .await?;
        let timeout_ms = u64::try_from(target.provider_timeout_ms).unwrap_or(30_000);
        let client = endpoint.build_http_client(Duration::from_millis(timeout_ms))?;

        let credential = self
            .decrypt_provider_credential(target.model.provider_id, target.provider_auth_type)
            .await?;

        let adapter = self.registry.get(target.model.provider_type)?;

        tracing::info!(
            request_id = %request_id,
            provider_slug = %target.model.provider_slug,
            provider_type = %target.model.provider_type,
            model = %target.model.model_identifier,
            base_url = %redact_url_credentials(&target.provider_base_url),
            stream = request.stream,
            "dispatching chat completion to upstream provider"
        );

        let ctx = ProviderCallContext {
            request_id: request_id.clone(),
            provider_id: target.model.provider_id,
            provider_slug: target.model.provider_slug.clone(),
            base_url: target.provider_base_url.clone(),
            auth_type: target.provider_auth_type,
            timeout_ms,
            credential,
        };

        // Ensure the upstream model identifier is forwarded verbatim (strips any `provider_slug/` prefix).
        request.model.clone_from(&target.model.model_identifier);

        Ok((adapter, client, ctx, request))
    }

    async fn prepare_chat_execution(
        &self,
        request_id: &RequestId,
        request: ChatCompletionRequest,
    ) -> Result<
        (
            Arc<dyn ProviderAdapter>,
            Client,
            ProviderCallContext,
            ChatCompletionRequest,
        ),
        CoreError,
    > {
        request.validate()?;

        let target: ResolvedModelTarget = self
            .model_repo
            .resolve_for_chat(&request.model)
            .await?
            .ok_or_else(|| {
            CoreError::ModelNotFound(format!(
                "Model '{}' is not registered in the Model Registry.",
                request.model
            ))
        })?;

        if !target.model.status.is_enabled() || !target.provider_status.is_active() {
            return Err(CoreError::ModelUnavailable(format!(
                "Model '{}' is currently unavailable.",
                target.model.model_identifier
            )));
        }

        // Strict capability check: Unknown is NEVER treated as Supported (FR-MOD-002).
        request.verify_capabilities(&target.model.model_identifier, &target.model.capabilities)?;

        self.build_target_execution(&target, request_id, request)
            .await
    }
}

fn validate_provider_slug(slug: &str) -> Result<String, CoreError> {
    let trimmed = slug.trim().to_ascii_lowercase();
    let valid = !trimmed.is_empty()
        && trimmed.len() <= 100
        && !trimmed.starts_with('-')
        && !trimmed.ends_with('-')
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'));

    if !valid {
        return Err(CoreError::InvalidRequest(
            "Provider slug must be 1..=100 lowercase ASCII characters (a-z, 0-9, '-', '_')."
                .to_owned(),
        ));
    }
    Ok(trimmed)
}

fn validate_timeout_ms(timeout_ms: i32) -> Result<i32, CoreError> {
    if !(MIN_PROVIDER_TIMEOUT_MS..=MAX_PROVIDER_TIMEOUT_MS).contains(&timeout_ms) {
        return Err(CoreError::InvalidRequest(format!(
            "Provider timeout_ms must be between {MIN_PROVIDER_TIMEOUT_MS} and {MAX_PROVIDER_TIMEOUT_MS}."
        )));
    }
    Ok(timeout_ms)
}

#[async_trait]
impl ProviderAdminService for ProviderRuntimeService {
    async fn list_providers(&self) -> Result<Vec<ProviderView>, CoreError> {
        self.provider_repo.list().await
    }

    async fn get_provider(&self, id: Uuid) -> Result<ProviderView, CoreError> {
        self.provider_repo
            .get_by_id(id)
            .await?
            .ok_or_else(|| CoreError::NotFound(format!("Provider '{id}' was not found.")))
    }

    async fn create_provider(
        &self,
        command: CreateProviderCommand,
    ) -> Result<ProviderView, CoreError> {
        let name = command.name.trim().to_owned();
        if name.is_empty() || name.len() > 100 {
            return Err(CoreError::InvalidRequest(
                "Provider name must be between 1 and 100 characters.".to_owned(),
            ));
        }

        let slug = validate_provider_slug(&command.slug)?;
        let auth_type = command
            .auth_type
            .unwrap_or_else(|| command.provider_type.default_auth_type());

        if auth_type == AuthType::None && command.provider_type != ProviderType::OpenaiCompatible {
            return Err(CoreError::InvalidRequest(format!(
                "Provider type '{}' does not allow auth_type='none'.",
                command.provider_type
            )));
        }

        let base_url = match command.base_url {
            Some(url) if !url.trim().is_empty() => url.trim().to_owned(),
            _ => command
                .provider_type
                .default_base_url()
                .map(ToOwned::to_owned)
                .ok_or_else(|| {
                    CoreError::InvalidRequest(
                        "Field 'base_url' is required for provider_type 'openai_compatible'."
                            .to_owned(),
                    )
                })?,
        };

        // Enforce SSRF validation before saving provider endpoint (NFR-SEC-009).
        let validated = self.ssrf_policy.validate_and_resolve(&base_url).await?;
        let normalized_base_url = validated.base_url.as_str().trim_end_matches('/').to_owned();

        let timeout_ms =
            validate_timeout_ms(command.timeout_ms.unwrap_or(DEFAULT_PROVIDER_TIMEOUT_MS))?;

        let provider_id = Uuid::new_v4();
        let encrypted_cred = match command.api_key {
            Some(secret) => {
                if secret.expose_secret().trim().is_empty() {
                    return Err(CoreError::InvalidRequest(
                        "Provider api_key must not be blank.".to_owned(),
                    ));
                }
                let cred_name = command
                    .credential_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(DEFAULT_CREDENTIAL_NAME)
                    .to_owned();
                let blob = self
                    .key_ring
                    .encrypt(provider_id, &cred_name, &secret)
                    .map_err(|err| {
                        tracing::error!(error = %err, "failed to encrypt provider credential");
                        CoreError::Internal("failed to encrypt provider credential".to_owned())
                    })?;
                Some(NewEncryptedCredential {
                    id: Uuid::new_v4(),
                    provider_id,
                    credential_name: cred_name,
                    ciphertext: blob.ciphertext,
                    nonce: blob.nonce,
                    key_version: blob.key_version,
                    rotated_at: None,
                })
            }
            None if auth_type == AuthType::None => None,
            None => {
                return Err(CoreError::InvalidRequest(
                    "Field 'api_key' is required unless auth_type is 'none'.".to_owned(),
                ));
            }
        };

        self.provider_repo
            .create_with_credential(
                &NewProviderRecord {
                    id: provider_id,
                    name,
                    slug,
                    provider_type: command.provider_type,
                    base_url: normalized_base_url,
                    auth_type,
                    timeout_ms,
                    status: command.status,
                },
                encrypted_cred.as_ref(),
            )
            .await
    }

    async fn update_provider(
        &self,
        id: Uuid,
        command: UpdateProviderCommand,
    ) -> Result<ProviderView, CoreError> {
        let existing = self.get_provider(id).await?;

        let name = match command.name {
            Some(n) => {
                let trimmed = n.trim().to_owned();
                if trimmed.is_empty() || trimmed.len() > 100 {
                    return Err(CoreError::InvalidRequest(
                        "Provider name must be between 1 and 100 characters.".to_owned(),
                    ));
                }
                Some(trimmed)
            }
            None => None,
        };

        let base_url = match command.base_url {
            Some(raw_url) => {
                let validated = self.ssrf_policy.validate_and_resolve(&raw_url).await?;
                Some(validated.base_url.as_str().trim_end_matches('/').to_owned())
            }
            None => None,
        };

        if let Some(AuthType::None) = command.auth_type {
            if existing.provider_type != ProviderType::OpenaiCompatible {
                return Err(CoreError::InvalidRequest(format!(
                    "Provider type '{}' does not allow auth_type='none'.",
                    existing.provider_type
                )));
            }
        }

        let timeout_ms = command.timeout_ms.map(validate_timeout_ms).transpose()?;

        let encrypted_cred = match command.api_key {
            Some(secret) => {
                if secret.expose_secret().trim().is_empty() {
                    return Err(CoreError::InvalidRequest(
                        "Provider api_key must not be blank.".to_owned(),
                    ));
                }
                let cred_name = command
                    .credential_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(DEFAULT_CREDENTIAL_NAME)
                    .to_owned();
                let blob = self
                    .key_ring
                    .encrypt(id, &cred_name, &secret)
                    .map_err(|err| {
                        tracing::error!(error = %err, "failed to encrypt rotated provider credential");
                        CoreError::Internal("failed to encrypt provider credential".to_owned())
                    })?;
                Some(NewEncryptedCredential {
                    id: Uuid::new_v4(),
                    provider_id: id,
                    credential_name: cred_name,
                    ciphertext: blob.ciphertext,
                    nonce: blob.nonce,
                    key_version: blob.key_version,
                    rotated_at: Some(Utc::now()),
                })
            }
            None => None,
        };

        self.provider_repo
            .update_with_optional_credential(
                id,
                &ProviderPatch {
                    name,
                    base_url,
                    auth_type: command.auth_type,
                    timeout_ms,
                    status: command.status,
                },
                encrypted_cred.as_ref(),
            )
            .await
    }

    async fn delete_provider(
        &self,
        id: Uuid,
        disable_only: bool,
    ) -> Result<DeleteProviderOutcome, CoreError> {
        self.provider_repo.delete_or_disable(id, disable_only).await
    }

    async fn test_provider_connection(
        &self,
        id: Uuid,
        request_id: &RequestId,
    ) -> Result<ConnectionTestResult, CoreError> {
        let provider = self.get_provider(id).await?;
        let endpoint = self
            .ssrf_policy
            .validate_and_resolve(&provider.base_url)
            .await?;
        let timeout_ms = u64::try_from(provider.timeout_ms).unwrap_or(30_000);
        let client = endpoint.build_http_client(Duration::from_millis(timeout_ms))?;

        let credential = self
            .decrypt_provider_credential(provider.id, provider.auth_type)
            .await?;
        let adapter = self.registry.get(provider.provider_type)?;

        let ctx = ProviderCallContext {
            request_id: request_id.clone(),
            provider_id: provider.id,
            provider_slug: provider.slug.clone(),
            base_url: provider.base_url.clone(),
            auth_type: provider.auth_type,
            timeout_ms,
            credential,
        };

        let result = adapter.test_connection(&client, &ctx).await;

        let error_code_str = result
            .error_code
            .and_then(|c| serde_json::to_value(c).ok())
            .and_then(|v| v.as_str().map(ToOwned::to_owned));

        self.provider_repo
            .record_health_event(&NewProviderHealthEvent {
                id: Uuid::new_v4(),
                provider_id: provider.id,
                status: result.status,
                latency_ms: i64::try_from(result.latency_ms).ok(),
                error_code: error_code_str,
                checked_at: result.checked_at,
            })
            .await?;

        Ok(result)
    }

    async fn discover_provider_models(
        &self,
        id: Uuid,
        request_id: &RequestId,
    ) -> Result<ModelDiscoveryResult, CoreError> {
        let provider = self.get_provider(id).await?;
        let endpoint = self
            .ssrf_policy
            .validate_and_resolve(&provider.base_url)
            .await?;
        let timeout_ms = u64::try_from(provider.timeout_ms).unwrap_or(30_000);
        let client = endpoint.build_http_client(Duration::from_millis(timeout_ms))?;

        let credential = self
            .decrypt_provider_credential(provider.id, provider.auth_type)
            .await?;
        let adapter = self.registry.get(provider.provider_type)?;

        let ctx = ProviderCallContext {
            request_id: request_id.clone(),
            provider_id: provider.id,
            provider_slug: provider.slug.clone(),
            base_url: provider.base_url.clone(),
            auth_type: provider.auth_type,
            timeout_ms,
            credential,
        };

        let mut models = adapter.discover_models(&client, &ctx).await?;
        let existing = self
            .model_repo
            .list(&ModelFilter {
                provider_id: Some(provider.id),
                status: None,
            })
            .await?;
        let existing_ids: std::collections::HashSet<String> = existing
            .into_iter()
            .map(|m| m.model_identifier.to_ascii_lowercase())
            .collect();

        for item in &mut models {
            item.already_registered =
                existing_ids.contains(&item.model_identifier.to_ascii_lowercase());
        }

        Ok(ModelDiscoveryResult {
            provider_id: provider.id,
            provider_type: provider.provider_type,
            discovered_at: Utc::now(),
            models,
        })
    }
}

#[async_trait]
impl ModelAdminService for ProviderRuntimeService {
    async fn list_models(&self, filter: &ModelFilter) -> Result<Vec<ModelView>, CoreError> {
        self.model_repo.list(filter).await
    }

    async fn register_model(&self, command: RegisterModelCommand) -> Result<ModelView, CoreError> {
        if command.model_identifier.trim().is_empty() || command.model_identifier.len() > 200 {
            return Err(CoreError::InvalidRequest(
                "Field 'model_identifier' must be between 1 and 200 characters.".to_owned(),
            ));
        }
        if command.display_name.trim().is_empty() || command.display_name.len() > 200 {
            return Err(CoreError::InvalidRequest(
                "Field 'display_name' must be between 1 and 200 characters.".to_owned(),
            ));
        }
        if let Some(ctx_win) = command.context_window {
            if ctx_win <= 0 {
                return Err(CoreError::InvalidRequest(
                    "Field 'context_window' must be greater than 0.".to_owned(),
                ));
            }
        }

        // Verify provider exists with clear 404 before inserting model.
        let _ = self.get_provider(command.provider_id).await?;

        self.model_repo.register(Uuid::new_v4(), &command).await
    }

    async fn batch_register_models(
        &self,
        command: BatchRegisterModelsCommand,
    ) -> Result<BatchRegisterModelsResult, CoreError> {
        if command.models.is_empty() {
            return Err(CoreError::InvalidRequest(
                "At least one model must be provided for batch registration.".to_owned(),
            ));
        }
        if command.models.len() > 100 {
            return Err(CoreError::InvalidRequest(
                "Batch model registration supports at most 100 models per request.".to_owned(),
            ));
        }

        let mut result = BatchRegisterModelsResult::default();
        for item in command.models {
            let provider_id = item.provider_id;
            let model_identifier = item.model_identifier.clone();
            match self.register_model(item).await {
                Ok(created) => result.created.push(created),
                Err(CoreError::Conflict(msg)) if command.skip_existing => {
                    result.skipped.push(BatchModelSkipped {
                        provider_id,
                        model_identifier,
                        reason: msg,
                    });
                }
                Err(err) => {
                    result.failed.push(BatchModelFailure {
                        provider_id,
                        model_identifier,
                        error: err.to_string(),
                    });
                }
            }
        }
        Ok(result)
    }

    async fn update_model(
        &self,
        id: Uuid,
        command: UpdateModelCommand,
    ) -> Result<ModelView, CoreError> {
        if let Some(ref display_name) = command.display_name {
            if display_name.trim().is_empty() || display_name.len() > 200 {
                return Err(CoreError::InvalidRequest(
                    "Field 'display_name' must be between 1 and 200 characters.".to_owned(),
                ));
            }
        }
        if let Some(ctx_win) = command.context_window {
            if ctx_win <= 0 {
                return Err(CoreError::InvalidRequest(
                    "Field 'context_window' must be greater than 0.".to_owned(),
                ));
            }
        }

        self.model_repo.update(id, &command).await
    }
}

#[async_trait]
impl UpstreamExecutor for ProviderRuntimeService {
    async fn execute_chat(
        &self,
        target: &ResolvedModelTarget,
        request_id: &RequestId,
        request: ChatCompletionRequest,
    ) -> Result<ChatCompletionResponse, CoreError> {
        let (adapter, client, ctx, resolved_req) = self
            .build_target_execution(target, request_id, request)
            .await?;
        adapter.chat_completion(&client, &ctx, &resolved_req).await
    }

    async fn execute_chat_stream(
        &self,
        target: &ResolvedModelTarget,
        request_id: &RequestId,
        request: ChatCompletionRequest,
    ) -> Result<ChatChunkStream, CoreError> {
        let (adapter, client, ctx, resolved_req) = self
            .build_target_execution(target, request_id, request)
            .await?;
        adapter
            .chat_completion_stream(&client, &ctx, &resolved_req)
            .await
    }
}

#[async_trait]
impl ChatGatewayService for ProviderRuntimeService {
    async fn list_public_models(&self) -> Result<Vec<ModelView>, CoreError> {
        self.model_repo.list_public_enabled().await
    }

    async fn chat_completion(
        &self,
        request_id: &RequestId,
        request: ChatCompletionRequest,
        _routing: RequestRoutingOptions,
    ) -> Result<RoutedChatResponse, CoreError> {
        let (adapter, client, ctx, resolved_req) =
            self.prepare_chat_execution(request_id, request).await?;
        let provider_slug = ctx.provider_slug.clone();
        let model_identifier = resolved_req.model.clone();
        let response = adapter
            .chat_completion(&client, &ctx, &resolved_req)
            .await?;
        Ok(RoutedChatResponse {
            response,
            provider_slug,
            model_identifier,
            model_substituted: false,
        })
    }

    async fn chat_completion_stream(
        &self,
        request_id: &RequestId,
        request: ChatCompletionRequest,
        _routing: RequestRoutingOptions,
    ) -> Result<RoutedChatStream, CoreError> {
        let (adapter, client, ctx, resolved_req) =
            self.prepare_chat_execution(request_id, request).await?;
        let provider_slug = ctx.provider_slug.clone();
        let model_identifier = resolved_req.model.clone();
        let stream = adapter
            .chat_completion_stream(&client, &ctx, &resolved_req)
            .await?;
        Ok(RoutedChatStream {
            stream,
            provider_slug,
            model_identifier,
            model_substituted: false,
        })
    }
}
