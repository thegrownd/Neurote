# RFC-001: NEUROUTE Local AI Agent (`crates/neuroute-agent` & `apps/cli`)

- **Status:** Accepted (Post-`v1.0.0` Scope Extension)
- **Date:** 2026-12-21
- **Baseline Reference:** `NR-SRS-001` (`AGENTS.md §1, §3.5, §4, §7`)
- **Affected Modules:** `crates/neuroute-agent` *(new)*, `apps/cli` *(new)*, `crates/neuroute-providers` *(multi-turn parallel tool-calling conformance)*

---

## 1. Context & Motivation

In `NR-SRS-001` (`v1.0.0` baseline), autonomous AI agent execution was explicitly marked **Out of Scope** unless introduced via a formal RFC (`AGENTS.md §1 & §7`). With NEUROUTE's core gateway (`v1.0.0`), soft-code plug-and-play controls (`v1.1.0`), and native Desktop edition (`v1.2.0`) complete, users need a first-party, 100% Rust **Local AI Agent CLI** (`neuroute-cli`) that connects their local workstation to any provider registered in NEUROUTE (including Gemini Free Tier, Groq, DeepSeek, OpenAI, Anthropic, and local Ollama) while preserving NEUROUTE's strict security and architectural invariants.

---

## 2. Architectural Separation & Dependency Boundaries

This RFC introduces a strict two-plane separation so `neuroute-server`, `neuroute-core`, and `neuroute-gateway` remain pure AI Model Router & Gateway components:

1. **Gateway Plane (`apps/server`, `apps/desktop`, `crates/neuroute-gateway`, `crates/neuroute-core`, etc.)**
   - Performs **zero** local filesystem or shell tool execution on behalf of prompts.
   - Continues to expose only the public OpenAI-compatible contract (`POST /v1/chat/completions`, `GET /v1/models`) and Admin/Ops APIs.
   - `neuroute-core` remains 100% free of HTTP clients, database drivers, filesystem I/O, and shell execution (`SRS §3.5`).
2. **Client Agent Plane (`crates/neuroute-agent` & `apps/cli`)**
   - Acts strictly as an **external HTTP API client** of NEUROUTE over `POST /v1/chat/completions` and `GET /v1/models`.
   - Reuses canonical OpenAI-compatible wire structs from `neuroute-core::chat` and secret redaction utilities from `neuroute-observability::redaction`.
   - Never depends on `neuroute-storage`, `neuroute-gateway`, `neuroute-providers`, `neuroute-router`, or `neuroute-auth`.

```text
apps/cli (neuroute-cli)
  └── crates/neuroute-agent (AgentLoop, WorkspaceSandbox, Local Tools, GatewayClient)
        ├── crates/neuroute-core (chat wire types only)
        └── crates/neuroute-observability (redaction utilities only)
              │
              ▼  HTTP/JSON (Authorization: Bearer nrk_..., x-request-id)
        NEUROUTE Gateway (/v1/chat/completions, /v1/models)
```

---

## 3. Security & Safety Contract (Local Workstation Threat Model)

Giving an LLM access to local files and shell commands introduces high-impact risks (arbitrary code execution, secret exfiltration, workspace escape, and infinite token loops). `crates/neuroute-agent` enforces the following mandatory controls:

### 3.1 Human-in-the-Loop Approval Policy
| Mode | Read-Only Tools (`read_file`, `list_dir`, `search_files`) | Sensitive File Read (`.env`, `*.key`, `*.pem`, `master.key`, etc.) | Mutating / Shell Tools (`write_file`, `edit_file`, `run_command`) |
| :--- | :---: | :---: | :---: |
| **`AutoReadOnly`** *(default)* | Auto-approved | **Prompt `[y/N]`** | **Prompt `[y/N]`** |
| **`Ask`** | **Prompt `[y/N]`** | **Prompt `[y/N]`** | **Prompt `[y/N]`** |
| **`AutoAll`** *(explicit opt-in)* | Auto-approved | Auto-approved | Auto-approved *(warning banner shown)* |

- Default answer on interactive prompts is always **No (`N`)**.
- User denials are returned cleanly to the model as a structured tool response (`User denied execution...`) rather than aborting or retrying silently.

### 3.2 Workspace Sandboxing & Path Traversal Defense
- Every filesystem tool resolves paths through `WorkspaceSandbox` anchored at `canonical_root = std::fs::canonicalize(workspace_root)`.
- Relative parent traversal (`../`, `..\`), absolute paths outside `canonical_root`, Windows UNC/verbatim prefix escapes, and symlink/junction escapes are rejected before any file read or write occurs.
- For new files (`write_file`), the nearest existing ancestor is canonicalized and verified to lie within `canonical_root`, and all trailing path segments are validated to contain only `Component::Normal` components.

### 3.3 Bounded Shell Execution & Output Caps
- `run_command` executes exclusively with `current_dir = canonical_root` using `powershell.exe -NoProfile -NonInteractive -Command` on Windows and `sh -c` on Unix.
- Every command enforces a hard timeout (default `30s`, hard upper cap `300s`) with `kill_on_drop(true)`.
- `stdout` and `stderr` are capped to bounded byte buffers (`32 KiB` each) and truncated explicitly with a marker so large outputs cannot exhaust memory or context limits.

### 3.4 Privacy, Secret Redaction & Loop Safeguards (`NFR-PRIV-001`, `FR-MOD-002`, `FR-USAGE-007`)
- **In-Memory Conversation Only:** Agent transcripts are kept in memory for the active session and never persisted to disk by default.
- **No Secret Leaks:** `AgentConfig` redacts `api_key` in `Debug` output (`[REDACTED]`), and transport diagnostics pass through `redact_sensitive_text`.
- **Strict Capability Honesty (`FR-MOD-002`):** NEUROUTE never treats `tool_calling = Unknown` as `Supported`. When a registered model rejects tool calling, `neuroute-agent` surfaces a dedicated `ToolCallingUnsupported` error with clear remediation steps.
- **Honest Usage Accounting (`FR-USAGE-007`):** Token counts are displayed only when reported by upstream providers; missing usage is never fabricated.
- **Runaway Loop Guard:** `AgentLoop` caps consecutive tool iterations at `max_steps` (default `15`).

---

## 4. Provider Conformance Amendment

To ensure multi-turn parallel tool calling works consistently across all P0 providers behind NEUROUTE Gateway:
- `GeminiAdapter` coalesces consecutive `MessageRole::Tool` messages into a single `role: "user"` turn containing multiple `functionResponse` parts and resolves function names from preceding `tool_calls` by `tool_call_id` when `msg.name` is omitted.
- `AnthropicAdapter` coalesces consecutive `MessageRole::Tool` messages into a single `role: "user"` turn containing multiple `tool_result` blocks so `user`/`assistant` alternation remains strictly valid.

---

## 5. Desktop GUI Agent Plane Addendum (`v1.3.0`)

`apps/desktop` (`NEUROUTE Desktop`) acts as a local personal workstation application running exclusively on `127.0.0.1`. Integrating `crates/neuroute-agent` into `apps/desktop/src-tauri` preserves the strict two-plane architecture:

- **Gateway Plane (`apps/server`, `crates/neuroute-core`, `crates/neuroute-gateway`, `crates/neuroute-router`, `crates/neuroute-storage`)** remains 100% free of local filesystem and shell execution.
- **Desktop Client Agent Plane (`apps/desktop/src-tauri/src/desktop_agent.rs`)** exposes localhost-only `/api/desktop/agent/*` endpoints guarded by `HttpOnly` session cookies, `X-CSRF-Token`, and `SystemAdmin` RBAC, communicating with NEUROUTE Gateway exclusively over `POST /v1/chat/completions`.
- **Hard Secret Isolation:** `WorkspaceSandbox` hard-blocks access to NEUROUTE's own local secret files (`master.key`, `local-session.secret`, `pg-local.secret`, `pg-init.pwfile` inside `io.neuroute.desktop`), regardless of the chosen workspace directory or approval mode.
- **Async Human-in-the-Loop UI Approval:** Mutating tools (`write_file`, `edit_file`), shell execution (`run_command`), and sensitive reads pause on a per-call `oneshot` channel and emit an SSE `approval_required` event until the user explicitly clicks **Izinkan** or **Tolak** in Chat AI.

---

## 6. Universal Cloud Skill Protocol (`ToolProtocol::Auto`)

Many free cloud models (e.g., OpenRouter free tiers, newly auto-discovered models with `tool_calling = Unknown`, or text-only models) reject native OpenAI `tools` payloads or are rightly blocked by `neuroute-router` under `FR-MOD-002` (`Unknown != Supported`).

- `crates/neuroute-agent` supports `ToolProtocol::Auto` (default): it attempts native OpenAI function calling first, and when the router or upstream provider signals tool-calling incompatibility, transparently switches the run to **Universal Skill Mode** (`tools: None`, `tool_choice: None` — keeping `FR-MOD-002` 100% intact).
- In Universal Skill Mode, the agent uses a structured `<neuroute_tool>{"name": "...", "arguments": {...}}</neuroute_tool>` prompt-bridge protocol parsed locally by Rust, passing every parsed tool invocation through the **exact same** `WorkspaceSandbox` checks and human-in-the-loop approval flow as native tool calls.

---

## 7. Local-Device Chat History Privacy Boundary (`NFR-PRIV-001`)

- NEUROUTE Gateway, PostgreSQL (`request_records`, `usage_records`), Prometheus metrics, OpenTelemetry traces, and server logs continue to store **zero user prompts or assistant responses** by default (`NFR-PRIV-001`).
- Multi-thread Chat AI persistence in `NEUROUTE Desktop` is stored strictly client-side in `%LOCALAPPDATA%\io.neuroute.desktop\local-chat-history.json` (or user-scoped browser `localStorage` in Web Dashboard mode), bounded in size, atomically written, toggleable, and deletable with one click.
