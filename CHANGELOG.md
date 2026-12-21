# Changelog

All notable changes to **NEUROUTE** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html) (`NR-SRS-001 §16`).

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
