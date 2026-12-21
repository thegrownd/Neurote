#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use neuroute_agent::error::AgentError;
use neuroute_agent::protocol::ToolProtocol;
use neuroute_agent::sandbox::WorkspaceSandbox;
use neuroute_agent::tools::{execute_tool_call, inspect_tool_call, ToolPreview, ToolRiskLevel};
use neuroute_agent::{
    AgentCallbacks, AgentConfig, AgentLoop, ApprovalDecision, ApprovalMode, AsyncAgentCallbacks,
};
use neuroute_core::chat::{ChatMessage, FunctionCall, MessageContent, MessageRole, ToolCall};
use serde_json::json;
use tempfile::tempdir;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

fn make_tool_call(id: &str, name: &str, args: serde_json::Value) -> ToolCall {
    ToolCall {
        id: id.to_owned(),
        call_type: "function".to_owned(),
        function: FunctionCall {
            name: name.to_owned(),
            arguments: args.to_string(),
        },
    }
}

struct ScriptedCallbacks {
    decision: ApprovalDecision,
    approval_prompts: usize,
    executed_tools: Vec<String>,
}

impl ScriptedCallbacks {
    fn new(decision: ApprovalDecision) -> Self {
        Self {
            decision,
            approval_prompts: 0,
            executed_tools: Vec::new(),
        }
    }
}

impl AgentCallbacks for ScriptedCallbacks {
    fn request_approval(&mut self, _preview: &ToolPreview) -> ApprovalDecision {
        self.approval_prompts += 1;
        self.decision.clone()
    }

    fn on_tool_start(&mut self, preview: &ToolPreview, _auto_approved: bool) {
        self.executed_tools.push(preview.tool_name.clone());
    }
}

#[test]
fn sandbox_blocks_path_traversal_unc_and_external_absolute_paths() {
    let dir = tempdir().unwrap();
    let sandbox = WorkspaceSandbox::new(dir.path()).unwrap();

    // Traversal escapes must be blocked for both read and write
    assert!(matches!(
        sandbox.resolve_existing("../outside.txt"),
        Err(AgentError::PathViolation(_))
    ));
    assert!(matches!(
        sandbox.resolve_for_write("../../escape.txt"),
        Err(AgentError::PathViolation(_))
    ));
    assert!(matches!(
        sandbox.resolve_for_write("subdir/../../escape.txt"),
        Err(AgentError::PathViolation(_))
    ));
    assert!(matches!(
        sandbox.resolve_for_write(r"\\server\share\evil.txt"),
        Err(AgentError::PathViolation(_))
    ));
    assert!(matches!(
        sandbox.resolve_for_write(""),
        Err(AgentError::PathViolation(_))
    ));

    // External sibling directory absolute path must be rejected
    let sibling = tempdir().unwrap();
    let outside_file = sibling.path().join("secret.txt");
    fs::write(&outside_file, "top-secret").unwrap();
    assert!(matches!(
        sandbox.resolve_existing(outside_file.to_str().unwrap()),
        Err(AgentError::PathViolation(_))
    ));
    assert!(matches!(
        sandbox.resolve_for_write(outside_file.to_str().unwrap()),
        Err(AgentError::PathViolation(_))
    ));

    // Valid nested relative path inside workspace succeeds
    let valid_new = sandbox.resolve_for_write("notes/summary.txt").unwrap();
    assert!(valid_new.starts_with(sandbox.root()));
    assert_eq!(sandbox.relative_display(&valid_new), "notes/summary.txt");

    // Sensitive filenames are detected accurately
    assert!(WorkspaceSandbox::is_sensitive_path(Path::new(".env")));
    assert!(WorkspaceSandbox::is_sensitive_path(Path::new(".env.local")));
    assert!(!WorkspaceSandbox::is_sensitive_path(Path::new(
        ".env.example"
    )));
    assert!(WorkspaceSandbox::is_sensitive_path(Path::new("master.key")));
    assert!(WorkspaceSandbox::is_sensitive_path(Path::new("cert.pem")));
    assert!(!WorkspaceSandbox::is_sensitive_path(Path::new("README.md")));
}

#[tokio::test]
async fn local_tools_support_write_read_edit_list_search_and_command_timeout() {
    let dir = tempdir().unwrap();
    let sandbox = WorkspaceSandbox::new(dir.path()).unwrap();

    // 1. write_file
    let write_call = make_tool_call(
        "c1",
        "write_file",
        json!({ "path": "src/demo.txt", "content": "line one\nhello neuroute\nline three\n" }),
    );
    let preview = inspect_tool_call(&sandbox, &write_call).unwrap();
    assert_eq!(preview.risk, ToolRiskLevel::WriteFile);
    let res = execute_tool_call(&sandbox, &write_call, 10).await;
    assert!(!res.is_error, "write failed: {}", res.output);

    // 2. read_file with line range
    let read_call = make_tool_call(
        "c2",
        "read_file",
        json!({ "path": "src/demo.txt", "start_line": 2, "end_line": 2 }),
    );
    let read_preview = inspect_tool_call(&sandbox, &read_call).unwrap();
    assert_eq!(read_preview.risk, ToolRiskLevel::ReadOnly);
    let read_res = execute_tool_call(&sandbox, &read_call, 10).await;
    assert!(!read_res.is_error);
    assert!(read_res.output.contains("2: hello neuroute"));

    // 3. edit_file
    let edit_call = make_tool_call(
        "c3",
        "edit_file",
        json!({
            "path": "src/demo.txt",
            "target": "hello neuroute",
            "replacement": "hello local agent"
        }),
    );
    let edit_res = execute_tool_call(&sandbox, &edit_call, 10).await;
    assert!(!edit_res.is_error, "edit failed: {}", edit_res.output);
    let updated = fs::read_to_string(dir.path().join("src/demo.txt")).unwrap();
    assert!(updated.contains("hello local agent"));

    // 4. list_dir + search_files (also verifies sensitive .env is skipped during search & flagged on read)
    fs::write(dir.path().join(".env"), "API_SECRET=do_not_leak").unwrap();
    let env_read = make_tool_call("c_env", "read_file", json!({ "path": ".env" }));
    let env_preview = inspect_tool_call(&sandbox, &env_read).unwrap();
    assert_eq!(env_preview.risk, ToolRiskLevel::SensitiveRead);

    let list_res = execute_tool_call(
        &sandbox,
        &make_tool_call("c4", "list_dir", json!({ "recursive": true })),
        10,
    )
    .await;
    assert!(!list_res.is_error);
    assert!(list_res.output.contains("src/demo.txt"));

    let search_res = execute_tool_call(
        &sandbox,
        &make_tool_call("c5", "search_files", json!({ "query": "local agent" })),
        10,
    )
    .await;
    assert!(!search_res.is_error);
    assert!(search_res.output.contains("src/demo.txt:2:"));

    let secret_search = execute_tool_call(
        &sandbox,
        &make_tool_call("c5b", "search_files", json!({ "query": "do_not_leak" })),
        10,
    )
    .await;
    assert!(secret_search.output.contains("Tidak ditemukan kecocokan"));
    assert!(!secret_search.output.contains(".env"));
    assert!(!secret_search.output.contains("API_SECRET"));

    // 5. run_command success + timeout enforcement
    let ok_cmd = if cfg!(target_os = "windows") {
        "Write-Output 'neuroute-ok'"
    } else {
        "echo neuroute-ok"
    };
    let cmd_res = execute_tool_call(
        &sandbox,
        &make_tool_call("c6", "run_command", json!({ "command": ok_cmd })),
        10,
    )
    .await;
    assert!(!cmd_res.is_error, "cmd failed: {}", cmd_res.output);
    assert!(cmd_res.output.contains("neuroute-ok"));

    let slow_cmd = if cfg!(target_os = "windows") {
        "Start-Sleep -Seconds 5"
    } else {
        "sleep 5"
    };
    let timeout_res = execute_tool_call(
        &sandbox,
        &make_tool_call(
            "c7",
            "run_command",
            json!({ "command": slow_cmd, "timeout_secs": 1 }),
        ),
        1,
    )
    .await;
    assert!(timeout_res.is_error);
    assert!(timeout_res.output.contains("timeout"));
}

#[test]
fn agent_config_debug_redacts_api_key() {
    let cfg = AgentConfig {
        api_key: Some("nrk_super_secret_virtual_api_key_12345".to_owned()),
        ..AgentConfig::default()
    };
    let debug_str = format!("{cfg:?}");
    assert!(!debug_str.contains("nrk_super_secret"));
    assert!(debug_str.contains("[REDACTED]"));
}

struct SequenceResponder {
    counter: Arc<AtomicUsize>,
    responses: Vec<ResponseTemplate>,
}

impl Respond for SequenceResponder {
    fn respond(&self, _request: &Request) -> ResponseTemplate {
        let idx = self.counter.fetch_add(1, Ordering::SeqCst);
        self.responses
            .get(idx)
            .cloned()
            .unwrap_or_else(|| ResponseTemplate::new(500))
    }
}

#[tokio::test]
async fn agent_loop_executes_multi_turn_tool_calls_with_approval_and_denial() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("README.md"), "# Proyek Neuroute").unwrap();

    let server = MockServer::start().await;
    let counter = Arc::new(AtomicUsize::new(0));

    // Turn 1: model calls list_dir (read-only, auto-approved) AND write_file (mutating, asks [y/N])
    let turn1 = ResponseTemplate::new(200)
        .insert_header("x-neuroute-provider", "gemini-free")
        .insert_header("x-neuroute-model", "gemini-2.5-flash")
        .set_body_json(json!({
            "id": "chatcmpl-turn1",
            "object": "chat.completion",
            "created": 1_735_000_000,
            "model": "gemini-2.5-flash",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [
                        {
                            "id": "call_list",
                            "type": "function",
                            "function": {
                                "name": "list_dir",
                                "arguments": "{\"path\":\".\"}"
                            }
                        },
                        {
                            "id": "call_write",
                            "type": "function",
                            "function": {
                                "name": "write_file",
                                "arguments": "{\"path\":\"catatan.txt\",\"content\":\"Ringkasan folder: README.md\"}"
                            }
                        }
                    ]
                },
                "finish_reason": "tool_calls"
            }],
            "usage": { "prompt_tokens": 50, "completion_tokens": 20, "total_tokens": 70 }
        }));

    // Turn 2: model receives both tool outputs and responds with final summary
    let turn2 = ResponseTemplate::new(200)
        .insert_header("x-neuroute-provider", "gemini-free")
        .insert_header("x-neuroute-model", "gemini-2.5-flash")
        .set_body_json(json!({
            "id": "chatcmpl-turn2",
            "object": "chat.completion",
            "created": 1_735_000_001,
            "model": "gemini-2.5-flash",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": "Selesai! File catatan.txt telah dibuat."
                },
                "finish_reason": "stop"
            }],
            "usage": { "prompt_tokens": 90, "completion_tokens": 15, "total_tokens": 105 }
        }));

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("authorization", "Bearer nrk_test_key"))
        .respond_with(SequenceResponder {
            counter: counter.clone(),
            responses: vec![turn1, turn2],
        })
        .mount(&server)
        .await;

    let mut agent = AgentLoop::new(AgentConfig {
        gateway_url: server.uri(),
        api_key: Some("nrk_test_key".to_owned()),
        model: "gemini-2.5-flash".to_owned(),
        workspace_root: dir.path().to_path_buf(),
        approval_mode: ApprovalMode::AutoReadOnly,
        ..AgentConfig::default()
    })
    .unwrap();

    // Run 1: Approve write_file -> list_dir auto-runs (0 prompts), write_file triggers 1 prompt
    let mut cb = ScriptedCallbacks::new(ApprovalDecision::Approve);
    let summary = agent
        .run_prompt("Lihat folder dan buat catatan.txt", &mut cb)
        .await
        .unwrap();

    assert_eq!(summary.steps_used, 2);
    assert_eq!(summary.tool_calls_executed, 2);
    assert_eq!(summary.tool_calls_denied, 0);
    assert_eq!(cb.approval_prompts, 1); // Only write_file prompted; list_dir was auto-approved
    assert_eq!(cb.executed_tools, vec!["list_dir", "write_file"]);
    assert_eq!(
        summary.last_metadata.provider.as_deref(),
        Some("gemini-free")
    );
    assert_eq!(summary.reported_usage.unwrap().total_tokens, 175);
    assert_eq!(
        fs::read_to_string(dir.path().join("catatan.txt")).unwrap(),
        "Ringkasan folder: README.md"
    );

    // Run 2: Verify user refusal blocks file creation cleanly and returns control to AI
    let server2 = MockServer::start().await;
    let counter2 = Arc::new(AtomicUsize::new(0));
    let deny_turn1 = ResponseTemplate::new(200).set_body_json(json!({
        "id": "chatcmpl-deny1",
        "object": "chat.completion",
        "created": 1_735_000_002,
        "model": "gemini-2.5-flash",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "call_blocked",
                    "type": "function",
                    "function": {
                        "name": "write_file",
                        "arguments": "{\"path\":\"blocked.txt\",\"content\":\"should not exist\"}"
                    }
                }]
            },
            "finish_reason": "tool_calls"
        }]
    }));
    let deny_turn2 = ResponseTemplate::new(200).set_body_json(json!({
        "id": "chatcmpl-deny2",
        "object": "chat.completion",
        "created": 1_735_000_003,
        "model": "gemini-2.5-flash",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": "Baik, saya tidak membuat blocked.txt sesuai penolakan Anda."
            },
            "finish_reason": "stop"
        }]
    }));

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(SequenceResponder {
            counter: counter2,
            responses: vec![deny_turn1, deny_turn2],
        })
        .mount(&server2)
        .await;

    let mut agent2 = AgentLoop::new(AgentConfig {
        gateway_url: server2.uri(),
        model: "gemini-2.5-flash".to_owned(),
        workspace_root: dir.path().to_path_buf(),
        approval_mode: ApprovalMode::AutoReadOnly,
        ..AgentConfig::default()
    })
    .unwrap();

    let mut deny_cb = ScriptedCallbacks::new(ApprovalDecision::Deny(None));
    let deny_summary = agent2
        .run_prompt("Buat blocked.txt", &mut deny_cb)
        .await
        .unwrap();

    assert_eq!(deny_summary.tool_calls_executed, 0);
    assert_eq!(deny_summary.tool_calls_denied, 1);
    assert!(!dir.path().join("blocked.txt").exists());
    assert!(deny_summary.reported_usage.is_none()); // Honest missing usage
}

#[tokio::test]
async fn agent_surfaces_clear_tool_calling_unsupported_and_max_steps_errors() {
    let dir = tempdir().unwrap();

    // 1. Model does not declare tool_calling = Supported (FR-MOD-002)
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": {
                "code": "INVALID_REQUEST",
                "message": "Model 'llama3-plain' does not declare tool_calling as supported (state: Unknown).",
                "request_id": "req_cap_check",
                "details": null
            }
        })))
        .mount(&server)
        .await;

    let mut agent = AgentLoop::new(AgentConfig {
        gateway_url: server.uri(),
        model: "llama3-plain".to_owned(),
        workspace_root: dir.path().to_path_buf(),
        tool_protocol: ToolProtocol::NativeOnly,
        ..AgentConfig::default()
    })
    .unwrap();

    let mut cb = ScriptedCallbacks::new(ApprovalDecision::Approve);
    let err = agent.run_prompt("Halo", &mut cb).await.unwrap_err();
    assert!(matches!(err, AgentError::ToolCallingUnsupported { .. }));
    assert!(err.to_string().contains("tool_calling"));

    // 2. Infinite tool loop capped by max_steps
    let loop_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "chatcmpl-loop",
            "object": "chat.completion",
            "created": 1_735_000_010,
            "model": "loop-model",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_forever",
                        "type": "function",
                        "function": { "name": "list_dir", "arguments": "{}" }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        })))
        .mount(&loop_server)
        .await;

    let mut bounded = AgentLoop::new(AgentConfig {
        gateway_url: loop_server.uri(),
        model: "loop-model".to_owned(),
        workspace_root: dir.path().to_path_buf(),
        max_steps: 2,
        ..AgentConfig::default()
    })
    .unwrap();

    let loop_err = bounded.run_prompt("Loop terus", &mut cb).await.unwrap_err();
    assert!(matches!(loop_err, AgentError::MaxStepsExceeded(2)));
}

struct AsyncScriptedCallbacks {
    decision: ApprovalDecision,
    protocol_switched: bool,
    approvals_requested: usize,
    tools_executed: Vec<String>,
}

#[async_trait]
impl AsyncAgentCallbacks for AsyncScriptedCallbacks {
    async fn on_protocol_switched(&mut self, _reason: &str) {
        self.protocol_switched = true;
    }

    async fn request_approval(&mut self, _preview: &ToolPreview) -> ApprovalDecision {
        self.approvals_requested += 1;
        self.decision.clone()
    }

    async fn on_tool_start(&mut self, preview: &ToolPreview, _auto_approved: bool) {
        self.tools_executed.push(preview.tool_name.clone());
    }
}

#[tokio::test]
async fn universal_skill_fallback_works_for_free_cloud_models_without_native_tools() {
    let dir = tempdir().unwrap();

    // Verify hard-block on NEUROUTE internal secrets even inside workspace
    let fake_neuroute = dir.path().join("io.neuroute.desktop");
    fs::create_dir_all(&fake_neuroute).unwrap();
    fs::write(fake_neuroute.join("master.key"), "TOP_SECRET_MASTER_KEY").unwrap();
    let sandbox = WorkspaceSandbox::new(dir.path()).unwrap();
    assert!(matches!(
        sandbox.resolve_existing("io.neuroute.desktop/master.key"),
        Err(AgentError::PathViolation(_))
    ));

    // Verify system_info read-only tool works cleanly
    let sys_call = make_tool_call("sys1", "system_info", json!({}));
    let sys_preview = inspect_tool_call(&sandbox, &sys_call).unwrap();
    assert_eq!(sys_preview.risk, ToolRiskLevel::ReadOnly);
    let sys_res = execute_tool_call(&sandbox, &sys_call, 10).await;
    assert!(!sys_res.is_error);
    assert!(sys_res.output.contains("NEUROUTE Local Agent Aktif"));

    // Simulate a free OpenRouter cloud model whose `tool_calling` capability is Unknown:
    // Req 1 (native tools): router rejects with HTTP 400 (FR-MOD-002)
    // Req 2 (auto fallback, tools=None): model emits <neuroute_tool> calling system_info & run_command
    // Req 3 (after tool results): model replies with clean final summary
    let server = MockServer::start().await;
    let counter = Arc::new(AtomicUsize::new(0));

    let reject_native = ResponseTemplate::new(400).set_body_json(json!({
        "error": {
            "code": "INVALID_REQUEST",
            "message": "Model '~deepseek/deepseek-v4-flash-latest' does not declare tool_calling as supported (state: Unknown).",
            "request_id": "req_unknown_cap",
            "details": null
        }
    }));

    let shell_cmd = if cfg!(target_os = "windows") {
        "Write-Output 'HALO_LAPTOP_OK'"
    } else {
        "echo HALO_LAPTOP_OK"
    };
    let universal_turn1 = ResponseTemplate::new(200)
        .insert_header("x-neuroute-provider", "openrouter")
        .insert_header("x-neuroute-model", "~deepseek/deepseek-v4-flash-latest")
        .set_body_json(json!({
            "id": "chatcmpl-u1",
            "object": "chat.completion",
            "created": 1_735_000_100,
            "model": "~deepseek/deepseek-v4-flash-latest",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": format!(
                        "Saya cek laptop Anda sekarang.\n<neuroute_tool>{{\"name\":\"system_info\",\"arguments\":{{}}}}</neuroute_tool>\n<neuroute_tool>{{\"name\":\"run_command\",\"arguments\":{{\"command\":\"{shell_cmd}\"}}}}</neuroute_tool>"
                    )
                },
                "finish_reason": "stop"
            }]
        }));

    let universal_turn2 = ResponseTemplate::new(200)
        .insert_header("x-neuroute-provider", "openrouter")
        .insert_header("x-neuroute-model", "~deepseek/deepseek-v4-flash-latest")
        .set_body_json(json!({
            "id": "chatcmpl-u2",
            "object": "chat.completion",
            "created": 1_735_000_101,
            "model": "~deepseek/deepseek-v4-flash-latest",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": "Ya, saya bisa mengakses laptop Anda! Terminal mengembalikan HALO_LAPTOP_OK."
                },
                "finish_reason": "stop"
            }]
        }));

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(SequenceResponder {
            counter: counter.clone(),
            responses: vec![reject_native, universal_turn1, universal_turn2],
        })
        .mount(&server)
        .await;

    let mut agent = AgentLoop::new(AgentConfig {
        gateway_url: server.uri(),
        model: "~deepseek/deepseek-v4-flash-latest".to_owned(),
        workspace_root: dir.path().to_path_buf(),
        approval_mode: ApprovalMode::AutoReadOnly,
        tool_protocol: ToolProtocol::Auto,
        ..AgentConfig::default()
    })
    .unwrap();

    // Verify seeding prior persistent chat history keeps context cleanly
    agent.seed_history(vec![
        ChatMessage {
            role: MessageRole::User,
            content: Some(MessageContent::Text("Halo sebelumnya".to_owned())),
            name: None,
            tool_calls: None,
            tool_call_id: None,
        },
        ChatMessage {
            role: MessageRole::Assistant,
            content: Some(MessageContent::Text("Halo juga!".to_owned())),
            name: None,
            tool_calls: None,
            tool_call_id: None,
        },
    ]);
    assert_eq!(agent.history_len(), 3);

    let mut cb = AsyncScriptedCallbacks {
        decision: ApprovalDecision::Approve,
        protocol_switched: false,
        approvals_requested: 0,
        tools_executed: Vec::new(),
    };

    let summary = agent
        .run_prompt_async("Cek laptop saya dan jalankan terminal", &mut cb)
        .await
        .unwrap();

    assert!(summary.used_universal_protocol);
    assert!(cb.protocol_switched);
    assert_eq!(cb.approvals_requested, 1); // system_info auto-approved, run_command asked approval
    assert_eq!(cb.tools_executed, vec!["system_info", "run_command"]);
    assert_eq!(summary.tool_calls_executed, 2);
    assert!(summary.final_answer.contains("HALO_LAPTOP_OK"));
}
