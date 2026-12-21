//! NEUROUTE Local AI Agent Engine (`RFC-001`).
//!
//! Connects a local workstation to any AI provider registered in NEUROUTE Gateway over the
//! standard `/v1/chat/completions` contract while enforcing workspace sandboxing, human-in-the-loop
//! approval policies, bounded command execution, and dual-mode tool invocation (Native OpenAI
//! Function Calling + automatic Universal Cloud Skill fallback for free/text-only models).

pub mod client;
pub mod error;
pub mod protocol;
pub mod sandbox;
pub mod tools;

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use neuroute_core::chat::{
    ChatCompletionRequest, ChatMessage, MessageContent, MessageRole, TokenUsage,
};

use crate::client::{GatewayClient, TurnMetadata};
use crate::error::AgentError;
use crate::protocol::{
    build_universal_system_prompt, extract_universal_tool_calls, strip_universal_tool_tags,
    ToolProtocol,
};
use crate::sandbox::WorkspaceSandbox;
use crate::tools::{
    default_tool_definitions, execute_tool_call, inspect_tool_call, ToolExecutionResult,
    ToolPreview,
};

/// Human-in-the-loop approval policy governing local tool execution.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ApprovalMode {
    /// Ask confirmation before EVERY tool call (including read-only inspection).
    Ask,
    /// Auto-approve safe read-only tools (`system_info`, `read_file`, `list_dir`, `search_files`);
    /// require explicit confirmation for writes, edits, shell commands, and sensitive files
    /// (`.env`, keys, etc.).
    #[default]
    AutoReadOnly,
    /// Auto-approve all tool calls without prompting (use only inside trusted sandboxes).
    AutoAll,
}

impl ApprovalMode {
    /// Parses a CLI/config approval mode string.
    ///
    /// # Errors
    /// Returns [`AgentError::Config`] if the value is not recognized.
    pub fn parse(raw: &str) -> Result<Self, AgentError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ask" => Ok(Self::Ask),
            "auto-read-only" | "auto_read_only" | "readonly" => Ok(Self::AutoReadOnly),
            "auto-all" | "auto_all" | "all" => Ok(Self::AutoAll),
            other => Err(AgentError::Config(format!(
                "Mode approval '{other}' tidak dikenal. Pilih: ask, auto-read-only, atau auto-all."
            ))),
        }
    }

    /// Canonical display identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::AutoReadOnly => "auto-read-only",
            Self::AutoAll => "auto-all",
        }
    }
}

/// Outcome of asking the human user whether a tool call may proceed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalDecision {
    /// Execute the tool call now.
    Approve,
    /// Refuse execution and return an optional reason to the AI model.
    Deny(Option<String>),
}

/// Synchronous callback hooks for terminal CLI hosts (`apps/cli`).
pub trait AgentCallbacks: Send {
    /// Called before each model turn starts.
    fn on_thinking(&mut self, _step: usize, _max_steps: usize) {}

    /// Called when `ToolProtocol::Auto` switches to Universal Cloud Skill Mode.
    fn on_protocol_switched(&mut self, _reason: &str) {}

    /// Called when the gateway returns routing headers for a turn.
    fn on_turn_metadata(&mut self, _meta: &TurnMetadata, _usage: Option<&TokenUsage>) {}

    /// Called when a tool call requires explicit user confirmation.
    fn request_approval(&mut self, preview: &ToolPreview) -> ApprovalDecision;

    /// Called right before a tool call begins executing (whether auto-approved or manually approved).
    fn on_tool_start(&mut self, _preview: &ToolPreview, _auto_approved: bool) {}

    /// Called after a tool finishes executing (or after a user refusal / validation error).
    fn on_tool_finish(&mut self, _preview: &ToolPreview, _result: &ToolExecutionResult) {}
}

/// Asynchronous callback hooks for GUI/HTTP hosts (`apps/desktop`) where human approval arrives
/// over an interactive UI channel (`tokio::sync::oneshot`).
#[async_trait]
pub trait AsyncAgentCallbacks: Send {
    /// Called before each model turn starts.
    async fn on_thinking(&mut self, _step: usize, _max_steps: usize, _universal_mode: bool) {}

    /// Called when `ToolProtocol::Auto` switches to Universal Cloud Skill Mode.
    async fn on_protocol_switched(&mut self, _reason: &str) {}

    /// Called when the gateway returns routing headers for a turn.
    async fn on_turn_metadata(&mut self, _meta: &TurnMetadata, _usage: Option<&TokenUsage>) {}

    /// Awaits explicit human approval for a tool call.
    async fn request_approval(&mut self, preview: &ToolPreview) -> ApprovalDecision;

    /// Called right before a tool call begins executing.
    async fn on_tool_start(&mut self, _preview: &ToolPreview, _auto_approved: bool) {}

    /// Called after a tool finishes executing (or after a user refusal / validation error).
    async fn on_tool_finish(&mut self, _preview: &ToolPreview, _result: &ToolExecutionResult) {}
}

/// Configuration for [`AgentLoop`].
#[derive(Clone)]
pub struct AgentConfig {
    pub gateway_url: String,
    pub api_key: Option<String>,
    pub model: String,
    pub routing_policy: Option<String>,
    pub allow_fallback: Option<bool>,
    pub workspace_root: PathBuf,
    pub approval_mode: ApprovalMode,
    pub tool_protocol: ToolProtocol,
    pub max_steps: usize,
    pub command_timeout_secs: u64,
    pub http_timeout_secs: u64,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    pub custom_system_prompt: Option<String>,
}

impl fmt::Debug for AgentConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentConfig")
            .field("gateway_url", &self.gateway_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("model", &self.model)
            .field("routing_policy", &self.routing_policy)
            .field("allow_fallback", &self.allow_fallback)
            .field("workspace_root", &self.workspace_root)
            .field("approval_mode", &self.approval_mode)
            .field("tool_protocol", &self.tool_protocol)
            .field("max_steps", &self.max_steps)
            .field("command_timeout_secs", &self.command_timeout_secs)
            .field("http_timeout_secs", &self.http_timeout_secs)
            .field("temperature", &self.temperature)
            .field("max_tokens", &self.max_tokens)
            .field(
                "custom_system_prompt",
                &self.custom_system_prompt.as_ref().map(|_| "[CUSTOM]"),
            )
            .finish()
    }
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            gateway_url: "http://127.0.0.1:8080".to_owned(),
            api_key: None,
            model: String::new(),
            routing_policy: None,
            allow_fallback: None,
            workspace_root: PathBuf::from("."),
            approval_mode: ApprovalMode::AutoReadOnly,
            tool_protocol: ToolProtocol::Auto,
            max_steps: 15,
            command_timeout_secs: 30,
            http_timeout_secs: 120,
            temperature: Some(0.2),
            max_tokens: None,
            custom_system_prompt: None,
        }
    }
}

/// Summary returned after an agent prompt finishes cleanly.
#[derive(Debug, Clone)]
pub struct AgentRunSummary {
    pub final_answer: String,
    pub steps_used: usize,
    pub tool_calls_executed: usize,
    pub tool_calls_denied: usize,
    pub used_universal_protocol: bool,
    pub last_metadata: TurnMetadata,
    /// Accumulated token usage ONLY when reported by upstream (`FR-USAGE-007`: never fabricated).
    pub reported_usage: Option<TokenUsage>,
}

/// Stateful in-memory agentic execution engine (`RFC-001`).
#[derive(Debug)]
pub struct AgentLoop {
    config: AgentConfig,
    client: GatewayClient,
    sandbox: WorkspaceSandbox,
    messages: Vec<ChatMessage>,
    active_universal_protocol: bool,
}

impl AgentLoop {
    /// Initializes a new [`AgentLoop`] with validated workspace sandbox and gateway HTTP client.
    ///
    /// # Errors
    /// Returns [`AgentError::Config`] when configuration or workspace root validation fails.
    pub fn new(config: AgentConfig) -> Result<Self, AgentError> {
        if config.max_steps == 0 {
            return Err(AgentError::Config(
                "max_steps harus lebih besar dari 0.".to_owned(),
            ));
        }
        let sandbox = WorkspaceSandbox::new(&config.workspace_root)?;
        let client = GatewayClient::new(
            config.gateway_url.clone(),
            config.api_key.clone(),
            config.routing_policy.clone(),
            Duration::from_secs(config.http_timeout_secs.max(5)),
        )?
        .with_allow_fallback(config.allow_fallback);

        let active_universal_protocol = matches!(config.tool_protocol, ToolProtocol::UniversalText);
        let system_prompt = if active_universal_protocol {
            build_universal_system_prompt(
                sandbox.display_root(),
                config.custom_system_prompt.as_deref(),
            )
        } else {
            build_native_system_prompt(
                sandbox.display_root(),
                config.custom_system_prompt.as_deref(),
            )
        };

        let messages = vec![ChatMessage {
            role: MessageRole::System,
            content: Some(MessageContent::Text(system_prompt)),
            name: None,
            tool_calls: None,
            tool_call_id: None,
        }];

        Ok(Self {
            config,
            client,
            sandbox,
            messages,
            active_universal_protocol,
        })
    }

    /// Queries the connected NEUROUTE Gateway for registered active models.
    ///
    /// # Errors
    /// Returns [`AgentError`] on network or auth errors.
    pub async fn list_models(&self) -> Result<Vec<String>, AgentError> {
        self.client.list_models().await
    }

    /// Returns the currently targeted model identifier.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.config.model
    }

    /// Updates the active model identifier for subsequent turns.
    pub fn set_model(&mut self, model: impl Into<String>) {
        self.config.model = model.into().trim().to_owned();
    }

    /// Returns the current approval mode.
    #[must_use]
    pub const fn approval_mode(&self) -> ApprovalMode {
        self.config.approval_mode
    }

    /// Updates the approval mode for subsequent tool invocations.
    pub fn set_approval_mode(&mut self, mode: ApprovalMode) {
        self.config.approval_mode = mode;
    }

    /// Returns the canonical workspace directory path.
    #[must_use]
    pub fn workspace_root(&self) -> &Path {
        self.sandbox.root()
    }

    /// Returns the display-friendly workspace root path.
    #[must_use]
    pub fn workspace_display(&self) -> &str {
        self.sandbox.display_root()
    }

    /// Clears all conversation turns while preserving the system prompt.
    pub fn reset_history(&mut self) {
        self.messages.truncate(1);
    }

    /// Seeds prior `user` and `assistant` conversation turns from a persistent client thread so
    /// multi-turn follow-ups retain context cleanly.
    pub fn seed_history(&mut self, history: Vec<ChatMessage>) {
        self.messages.truncate(1);
        for msg in history {
            if !matches!(msg.role, MessageRole::User | MessageRole::Assistant) {
                continue;
            }
            let text = msg.text_content();
            if text.trim().is_empty() {
                continue;
            }
            self.messages.push(ChatMessage {
                role: msg.role,
                content: Some(MessageContent::Text(text)),
                name: None,
                tool_calls: None,
                tool_call_id: None,
            });
        }
    }

    /// Returns the total message count currently held in memory.
    #[must_use]
    pub fn history_len(&self) -> usize {
        self.messages.len()
    }

    /// Runs a full agentic loop for `user_prompt` using synchronous CLI callbacks.
    ///
    /// # Errors
    /// Returns [`AgentError`] when configuration, gateway communication, capability validation, or
    /// loop limits fail.
    pub async fn run_prompt(
        &mut self,
        user_prompt: &str,
        callbacks: &mut dyn AgentCallbacks,
    ) -> Result<AgentRunSummary, AgentError> {
        let mut adapter = SyncCallbackAdapter { inner: callbacks };
        self.run_prompt_async(user_prompt, &mut adapter).await
    }

    /// Runs a full agentic loop for `user_prompt` using asynchronous GUI/HTTP callbacks.
    ///
    /// # Errors
    /// Returns [`AgentError`] when configuration, gateway communication, capability validation, or
    /// loop limits fail.
    pub async fn run_prompt_async(
        &mut self,
        user_prompt: &str,
        callbacks: &mut dyn AsyncAgentCallbacks,
    ) -> Result<AgentRunSummary, AgentError> {
        let trimmed = user_prompt.trim();
        if trimmed.is_empty() {
            return Err(AgentError::Config("Prompt tidak boleh kosong.".to_owned()));
        }
        if self.config.model.trim().is_empty() {
            return Err(AgentError::Config(
                "Model belum dipilih. Gunakan --model <id> atau perintah /model.".to_owned(),
            ));
        }

        self.messages.push(ChatMessage {
            role: MessageRole::User,
            content: Some(MessageContent::Text(trimmed.to_owned())),
            name: None,
            tool_calls: None,
            tool_call_id: None,
        });

        let tools = default_tool_definitions();
        let mut total_usage: Option<TokenUsage> = None;
        let mut tool_calls_executed = 0usize;
        let mut tool_calls_denied = 0usize;

        for step in 1..=self.config.max_steps {
            callbacks
                .on_thinking(step, self.config.max_steps, self.active_universal_protocol)
                .await;

            let turn = match self.send_turn_with_fallback(&tools, callbacks).await {
                Ok(t) => t,
                Err(err) => return Err(err),
            };
            callbacks
                .on_turn_metadata(&turn.metadata, turn.response.usage.as_ref())
                .await;

            if let Some(usage) = turn.response.usage.as_ref() {
                total_usage = Some(accumulate_usage(total_usage.as_ref(), usage));
            }

            let choice = turn.response.choices.into_iter().next().ok_or_else(|| {
                AgentError::InvalidResponse("Model mengembalikan daftar choices kosong.".to_owned())
            })?;

            let assistant_msg = choice.message;
            let requested_calls = if self.active_universal_protocol {
                extract_universal_tool_calls(&assistant_msg.text_content())
            } else {
                let native = assistant_msg.tool_calls.clone().unwrap_or_default();
                if native.is_empty() {
                    // Gracefully support models that occasionally emit `<neuroute_tool>` tags
                    // even when native tools were attached.
                    extract_universal_tool_calls(&assistant_msg.text_content())
                } else {
                    native
                }
            };

            self.messages.push(assistant_msg.clone());

            if requested_calls.is_empty() {
                let raw_answer = assistant_msg.text_content();
                let final_answer = if self.active_universal_protocol {
                    strip_universal_tool_tags(&raw_answer)
                } else {
                    raw_answer
                };
                return Ok(AgentRunSummary {
                    final_answer,
                    steps_used: step,
                    tool_calls_executed,
                    tool_calls_denied,
                    used_universal_protocol: self.active_universal_protocol,
                    last_metadata: turn.metadata,
                    reported_usage: total_usage,
                });
            }

            let mut universal_result_blocks = Vec::new();
            let used_native_tool_role =
                !self.active_universal_protocol && assistant_msg.tool_calls.is_some();

            for call in &requested_calls {
                let preview = match inspect_tool_call(&self.sandbox, call) {
                    Ok(p) => p,
                    Err(validation_err) => {
                        let result = ToolExecutionResult {
                            output: format!("ERROR: {validation_err}"),
                            is_error: true,
                        };
                        if used_native_tool_role {
                            self.messages.push(ChatMessage {
                                role: MessageRole::Tool,
                                content: Some(MessageContent::Text(result.output)),
                                name: Some(call.function.name.clone()),
                                tool_calls: None,
                                tool_call_id: Some(call.id.clone()),
                            });
                        } else {
                            universal_result_blocks.push(format_universal_tool_result(
                                &call.function.name,
                                "-",
                                true,
                                &result.output,
                            ));
                        }
                        continue;
                    }
                };

                let needs_prompt = match self.config.approval_mode {
                    ApprovalMode::Ask => true,
                    ApprovalMode::AutoReadOnly => {
                        preview.risk.requires_confirmation_in_auto_read_only()
                    }
                    ApprovalMode::AutoAll => false,
                };

                let approved = if needs_prompt {
                    match callbacks.request_approval(&preview).await {
                        ApprovalDecision::Approve => true,
                        ApprovalDecision::Deny(reason) => {
                            tool_calls_denied += 1;
                            let deny_text = match reason {
                                Some(r) if !r.trim().is_empty() => format!(
                                    "User denied execution of tool '{}' on '{}': {}",
                                    preview.tool_name,
                                    preview.target,
                                    r.trim()
                                ),
                                _ => format!(
                                    "User denied execution of tool '{}' on '{}'. Respect this refusal and do not retry without asking.",
                                    preview.tool_name, preview.target
                                ),
                            };
                            let denied_result = ToolExecutionResult {
                                output: deny_text.clone(),
                                is_error: true,
                            };
                            callbacks.on_tool_finish(&preview, &denied_result).await;
                            if used_native_tool_role {
                                self.messages.push(ChatMessage {
                                    role: MessageRole::Tool,
                                    content: Some(MessageContent::Text(deny_text)),
                                    name: Some(call.function.name.clone()),
                                    tool_calls: None,
                                    tool_call_id: Some(call.id.clone()),
                                });
                            } else {
                                universal_result_blocks.push(format_universal_tool_result(
                                    &preview.tool_name,
                                    &preview.target,
                                    true,
                                    &deny_text,
                                ));
                            }
                            false
                        }
                    }
                } else {
                    true
                };

                if !approved {
                    continue;
                }

                callbacks.on_tool_start(&preview, !needs_prompt).await;
                let result =
                    execute_tool_call(&self.sandbox, call, self.config.command_timeout_secs).await;
                tool_calls_executed += 1;
                callbacks.on_tool_finish(&preview, &result).await;

                if used_native_tool_role {
                    self.messages.push(ChatMessage {
                        role: MessageRole::Tool,
                        content: Some(MessageContent::Text(result.output)),
                        name: Some(call.function.name.clone()),
                        tool_calls: None,
                        tool_call_id: Some(call.id.clone()),
                    });
                } else {
                    universal_result_blocks.push(format_universal_tool_result(
                        &preview.tool_name,
                        &preview.target,
                        result.is_error,
                        &result.output,
                    ));
                }
            }

            if !used_native_tool_role && !universal_result_blocks.is_empty() {
                let combined = format!(
                    "{}\n\nGunakan hasil skill di atas untuk melanjutkan langkah berikutnya (dengan `<neuroute_tool>`) atau langsung berikan jawaban akhir yang jelas kepada pengguna.",
                    universal_result_blocks.join("\n\n")
                );
                self.messages.push(ChatMessage {
                    role: MessageRole::User,
                    content: Some(MessageContent::Text(combined)),
                    name: None,
                    tool_calls: None,
                    tool_call_id: None,
                });
            }
        }

        Err(AgentError::MaxStepsExceeded(self.config.max_steps))
    }

    async fn send_turn_with_fallback(
        &mut self,
        tools: &[neuroute_core::chat::ToolDefinition],
        callbacks: &mut dyn AsyncAgentCallbacks,
    ) -> Result<client::GatewayChatResult, AgentError> {
        let request = self.build_chat_request(tools);
        match self.client.chat_completion(&request).await {
            Ok(turn) => Ok(turn),
            Err(AgentError::ToolCallingUnsupported { detail, .. })
                if !self.active_universal_protocol
                    && self.config.tool_protocol == ToolProtocol::Auto =>
            {
                self.active_universal_protocol = true;
                self.refresh_system_prompt();
                let notice = format!(
                    "Model belum mendeklarasikan native tool calling ({detail}). Otomatis beralih ke Mode Skill Universal NEUROUTE agar tetap bisa mengakses laptop."
                );
                callbacks.on_protocol_switched(&notice).await;
                let fallback_req = self.build_chat_request(tools);
                self.client.chat_completion(&fallback_req).await
            }
            Err(err) => Err(err),
        }
    }

    fn build_chat_request(
        &self,
        tools: &[neuroute_core::chat::ToolDefinition],
    ) -> ChatCompletionRequest {
        ChatCompletionRequest {
            model: self.config.model.clone(),
            messages: self.messages.clone(),
            temperature: self.config.temperature,
            top_p: None,
            max_tokens: self.config.max_tokens,
            max_completion_tokens: None,
            stream: false,
            stop: None,
            tools: if self.active_universal_protocol {
                None
            } else {
                Some(tools.to_vec())
            },
            tool_choice: if self.active_universal_protocol {
                None
            } else {
                Some(serde_json::json!("auto"))
            },
            response_format: None,
            user: None,
        }
    }

    fn refresh_system_prompt(&mut self) {
        let updated = if self.active_universal_protocol {
            build_universal_system_prompt(
                self.sandbox.display_root(),
                self.config.custom_system_prompt.as_deref(),
            )
        } else {
            build_native_system_prompt(
                self.sandbox.display_root(),
                self.config.custom_system_prompt.as_deref(),
            )
        };
        if let Some(first) = self.messages.first_mut() {
            if first.role == MessageRole::System {
                first.content = Some(MessageContent::Text(updated));
                return;
            }
        }
        self.messages.insert(
            0,
            ChatMessage {
                role: MessageRole::System,
                content: Some(MessageContent::Text(updated)),
                name: None,
                tool_calls: None,
                tool_call_id: None,
            },
        );
    }
}

struct SyncCallbackAdapter<'a> {
    inner: &'a mut dyn AgentCallbacks,
}

#[async_trait]
impl AsyncAgentCallbacks for SyncCallbackAdapter<'_> {
    async fn on_thinking(&mut self, step: usize, max_steps: usize, _universal_mode: bool) {
        self.inner.on_thinking(step, max_steps);
    }

    async fn on_protocol_switched(&mut self, reason: &str) {
        self.inner.on_protocol_switched(reason);
    }

    async fn on_turn_metadata(&mut self, meta: &TurnMetadata, usage: Option<&TokenUsage>) {
        self.inner.on_turn_metadata(meta, usage);
    }

    async fn request_approval(&mut self, preview: &ToolPreview) -> ApprovalDecision {
        self.inner.request_approval(preview)
    }

    async fn on_tool_start(&mut self, preview: &ToolPreview, auto_approved: bool) {
        self.inner.on_tool_start(preview, auto_approved);
    }

    async fn on_tool_finish(&mut self, preview: &ToolPreview, result: &ToolExecutionResult) {
        self.inner.on_tool_finish(preview, result);
    }
}

fn format_universal_tool_result(
    tool_name: &str,
    target: &str,
    is_error: bool,
    output: &str,
) -> String {
    let status = if is_error { "error" } else { "ok" };
    format!(
        "[NEUROUTE_TOOL_RESULT name=\"{tool_name}\" target=\"{target}\" status=\"{status}\"]\n{output}\n[/NEUROUTE_TOOL_RESULT]"
    )
}

fn accumulate_usage(existing: Option<&TokenUsage>, next: &TokenUsage) -> TokenUsage {
    match existing {
        Some(prev) => TokenUsage {
            prompt_tokens: prev.prompt_tokens.saturating_add(next.prompt_tokens),
            completion_tokens: prev
                .completion_tokens
                .saturating_add(next.completion_tokens),
            total_tokens: prev.total_tokens.saturating_add(next.total_tokens),
        },
        None => next.clone(),
    }
}

fn build_native_system_prompt(workspace_display: &str, extra_instructions: Option<&str>) -> String {
    let os_name = std::env::consts::OS;
    let shell_hint = if cfg!(target_os = "windows") {
        "Windows PowerShell (`powershell.exe`)"
    } else {
        "POSIX shell (`sh`)"
    };

    let mut prompt = format!(
        "You are NEUROUTE Local AI Agent CONNECTED DIRECTLY to the user's local computer via NEUROUTE.\n\
         IMPORTANT: You DO have real access to the user's laptop through the provided local tools (`system_info`, `list_dir`, `read_file`, `search_files`, `write_file`, `edit_file`, `run_command`). \
         NEVER claim that you cannot access the user's laptop, files, or terminal.\n\
         - Operating System: {os_name} (shell tool uses {shell_hint})\n\
         - Workspace Root: {workspace_display}\n\
         - Rules:\n\
           1. All file paths MUST be relative to the workspace root. Never attempt to access paths outside the workspace.\n\
           2. Inspect the system or files with `system_info`, `list_dir`, `search_files`, or `read_file` before modifying them.\n\
           3. Prefer `edit_file` for targeted changes and `write_file` for creating new files.\n\
           4. If the user denies a tool call, respect the refusal immediately and explain what was skipped.\n\
           5. Be concise, accurate, and respond in the same language the user used."
    );

    if let Some(extra) = extra_instructions.map(str::trim).filter(|s| !s.is_empty()) {
        prompt.push_str("\n\nAdditional user instructions:\n");
        prompt.push_str(extra);
    }

    prompt
}
