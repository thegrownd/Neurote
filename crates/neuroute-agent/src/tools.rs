use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use neuroute_core::chat::{FunctionDefinition, ToolCall, ToolDefinition};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use crate::sandbox::WorkspaceSandbox;

const MAX_READ_BYTES: usize = 64 * 1024;
const MAX_READ_LINES: usize = 500;
const MAX_WRITE_BYTES: usize = 512 * 1024;
const MAX_LIST_ENTRIES: usize = 200;
const MAX_SEARCH_MATCHES: usize = 100;
const MAX_SEARCH_FILE_BYTES: u64 = 512 * 1024;
const MAX_COMMAND_OUTPUT_BYTES: usize = 32 * 1024;
const MAX_COMMAND_TIMEOUT_SECS: u64 = 300;
const IGNORED_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".next",
    "dist",
    ".venv",
    "appdata",
    ".ssh",
    ".aws",
    ".gnupg",
    "io.neuroute.desktop",
];

fn is_ignored_dir_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    IGNORED_DIRS.contains(&lower.as_str())
}

/// Risk category of a requested local tool invocation used to drive approval prompts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolRiskLevel {
    /// Safe read-only inspection inside the workspace.
    ReadOnly,
    /// Read-only access targeting a credential/secret file (`.env`, `*.key`, etc.).
    SensitiveRead,
    /// Creates or modifies files inside the workspace.
    WriteFile,
    /// Executes a shell/PowerShell command on the local machine.
    RunCommand,
}

impl ToolRiskLevel {
    /// Returns `true` when the operation mutates files/system or accesses sensitive secrets.
    #[must_use]
    pub const fn requires_confirmation_in_auto_read_only(self) -> bool {
        !matches!(self, Self::ReadOnly)
    }
}

/// Human-readable preview of a tool call presented before approval & execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolPreview {
    pub tool_name: String,
    pub target: String,
    pub summary: String,
    pub details: Option<String>,
    pub risk: ToolRiskLevel,
}

/// Structured outcome of executing a local tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolExecutionResult {
    pub output: String,
    pub is_error: bool,
}

impl ToolExecutionResult {
    fn ok(output: String) -> Self {
        Self {
            output,
            is_error: false,
        }
    }

    fn err(message: String) -> Self {
        Self {
            output: format!("ERROR: {message}"),
            is_error: true,
        }
    }
}

/// Returns the OpenAI-compatible JSON Schema definitions for all built-in local agent tools.
#[must_use]
pub fn default_tool_definitions() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            tool_type: "function".to_owned(),
            function: FunctionDefinition {
                name: "read_file".to_owned(),
                description: Some(
                    "Read a UTF-8 text file inside the workspace with optional 1-based line range."
                        .to_owned(),
                ),
                parameters: Some(json!({
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Relative path to the file inside the workspace."
                        },
                        "start_line": {
                            "type": "integer",
                            "minimum": 1,
                            "description": "Optional 1-based starting line number (inclusive)."
                        },
                        "end_line": {
                            "type": "integer",
                            "minimum": 1,
                            "description": "Optional 1-based ending line number (inclusive)."
                        }
                    },
                    "required": ["path"]
                })),
            },
        },
        ToolDefinition {
            tool_type: "function".to_owned(),
            function: FunctionDefinition {
                name: "write_file".to_owned(),
                description: Some(
                    "Create a new file or overwrite an existing file inside the workspace."
                        .to_owned(),
                ),
                parameters: Some(json!({
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Relative path to create or overwrite inside the workspace."
                        },
                        "content": {
                            "type": "string",
                            "description": "Full UTF-8 text content to write to the file."
                        }
                    },
                    "required": ["path", "content"]
                })),
            },
        },
        ToolDefinition {
            tool_type: "function".to_owned(),
            function: FunctionDefinition {
                name: "edit_file".to_owned(),
                description: Some(
                    "Replace an exact text block inside an existing workspace file.".to_owned(),
                ),
                parameters: Some(json!({
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Relative path to the existing file inside the workspace."
                        },
                        "target": {
                            "type": "string",
                            "description": "Exact existing text block to locate and replace."
                        },
                        "replacement": {
                            "type": "string",
                            "description": "Replacement text block."
                        },
                        "replace_all": {
                            "type": "boolean",
                            "description": "When true, replaces all occurrences; otherwise fails if ambiguous."
                        }
                    },
                    "required": ["path", "target", "replacement"]
                })),
            },
        },
        ToolDefinition {
            tool_type: "function".to_owned(),
            function: FunctionDefinition {
                name: "list_dir".to_owned(),
                description: Some(
                    "List files and subdirectories inside the workspace (skips .git, target, node_modules)."
                        .to_owned(),
                ),
                parameters: Some(json!({
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Optional relative directory path (defaults to workspace root '.')."
                        },
                        "recursive": {
                            "type": "boolean",
                            "description": "Whether to traverse subdirectories recursively (default false)."
                        },
                        "max_depth": {
                            "type": "integer",
                            "minimum": 1,
                            "maximum": 5,
                            "description": "Maximum recursion depth when recursive is true (default 2)."
                        }
                    }
                })),
            },
        },
        ToolDefinition {
            tool_type: "function".to_owned(),
            function: FunctionDefinition {
                name: "search_files".to_owned(),
                description: Some(
                    "Search text or code across UTF-8 files inside the workspace.".to_owned(),
                ),
                parameters: Some(json!({
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Text substring to search for."
                        },
                        "path": {
                            "type": "string",
                            "description": "Optional subdirectory to search (defaults to '.')."
                        },
                        "case_sensitive": {
                            "type": "boolean",
                            "description": "Whether matching is case-sensitive (default false)."
                        },
                        "extension": {
                            "type": "string",
                            "description": "Optional file extension filter without leading dot (e.g. 'rs', 'ts')."
                        }
                    },
                    "required": ["query"]
                })),
            },
        },
        ToolDefinition {
            tool_type: "function".to_owned(),
            function: FunctionDefinition {
                name: "run_command".to_owned(),
                description: Some(
                    "Run a terminal command (PowerShell on Windows, sh on Linux/macOS) in the workspace directory with a timeout."
                        .to_owned(),
                ),
                parameters: Some(json!({
                    "type": "object",
                    "properties": {
                        "command": {
                            "type": "string",
                            "description": "Shell command line to execute."
                        },
                        "timeout_secs": {
                            "type": "integer",
                            "minimum": 1,
                            "maximum": 300,
                            "description": "Optional command timeout in seconds (default 30, max 300)."
                        }
                    },
                    "required": ["command"]
                })),
            },
        },
        ToolDefinition {
            tool_type: "function".to_owned(),
            function: FunctionDefinition {
                name: "system_info".to_owned(),
                description: Some(
                    "Get safe read-only information about the local computer (OS, CPU architecture, shell, active workspace folder, and available standard user folders)."
                        .to_owned(),
                ),
                parameters: Some(json!({
                    "type": "object",
                    "properties": {}
                })),
            },
        },
    ]
}

#[derive(Debug, Deserialize)]
struct ReadFileArgs {
    path: String,
    #[serde(default)]
    start_line: Option<usize>,
    #[serde(default)]
    end_line: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct WriteFileArgs {
    path: String,
    content: String,
}

#[derive(Debug, Deserialize)]
struct EditFileArgs {
    path: String,
    target: String,
    replacement: String,
    #[serde(default)]
    replace_all: bool,
}

#[derive(Debug, Deserialize, Default)]
struct ListDirArgs {
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    recursive: bool,
    #[serde(default)]
    max_depth: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct SearchFilesArgs {
    query: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    case_sensitive: bool,
    #[serde(default)]
    extension: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RunCommandArgs {
    command: String,
    #[serde(default)]
    timeout_secs: Option<u64>,
}

fn parse_args<T: for<'de> Deserialize<'de>>(raw: &str) -> Result<T, String> {
    let trimmed = raw.trim();
    let json_text = if trimmed.is_empty() { "{}" } else { trimmed };
    serde_json::from_str::<T>(json_text)
        .map_err(|err| format!("Argumen JSON tool tidak valid: {err}"))
}

/// Inspects a tool call, validates its arguments and sandbox target, and constructs a preview
/// suitable for human-in-the-loop `[y/N]` confirmation.
///
/// # Errors
/// Returns an error string when tool name, arguments, or sandbox path validation fails.
pub fn inspect_tool_call(
    sandbox: &WorkspaceSandbox,
    call: &ToolCall,
) -> Result<ToolPreview, String> {
    match call.function.name.as_str() {
        "read_file" => {
            let args: ReadFileArgs = parse_args(&call.function.arguments)?;
            let resolved = sandbox
                .resolve_existing(&args.path)
                .map_err(|e| e.to_string())?;
            let rel = sandbox.relative_display(&resolved);
            let sensitive = WorkspaceSandbox::is_sensitive_path(&resolved);
            let risk = if sensitive {
                ToolRiskLevel::SensitiveRead
            } else {
                ToolRiskLevel::ReadOnly
            };
            let range_hint = match (args.start_line, args.end_line) {
                (Some(s), Some(e)) => format!(" (baris {s}-{e})"),
                (Some(s), None) => format!(" (mulai baris {s})"),
                (None, Some(e)) => format!(" (sampai baris {e})"),
                (None, None) => String::new(),
            };
            Ok(ToolPreview {
                tool_name: "read_file".to_owned(),
                target: rel.clone(),
                summary: if sensitive {
                    format!("Membaca file sensitif '{rel}'{range_hint}")
                } else {
                    format!("Membaca file '{rel}'{range_hint}")
                },
                details: None,
                risk,
            })
        }
        "list_dir" => {
            let args: ListDirArgs = parse_args(&call.function.arguments)?;
            let target_arg = args.path.as_deref().unwrap_or(".");
            let resolved = sandbox
                .resolve_existing(target_arg)
                .map_err(|e| e.to_string())?;
            let rel = sandbox.relative_display(&resolved);
            Ok(ToolPreview {
                tool_name: "list_dir".to_owned(),
                target: rel.clone(),
                summary: format!(
                    "Melihat isi folder '{rel}'{}",
                    if args.recursive { " (rekursif)" } else { "" }
                ),
                details: None,
                risk: ToolRiskLevel::ReadOnly,
            })
        }
        "search_files" => {
            let args: SearchFilesArgs = parse_args(&call.function.arguments)?;
            let target_arg = args.path.as_deref().unwrap_or(".");
            let resolved = sandbox
                .resolve_existing(target_arg)
                .map_err(|e| e.to_string())?;
            let rel = sandbox.relative_display(&resolved);
            Ok(ToolPreview {
                tool_name: "search_files".to_owned(),
                target: rel.clone(),
                summary: format!("Mencari '{}' di folder '{rel}'", args.query),
                details: None,
                risk: ToolRiskLevel::ReadOnly,
            })
        }
        "write_file" => {
            let args: WriteFileArgs = parse_args(&call.function.arguments)?;
            let resolved = sandbox
                .resolve_for_write(&args.path)
                .map_err(|e| e.to_string())?;
            let rel = sandbox.relative_display(&resolved);
            let action = if resolved.exists() {
                "Menimpa file"
            } else {
                "Membuat file baru"
            };
            let line_count = args.content.lines().count();
            let byte_len = args.content.len();
            let snippet = truncate_preview(&args.content, 240);
            Ok(ToolPreview {
                tool_name: "write_file".to_owned(),
                target: rel.clone(),
                summary: format!("{action} '{rel}' ({byte_len} byte, {line_count} baris)"),
                details: Some(snippet),
                risk: ToolRiskLevel::WriteFile,
            })
        }
        "edit_file" => {
            let args: EditFileArgs = parse_args(&call.function.arguments)?;
            let resolved = sandbox
                .resolve_existing(&args.path)
                .map_err(|e| e.to_string())?;
            let rel = sandbox.relative_display(&resolved);
            let details = format!(
                "- {}\n+ {}",
                truncate_preview(&args.target, 160),
                truncate_preview(&args.replacement, 160)
            );
            Ok(ToolPreview {
                tool_name: "edit_file".to_owned(),
                target: rel.clone(),
                summary: format!("Mengedit file '{rel}'"),
                details: Some(details),
                risk: ToolRiskLevel::WriteFile,
            })
        }
        "run_command" => {
            let args: RunCommandArgs = parse_args(&call.function.arguments)?;
            let cmd_trimmed = args.command.trim();
            if cmd_trimmed.is_empty() {
                return Err("Perintah 'command' tidak boleh kosong.".to_owned());
            }
            let timeout = args
                .timeout_secs
                .unwrap_or(30)
                .min(MAX_COMMAND_TIMEOUT_SECS);
            Ok(ToolPreview {
                tool_name: "run_command".to_owned(),
                target: sandbox.display_root().to_owned(),
                summary: format!("Menjalankan perintah terminal (timeout {timeout}s)"),
                details: Some(cmd_trimmed.to_owned()),
                risk: ToolRiskLevel::RunCommand,
            })
        }
        "system_info" => Ok(ToolPreview {
            tool_name: "system_info".to_owned(),
            target: sandbox.display_root().to_owned(),
            summary: "Membaca informasi sistem lokal & folder kerja aktif".to_owned(),
            details: None,
            risk: ToolRiskLevel::ReadOnly,
        }),
        other => Err(format!("Tool '{other}' tidak dikenal.")),
    }
}

/// Executes an approved tool call inside `sandbox`.
pub async fn execute_tool_call(
    sandbox: &WorkspaceSandbox,
    call: &ToolCall,
    default_timeout_secs: u64,
) -> ToolExecutionResult {
    match call.function.name.as_str() {
        "read_file" => execute_read_file(sandbox, &call.function.arguments),
        "write_file" => execute_write_file(sandbox, &call.function.arguments),
        "edit_file" => execute_edit_file(sandbox, &call.function.arguments),
        "list_dir" => execute_list_dir(sandbox, &call.function.arguments),
        "search_files" => execute_search_files(sandbox, &call.function.arguments),
        "run_command" => {
            execute_run_command(sandbox, &call.function.arguments, default_timeout_secs).await
        }
        "system_info" => execute_system_info(sandbox),
        other => ToolExecutionResult::err(format!("Tool '{other}' tidak tersedia.")),
    }
}

fn execute_read_file(sandbox: &WorkspaceSandbox, raw_args: &str) -> ToolExecutionResult {
    let args: ReadFileArgs = match parse_args(raw_args) {
        Ok(a) => a,
        Err(e) => return ToolExecutionResult::err(e),
    };
    let resolved = match sandbox.resolve_existing(&args.path) {
        Ok(p) => p,
        Err(e) => return ToolExecutionResult::err(e.to_string()),
    };
    if !resolved.is_file() {
        return ToolExecutionResult::err(format!(
            "'{}' bukan file reguler.",
            sandbox.relative_display(&resolved)
        ));
    }

    let bytes = match fs::read(&resolved) {
        Ok(b) => b,
        Err(err) => return ToolExecutionResult::err(format!("Gagal membaca file: {err}")),
    };

    // Detect binary files early (null bytes in initial chunk).
    if bytes.iter().take(4096).any(|&b| b == 0) {
        return ToolExecutionResult::err(format!(
            "File '{}' terdeteksi sebagai file biner dan tidak dapat dibaca sebagai teks.",
            sandbox.relative_display(&resolved)
        ));
    }

    let content = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(_) => {
            return ToolExecutionResult::err(format!(
                "File '{}' bukan teks UTF-8 yang valid.",
                sandbox.relative_display(&resolved)
            ));
        }
    };

    let all_lines: Vec<&str> = content.lines().collect();
    let total_lines = all_lines.len();
    let start = args.start_line.unwrap_or(1).max(1);
    let requested_end = args.end_line.unwrap_or(total_lines).max(start);
    let effective_end = requested_end
        .min(total_lines)
        .min(start.saturating_add(MAX_READ_LINES - 1));

    let mut out = String::new();
    let mut truncated_bytes = false;
    let mut last_rendered = start.saturating_sub(1);

    if start <= total_lines {
        for (idx, line) in all_lines
            .iter()
            .enumerate()
            .skip(start - 1)
            .take(effective_end.saturating_sub(start - 1))
        {
            let formatted = format!("{}: {line}\n", idx + 1);
            if out.len() + formatted.len() > MAX_READ_BYTES {
                truncated_bytes = true;
                break;
            }
            out.push_str(&formatted);
            last_rendered = idx + 1;
        }
    }

    let header = format!(
        "File: {} (total {} baris, menampilkan {}-{}{})\n",
        sandbox.relative_display(&resolved),
        total_lines,
        if total_lines == 0 { 0 } else { start },
        last_rendered,
        if truncated_bytes || effective_end < total_lines {
            ", terpotong — gunakan start_line/end_line untuk lanjut"
        } else {
            ""
        }
    );

    ToolExecutionResult::ok(format!("{header}{out}"))
}

fn execute_write_file(sandbox: &WorkspaceSandbox, raw_args: &str) -> ToolExecutionResult {
    let args: WriteFileArgs = match parse_args(raw_args) {
        Ok(a) => a,
        Err(e) => return ToolExecutionResult::err(e),
    };
    if args.content.len() > MAX_WRITE_BYTES {
        return ToolExecutionResult::err(format!(
            "Ukuran konten ({} byte) melebihi batas maksimum {} byte.",
            args.content.len(),
            MAX_WRITE_BYTES
        ));
    }

    let resolved = match sandbox.resolve_for_write(&args.path) {
        Ok(p) => p,
        Err(e) => return ToolExecutionResult::err(e.to_string()),
    };

    if let Some(parent) = resolved.parent() {
        if let Err(err) = fs::create_dir_all(parent) {
            return ToolExecutionResult::err(format!("Gagal membuat direktori induk: {err}"));
        }
    }

    if let Err(err) = fs::write(&resolved, args.content.as_bytes()) {
        return ToolExecutionResult::err(format!("Gagal menulis file: {err}"));
    }

    ToolExecutionResult::ok(format!(
        "Berhasil menulis '{}' ({} byte, {} baris).",
        sandbox.relative_display(&resolved),
        args.content.len(),
        args.content.lines().count()
    ))
}

fn execute_edit_file(sandbox: &WorkspaceSandbox, raw_args: &str) -> ToolExecutionResult {
    let args: EditFileArgs = match parse_args(raw_args) {
        Ok(a) => a,
        Err(e) => return ToolExecutionResult::err(e),
    };
    if args.target.is_empty() {
        return ToolExecutionResult::err("Field 'target' tidak boleh kosong.".to_owned());
    }

    let resolved = match sandbox.resolve_existing(&args.path) {
        Ok(p) => p,
        Err(e) => return ToolExecutionResult::err(e.to_string()),
    };
    if !resolved.is_file() {
        return ToolExecutionResult::err(format!(
            "'{}' bukan file reguler.",
            sandbox.relative_display(&resolved)
        ));
    }

    let original = match fs::read_to_string(&resolved) {
        Ok(s) => s,
        Err(err) => return ToolExecutionResult::err(format!("Gagal membaca file: {err}")),
    };

    let occurrences = original.matches(&args.target).count();
    if occurrences == 0 {
        return ToolExecutionResult::err(format!(
            "Teks target tidak ditemukan di '{}'. Baca ulang file terlebih dahulu untuk memastikan kecocokan eksak.",
            sandbox.relative_display(&resolved)
        ));
    }
    if occurrences > 1 && !args.replace_all {
        return ToolExecutionResult::err(format!(
            "Teks target ditemukan {occurrences} kali di '{}'. Sertakan konteks lebih spesifik atau set replace_all=true.",
            sandbox.relative_display(&resolved)
        ));
    }

    let updated = if args.replace_all {
        original.replace(&args.target, &args.replacement)
    } else {
        original.replacen(&args.target, &args.replacement, 1)
    };

    if updated.len() > MAX_WRITE_BYTES {
        return ToolExecutionResult::err(format!(
            "Hasil edit ({} byte) melebihi batas maksimum {} byte.",
            updated.len(),
            MAX_WRITE_BYTES
        ));
    }

    if let Err(err) = fs::write(&resolved, updated.as_bytes()) {
        return ToolExecutionResult::err(format!("Gagal menyimpan hasil edit: {err}"));
    }

    ToolExecutionResult::ok(format!(
        "Berhasil mengedit '{}' ({occurrences} penggantian diterapkan).",
        sandbox.relative_display(&resolved)
    ))
}

fn execute_list_dir(sandbox: &WorkspaceSandbox, raw_args: &str) -> ToolExecutionResult {
    let args: ListDirArgs = match parse_args(raw_args) {
        Ok(a) => a,
        Err(e) => return ToolExecutionResult::err(e),
    };
    let target_arg = args.path.as_deref().unwrap_or(".");
    let resolved = match sandbox.resolve_existing(target_arg) {
        Ok(p) => p,
        Err(e) => return ToolExecutionResult::err(e.to_string()),
    };
    if !resolved.is_dir() {
        return ToolExecutionResult::err(format!(
            "'{}' bukan sebuah direktori.",
            sandbox.relative_display(&resolved)
        ));
    }

    let max_depth = if args.recursive {
        args.max_depth.unwrap_or(2).clamp(1, 5)
    } else {
        1
    };

    let mut entries = Vec::new();
    let mut truncated = false;
    collect_dir_entries(
        sandbox,
        &resolved,
        1,
        max_depth,
        &mut entries,
        &mut truncated,
    );

    if entries.is_empty() {
        return ToolExecutionResult::ok(format!(
            "Direktori '{}' kosong.",
            sandbox.relative_display(&resolved)
        ));
    }

    let mut out = format!("Isi direktori '{}':\n", sandbox.relative_display(&resolved));
    for line in &entries {
        out.push_str(line);
        out.push('\n');
    }
    if truncated {
        out.push_str(&format!(
            "... (dibatasi hingga {MAX_LIST_ENTRIES} entri; persempit parameter path)\n"
        ));
    }
    ToolExecutionResult::ok(out)
}

fn collect_dir_entries(
    sandbox: &WorkspaceSandbox,
    dir: &Path,
    depth: usize,
    max_depth: usize,
    out: &mut Vec<String>,
    truncated: &mut bool,
) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<_> = read_dir.flatten().collect();
    items.sort_by_key(|entry| entry.file_name());

    for entry in items {
        if out.len() >= MAX_LIST_ENTRIES {
            *truncated = true;
            return;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        // Skip symlinks pointing outside workspace to avoid leaking external directory listings.
        if file_type.is_symlink() {
            let Ok(canon) = fs::canonicalize(&path) else {
                continue;
            };
            if !canon.starts_with(sandbox.root()) {
                continue;
            }
        }

        let is_dir = file_type.is_dir();
        if is_dir && is_ignored_dir_name(&name) {
            continue;
        }

        let rel = sandbox.relative_display(&path);
        if is_dir {
            out.push(format!("[DIR]  {rel}/"));
            if depth < max_depth {
                collect_dir_entries(sandbox, &path, depth + 1, max_depth, out, truncated);
            }
        } else {
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            out.push(format!("[FILE] {rel} ({size} B)"));
        }
    }
}

fn execute_search_files(sandbox: &WorkspaceSandbox, raw_args: &str) -> ToolExecutionResult {
    let args: SearchFilesArgs = match parse_args(raw_args) {
        Ok(a) => a,
        Err(e) => return ToolExecutionResult::err(e),
    };
    if args.query.trim().is_empty() {
        return ToolExecutionResult::err("Parameter 'query' tidak boleh kosong.".to_owned());
    }
    let target_arg = args.path.as_deref().unwrap_or(".");
    let resolved = match sandbox.resolve_existing(target_arg) {
        Ok(p) => p,
        Err(e) => return ToolExecutionResult::err(e.to_string()),
    };

    let needle = if args.case_sensitive {
        args.query.clone()
    } else {
        args.query.to_ascii_lowercase()
    };
    let ext_filter = args
        .extension
        .as_deref()
        .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let mut matches = Vec::new();
    let mut truncated = false;
    search_recursive(
        sandbox,
        &resolved,
        &needle,
        args.case_sensitive,
        ext_filter.as_deref(),
        0,
        &mut matches,
        &mut truncated,
    );

    if matches.is_empty() {
        return ToolExecutionResult::ok(format!(
            "Tidak ditemukan kecocokan untuk '{}' di '{}'.",
            args.query,
            sandbox.relative_display(&resolved)
        ));
    }

    let mut out = format!(
        "Hasil pencarian '{}' ({} kecocokan{}):\n",
        args.query,
        matches.len(),
        if truncated { ", dibatasi" } else { "" }
    );
    for line in matches {
        out.push_str(&line);
        out.push('\n');
    }
    ToolExecutionResult::ok(out)
}

#[allow(clippy::too_many_arguments)]
fn search_recursive(
    sandbox: &WorkspaceSandbox,
    path: &Path,
    needle: &str,
    case_sensitive: bool,
    ext_filter: Option<&str>,
    depth: usize,
    out: &mut Vec<String>,
    truncated: &mut bool,
) {
    if depth > 8 || out.len() >= MAX_SEARCH_MATCHES {
        if out.len() >= MAX_SEARCH_MATCHES {
            *truncated = true;
        }
        return;
    }

    if path.is_file() {
        search_single_file(
            sandbox,
            path,
            needle,
            case_sensitive,
            ext_filter,
            out,
            truncated,
        );
        return;
    }

    let Ok(read_dir) = fs::read_dir(path) else {
        return;
    };
    let mut items: Vec<_> = read_dir.flatten().collect();
    items.sort_by_key(|entry| entry.file_name());

    for entry in items {
        if out.len() >= MAX_SEARCH_MATCHES {
            *truncated = true;
            return;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let child = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if ft.is_dir() {
            if is_ignored_dir_name(&name) {
                continue;
            }
            search_recursive(
                sandbox,
                &child,
                needle,
                case_sensitive,
                ext_filter,
                depth + 1,
                out,
                truncated,
            );
        } else if ft.is_file() {
            search_single_file(
                sandbox,
                &child,
                needle,
                case_sensitive,
                ext_filter,
                out,
                truncated,
            );
        }
    }
}

fn search_single_file(
    sandbox: &WorkspaceSandbox,
    file_path: &Path,
    needle: &str,
    case_sensitive: bool,
    ext_filter: Option<&str>,
    out: &mut Vec<String>,
    truncated: &mut bool,
) {
    // Never scrape sensitive secret files automatically during broad workspace search.
    if WorkspaceSandbox::is_sensitive_path(file_path) {
        return;
    }
    if let Some(ext) = ext_filter {
        let actual = file_path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        if actual.as_deref() != Some(ext) {
            return;
        }
    }
    if fs::metadata(file_path)
        .map(|m| m.len() > MAX_SEARCH_FILE_BYTES)
        .unwrap_or(true)
    {
        return;
    }
    let Ok(text) = fs::read_to_string(file_path) else {
        return;
    };

    let rel = sandbox.relative_display(file_path);
    for (idx, line) in text.lines().enumerate() {
        let matched = if case_sensitive {
            line.contains(needle)
        } else {
            line.to_ascii_lowercase().contains(needle)
        };
        if matched {
            if out.len() >= MAX_SEARCH_MATCHES {
                *truncated = true;
                return;
            }
            out.push(format!(
                "{rel}:{}: {}",
                idx + 1,
                truncate_preview(line.trim(), 180)
            ));
        }
    }
}

async fn execute_run_command(
    sandbox: &WorkspaceSandbox,
    raw_args: &str,
    default_timeout_secs: u64,
) -> ToolExecutionResult {
    let args: RunCommandArgs = match parse_args(raw_args) {
        Ok(a) => a,
        Err(e) => return ToolExecutionResult::err(e),
    };
    let cmd_str = args.command.trim();
    if cmd_str.is_empty() {
        return ToolExecutionResult::err("Perintah 'command' tidak boleh kosong.".to_owned());
    }

    let timeout_secs = args
        .timeout_secs
        .unwrap_or(default_timeout_secs)
        .clamp(1, MAX_COMMAND_TIMEOUT_SECS);

    let mut command = build_shell_command(cmd_str, sandbox.root());
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(err) => {
            return ToolExecutionResult::err(format!("Gagal menjalankan shell command: {err}"));
        }
    };

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_task = tokio::spawn(async move {
        match stdout_pipe {
            Some(pipe) => read_bounded_stream(pipe, MAX_COMMAND_OUTPUT_BYTES).await,
            None => (String::new(), false),
        }
    });
    let stderr_task = tokio::spawn(async move {
        match stderr_pipe {
            Some(pipe) => read_bounded_stream(pipe, MAX_COMMAND_OUTPUT_BYTES).await,
            None => (String::new(), false),
        }
    });

    let wait_outcome = tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait()).await;
    match wait_outcome {
        Ok(Ok(status)) => {
            let (stdout_text, stdout_trunc) = stdout_task.await.unwrap_or_default();
            let (stderr_text, stderr_trunc) = stderr_task.await.unwrap_or_default();
            let code = status.code().unwrap_or(-1);
            let mut result = format!("exit_code: {code}\n");
            if !stdout_text.is_empty() {
                result.push_str("--- stdout ---\n");
                result.push_str(&stdout_text);
                if stdout_trunc {
                    result.push_str("\n[stdout terpotong pada batas 32 KB]");
                }
                result.push('\n');
            }
            if !stderr_text.is_empty() {
                result.push_str("--- stderr ---\n");
                result.push_str(&stderr_text);
                if stderr_trunc {
                    result.push_str("\n[stderr terpotong pada batas 32 KB]");
                }
                result.push('\n');
            }
            ToolExecutionResult {
                output: result,
                is_error: !status.success(),
            }
        }
        Ok(Err(err)) => ToolExecutionResult::err(format!("Error menunggu proses selesai: {err}")),
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            ToolExecutionResult::err(format!(
                "Perintah dihentikan paksa karena melebihi timeout {timeout_secs} detik."
            ))
        }
    }
}

fn execute_system_info(sandbox: &WorkspaceSandbox) -> ToolExecutionResult {
    let os = std::env::consts::OS;
    let family = std::env::consts::FAMILY;
    let arch = std::env::consts::ARCH;
    let shell = if cfg!(target_os = "windows") {
        "powershell.exe (Windows PowerShell)"
    } else {
        "sh (POSIX shell)"
    };
    let cpu_threads = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(1);

    let mut out = format!(
        "Sistem Lokal (NEUROUTE Local Agent Aktif):\n\
         - OS: {os} ({family}, arsitektur {arch})\n\
         - CPU Logical Threads: {cpu_threads}\n\
         - Shell Terminal: {shell}\n\
         - Folder Kerja Aktif (Workspace): {}\n",
        sandbox.display_root()
    );

    if let Ok(entries) = fs::read_dir(sandbox.root()) {
        let count = entries.flatten().take(100).count();
        out.push_str(&format!("- Entri di root folder kerja: {count} item\n"));
    }

    ToolExecutionResult::ok(out)
}

fn build_shell_command(cmd_str: &str, working_dir: &Path) -> Command {
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", cmd_str]);
        cmd.current_dir(working_dir);
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(target_os = "windows"))]
    {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", cmd_str]);
        cmd.current_dir(working_dir);
        cmd
    }
}

async fn read_bounded_stream<R: AsyncRead + Unpin>(
    mut reader: R,
    max_bytes: usize,
) -> (String, bool) {
    let mut collected = Vec::new();
    let mut truncated = false;
    let mut chunk = [0u8; 4096];

    loop {
        match reader.read(&mut chunk).await {
            Ok(0) => break,
            Ok(n) => {
                if collected.len() < max_bytes {
                    let remaining = max_bytes - collected.len();
                    let take = n.min(remaining);
                    collected.extend_from_slice(&chunk[..take]);
                    if n > remaining {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
            Err(_) => break,
        }
    }

    (String::from_utf8_lossy(&collected).into_owned(), truncated)
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (count, ch) in text.chars().enumerate() {
        if count >= max_chars {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

/// Validates that a JSON value can be safely formatted for tool response logging.
#[allow(dead_code)]
fn _ensure_value_used(_: &Value) {}
