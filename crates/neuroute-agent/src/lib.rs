//! NEUROUTE Local AI Agent Engine (`RFC-001`).
//!
//! Connects a local workstation to any AI provider registered in NEUROUTE Gateway over the
//! standard `/v1/chat/completions` contract while enforcing workspace sandboxing, human-in-the-loop
//! approval policies, bounded command execution, and in-memory-only conversation privacy.

pub mod client;
pub mod error;
pub mod sandbox;
pub mod tools;

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use neuroute_core::chat::{
    ChatCompletionRequest, ChatMessage, MessageContent, MessageRole, TokenUsage,
};

use crate::client::{GatewayClient, TurnMetadata};
use crate::error::AgentError;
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
    /// Auto-approve safe read-only tools (`read_file`, `list_dir`, `search_files`); require
    /// explicit confirmation for writes, edits, shell commands, and sensitive files (`.env`, keys).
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

/// Callback hooks allowing a CLI or UI host to render live progress and prompt for `[y/N]` approval.
pub trait AgentCallbacks {
    /// Called before each model turn starts.
    fn on_thinking(&mut self, _step: usize, _max_steps: usize) {}

    /// Called when the gateway returns routing headers for a turn.
    fn on_turn_metadata(&mut self, _meta: &TurnMetadata, _usage: Option<&TokenUsage>) {}

    /// Called when a tool call requires explicit user confirmation.
    fn request_approval(&mut self, preview: &ToolPreview) -> ApprovalDecision;

    /// Called right before a tool call begins executing (whether auto-approved or manually approved).
    fn on_tool_start(&mut self, _preview: &ToolPreview, _auto_approved: bool) {}

    /// Called after a tool finishes executing (or after a user refusal / validation error).
    fn on_tool_finish(&mut self, _preview: &ToolPreview, _result: &ToolExecutionResult) {}
}

/// Configuration for [`AgentLoop`].
#[derive(Clone)]
pub struct AgentConfig {
    pub gateway_url: String,
    pub api_key: Option<String>,
    pub model: String,
    pub routing_policy: Option<String>,
    pub workspace_root: PathBuf,
    pub approval_mode: ApprovalMode,
    pub max_steps: usize,
    pub command_timeout_secs: u64,
    pub http_timeout_secs: u64,
    pub temperature: Option<f64>,
}

impl fmt::Debug for AgentConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentConfig")
            .field("gateway_url", &self.gateway_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("model", &self.model)
            .field("routing_policy", &self.routing_policy)
            .field("workspace_root", &self.workspace_root)
            .field("approval_mode", &self.approval_mode)
            .field("max_steps", &self.max_steps)
            .field("command_timeout_secs", &self.command_timeout_secs)
            .field("http_timeout_secs", &self.http_timeout_secs)
            .field("temperature", &self.temperature)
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
            workspace_root: PathBuf::from("."),
            approval_mode: ApprovalMode::AutoReadOnly,
            max_steps: 15,
            command_timeout_secs: 30,
            http_timeout_secs: 120,
            temperature: Some(0.2),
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
        )?;

        let system_prompt = build_system_prompt(sandbox.display_root());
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

    /// Returns the total message count currently held in memory.
    #[must_use]
    pub fn history_len(&self) -> usize {
        self.messages.len()
    }

    /// Runs a full agentic loop for `user_prompt` until the model returns a final text answer or
    /// reaches `max_steps`.
    ///
    /// # Errors
    /// Returns [`AgentError`] when configuration, gateway communication, capability validation, or
    /// loop limits fail.
    pub async fn run_prompt(
        &mut self,
        user_prompt: &str,
        callbacks: &mut dyn AgentCallbacks,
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
            callbacks.on_thinking(step, self.config.max_steps);

            let request = ChatCompletionRequest {
                model: self.config.model.clone(),
                messages: self.messages.clone(),
                temperature: self.config.temperature,
                top_p: None,
                max_tokens: None,
                max_completion_tokens: None,
                stream: false,
                stop: None,
                tools: Some(tools.clone()),
                tool_choice: Some(serde_json::json!("auto")),
                response_format: None,
                user: None,
            };

            let turn = self.client.chat_completion(&request).await?;
            callbacks.on_turn_metadata(&turn.metadata, turn.response.usage.as_ref());

            if let Some(usage) = turn.response.usage.as_ref() {
                total_usage = Some(accumulate_usage(total_usage.as_ref(), usage));
            }

            let choice = turn.response.choices.into_iter().next().ok_or_else(|| {
                AgentError::InvalidResponse("Model mengembalikan daftar choices kosong.".to_owned())
            })?;

            let assistant_msg = choice.message;
            let requested_calls = assistant_msg.tool_calls.clone().unwrap_or_default();
            self.messages.push(assistant_msg.clone());

            if requested_calls.is_empty() {
                return Ok(AgentRunSummary {
                    final_answer: assistant_msg.text_content(),
                    steps_used: step,
                    tool_calls_executed,
                    tool_calls_denied,
                    last_metadata: turn.metadata,
                    reported_usage: total_usage,
                });
            }

            for call in &requested_calls {
                let preview = match inspect_tool_call(&self.sandbox, call) {
                    Ok(p) => p,
                    Err(validation_err) => {
                        let result = ToolExecutionResult {
                            output: format!("ERROR: {validation_err}"),
                            is_error: true,
                        };
                        self.messages.push(ChatMessage {
                            role: MessageRole::Tool,
                            content: Some(MessageContent::Text(result.output)),
                            name: Some(call.function.name.clone()),
                            tool_calls: None,
                            tool_call_id: Some(call.id.clone()),
                        });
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
                    match callbacks.request_approval(&preview) {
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
                            callbacks.on_tool_finish(&preview, &denied_result);
                            self.messages.push(ChatMessage {
                                role: MessageRole::Tool,
                                content: Some(MessageContent::Text(deny_text)),
                                name: Some(call.function.name.clone()),
                                tool_calls: None,
                                tool_call_id: Some(call.id.clone()),
                            });
                            false
                        }
                    }
                } else {
                    true
                };

                if !approved {
                    continue;
                }

                callbacks.on_tool_start(&preview, !needs_prompt);
                let result =
                    execute_tool_call(&self.sandbox, call, self.config.command_timeout_secs).await;
                tool_calls_executed += 1;
                callbacks.on_tool_finish(&preview, &result);

                self.messages.push(ChatMessage {
                    role: MessageRole::Tool,
                    content: Some(MessageContent::Text(result.output)),
                    name: Some(call.function.name.clone()),
                    tool_calls: None,
                    tool_call_id: Some(call.id.clone()),
                });
            }
        }

        Err(AgentError::MaxStepsExceeded(self.config.max_steps))
    }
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

fn build_system_prompt(workspace_display: &str) -> String {
    let os_name = std::env::consts::OS;
    let shell_hint = if cfg!(target_os = "windows") {
        "Windows PowerShell (`powershell.exe`)"
    } else {
        "POSIX shell (`sh`)"
    };

    format!(
        "You are NEUROUTE Local AI Agent operating safely inside the user's local workspace.\n\
         - Operating System: {os_name} (shell tool uses {shell_hint})\n\
         - Workspace Root: {workspace_display}\n\
         - Rules:\n\
           1. All file paths MUST be relative to the workspace root. Never attempt to access paths outside the workspace.\n\
           2. Inspect files with `list_dir`, `search_files`, or `read_file` before modifying them.\n\
           3. Prefer `edit_file` for targeted changes and `write_file` for creating new files.\n\
           4. If the user denies a tool call, respect the refusal immediately and explain what was skipped.\n\
           5. Be concise, accurate, and respond in the same language the user used."
    )
}
