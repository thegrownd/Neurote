# NEUROUTE

**Intelligent AI Model Router & Gateway**  
*One API. Multiple AI providers. Intelligent routing.*

NEUROUTE is an open-source, self-hosted AI infrastructure platform written in Rust (Modular Monolith) with PostgreSQL and a React + TypeScript admin dashboard, licensed under Apache-2.0.

## Current Milestone: Phase 4 — Security & Management (`v0.4.0`)

- **Rust Cargo Workspace (12 members)**: `apps/server`, `neuroute-core`, `neuroute-config`, `neuroute-observability`, `neuroute-storage`, `neuroute-providers`, `neuroute-load-balancer`, `neuroute-router`, `neuroute-failover`, `neuroute-auth`, `neuroute-usage`, `neuroute-gateway` (strict dependency boundaries per `NR-SRS-001 §3.5`)
- **Security, Virtual API Keys & RBAC (`AC-023`–`AC-026`, `AC-029`)**: Cryptographically random hash-only Virtual API keys (`nrk_*`, shown once, revoke/expire/scopes), backend RBAC across 5 canonical roles (`system_admin`, `org_admin`, `developer`, `viewer`, `anonymous_api_client`) with strict cross-organization isolation, Argon2id user sessions (`HttpOnly`/`SameSite`/CSRF), per-key & login rate limiting, and redacted `audit_logs`
- **Honest Usage & Historical Cost Accounting (`AC-027`–`AC-028`)**: Exact `Decimal` cost calculation with immutable historical `model_pricing` (`effective_from`/`effective_until`), canonical `cost_status` (`provider_reported`, `calculated_from_provider_usage`, `estimated`, `unavailable`), honest `usage_status` (`complete`, `partial`, `missing` — never fabricates tokens), non-blocking pass-through SSE tracking, and JSON/CSV export
- **Intelligent Routing & Failover (`AC-016`–`AC-022`)**: Deterministic 10-step filtering across 8 strategies, strict capabilities (`Unknown` ≠ `Supported`), zero silent model substitution, 9 failure classes, safe retry with backoff, and per-provider circuit breakers
- **Provider Integration (`AC-009`–`AC-015`)**: OpenAI, Anthropic, Google Gemini, OpenAI-compatible adapters with incremental SSE streaming, AES-256-GCM AEAD credential encryption with key rotation, and strict SSRF protection
- **Public, Auth & Admin APIs**:
  - Public: `POST /v1/chat/completions`, `GET /v1/models`, `GET /health`, `GET /ready`
  - Auth: `POST /api/auth/login`, `POST /api/auth/logout`, `GET /api/auth/me`
  - Admin: `/api/admin/providers*` (+ `/test`), `/api/admin/models*`, `/api/admin/routing-policies*`, `/api/admin/api-keys*`, `GET /api/admin/usage` (`json`/`csv`), `GET /api/admin/audit-logs`, `/api/admin/organizations*`, `/api/admin/projects*`, `/api/admin/users*`

## Quick Start (Docker Compose)

```bash
docker compose up -d --build
curl http://127.0.0.1:8080/health
curl http://127.0.0.1:8080/ready
curl http://127.0.0.1:8080/v1/models
```

## Quality & Test Suite

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --lib --bins
```

With PostgreSQL running (`docker compose up -d postgres`):

```bash
DATABASE_URL=postgresql://neuroute:neuroute_dev_password@127.0.0.1:5432/neuroute NEUROUTE_REQUIRE_DB_TESTS=1 cargo test --workspace --tests -- --nocapture
```

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
