//! NEUROUTE Desktop Local AI Agent Manager (`RFC-001 §5 & §6`).
//!
//! Runs `crates/neuroute-agent` asynchronously inside the local Desktop workstation process
//! (`127.0.0.1` only), streaming real-time skill events & interactive `[Izinkan]/[Tolak]`
//! approval prompts to Chat AI over replayable SSE channels.

use std::collections::HashMap;
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::stream::Stream;
use neuroute_agent::client::TurnMetadata;
use neuroute_agent::error::AgentError;
use neuroute_agent::protocol::ToolProtocol;
use neuroute_agent::sandbox::WorkspaceSandbox;
use neuroute_agent::tools::{ToolExecutionResult, ToolPreview, ToolRiskLevel};
use neuroute_agent::{AgentConfig, AgentLoop, ApprovalDecision, ApprovalMode, AsyncAgentCallbacks};
use neuroute_core::chat::{ChatMessage, MessageContent, MessageRole, TokenUsage};
use neuroute_observability::redaction::redact_sensitive_text;
use serde::{Deserialize, Serialize};
use tokio::sync::{oneshot, Notify};
use uuid::Uuid;

const MAX_RETAINED_RUNS: usize = 20;
const MAX_OUTPUT_PREVIEW_CHARS: usize = 3_500;

/// Metadata describing one built-in Desktop local agent skill displayed in the UI.
#[derive(Debug, Clone, Serialize)]
pub struct AgentSkillDescriptor {
    pub name: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub requires_approval_by_default: bool,
}

/// Returns the 7 built-in NEUROUTE local workstation skills.
#[must_use]
pub fn builtin_agent_skills() -> Vec<AgentSkillDescriptor> {
    vec![
        AgentSkillDescriptor {
            name: "system_info",
            label: "Info Sistem",
            description: "Membaca OS, CPU threads, shell aktif, dan folder kerja.",
            requires_approval_by_default: false,
        },
        AgentSkillDescriptor {
            name: "list_dir",
            label: "Lihat Folder",
            description: "Melihat daftar file dan subfolder di folder kerja.",
            requires_approval_by_default: false,
        },
        AgentSkillDescriptor {
            name: "read_file",
            label: "Baca File",
            description:
                "Membaca isi file teks di folder kerja (file sensitif tetap meminta izin).",
            requires_approval_by_default: false,
        },
        AgentSkillDescriptor {
            name: "search_files",
            label: "Cari Teks/Kode",
            description: "Mencari kata atau kode di seluruh file teks folder kerja.",
            requires_approval_by_default: false,
        },
        AgentSkillDescriptor {
            name: "write_file",
            label: "Buat / Tulis File",
            description: "Membuat atau menimpa file di dalam folder kerja.",
            requires_approval_by_default: true,
        },
        AgentSkillDescriptor {
            name: "edit_file",
            label: "Edit File",
            description: "Mengubah bagian tertentu pada file di dalam folder kerja.",
            requires_approval_by_default: true,
        },
        AgentSkillDescriptor {
            name: "run_command",
            label: "Terminal / PowerShell",
            description: "Menjalankan perintah terminal di laptop dengan timeout & persetujuan.",
            requires_approval_by_default: true,
        },
    ]
}

/// Incoming prior conversation message for seeding multi-turn Desktop Agent runs.
#[derive(Debug, Clone, Deserialize)]
pub struct AgentHistoryItem {
    pub role: String,
    pub content: String,
}

/// Request payload for `POST /api/desktop/agent/runs`.
#[derive(Debug, Clone, Deserialize)]
pub struct StartDesktopAgentRunRequest {
    pub model: String,
    pub prompt: String,
    #[serde(default)]
    pub history: Vec<AgentHistoryItem>,
    #[serde(default)]
    pub routing_policy: Option<String>,
    #[serde(default)]
    pub allow_fallback: Option<bool>,
    #[serde(default)]
    pub temperature: Option<f64>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub workspace_root: Option<String>,
    #[serde(default)]
    pub approval_mode: Option<String>,
    #[serde(default = "default_true")]
    pub universal_fallback: bool,
}

const fn default_true() -> bool {
    true
}

/// Response returned immediately from `POST /api/desktop/agent/runs`.
#[derive(Debug, Clone, Serialize)]
pub struct StartDesktopAgentRunResponse {
    pub run_id: String,
    pub workspace_root: String,
    pub approval_mode: String,
}

/// Request payload for `POST /api/desktop/agent/runs/{run_id}/approve`.
#[derive(Debug, Clone, Deserialize)]
pub struct ApproveDesktopAgentToolRequest {
    pub approval_id: String,
    pub decision: String,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Structured SSE event pushed to Chat AI while an agent run executes.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentStreamEvent {
    Thinking {
        step: usize,
        max_steps: usize,
        universal_mode: bool,
    },
    ProtocolSwitched {
        reason: String,
    },
    TurnMeta {
        request_id: Option<String>,
        provider: Option<String>,
        model: Option<String>,
        model_substituted: bool,
        usage: Option<TokenUsage>,
    },
    ApprovalRequired {
        approval_id: String,
        tool_name: String,
        target: String,
        summary: String,
        details: Option<String>,
        risk: String,
    },
    ToolStarted {
        step_id: String,
        tool_name: String,
        target: String,
        summary: String,
        details: Option<String>,
        risk: String,
        auto_approved: bool,
    },
    ToolFinished {
        step_id: String,
        tool_name: String,
        target: String,
        is_error: bool,
        output_preview: String,
    },
    Completed {
        final_answer: String,
        steps_used: usize,
        tool_calls_executed: usize,
        tool_calls_denied: usize,
        used_universal_protocol: bool,
        latency_ms: u64,
        request_id: Option<String>,
        provider: Option<String>,
        model: Option<String>,
        model_substituted: bool,
        usage: Option<TokenUsage>,
    },
    Failed {
        code: String,
        message: String,
        request_id: Option<String>,
    },
    Cancelled {
        message: String,
    },
}

struct AgentRunEntry {
    created_at: Instant,
    events: StdMutex<Vec<AgentStreamEvent>>,
    notify: Notify,
    finished: AtomicBool,
    pending_approvals: StdMutex<HashMap<String, oneshot::Sender<ApprovalDecision>>>,
    abort_handle: StdMutex<Option<tokio::task::AbortHandle>>,
}

impl AgentRunEntry {
    fn new() -> Self {
        Self {
            created_at: Instant::now(),
            events: StdMutex::new(Vec::new()),
            notify: Notify::new(),
            finished: AtomicBool::new(false),
            pending_approvals: StdMutex::new(HashMap::new()),
            abort_handle: StdMutex::new(None),
        }
    }

    fn push_event(&self, event: AgentStreamEvent) {
        let mut guard = self
            .events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.push(event);
        drop(guard);
        self.notify.notify_waiters();
    }

    fn mark_finished(&self) {
        self.finished.store(true, Ordering::SeqCst);
        self.pending_approvals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        self.notify.notify_waiters();
    }
}

/// Manages active and recently completed local AI agent runs inside NEUROUTE Desktop.
pub struct DesktopAgentManager {
    gateway_url: String,
    runs: StdMutex<HashMap<String, Arc<AgentRunEntry>>>,
}

impl DesktopAgentManager {
    /// Creates a new manager targeting the in-process localhost NEUROUTE Gateway.
    #[must_use]
    pub fn new(gateway_url: String) -> Self {
        Self {
            gateway_url,
            runs: StdMutex::new(HashMap::new()),
        }
    }

    /// Starts an asynchronous agentic run and returns its `run_id` immediately.
    pub fn start_run(
        &self,
        req: StartDesktopAgentRunRequest,
        resolved_workspace: PathBuf,
        default_approval_mode: &str,
    ) -> Result<StartDesktopAgentRunResponse, String> {
        let model = req.model.trim().to_owned();
        if model.is_empty() {
            return Err("Model AI belum dipilih.".to_owned());
        }
        let prompt = req.prompt.trim().to_owned();
        if prompt.is_empty() {
            return Err("Pesan tidak boleh kosong.".to_owned());
        }

        let approval_raw = req
            .approval_mode
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(default_approval_mode);
        let approval_mode = ApprovalMode::parse(approval_raw).map_err(|e| e.to_string())?;

        // Validate workspace upfront so UI gets instant feedback on invalid folders.
        let sandbox_check =
            WorkspaceSandbox::new(&resolved_workspace).map_err(|e| e.to_string())?;
        let display_workspace = sandbox_check.display_root().to_owned();

        let protocol = if req.universal_fallback {
            ToolProtocol::Auto
        } else {
            ToolProtocol::NativeOnly
        };

        let config = AgentConfig {
            gateway_url: self.gateway_url.clone(),
            api_key: None, // Localhost Desktop engine runs with require_api_key=false
            model,
            routing_policy: req.routing_policy.filter(|s| !s.trim().is_empty()),
            allow_fallback: req.allow_fallback,
            workspace_root: resolved_workspace,
            approval_mode,
            tool_protocol: protocol,
            max_steps: 15,
            command_timeout_secs: 45,
            http_timeout_secs: 150,
            temperature: req.temperature,
            max_tokens: req.max_tokens,
            custom_system_prompt: req.system_prompt.filter(|s| !s.trim().is_empty()),
        };

        let mut agent = AgentLoop::new(config).map_err(|e| e.to_string())?;

        let seeded: Vec<ChatMessage> = req
            .history
            .into_iter()
            .filter_map(|item| {
                let role = match item.role.trim().to_ascii_lowercase().as_str() {
                    "user" => MessageRole::User,
                    "assistant" => MessageRole::Assistant,
                    _ => return None,
                };
                let text = item.content.trim().to_owned();
                if text.is_empty() {
                    return None;
                }
                Some(ChatMessage {
                    role,
                    content: Some(MessageContent::Text(text)),
                    name: None,
                    tool_calls: None,
                    tool_call_id: None,
                })
            })
            .collect();
        agent.seed_history(seeded);

        let run_id = format!("run_{}", Uuid::new_v4().simple());
        let entry = Arc::new(AgentRunEntry::new());

        {
            let mut runs_guard = self
                .runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if runs_guard.len() >= MAX_RETAINED_RUNS {
                // Evict oldest finished runs first.
                let mut finished_keys: Vec<(String, Instant)> = runs_guard
                    .iter()
                    .filter(|(_, e)| e.finished.load(Ordering::SeqCst))
                    .map(|(k, e)| (k.clone(), e.created_at))
                    .collect();
                finished_keys.sort_by_key(|(_, ts)| *ts);
                for (old_key, _) in finished_keys.into_iter().take(5) {
                    runs_guard.remove(&old_key);
                }
            }
            runs_guard.insert(run_id.clone(), entry.clone());
        }

        let task_entry = entry.clone();
        let started = Instant::now();
        let join = tokio::spawn(async move {
            let mut callbacks = DesktopSseCallbacks {
                entry: task_entry.clone(),
                current_step_id: None,
                step_counter: 0,
            };

            match agent.run_prompt_async(&prompt, &mut callbacks).await {
                Ok(summary) => {
                    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(0);
                    task_entry.push_event(AgentStreamEvent::Completed {
                        final_answer: summary.final_answer,
                        steps_used: summary.steps_used,
                        tool_calls_executed: summary.tool_calls_executed,
                        tool_calls_denied: summary.tool_calls_denied,
                        used_universal_protocol: summary.used_universal_protocol,
                        latency_ms,
                        request_id: summary.last_metadata.request_id,
                        provider: summary.last_metadata.provider,
                        model: summary.last_metadata.model,
                        model_substituted: summary.last_metadata.model_substituted,
                        usage: summary.reported_usage,
                    });
                }
                Err(err) => {
                    let (code, message, request_id) = map_agent_error(&err);
                    task_entry.push_event(AgentStreamEvent::Failed {
                        code,
                        message,
                        request_id,
                    });
                }
            }
            task_entry.mark_finished();
        });

        *entry
            .abort_handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(join.abort_handle());

        Ok(StartDesktopAgentRunResponse {
            run_id,
            workspace_root: display_workspace,
            approval_mode: approval_mode.as_str().to_owned(),
        })
    }

    /// Resolves a pending human-in-the-loop approval prompt for `run_id`.
    pub fn resolve_approval(
        &self,
        run_id: &str,
        req: ApproveDesktopAgentToolRequest,
    ) -> Result<(), String> {
        let entry = self
            .get_run(run_id)
            .ok_or_else(|| "Sesi agen tidak ditemukan atau sudah berakhir.".to_owned())?;

        let decision = match req.decision.trim().to_ascii_lowercase().as_str() {
            "approve" | "allow" | "yes" => ApprovalDecision::Approve,
            "deny" | "reject" | "no" => ApprovalDecision::Deny(req.reason),
            other => {
                return Err(format!(
                    "Keputusan persetujuan '{other}' tidak valid. Gunakan 'approve' atau 'deny'."
                ));
            }
        };

        let tx = entry
            .pending_approvals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&req.approval_id)
            .ok_or_else(|| {
                "Permintaan persetujuan sudah dijawab sebelumnya atau tidak berlaku lagi."
                    .to_owned()
            })?;

        tx.send(decision)
            .map_err(|_| "Sesi agen sudah berhenti sebelum persetujuan diterima.".to_owned())
    }

    /// Aborts a running agent session immediately (including killing any running child shell).
    pub fn cancel_run(&self, run_id: &str) -> Result<(), String> {
        let entry = self
            .get_run(run_id)
            .ok_or_else(|| "Sesi agen tidak ditemukan.".to_owned())?;

        if let Some(handle) = entry
            .abort_handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            handle.abort();
        }
        if !entry.finished.load(Ordering::SeqCst) {
            entry.push_event(AgentStreamEvent::Cancelled {
                message: "Aksi agen lokal dibatalkan oleh pengguna.".to_owned(),
            });
            entry.mark_finished();
        }
        Ok(())
    }

    /// Builds a replayable SSE stream delivering every event from index 0 through completion.
    pub fn subscribe_sse(
        &self,
        run_id: &str,
    ) -> Option<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
        let entry = self.get_run(run_id)?;
        let stream = async_stream_events(entry);
        Some(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(10))))
    }

    fn get_run(&self, run_id: &str) -> Option<Arc<AgentRunEntry>> {
        self.runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(run_id)
            .cloned()
    }
}

fn async_stream_events(entry: Arc<AgentRunEntry>) -> impl Stream<Item = Result<Event, Infallible>> {
    futures_util::stream::unfold((entry, 0usize), |(entry, mut cursor)| async move {
        loop {
            let next_event = {
                let guard = entry
                    .events
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.get(cursor).cloned()
            };

            if let Some(ev) = next_event {
                cursor += 1;
                let payload = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".to_owned());
                return Some((Ok(Event::default().data(payload)), (entry, cursor)));
            }

            if entry.finished.load(Ordering::SeqCst) {
                return None;
            }

            // Register notification future BEFORE re-checking length to prevent missed wakeups.
            let notified = entry.notify.notified();
            let has_more = {
                let guard = entry
                    .events
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.len() > cursor
            };
            if has_more {
                continue;
            }
            if entry.finished.load(Ordering::SeqCst) {
                return None;
            }
            notified.await;
        }
    })
}

struct DesktopSseCallbacks {
    entry: Arc<AgentRunEntry>,
    current_step_id: Option<String>,
    step_counter: usize,
}

#[async_trait]
impl AsyncAgentCallbacks for DesktopSseCallbacks {
    async fn on_thinking(&mut self, step: usize, max_steps: usize, universal_mode: bool) {
        self.entry.push_event(AgentStreamEvent::Thinking {
            step,
            max_steps,
            universal_mode,
        });
    }

    async fn on_protocol_switched(&mut self, reason: &str) {
        self.entry.push_event(AgentStreamEvent::ProtocolSwitched {
            reason: redact_sensitive_text(reason),
        });
    }

    async fn on_turn_metadata(&mut self, meta: &TurnMetadata, usage: Option<&TokenUsage>) {
        self.entry.push_event(AgentStreamEvent::TurnMeta {
            request_id: meta.request_id.clone(),
            provider: meta.provider.clone(),
            model: meta.model.clone(),
            model_substituted: meta.model_substituted,
            usage: usage.cloned(),
        });
    }

    async fn request_approval(&mut self, preview: &ToolPreview) -> ApprovalDecision {
        let approval_id = format!("apr_{}", Uuid::new_v4().simple());
        let (tx, rx) = oneshot::channel::<ApprovalDecision>();
        self.entry
            .pending_approvals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(approval_id.clone(), tx);

        self.entry.push_event(AgentStreamEvent::ApprovalRequired {
            approval_id: approval_id.clone(),
            tool_name: preview.tool_name.clone(),
            target: preview.target.clone(),
            summary: preview.summary.clone(),
            details: preview.details.clone(),
            risk: risk_as_str(preview.risk).to_owned(),
        });

        rx.await.unwrap_or_else(|_| {
            ApprovalDecision::Deny(Some("Permintaan persetujuan dibatalkan.".to_owned()))
        })
    }

    async fn on_tool_start(&mut self, preview: &ToolPreview, auto_approved: bool) {
        self.step_counter += 1;
        let step_id = format!("step_{}", self.step_counter);
        self.current_step_id = Some(step_id.clone());
        self.entry.push_event(AgentStreamEvent::ToolStarted {
            step_id,
            tool_name: preview.tool_name.clone(),
            target: preview.target.clone(),
            summary: preview.summary.clone(),
            details: preview.details.clone(),
            risk: risk_as_str(preview.risk).to_owned(),
            auto_approved,
        });
    }

    async fn on_tool_finish(&mut self, preview: &ToolPreview, result: &ToolExecutionResult) {
        let step_id = self.current_step_id.take().unwrap_or_else(|| {
            self.step_counter += 1;
            format!("step_{}", self.step_counter)
        });
        let redacted = redact_sensitive_text(&result.output);
        let preview_text = truncate_chars(&redacted, MAX_OUTPUT_PREVIEW_CHARS);
        self.entry.push_event(AgentStreamEvent::ToolFinished {
            step_id,
            tool_name: preview.tool_name.clone(),
            target: preview.target.clone(),
            is_error: result.is_error,
            output_preview: preview_text,
        });
    }
}

const fn risk_as_str(risk: ToolRiskLevel) -> &'static str {
    match risk {
        ToolRiskLevel::ReadOnly => "read_only",
        ToolRiskLevel::SensitiveRead => "sensitive_read",
        ToolRiskLevel::WriteFile => "write_file",
        ToolRiskLevel::RunCommand => "run_command",
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("\n... (output dipotong untuk tampilan)");
            break;
        }
        out.push(ch);
    }
    out
}

fn map_agent_error(err: &AgentError) -> (String, String, Option<String>) {
    match err {
        AgentError::GatewayApi {
            code,
            message,
            request_id,
            ..
        } => (
            code.clone().unwrap_or_else(|| "UPSTREAM_ERROR".to_owned()),
            redact_sensitive_text(message),
            request_id.clone(),
        ),
        AgentError::ToolCallingUnsupported { detail, .. } => (
            "TOOL_CALLING_UNSUPPORTED".to_owned(),
            redact_sensitive_text(detail),
            None,
        ),
        AgentError::MaxStepsExceeded(n) => (
            "MAX_STEPS_EXCEEDED".to_owned(),
            format!("Agen mencapai batas maksimum {n} langkah tool dalam satu giliran."),
            None,
        ),
        other => (
            "AGENT_ERROR".to_owned(),
            redact_sensitive_text(&other.to_string()),
            None,
        ),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn desktop_agent_manager_validates_inputs_and_supports_clean_cancel() {
        let mgr = DesktopAgentManager::new("http://127.0.0.1:1".to_owned());
        let dir = tempdir().unwrap();

        // Missing model rejected cleanly
        let err = mgr
            .start_run(
                StartDesktopAgentRunRequest {
                    model: "  ".to_owned(),
                    prompt: "halo".to_owned(),
                    history: vec![],
                    routing_policy: None,
                    allow_fallback: None,
                    temperature: None,
                    max_tokens: None,
                    system_prompt: None,
                    workspace_root: None,
                    approval_mode: None,
                    universal_fallback: true,
                },
                dir.path().to_path_buf(),
                "auto-read-only",
            )
            .unwrap_err();
        assert!(err.contains("Model AI"));

        // Valid start returns run_id and cancel terminates cleanly
        let started = mgr
            .start_run(
                StartDesktopAgentRunRequest {
                    model: "test-model".to_owned(),
                    prompt: "cek laptop".to_owned(),
                    history: vec![],
                    routing_policy: None,
                    allow_fallback: Some(true),
                    temperature: Some(0.2),
                    max_tokens: Some(256),
                    system_prompt: None,
                    workspace_root: None,
                    approval_mode: Some("ask".to_owned()),
                    universal_fallback: true,
                },
                dir.path().to_path_buf(),
                "auto-read-only",
            )
            .unwrap();
        assert!(started.run_id.starts_with("run_"));
        assert_eq!(started.approval_mode, "ask");
        assert!(mgr.subscribe_sse(&started.run_id).is_some());
        mgr.cancel_run(&started.run_id).unwrap();
    }
}
