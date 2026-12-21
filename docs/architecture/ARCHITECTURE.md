# NEUROUTE Architecture (`v0.8.0`)

**NEUROUTE** (*Intelligent AI Model Router & Gateway*) is built as a **Modular Monolith** inside a single Rust Cargo Workspace (`NR-SRS-001 §3`, `Manajemen Proyek BAB IV`), combining low-overhead async HTTP routing with strict compile-time module boundaries.

---

## 1. System Architecture & Request Pipeline

```mermaid
flowchart TD
    Client["Client Application (Virtual API Key)"] -->|"HTTP + x-request-id + traceparent"| GW["neuroute-gateway (Axum HTTP, /v1/*, /api/*, /health, /ready, /metrics)"]
    GW --> Auth["neuroute-auth (Virtual API Key Hash, RBAC, Sessions/CSRF, Rate Limit)"]
    Auth --> Router["neuroute-router (Deterministic 10-Step Policy & Candidate Filtering)"]
    Router --> LB["neuroute-load-balancer (RR / Weighted / Least-Conn / Latency / Concurrency)"]
    LB --> Fail["neuroute-failover (9 Failure Classes, Safe Retry, Exponential Backoff, Circuit Breaker)"]
    Fail --> Prov["neuroute-providers (OpenAI, Anthropic, Gemini, OpenAI-Compatible + AEAD + SSRF)"]
    Prov -->|"JSON or Incremental SSE Pass-Through"| GW
    Fail -.->|"Non-blocking Async Recording"| Usage["neuroute-usage (Honest Token & Historical Pricing Cost Accounting)"]

    PG[("PostgreSQL 16 (SQLx + Versioned Migrations)")] -.-> Storage["neuroute-storage"]
    Storage -.-> Auth
    Storage -.-> Prov
    Storage -.-> Fail
    Storage -.-> Usage

    Obs["neuroute-observability (Redacted Logs, Prometheus Metrics, OpenTelemetry OTLP)"] -.-> GW
    Obs -.-> Fail
    Obs -.-> Usage

    Dash["apps/dashboard (React 19 + TS + Tailwind + shadcn/ui)"] -->|"Same-Origin Cookie + X-CSRF-Token"| GW
```

---

## 2. Cargo Workspace Layout (12 Rust Members + Dashboard)

| Component | Path | Primary Responsibility |
| :--- | :--- | :--- |
| **Server Binary** | `apps/server` | Composition root: loads config, initializes tracing/OTel & Prometheus, seeds optional bootstrap admin, runs migrations, binds Axum listener, orchestrates graceful shutdown |
| **Admin Dashboard** | `apps/dashboard` | React + TypeScript + Vite + Tailwind + shadcn/ui + TanStack Query + Recharts + Zod admin interface served behind unprivileged Nginx reverse proxy |
| **`neuroute-core`** | `crates/neuroute-core` | Pure domain entities, service/repository/observability traits, 11 canonical error codes, and standard error envelope (`zero HTTP/DB/Prometheus/OTel deps`) |
| **`neuroute-config`** | `crates/neuroute-config` | Precedence-based config (`Defaults < YAML/TOML < Env Vars`) with fail-fast startup validation and secret redaction |
| **`neuroute-observability`** | `crates/neuroute-observability` | Structured logging (`tracing`), linear-time secret/prompt redaction, instance-scoped `PrometheusMetrics` registry, W3C `traceparent` extraction, and optional OpenTelemetry OTLP HTTP/Rustls exporter |
| **`neuroute-storage`** | `crates/neuroute-storage` | PostgreSQL (SQLx + pure Rustls) repository implementations and embedded forward-recovery SQL migrations |
| **`neuroute-providers`** | `crates/neuroute-providers` | Provider adapter trait + P0 adapters (OpenAI, Anthropic, Gemini, OpenAI-compatible), AES-256-GCM AEAD credential encryption with keyring rotation, and strict SSRF URL/DNS/redirect validation |
| **`neuroute-load-balancer`** | `crates/neuroute-load-balancer` | Round Robin, Weighted, Least Connections, Latency tracker (EWMA), and per-provider concurrency leases |
| **`neuroute-router`** | `crates/neuroute-router` | Deterministic 10-step candidate filtering across 8 strategies (`Direct`, `Priority`, `LowestCost`, `LowestLatency`, `Weighted`, `RoundRobin`, `AvailabilityFirst`, `CapabilityMatch`), strict capability checks (`Unknown ≠ Supported`), zero silent model substitution, prompt-free routing decision trace |
| **`neuroute-failover`** | `crates/neuroute-failover` | 9 canonical failure classes, safe retry with bounded exponential backoff (blocks unsafe retries of tool-calling requests lacking idempotency), per-provider circuit breaker (`Closed`/`Open`/`HalfOpen`), and zero-buffering pass-through SSE tracking |
| **`neuroute-auth`** | `crates/neuroute-auth` | Hash-only Virtual API keys (`nrk_*`), Argon2id password hashing, 5-role backend RBAC with strict cross-org isolation, `HttpOnly`/`SameSite`/CSRF session management, per-key & login rate limiters, redacted `audit_logs` |
| **`neuroute-usage`** | `crates/neuroute-usage` | Honest token accounting (`complete`/`partial`/`missing`), immutable historical `model_pricing` lookup, canonical `cost_status` tagging, and JSON/CSV export |
| **`neuroute-gateway`** | `crates/neuroute-gateway` | Axum HTTP endpoints (`/health`, `/ready`, `/metrics`, `/v1/*`, `/api/auth/*`, `/api/admin/*`), correlation ID + metrics + W3C trace middleware, SSE streaming response builder, and `ShutdownCoordinator` |

---

## 3. Enforced Dependency Boundaries (`NR-SRS-001 §3.5`)

1. **`neuroute-core` has zero framework dependencies**: No `axum`, `hyper`, `reqwest`, `sqlx`, `prometheus`, `opentelemetry`, or `tokio`.
2. **Domain logic depends only on traits**: `neuroute-router`, `neuroute-failover`, `neuroute-auth`, `neuroute-usage`, and `neuroute-load-balancer` never depend on `sqlx`, `reqwest`, or concrete storage/metrics crates.
3. **Gateway never makes routing decisions**: `neuroute-gateway` delegates exclusively to `neuroute-core` service traits (`ChatGatewayService`, `AuthGatewayService`, etc.).
4. **Non-blocking SSE streaming**: `TrackedLeasedChunkStream` passes SSE frames incrementally without buffering and dispatches usage persistence asynchronously on stream completion, error, or cancellation.
5. **Zero circular dependencies & no global mutable business state**: All registries (`PrometheusMetrics`, `CircuitBreakerRegistry`, `LoadBalancer`, `RateLimiter`, `ShutdownCoordinator`) are constructed explicitly in `apps/server` and injected via `Arc`.

---

## 4. Graceful Shutdown Lifecycle (`FR-DEPLOY-004`, `NFR-REL-003`)

```mermaid
sequenceDiagram
    participant OS as SIGINT / SIGTERM
    participant Coord as ShutdownCoordinator
    participant Ready as GET /ready
    participant HTTP as Axum Server
    participant SSE as Active SSE Streams
    participant OTel as OTel TracerProvider
    participant DB as PostgreSQL Pool

    OS->>Coord: Shutdown signal received
    Coord->>Ready: begin_drain() -> returns 503 status="draining"
    Coord->>HTTP: Stop accepting new TCP connections
    Note over HTTP,SSE: In-flight HTTP & short SSE streams finish naturally
    Coord->>SSE: After NEUROUTE_SHUTDOWN_STREAM_GRACE_SECS, signal_streams_stop()
    SSE-->>SSE: Emit canonical shutdown error event & close cleanly
    HTTP-->>Coord: Server exits (bounded by NEUROUTE_SHUTDOWN_TIMEOUT_SECS)
    Coord->>OTel: Flush & shutdown OTLP span processor
    Coord->>DB: Close PgPool connections cleanly
```

---

## 5. PostgreSQL Schema Overview (`migrations/`)

All primary keys use `UUID` and timestamps use UTC `TIMESTAMPTZ`:

| Migration | Tables & Purpose |
| :--- | :--- |
| `0001_init_core_identity.sql` | `users`, `organizations`, `organization_members`, `projects`, `api_keys` (seeded with default org/project) |
| `0002_init_providers_and_models.sql` | `providers`, `provider_credentials` (AEAD `ciphertext`, `nonce`, `key_version`), `models`, `model_pricing` (`effective_from`/`effective_until`) |
| `0003_init_routing_policies.sql` | `routing_policies`, `routing_policy_rules` |
| `0004_init_requests_usage_health_audit.sql` | `request_records` (metadata-only, zero prompts), `usage_records` (append-oriented), `provider_health_events`, `audit_logs`, baseline indexes |
| `0005_routing_traces_and_failover_events.sql` | `request_routing_decisions` (prompt/secret-free), `failover_events` |
| `0006_sessions_and_security_indexes.sql` | `sessions` (token hash + CSRF token + expiration/revocation) and security indexes |
