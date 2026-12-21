//! Universal Cloud Skill Protocol (`RFC-001 §6`).
//!
//! Enables ANY cloud or local text-completion AI model — including free-tier models whose
//! Model Registry entry has `tool_calling = Unknown` or whose provider rejects native OpenAI
//! `tools` payloads — to invoke NEUROUTE's local workstation skills safely through a strict
//! `<neuroute_tool>...</neuroute_tool>` structured block without violating `FR-MOD-002`.

use neuroute_core::chat::{FunctionCall, ToolCall};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

pub const TOOL_OPEN_TAG: &str = "<neuroute_tool>";
pub const TOOL_CLOSE_TAG: &str = "</neuroute_tool>";

/// Strategy governing how `AgentLoop` invokes local workstation tools with the connected model.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ToolProtocol {
    /// Tries native OpenAI function calling first and automatically switches to
    /// [`ToolProtocol::UniversalText`] if the router (`FR-MOD-002`) or upstream provider indicates
    /// that the model does not support native tools.
    #[default]
    Auto,
    /// Requires native OpenAI `tools` support and surfaces `AgentError::ToolCallingUnsupported`
    /// if rejected.
    NativeOnly,
    /// Always uses the Universal Prompt-Bridge Skill Protocol (`tools: None`), compatible with
    /// 100% of cloud/free/local text completion models.
    UniversalText,
}

impl ToolProtocol {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::NativeOnly => "native_only",
            Self::UniversalText => "universal_text",
        }
    }
}

/// Builds the system prompt for **Universal Skill Mode**, instructing any text-only cloud AI
/// how to invoke NEUROUTE's 7 local workstation skills using `<neuroute_tool>` tags.
#[must_use]
pub fn build_universal_system_prompt(
    workspace_display: &str,
    extra_instructions: Option<&str>,
) -> String {
    let os_name = std::env::consts::OS;
    let shell_hint = if cfg!(target_os = "windows") {
        "Windows PowerShell (`powershell.exe`)"
    } else {
        "POSIX shell (`sh`)"
    };

    let mut prompt = format!(
        "You are NEUROUTE Local AI Agent CONNECTED DIRECTLY to the user's local computer via NEUROUTE Desktop.\n\
         IMPORTANT: You DO have real access to the user's laptop through NEUROUTE's local skills below. \
         NEVER claim that you cannot access the user's computer, files, or terminal.\n\
         - Operating System: {os_name} (terminal shell: {shell_hint})\n\
         - Active Workspace Folder: {workspace_display}\n\n\
         AVAILABLE LOCAL SKILLS (invoke ONLY using the exact XML tag format below):\n\
         1. `system_info` — args: {{}} — Read OS, CPU threads, shell, and active workspace summary.\n\
         2. `list_dir` — args: {{\"path\": \".\", \"recursive\": false, \"max_depth\": 2}} — List files/folders inside the workspace.\n\
         3. `read_file` — args: {{\"path\": \"relative/file.txt\", \"start_line\": 1, \"end_line\": 200}} — Read a UTF-8 file.\n\
         4. `search_files` — args: {{\"query\": \"text\", \"path\": \".\", \"case_sensitive\": false}} — Search text across files.\n\
         5. `write_file` — args: {{\"path\": \"relative/file.txt\", \"content\": \"...\"}} — Create/overwrite a file (asks user approval).\n\
         6. `edit_file` — args: {{\"path\": \"relative/file.txt\", \"target\": \"old\", \"replacement\": \"new\"}} — Edit a file (asks user approval).\n\
         7. `run_command` — args: {{\"command\": \"Get-ChildItem\", \"timeout_secs\": 30}} — Run a terminal command in the workspace (asks user approval).\n\n\
         HOW TO CALL A SKILL:\n\
         When you need to inspect the laptop, read/write files, or run a terminal command, output one or more blocks using this EXACT format and STOP waiting for the tool result:\n\
         <neuroute_tool>\n\
         {{\"name\": \"skill_name\", \"arguments\": {{}}}}\n\
         </neuroute_tool>\n\n\
         STRICT RULES:\n\
         - Output valid JSON inside `<neuroute_tool>...</neuroute_tool>`. Do NOT fabricate tool results.\n\
         - After NEUROUTE executes the skill and replies with `[NEUROUTE_TOOL_RESULT ...]`, continue or give your final clear answer to the user.\n\
         - All file paths must be relative to the active workspace folder.\n\
         - If the user denies a skill call, respect the refusal immediately.\n\
         - Always respond in the same language the user used."
    );

    if let Some(extra) = extra_instructions.map(str::trim).filter(|s| !s.is_empty()) {
        prompt.push_str("\n\nAdditional user instructions:\n");
        prompt.push_str(extra);
    }

    prompt
}

#[derive(Debug, Deserialize)]
struct RawUniversalCall {
    name: String,
    #[serde(default)]
    arguments: Option<Value>,
}

/// Extracts all valid `<neuroute_tool>...</neuroute_tool>` invocations from an assistant text reply.
#[must_use]
pub fn extract_universal_tool_calls(text: &str) -> Vec<ToolCall> {
    let mut calls = Vec::new();
    let mut cursor = text;

    while let Some(open_idx) = cursor.find(TOOL_OPEN_TAG) {
        let after_open = &cursor[open_idx + TOOL_OPEN_TAG.len()..];
        let Some(close_idx) = after_open.find(TOOL_CLOSE_TAG) else {
            break;
        };
        let raw_inner = after_open[..close_idx].trim();
        cursor = &after_open[close_idx + TOOL_CLOSE_TAG.len()..];

        let cleaned = strip_markdown_code_fence(raw_inner);
        let parsed = serde_json::from_str::<RawUniversalCall>(cleaned).or_else(|_| {
            extract_first_json_object(cleaned)
                .ok_or_else(|| serde_json::Error::io(std::io::Error::other("no json object")))
                .and_then(serde_json::from_str::<RawUniversalCall>)
        });

        if let Ok(raw) = parsed {
            let name = raw.name.trim().to_owned();
            if name.is_empty() {
                continue;
            }
            let arguments = match raw.arguments {
                None | Some(Value::Null) => "{}".to_owned(),
                Some(Value::String(s)) => {
                    let trimmed = s.trim();
                    if trimmed.is_empty() {
                        "{}".to_owned()
                    } else {
                        trimmed.to_owned()
                    }
                }
                Some(val) => serde_json::to_string(&val).unwrap_or_else(|_| "{}".to_owned()),
            };

            calls.push(ToolCall {
                id: format!("ucall_{}", Uuid::new_v4().simple()),
                call_type: "function".to_owned(),
                function: FunctionCall { name, arguments },
            });
        }
    }

    calls
}

/// Removes any `<neuroute_tool>...</neuroute_tool>` blocks from assistant prose so final answers
/// presented to the user stay clean.
#[must_use]
pub fn strip_universal_tool_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = text;

    while let Some(open_idx) = cursor.find(TOOL_OPEN_TAG) {
        out.push_str(&cursor[..open_idx]);
        let after_open = &cursor[open_idx + TOOL_OPEN_TAG.len()..];
        if let Some(close_idx) = after_open.find(TOOL_CLOSE_TAG) {
            cursor = &after_open[close_idx + TOOL_CLOSE_TAG.len()..];
        } else {
            cursor = "";
            break;
        }
    }
    out.push_str(cursor);
    out.trim().to_owned()
}

fn strip_markdown_code_fence(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let after_lang = match rest.find('\n') {
            Some(nl) => &rest[nl + 1..],
            None => rest,
        };
        return after_lang
            .trim()
            .strip_suffix("```")
            .map_or(after_lang.trim(), str::trim);
    }
    trimmed
}

fn extract_first_json_object(raw: &str) -> Option<&str> {
    let start = raw.find('{')?;
    let end = raw.rfind('}')?;
    if end >= start {
        Some(&raw[start..=end])
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_single_multi_and_fenced_universal_tool_calls() {
        let reply = r#"Baik, saya cek sistem dan isi folder Anda.
<neuroute_tool>
{"name": "system_info"}
</neuroute_tool>
<neuroute_tool>
```json
{"name": "run_command", "arguments": {"command": "Get-ChildItem", "timeout_secs": 15}}
```
</neuroute_tool>"#;

        let calls = extract_universal_tool_calls(reply);
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].function.name, "system_info");
        assert_eq!(calls[0].function.arguments, "{}");
        assert_eq!(calls[1].function.name, "run_command");
        assert!(calls[1].function.arguments.contains("Get-ChildItem"));

        let cleaned = strip_universal_tool_tags(reply);
        assert_eq!(cleaned, "Baik, saya cek sistem dan isi folder Anda.");
    }

    #[test]
    fn handles_stringified_arguments_and_plain_text_without_tags() {
        let plain = "Halo! Tidak ada perintah yang perlu dijalankan.";
        assert!(extract_universal_tool_calls(plain).is_empty());

        let stringified = r#"<neuroute_tool>{"name":"read_file","arguments":"{\"path\":\"README.md\"}"}</neuroute_tool>"#;
        let calls = extract_universal_tool_calls(stringified);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].function.name, "read_file");
        assert_eq!(calls[0].function.arguments, r#"{"path":"README.md"}"#);
    }
}
