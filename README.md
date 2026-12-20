# NEUROUTE

**Intelligent AI Model Router & Gateway**  
*One API. Multiple AI providers. Intelligent routing.*

NEUROUTE is an open-source, self-hosted AI infrastructure platform written in Rust (Modular Monolith) with PostgreSQL and a React + TypeScript admin dashboard, licensed under Apache-2.0.

## Current Milestone: Phase 3 — Intelligent Routing & Failover (`v0.3.0`)

- **Rust Cargo Workspace (10 members)**: `apps/server`, `neuroute-core`, `neuroute-config`, `neuroute-observability`, `neuroute-storage`, `neuroute-providers`, `neuroute-load-balancer`, `neuroute-router`, `neuroute-failover`, `neuroute-gateway` (strict dependency boundaries per `NR-SRS-001 §3.5`)
- **Intelligent Routing Engine (`AC-016`–`AC-020`)**: Deterministic 10-step candidate filtering across 8 strategies (`direct`, `priority`, `lowest_cost`, `lowest_latency`, `weighted`, `round_robin`, `availability_first`, `capability_match`), strict capability check (`Unknown` ≠ `Supported`), zero silent model substitution, and prompt/secret-free `request_routing_decisions` tracing
- **Failover, Safe Retry & Circuit Breaker (`AC-021`–`AC-022`)**: 9 canonical failure classes, exponential backoff safe retry (blocks unsafe retries on tool-calling timeouts without `Idempotency-Key`), per-provider `Closed`/`Open`/`Half-open` circuit breaker, concurrency backpressure, EWMA latency tracking, and `failover_events` logging
- **Provider Integration & Security (`AC-009`–`AC-015`)**: OpenAI, Anthropic, Google Gemini, OpenAI-compatible adapters with incremental SSE streaming, AES-256-GCM AEAD credential encryption with key rotation, and strict SSRF protection
- **Public & Admin APIs**:
  - Public: `POST /v1/chat/completions` (optional headers: `x-neuroute-policy`, `x-neuroute-allow-fallback`, `idempotency-key`), `GET /v1/models`, `GET /health`, `GET /ready`
  - Admin: `/api/admin/providers*` (+ `/test`), `/api/admin/models*`, `GET/POST/PATCH /api/admin/routing-policies*`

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
