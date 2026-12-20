---
description: Permanent engineering memory and baseline specification for NEUROUTE (Intelligent AI Model Router & Gateway), distilled from NR-SRS-001, Manajemen Proyek NEUROUTE, and Roadmap Development.
---

# NEUROUTE — Permanent Project Memory & Engineering Baseline

> **Canonical Naming**: Although the local workspace folder is named `Neurote`, the official project name across all specifications is **NEUROUTE**. Always use `neuroute` for crates, binaries, packages, databases, APIs, and `NEUROUTE_*` for environment variables.
>
> **Authoritative Source Documents** (do not delete or alter without explicit user instruction):
> - `Folder data tentang apa itu neurote/SRS.docx` (`NR-SRS-001`, v1.0.0-draft, Baseline Approved)
> - `Folder data tentang apa itu neurote/Manajemen Proyek NEUROUTE.docx` (BAB I–X)
> - `Folder data tentang apa itu neurote/Roadmap Development.docx` (Phases 1–7, `v0.1.0`–`v1.0.0`)

---

## 1. Product Identity & Strict Scope

- **Product**: **Neuroute** — *Intelligent AI Model Router & Gateway* (*"One API. Multiple AI providers. Intelligent routing."*)
- **Category / Model**: Open-Source, Self-Hosted AI Infrastructure (**Apache License 2.0**).
- **Target Platforms**: Linux, Windows, macOS (deployed via Docker, Bare Metal, Kubernetes).
- **Target Users**: Developers, AI Engineers, Startups, Enterprises.
- **Core Purpose**: Expose a single unified, OpenAI-compatible API gateway that connects client applications to multiple AI providers with deterministic policy-based routing, automatic safe failover, load balancing, streaming (SSE), virtual API key security, usage/cost accounting, observability, and an admin dashboard.

### Explicit Out of Scope (v1.0 — Do Not Build Unless Added via RFC)
- AI model training or fine-tuning.
- Model hosting, GPU inference engine, or GPU cloud provisioning.
- Paid model marketplace.
- Autonomous AI agent execution platform or general-purpose workflow automation.
- Permanent storage of user prompts/conversations by default.
- Guaranteeing accuracy or quality of upstream AI provider outputs.

---

## 2. Approved Baseline Tech Stack (`NR-SRS-001 §21`)

| Layer | Approved Technology |
| :--- | :--- |
| **Architecture** | **Modular Monolith** using **Rust Cargo Workspace** (not microservices initially) |
| **Backend Core** | **Rust** (stable via `rustup`), **Tokio** (async runtime), **Axum** (HTTP server), **Hyper**, **Tower** (middleware), **Reqwest** (HTTP client), **Serde**, **Rustls** (TLS) |
| **Database** | **PostgreSQL** (primary), **SQLx** (async SQL), versioned SQL migrations, `UUID` PKs, UTC `TIMESTAMPTZ` |
| **Cache / Coordination** | **Redis** (**optional** for single-instance deployment; used for cache & distributed rate limiting in multi-instance mode) |
| **Frontend Dashboard** | **TypeScript**, **React**, **Vite**, **Tailwind CSS**, **shadcn/ui**, **TanStack Query**, **Recharts**, **Zod** |
| **Observability** | **Tracing** (structured logging), **OpenTelemetry**, **Prometheus**, **Grafana** |
| **Ops & CI/CD** | **Docker**, **Docker Compose**, **Kubernetes** (P2), **GitHub Actions** |
| **Testing & QA** | `cargo test`, `cargo clippy`, `cargo fmt`, `cargo audit`, `criterion`, `proptest`, `k6` (load testing) |
| **API Docs** | Markdown + **OpenAPI** |
| **Optional Tooling** | Python (only for benchmark scripts, test tools, data analysis — never main backend) |

---

## 3. Architecture & Hard Module Boundaries (`SRS §3`)

### Request Execution Pipeline
`Client App (Virtual API Key)` → `HTTP API Gateway (Request ID, Payload Validation)` → `AuthN & AuthZ & Rate Limit` → `Request Normalizer` → `Routing Engine (Deterministic Policy & Candidate Filtering)` → `Load Balancer` → `Failover Engine (Safe Retry / Backoff / Circuit Breaker)` → `Provider Adapter` → `Response Handler (Normalization / SSE Streaming)` → `Async Usage & Cost Processor` → `Client Response`.

### Target Cargo Workspace Layout (`Manajemen Proyek BAB IV` & `SRS §3.4`)
- **Apps**: `apps/server`, `apps/worker`, `apps/dashboard`
- **11 Core Rust Crates** (create incrementally as phases require):
  1. `neuroute-core` — Domain entities, shared contracts, traits, canonical errors.
  2. `neuroute-gateway` — HTTP endpoints (`/v1/*`, `/api/admin/*`, `/health`, `/ready`, `/metrics`), middleware, request/response normalization, SSE pass-through.
  3. `neuroute-router` — Deterministic policy evaluation, candidate filtering, routing decision trace.
  4. `neuroute-providers` — Provider abstraction trait & adapters (**P0**: OpenAI, Anthropic, Google Gemini, OpenAI-compatible; **P1**: Groq, Mistral, DeepSeek, Ollama).
  5. `neuroute-auth` — Virtual API key hashing/scopes/revocation, RBAC, dashboard sessions, login rate limit.
  6. `neuroute-failover` — Failure classification, safe retry, exponential backoff, circuit breaker (`Closed`/`Open`/`Half-open`).
  7. `neuroute-load-balancer` — Round Robin, Weighted, Least Connections, Latency/Health-aware distribution, concurrency limits, backpressure.
  8. `neuroute-usage` — Token recording, historical pricing lookup, cost accuracy status, budgets, CSV/JSON export.
  9. `neuroute-observability` — Structured logging with secret/prompt redaction, Prometheus metrics, OpenTelemetry tracing.
  10. `neuroute-config` — Env vars + YAML/TOML, startup validation, safe defaults, reload/versioning (P1).
  11. `neuroute-storage` — PostgreSQL (SQLx) repository implementations & migrations.
- **Supporting Dirs**: `providers/` (clarify with user in Phase 1/2 whether adapters live as sub-crates here or modules inside `neuroute-providers`), `migrations/`, `deploy/{docker,kubernetes}/`, `docs/{architecture,api,development,security,user-guide}/`, `tests/{integration,compatibility,fixtures}/`, `benchmarks/`, `examples/`, `scripts/`, `.github/`.

### Hard Dependency Rules (`SRS §3.5` — Strictly Enforced)
1. `neuroute-core` MUST NOT depend on any HTTP framework (Axum/Hyper).
2. Domain logic MUST NOT depend directly on database implementations (use traits / dependency inversion).
3. Provider adapters MUST adhere strictly to the provider interface contract.
4. `neuroute-router` MUST NOT contain provider-specific HTTP logic.
5. `neuroute-gateway` MUST NOT make routing decisions itself.
6. `neuroute-usage` MUST NOT block or buffer SSE response streaming unnecessarily.
7. Storage implementation MUST be swappable behind abstractions.
8. **Zero circular dependencies** across crates, and **no unnecessary global mutable state**.

---

## 4. Non-Negotiable Engineering, Safety & Security Invariants

Every PR, design, and code change MUST uphold these invariants:

1. **No Silent Model Substitution (`FR-ROUTE-007`, `§13.4`)**: Never silently switch models for cost/quality/fallback unless explicitly allowed by policy or request config. Model substitution must be traceable; if no valid fallback exists, fail explicitly.
2. **Safe Retry Semantics (`FR-FAIL-004`)**: Never blindly retry requests that may already have been processed upstream and cause side effects (especially tool calling) without idempotency guarantees or explicit policy.
3. **Strict Capabilities (`FR-MOD-002`, `§13.4`)**: Capability states are `Supported`, `Unsupported`, `Unknown`. **`Unknown` MUST NEVER be treated as `Supported`**.
4. **Honest Usage & Cost Accounting (`FR-USAGE-003`, `FR-USAGE-007`)**: If a provider omits usage or SSE disconnects mid-stream, record `missing`/`partial` and never fabricate token numbers. Tag every cost with `cost_status`: `provider_reported`, `calculated_from_provider_usage`, `estimated`, or `unavailable`.
5. **Immutable Historical Pricing (`FR-MOD-004`)**: `model_pricing` uses `effective_from` / `effective_until`. Never overwrite past prices so historical cost reports remain accurate.
6. **Provider Credential Security (`NFR-SEC-002`, `§14.1`)**: Encrypt credentials with **Authenticated Encryption** (`ciphertext`, `nonce`, `key_version`). Master key MUST reside outside PostgreSQL (`NEUROUTE_MASTER_KEY_FILE`) with key rotation support. Restrict decryption strictly to the provider adapter layer; never return credentials in API responses.
7. **Virtual API Key Security (`FR-AUTH-002`, `NFR-SEC-003/004`)**: Cryptographically random generation, store **hash-only** (`key_prefix`, `key_hash`), show raw key **once** upon creation, support revocation, expiration, and scopes.
8. **Privacy by Default & Redaction (`NFR-PRIV-001/002`, `FR-OBS-004`)**: **Do NOT store or log prompts or response bodies by default.** Redact credentials, secrets, and sensitive data across logs, metrics, traces, routing decision traces, and audit logs.
9. **SSRF Protection (`NFR-SEC-009`, `§14.2`)**: Validate all provider `base_url` inputs, restrict internal/private/cloud-metadata IP access, control HTTP redirects, and check DNS resolution per deployment policy. Never blindly trust custom endpoints.
10. **Backend RBAC, Session Security & Audit (`§2.3`, `NFR-SEC-007/010/011`)**: Roles = `System Administrator`, `Organization Administrator`, `Developer`, `Viewer`, `Anonymous API Client`. Enforce authorization & cross-organization isolation strictly in backend (never frontend-only). Dashboard sessions require `HttpOnly`, `Secure`, `SameSite` cookies, CSRF protection, and login rate limiting. Record all admin mutations in `audit_logs` (without secrets).
11. **Streaming & Correlation ID (`FR-API-006/007`)**: Forward SSE incrementally without forced buffering; propagate client cancellations upstream when supported. Attach a unique `request_id` (correlation ID) to every request across logs, routing traces, provider calls, usage records, and errors.
12. **Standard Error Contract (`§8.4`, `§12`)**: Never expose stack traces or internal secrets to clients. Standardized error envelope:
    ```json
    {"error": {"code": "PROVIDER_UNAVAILABLE", "message": "...", "request_id": "req_...", "details": null}}
    ```
    Canonical error codes (11): `INVALID_REQUEST`, `UNAUTHORIZED`, `FORBIDDEN`, `MODEL_NOT_FOUND`, `MODEL_UNAVAILABLE`, `PROVIDER_UNAVAILABLE`, `PROVIDER_TIMEOUT`, `RATE_LIMITED`, `ROUTING_FAILED`, `UPSTREAM_ERROR`, `INTERNAL_ERROR`.
13. **Performance & Honest Benchmarks (`NFR-PERF-001`, `BAB VII`)**: Target gateway overhead **P95 < 20 ms** (excluding upstream provider latency) with zero memory leaks under soak tests. Never claim performance metrics without reproducible benchmarks documenting CPU, RAM, Rust version, concurrency, and method.

---

## 5. API, Routing, Failover & Database Summary

### Public API (`/v1`) & Ops (`SRS §8.2`)
- **P0**: `POST /v1/chat/completions`, `GET /v1/models`, `GET /health` (liveness), `GET /ready` (readiness — distinct semantics from `/health`).
- **P1**: `POST /v1/responses` (only after contract tests pass), `GET /v1/providers` (no secrets), `GET /metrics` (Prometheus).

### Admin API (`/api/admin/*`, `SRS §8.3`)
- Providers: `GET/POST /api/admin/providers`, `GET/PATCH/DELETE /api/admin/providers/{id}`, `POST /api/admin/providers/{id}/test`
- Models: `GET/POST /api/admin/models`, `PATCH /api/admin/models/{id}`
- Routing Policies: `GET/POST /api/admin/routing-policies`, `PATCH /api/admin/routing-policies/{id}`
- API Keys: `GET/POST /api/admin/api-keys`, `DELETE /api/admin/api-keys/{id}`
- Telemetry/Audit: `GET /api/admin/usage`, `GET /api/admin/audit-logs`
- *(Watch-item: Dashboard auth/session & org/project/user CRUD endpoints must be finalized in a lightweight spec before Phase 4–5.)*

### Routing Engine (`SRS §13`) & Failover (`SRS §4.5`)
- **Deterministic Filtering Order**: Validate requested model → retrieve eligible providers → remove disabled → remove unhealthy per health policy → verify required capabilities → verify org/API-key permissions → apply explicit provider restrictions → apply strategy → select candidate → persist routing decision trace (no prompts/secrets).
- **Strategies (8)**: `Direct`, `Priority`, `Lowest Cost`, `Lowest Latency`, `Weighted`, `Round Robin`, `Availability First`, `Capability Match`.
- **Failure Classes (9)**: Auth error, AuthZ error, Rate limit, Provider unavailable, Timeout, Invalid request, Context limit, Network error, Unknown provider error.
- **Provider Health States (5)**: `Healthy`, `Degraded`, `Unavailable`, `Disabled`, `Unknown`.

### PostgreSQL Schema (`SRS §9`)
- **15 Core Tables**: `users`, `organizations`, `organization_members`, `projects`, `providers`, `provider_credentials`, `models`, `model_pricing`, `routing_policies`, `routing_policy_rules`, `api_keys`, `request_records`, `usage_records`, `provider_health_events`, `audit_logs`.
- **14 Advanced Tables (for later phases)**: `sessions`, `roles`, `permissions`, `role_permissions`, `organization_settings`, `project_budgets`, `usage_budgets`, `provider_rate_limits`, `request_routing_decisions`, `failover_events`, `configuration_versions`, `notifications`, `webhook_endpoints`, `webhook_deliveries`.
- **Rules**: Foreign keys + unique constraints (`(organization_id, user_id)`, `(provider_id, model_identifier)`), append-oriented `usage_records`, soft deletion where historical refs exist, transactions for multi-table writes, forward-recovery migration strategy tested on empty DB and version upgrades, 8 baseline indexes (`SRS §9.6`).

### Baseline Environment Variables (`SRS §15.2`)
`NEUROUTE_ENV`, `NEUROUTE_HOST`, `NEUROUTE_PORT`, `DATABASE_URL`, `REDIS_URL`, `NEUROUTE_LOG_LEVEL`, `NEUROUTE_MASTER_KEY_FILE`. Never commit `.env` with real secrets to Git.

---

## 6. Phased Roadmap, Priority Tiers & Acceptance Criteria

Follow strict prioritization: **P0 (MVP)** → **P1 (Advanced)** → **P2 (Enterprise)** to prevent scope creep.

| Phase | Version | Core Scope | Acceptance Criteria |
| :--- | :--- | :--- | :--- |
| **Phase 1 — Foundation** | `v0.1.0` | Repo init, Cargo Workspace, core architecture, config validation, Axum HTTP server (`/health`, `/ready`), PostgreSQL + SQLx migrations, Docker image, CI pipeline | `AC-001` – `AC-008` |
| **Phase 2 — Provider Integration** | `v0.2.0` | Provider trait + OpenAI, Anthropic, Gemini (+ OpenAI-compatible) contract-tested adapters, encrypted credentials, connection test, Model Registry, SSE streaming | `AC-009` – `AC-015` |
| **Phase 3 — Intelligent Routing** | `v0.3.0` | Routing engine (direct, cost, latency, capability, priority), decision trace, explicit fallback, failover engine, safe retry, circuit breaker | `AC-016` – `AC-022` |
| **Phase 4 — Security & Management** | `v0.4.0` | Virtual API keys (hash/revoke/expire), AuthN/AuthZ, RBAC, rate limiting, usage tracking, cost estimation, audit trail | `AC-023` – `AC-029` |
| **Phase 5 — Dashboard** | `v0.5.0` | React + TS Admin UI (login, providers, models, routing policies, API keys, usage analytics, request logs, monitoring) with backend RBAC | `AC-030` – `AC-036` |
| **Phase 6 — Production Readiness** | `v0.8.0` | Integration, failure, security, API compatibility, & `k6`/Criterion load testing, backup & restore, graceful shutdown, OpenTelemetry/Prometheus, full docs | `AC-037` – `AC-044` |
| **Phase 7 — Stable Release** | `v1.0.0` | Feature freeze, all P0 done, API stability, security checklist sign-off, migration verification, release artifacts, changelog, public launch | `AC-045` – `AC-054` |

> **Cross-Phase Implementation Watch-Item**: Credential encryption (`AC-012`) is required in **Phase 2 (`v0.2.0`)**, ahead of Phase 4. Implement authenticated encryption + `NEUROUTE_MASTER_KEY_FILE` loading early (late Phase 1 / early Phase 2).

---

## 7. Governance, Testing & Definition of Done (`SRS §18, §20, §21.1`)

- **Traceability**: Every issue, PR, and test MUST map to SRS IDs (`OBJ-01..10`, `FR-*`, `NFR-*`, `UC-01..15`, `US-001..027`, `AC-001..054`).
- **RFC Requirement**: Any change to **core architecture, database schema, public API contract, security model, or routing behavior** requires a documented specification change or RFC before coding.
- **Branch Strategy**: `main` (stable), `develop` (integration), `feature/*`, `fix/*`, `hotfix/*`, `release/*`. Never merge on failing CI.
- **Minimum CI Pipeline**: `cargo fmt --check`, `cargo clippy`, unit tests, integration tests, provider contract tests, frontend typecheck/lint/build, `cargo audit`, Docker build, migration validation.
- **Definition of Done (`SRS §20`)**: Requirement ID mapped → implemented per architecture boundaries → unit + integration (+ contract if adapter) tests pass → error handling & security review done → zero sensitive data in logs → docs updated → CI green → PR reviewed → Acceptance Criteria verified.
