# Changelog

All notable changes to **NEUROUTE** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html) (`NR-SRS-001 §16`).

---

## [1.3.0] - 2026-12-21 — Desktop Local AI Agent Skills (Universal Cloud Support) & Persistent Chat History

### Added
- **Built-in Laptop Access Skills directly inside NEUROUTE Desktop Chat AI (`RFC-001 §5`, `apps/desktop/src-tauri/src/desktop_agent.rs`, `PlaygroundPage.tsx`)**:
  - Connected `crates/neuroute-agent` into NEUROUTE Desktop via localhost-only, session + CSRF protected `/api/desktop/agent/*` endpoints with live replayable SSE event streaming.
  - Added 7th safe read-only skill **`system_info`** alongside `list_dir`, `read_file`, `search_files`, `write_file`, `edit_file`, and `run_command` (Windows PowerShell with `CREATE_NO_WINDOW` / POSIX `sh`).
  - Added inline interactive **`Izinkan Aksi Ini` / `Tolak`** approval cards right inside Chat AI, expandable skill execution timelines, 1-click native OS folder picker (**Pilih Folder**) + quick folder shortcuts (`Documents`, `Desktop`, `Downloads`, `Home`), and 3 safety modes (`Baca Otomatis, Tulis/Terminal Tanya`, `Selalu Tanya`, `Otomatis di Folder Kerja`).
  - Added hard security block preventing agent reads/writes of NEUROUTE's own internal cryptographic secret files (`master.key`, `local-session.secret`, `pg-local.secret`, `pg-init.pwfile` inside `io.neuroute.desktop`).
- **Universal Cloud Skill Protocol (`RFC-001 §6`, `crates/neuroute-agent/src/protocol.rs`)**:
  - Introduced `ToolProtocol::Auto`: tries native OpenAI function calling first and automatically falls back to NEUROUTE's structured `<neuroute_tool>` prompt-bridge protocol (`tools: None`) when a free cloud model's `tool_calling` capability is `Unknown` or rejected upstream — preserving strict `FR-MOD-002` compliance while enabling **any** cloud or free AI model (OpenRouter, Gemini Free Tier, Groq, DeepSeek, Ollama) to operate local laptop skills safely.
- **Persistent Multi-Thread Chat AI History (`RFC-001 §7`, `apps/desktop/src-tauri/src/desktop_chats.rs`, `apps/dashboard/src/lib/chat-context.tsx`)**:
  - Lifted active chat & live agent run state into top-level `ChatSessionProvider` above `<Routes>` so switching pages or toggling Mode Sederhana ↔ Mode Pro never drops messages, active tool steps, or pending approvals (with live sidebar status indicators).
  - Added multi-thread conversation management (**`+ Chat Baru`**, auto-titled thread list, switch/delete thread, clear all, privacy toggle) persisted locally in `%LOCALAPPDATA%\io.neuroute.desktop\local-chat-history.json` (Desktop) or user-scoped `localStorage` (Web) — strictly honoring `NFR-PRIV-001` (zero prompts stored in PostgreSQL or gateway logs).

---

## [1.2.3] - 2026-12-21 — Desktop Upgrade Safety, Orphan PostgreSQL Auto-Cleanup & NSIS Hooks

### Fixed
- **Automatic Orphaned `postgres.exe` Cleanup (`apps/desktop/src-tauri/src/postgres.rs`)**: Eliminated `Access is denied (os error 5)` errors during in-place desktop upgrades or abrupt crashes. Before healing an incomplete `pg-runtime` folder or starting PostgreSQL, NEUROUTE now runs `pg_ctl stop -m fast` and cleanly terminates **only** orphaned `postgres.exe` processes whose executable path resides strictly inside `%LOCALAPPDATA%\io.neuroute.desktop\pg-runtime\` (never touching external, system, or Docker PostgreSQL instances), removes stale `postmaster.pid` files, clears read-only flags, and retries directory cleanup (`8 × 250 ms`).
- **NSIS Upgrade & Uninstall Lifecycle Hooks (`apps/desktop/src-tauri/nsis/hooks.nsh`, `tauri.conf.json`)**: Added `NSIS_HOOK_PREINSTALL` and `NSIS_HOOK_PREUNINSTALL` hooks so Windows upgrades and uninstalls stop NEUROUTE's embedded local PostgreSQL cleanly before modifying files.
- **Graceful `RunEvent::Exit` Shutdown (`apps/desktop/src-tauri/src/lib.rs`)**: Switched the Tauri runtime to `builder.build(...).run(...)` so OS/installer termination triggers `engine.shutdown()` cleanly, not only the System Tray *Quit* button.

---

## [1.2.2] - 2026-12-21 — Gemini Active Presets, Honest Upstream Errors & Interactive Model Picker

### Fixed & Improved
- **Updated Google Gemini Presets (`apps/dashboard/src/lib/presets.ts`)**: Replaced retired default presets (`gemini-2.5-flash` / `2.0-flash`) with current active & evergreen Google AI Studio models (`gemini-3.5-flash-lite`, `gemini-flash-latest`, `gemini-3.5-flash`, `gemini-flash-lite-latest`, `gemini-pro-latest`) and updated API key hints for both `AIza...` and `AQ....` keys.
- **Honest Upstream Error Fidelity (`crates/neuroute-providers/src/adapter.rs`, `apps/dashboard/src/lib/friendly-errors.ts`)**:
  - Preserved redacted upstream error details (`360`-char limit) across HTTP `401`, `402`, `403`, `404`, `5xx`, and other error statuses.
  - Mapped HTTP `402 Payment Required` (e.g. DeepSeek *Insufficient Balance*) to `CoreError::Forbidden` so empty account balances report clearly without falsely tripping circuit breakers.
  - Fixed `toFriendlyError()` so upstream `MODEL_NOT_FOUND` (e.g. retired model replacement guidance) displays the actual provider message under *"Model Tidak Tersedia di Penyedia AI"* instead of a misleading *"Model AI Belum Terpasang"*.
- **Interactive Model Picker & Playground Streaming Sync (`SimpleConnectAiPage.tsx`, `PlaygroundPage.tsx`)**: Upgraded **"Cari Model Lain"** to a searchable checklist prioritizing standard chat models over specialty TTS/image previews, added 1-click disable (`×`) on active model chips, and automatically disabled the Streaming SSE toggle in Chat AI when a discovered custom model does not declare `streaming = Supported` (`FR-MOD-002`).

---

## [1.2.1] - 2026-12-21 — NEUROUTE Desktop Boot Self-Healing & Splash Fix

### Fixed
- **Self-Healing Managed Local PostgreSQL (`apps/desktop/src-tauri/src/postgres.rs`)**: Added strict completeness verification (`initdb.exe`, `pg_ctl.exe`, `postgres.exe`, `psql.exe`, `share/postgres.bki`) before calling `postgresql_embedded::setup()`. Incomplete or interrupted `pg-runtime/16.6.0` extractions (and partial empty `pgdata` folders without `PG_VERSION` or `postgresql.conf`) are now cleaned up and re-downloaded automatically instead of failing with `os error 2` — while strictly preserving valid initialized databases.
- **Eliminated Splash Screen WebView2 Race Condition (`apps/desktop/src-tauri/src/lib.rs`, `apps/desktop/splash/index.html`)**: Introduced shared `BootState` synchronized via Tauri IPC (`get_boot_state`, `retry_boot`, `open_boot_folder`) alongside push updates so fast startup errors or completions never freeze the splash screen at 18%. Wired **Coba Lagi** to genuinely re-run the Rust boot pipeline and added a 1-click **Buka Folder Log** button.

---

## [Unreleased] — Local AI Agent CLI (`RFC-001`)

### Added
- **Architecture RFC (`docs/architecture/RFC-001-local-agent.md`)**: Formally extends post-`v1.0.0` scope with a strictly isolated Client Agent Plane (`crates/neuroute-agent` + `apps/cli`) communicating solely over NEUROUTE's public `/v1/*` OpenAI-compatible API.
- **Core Local Agent Engine (`crates/neuroute-agent`)**:
  - `WorkspaceSandbox` enforcing canonical workspace boundaries against path traversal (`../`), external absolute paths, Windows UNC escapes, and symlink escapes, plus sensitive-file detection (`.env`, `master.key`, `*.pem`, `*.key`, etc.).
  - 6 built-in local tools (`read_file`, `write_file`, `edit_file`, `list_dir`, `search_files`, `run_command` with PowerShell/`sh` support, hard timeout, `kill_on_drop`, and bounded 32 KiB output caps).
  - `AgentLoop` & `GatewayClient` (pure Rustls) with `ApprovalMode` (`AutoReadOnly` default, `Ask`, `AutoAll`), `max_steps` loop guard, in-memory-only privacy, redacted `Debug` output, honest upstream token display, and clear `ToolCallingUnsupported` diagnostics.
- **Interactive & Single-Prompt CLI (`apps/cli` → `neuroute-cli`)**: Supports single-prompt execution, interactive REPL (`/help`, `/models`, `/model`, `/approval`, `/workspace`, `/clear`, `/exit`), automatic model discovery from `GET /v1/models`, and interactive `[y/N]` security confirmation prompts.

### Fixed
- **Multi-Turn Parallel Tool Calling (`neuroute-providers`)**: Updated `GeminiAdapter` and `AnthropicAdapter` to coalesce consecutive `MessageRole::Tool` messages into a single `"user"` turn (and resolve Gemini function names from preceding `tool_calls` by `tool_call_id`) with new contract tests.

---

## [1.2.0] - 2026-12-21 — NEUROUTE Desktop & Simple Mode (`RFC-002`)

### Added
- **Native Desktop Application (`apps/desktop`, Tauri v2 + Rust)**:
  - Standalone Windows executable (`neuroute-desktop.exe`) plus native Windows installers (`NEUROUTE_1.2.0_x64-setup.exe` NSIS ~5.86 MiB & `NEUROUTE_1.2.0_x64_en-US.msi` ~8.86 MiB) with custom NEUROUTE neural app icon and System Tray icon.
  - **Zero-Docker Managed Local PostgreSQL (`postgresql_embedded`)**: Automatically sets up and runs a private persistent PostgreSQL 16 instance inside `%LOCALAPPDATA%\io.neuroute.desktop\` with auto-generated 32-byte AEAD master key, automatic free-port selection (`8080`+), in-process `neuroute-gateway` serving bundled Dashboard SPA on the exact same origin (`HttpOnly` cookie + CSRF), and optional switch to External PostgreSQL.
  - **Native Desktop Lifecycle**: Animated native Splash Screen with real-time boot progress, Single-Instance window focus guard, Minimize-to-System-Tray background gateway mode (right-click menu: Open, Copy Gateway `/v1` URL, Open Data Folder, Graceful Quit & Shutdown), optional Windows Autostart, and 1-click Local Personal Mode (`POST /api/desktop/quick-enter`) with toggleable Password Lock.
- **Simple Mode (User Biasa) + Pro Mode Toggle + Dark/Light Theme (`apps/dashboard`)**:
  - **Simple Mode** default in plain, friendly Indonesian with 5 everyday screens: **Beranda** (live status + 1-click gateway URL copy + 3-step checklist), **Chat AI** (clean streaming chat with 1-click Copy & friendly error hints), **Pasang AI** (unified 1-step Provider API key paste + auto-test + automatic model import), **Atur Pintar** (1-click cards: *Paling Hemat*, *Paling Cepat*, *Anti Gangguan*, *Bagi Beban Merata* + drag-free priority order), and **Hubungkan Aplikasi** (1-click key generation & copy-paste guides for Cursor, VS Code Cline/Continue, Open WebUI, Python, JS, `.env`).
  - **1-Click Mode Switch & Theme Switch**: Instant toggle between **Mode Sederhana** and **Mode Pro / Admin**, instant **Tema Gelap / Terang (Dark / Light)** switcher, and plain-Indonesian `toFriendlyError` mapping.

---

## [1.1.0] - 2026-12-21 — Soft-Code & Plug-and-Play App Experience (`RFC-001`)

### Added
- **1-Click App Launcher & Single-Port App Mode**: Added `NEUROUTE.bat` (Windows), `scripts/start-neuroute.ps1`, and `scripts/start-neuroute.sh` to auto-bootstrap local master key / `.env`, wait for readiness, and launch NEUROUTE directly in a browser app window. Added optional `NEUROUTE_DASHBOARD_DIR` support in `neuroute-server` so a single port serves both the React Dashboard SPA (with security headers) and the `/v1/*` + `/api/*` JSON APIs.
- **In-App First-Run Admin Setup & Quick-Start Guide**: Added atomic `GET /api/auth/setup-status` and `POST /api/auth/setup` (PostgreSQL advisory-lock protected, permanently locks once the first admin exists) plus a 4-step interactive Quick-Start Wizard on Monitoring.
- **1-Click Provider Presets & Live Auto-Discover Models**: Added curated 1-click provider presets (OpenAI, Anthropic, Gemini, Groq, DeepSeek, Mistral, OpenRouter, Ollama/Local, Custom) with save-and-test flow, SSRF-safe live `discover_models` across all 4 adapters (`POST /api/admin/providers/{id}/discover-models`), curated model preset catalog, and idempotent batch import (`POST /api/admin/models/batch`).
- **Visual No-Code Routing Policy Builder & Integration Hub**: Replaced raw JSON routing rules with a visual drag/reorder priority, weighted slider, allow/block provider, and explicit fallback chain builder (`VisualRuleBuilder`) plus 1-click routing templates. Upgraded Virtual API Keys with clickable model chips, expiry presets, and ready-to-paste SDK snippets (`.env`, OpenAI JS/TS, Python, cURL, Cursor/Cline/Open WebUI).
- **Built-in Live Chat Playground**: Added session + CSRF protected `POST /api/admin/playground/chat` and `PlaygroundPage` (streaming SSE & JSON, live Execution Inspector, strict `NFR-PRIV-001` zero prompt persistence).
- **Soft-Coded Runtime Settings (Live Hot-Reload), Team/RBAC UI, & Portable Config Bundles**: Added forward-recovery migration `0007_runtime_settings.sql` (`gateway_settings`), `GET/PATCH /api/admin/settings` with live in-process hot-reload across rate limiting, safe retry, circuit breaker, concurrency, and default routing policy (no restart needed), secret-free `GET /api/admin/config/export` & `POST /api/admin/config/import` (with `dry_run`), plus `SettingsPage` and `TeamPage` (Organizations, Projects, Users & RBAC Roles).

---

## [1.0.0] - 2026-12-21 — Stable Release (`AC-045`–`AC-054`)

### Added
- Frozen `v1.0.0` public API contract stability guarantees (`docs/api/VERSIONING.md`) with automated wire/OpenAPI parity tests (`v1_0_0_public_contract_and_openapi_parity`).
- Live PostgreSQL versioned upgrade migration test (`migrations_upgrade_from_v0_1_0_to_v1_0_0_preserves_existing_data`) validating forward-recovery upgrades from `v0.1.0` (`0001`–`0004`) to `v1.0.0` (`0005`–`0006`) with live data preservation.
- Contributor governance (`CONTRIBUTING.md`, `.github/pull_request_template.md`), Provider & Routing Guide (`docs/user-guide/PROVIDERS_AND_ROUTING.md`), Troubleshooting Guide (`docs/user-guide/TROUBLESHOOTING.md`), Full Acceptance Criteria Traceability Matrix (`docs/release/TRACEABILITY_MATRIX.md`), and Release Notes (`docs/release/RELEASE_NOTES_v1.0.0.md`).
- Release packaging scripts (`scripts/build-release.ps1`, `scripts/build-release.sh`) and GitHub Actions Release automation (`.github/workflows/release.yml`).
- Production frontend dependency audit (`npm audit --omit=dev --audit-level=moderate`) added to `.github/workflows/ci.yml`.

### Fixed & Security
- Upgraded `apps/dashboard` dependency `zod` from `3.24.2` to `^4.6.7`, resolving high-severity advisory `GHSA-mrhx-c7xc-m3w5` (`0` production npm vulnerabilities).
- Synchronized `ModelCapabilities` schema fields in `docs/api/openapi.yaml` (`image_input`, `audio_input`, `audio_output`) to match Rust runtime contracts 100%.

---

## [0.8.0] - 2026-12-21 — Production Readiness (`AC-037`–`AC-044`)

### Added
- Deep linear-time secret & prompt redaction (`neuroute-observability::redaction`), instance-scoped Prometheus `GET /metrics` (optional constant-time bearer auth, `MatchedPath` low-cardinality labels), W3C `traceparent` context extraction, and optional OpenTelemetry OTLP HTTP/protobuf tracing over Rustls.
- `ShutdownCoordinator` for graceful shutdown across HTTP and active SSE streams (`GET /ready` → `503 draining`, configurable stream grace window, bounded drain timeout, OpenTelemetry flush, PostgreSQL pool close).
- Comprehensive Phase 6 test suites: `observability_and_failure.rs`, `graceful_shutdown.rs`, `security_threat_model.rs` (all 10 SRS §14.4 threats), and `api_compatibility.rs` (OpenAI SDK wire format + all 11 canonical error codes).
- Criterion benchmarks (`routing_bench`, `gateway_overhead`), `k6` load & SSE streaming scripts (`benchmarks/k6/`), and honest documented benchmark report (`benchmarks/BENCHMARK_REPORT.md`).
- Cross-platform PostgreSQL backup & restore scripts (`scripts/backup-postgres.{sh,ps1}`, `scripts/restore-postgres.{sh,ps1}`), hardened `deploy/docker/docker-compose.prod.yml` with optional Prometheus + Grafana monitoring stack, and full `docs/` documentation including OpenAPI 3.1.0.

### Fixed
- Preserved HTTP `413 Payload Too Large` with canonical NEUROUTE `ErrorEnvelope` when `RequestBodyLimitLayer` rejects oversized JSON payloads.

---

## [0.5.0] - 2026-12-21 — Admin Dashboard (`AC-030`–`AC-036`)

### Added
- React 19 + TypeScript + Vite + Tailwind CSS + shadcn/ui + TanStack Query + Recharts + Zod Admin Dashboard (`apps/dashboard`) served via unprivileged Nginx same-origin reverse proxy.
- Secure cookie-based authentication (`HttpOnly`, `SameSite=Lax`, `Secure` in production) with in-memory `X-CSRF-Token` (zero secrets in `localStorage`) and idempotent bootstrap admin seeding.
- Full management views for Login, Monitoring, Providers (+ live connection test), Models & Historical Pricing, Routing Policies, Virtual API Keys (one-time reveal), Usage & Cost Analytics (Recharts + CSV export), and Request/Audit Logs.

---

## [0.4.0] - 2026-12-20 — Security & Management (`AC-023`–`AC-029`)

### Added
- `neuroute-auth` and `neuroute-usage` crates plus migration `0006_sessions_and_security_indexes.sql`.
- Cryptographically random hash-only Virtual API keys (`nrk_*`, shown once, revoke/expire/scopes), Argon2id password hashing, 5-role backend RBAC with strict cross-organization isolation, per-key & login rate limiting, and redacted `audit_logs`.
- Honest token accounting (`complete`/`partial`/`missing`), immutable historical `model_pricing` lookups, exact `Decimal` cost calculation with canonical `cost_status`, and JSON/CSV usage export.

---

## [0.3.0] - 2026-12-20 — Intelligent Routing & Failover (`AC-016`–`AC-022`)

### Added
- `neuroute-router`, `neuroute-failover`, and `neuroute-load-balancer` crates plus migration `0005_routing_traces_and_failover_events.sql`.
- Deterministic 10-step candidate filtering across 8 strategies (`Direct`, `Priority`, `LowestCost`, `LowestLatency`, `Weighted`, `RoundRobin`, `AvailabilityFirst`, `CapabilityMatch`), strict capability validation (`Unknown ≠ Supported`), zero silent model substitution, and prompt-free routing decision traces.
- 9 canonical failure classes, safe retry with bounded exponential backoff (blocking unsafe retries of tool-calling requests without idempotency), and per-provider circuit breakers (`Closed`/`Open`/`HalfOpen`).

---

## [0.2.0] - 2026-12-20 — Provider Integration (`AC-009`–`AC-015`)

### Added
- `neuroute-providers` crate with P0 contract-tested adapters for OpenAI, Anthropic, Google Gemini, and OpenAI-compatible endpoints, supporting incremental SSE streaming and correlation ID propagation.
- AES-256-GCM AEAD provider credential encryption with multi-version keyring rotation (`NEUROUTE_MASTER_KEY_FILE`).
- Strict SSRF URL, CIDR, DNS resolution, and redirect protection (`SsrfPolicy`).
- Model Registry and public `/v1/models` & `/v1/chat/completions` endpoints.

---

## [0.1.0] - 2026-12-20 — Foundation (`AC-001`–`AC-008`)

### Added
- Rust Cargo Workspace Modular Monolith (`apps/server`, `neuroute-core`, `neuroute-config`, `neuroute-observability`, `neuroute-storage`, `neuroute-gateway`) with strict `SRS §3.5` crate boundaries and `unsafe_code = "forbid"`.
- Validated env + YAML/TOML startup configuration, Axum HTTP server (`/health`, `/ready`, `x-request-id`), PostgreSQL/SQLx initial migrations (`0001`–`0004`, 15 core tables + 8 indexes), multi-stage Docker build, Docker Compose, and GitHub Actions CI.
