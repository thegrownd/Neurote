# NEUROUTE `v1.0.0` Release Notes (Stable Release)

- **Version Tag**: `v1.0.0`
- **Release Date**: `2026-12-21`
- **License**: Apache License 2.0
- **Baseline Specification**: `NR-SRS-001` (`AC-001` – `AC-054`, all P0 complete)

---

## 1. Highlights & Changelog Summary

NEUROUTE `v1.0.0` is the first stable open-source, self-hosted release of the **Intelligent AI Model Router & Gateway**:

- **Unified OpenAI-Compatible API (`v1` Stable)**: `POST /v1/chat/completions` (JSON + incremental SSE streaming without forced buffering), `GET /v1/models`, `GET /health`, `GET /ready`, and `GET /metrics` backed by the canonical 11-code error envelope.
- **4 Contract-Tested P0 Provider Adapters**: OpenAI, Anthropic, Google Gemini, and OpenAI-compatible endpoints with AES-256-GCM AEAD credential encryption (`NEUROUTE_MASTER_KEY_FILE` + multi-version keyring rotation) and strict SSRF validation.
- **Deterministic Routing & Safe Failover**: 10-step candidate filtering across 8 strategies (`Direct`, `Priority`, `LowestCost`, `LowestLatency`, `Weighted`, `RoundRobin`, `AvailabilityFirst`, `CapabilityMatch`), strict capability enforcement (`Unknown ≠ Supported`), zero silent model substitution, 9 failure classes, safe retry with tool-calling duplication protection, and per-provider circuit breakers.
- **Enterprise-Grade Security & Honest Accounting**: Hash-only Virtual API keys (`nrk_*`), 5-role backend RBAC with strict cross-organization isolation, Argon2id user sessions (`HttpOnly`/`Secure`/`SameSite`/CSRF), per-key & login rate limits, redacted `audit_logs`, honest token accounting (`complete`/`partial`/`missing`), and immutable historical `model_pricing`.
- **Admin Dashboard (`apps/dashboard`)**: React 19 + TypeScript + Tailwind CSS + shadcn/ui + TanStack Query + Recharts + Zod served via unprivileged Nginx same-origin reverse proxy.
- **Production Operations**: Deep linear-time secret/prompt redaction, Prometheus `GET /metrics`, W3C `traceparent` + optional OpenTelemetry OTLP over Rustls, graceful HTTP & SSE shutdown, verified PostgreSQL backup/restore scripts, hardened production Docker Compose + Prometheus/Grafana stack, and full OpenAPI 3.1.0 + operational documentation.

See [CHANGELOG.md](../../CHANGELOG.md) for the complete milestone history (`v0.1.0` → `v1.0.0`).

---

## 2. Migration Notes (`AC-049`)

- NEUROUTE `v1.0.0` embeds 6 versioned forward-recovery PostgreSQL migrations (`migrations/0001_*.sql` – `0006_*.sql`) creating 18 tables (15 core + `request_routing_decisions`, `failover_events`, `sessions`) and baseline + security indexes.
- Verified automatically on both **empty PostgreSQL 16 databases** and **step-by-step upgrades from `v0.1.0` (`0001`–`0004`) to `v1.0.0` (`0005`–`0006`)** with live pre-existing records preserved 100% intact.
- **Always take a verified PostgreSQL backup (`scripts/backup-postgres.{sh,ps1}`) and back up `NEUROUTE_MASTER_KEY_FILE` separately before upgrading production.**

---

## 3. Compatibility Notes (`AC-044`, `AC-047`, `AC-054`)

- Public API `v1` is frozen under Semantic Versioning (`docs/api/VERSIONING.md`).
- Compatible with standard OpenAI Chat Completions SDK requests (multi-role messages, `temperature`, `top_p`, `max_tokens`, `max_completion_tokens`, `stop`, `tools`, `tool_choice`, `response_format`, `stream: false/true` with `data: [DONE]` framing).
- Verified wire-level parity against `docs/api/openapi.yaml` (`OpenAPI 3.1.0`, `version: 1.0.0`, 25 paths, 11 canonical error codes, 8 explicit `ModelCapabilities` fields).

---

## 4. Verification & Benchmark Results Summary

| Suite / Gate | Measured Result (`v1.0.0`) |
| :--- | :--- |
| Rust Formatting & Clippy | `cargo fmt --all -- --check` (0 diff), `cargo clippy --workspace --all-targets -- -D warnings` (**0 warnings**) |
| Rust Automated Test Suite | **87/87 passed, 0 failed, 0 ignored** (unit, 4 provider contract suites, empty-DB & `v0.1.0 → v1.0.0` upgrade migrations, E2E Phases 2–4, observability/failure, graceful shutdown, 10-category security threat model, OpenAI API & OpenAPI parity) |
| Dashboard Frontend Suite | `typecheck` (0 errors), `eslint --max-warnings=0` (0 warnings), **4/4 Vitest passed**, production Vite build clean |
| Security Dependency Audits | `cargo audit` (**0 compiled vulnerabilities**; 2 uncompiled optional `sqlx` driver advisories verified absent via `cargo tree` and documented in `.cargo/audit.toml`); `npm audit --omit=dev` (**0 vulnerabilities** after upgrading `zod@^4.6.7` for `GHSA-mrhx-c7xc-m3w5`) |
| Static Code Audit | **0 `unsafe` blocks**, **0 `dbg!` macros** in production code; `neuroute-core` free of HTTP/DB/Prometheus/OTel deps |
| Benchmarks (`Intel i5-7200U 2C/4T, 11.9 GB RAM`) | Criterion pure gateway `POST /v1/chat/completions`: **50.6 µs (0.051 ms)**; router (10–50 candidates): **28.5–172.6 µs**; live `k6` 25 VUs: **350.17 req/s, 0.00% errors**, `/health` P95 **2.18 ms**, SSE 15 VUs: **1,839 streams, 0.00% errors**, memory stable **3.99 → 13.34 MiB** ([BENCHMARK_REPORT.md](../../benchmarks/BENCHMARK_REPORT.md)) |
| Backup & Restore Drill | Custom-format dump + SHA-256 verification + lossless restore into fresh PostgreSQL DB verified |
| Docker `v1.0.0` Deployment | `neuroute-server:1.0.0` & `neuroute-dashboard:1.0.0` built & verified end-to-end with `SIGTERM` graceful shutdown (`ExitCode=0`) |

---

## 5. Known Issues & Explicit `v1.0.0` Scope Boundaries

- **P2 Enterprise features** (Kubernetes Helm/manifests `FR-DEPLOY-006`, Redis multi-instance distributed rate limiting, external plugin SDK) and **P1 additional provider adapters** (Groq, Mistral, DeepSeek, Ollama — currently usable via `openai_compatible`) are scheduled for `v1.1+` minor releases.
- Under high concurrency against an uncached PostgreSQL instance on modest 2-core hardware, per-request synchronous DB reads/writes add latency to `/v1/chat/completions` (see `benchmarks/BENCHMARK_REPORT.md §5`); read-through caching and async buffered trace/usage writers are planned for `v1.1.0`.
- Upstream crate maintenance notices (`chrono` `RUSTSEC-2026-0543` and `unsafe-libyaml` `RUSTSEC-2024-0449` via `serde_yaml_ng`) carry zero active security vulnerabilities and are tracked for future minor-version migration.

---

## 6. Upgrade Instructions (from `v0.5.0` / `v0.8.0` to `v1.0.0`)

1. Run a verified backup of PostgreSQL:
   ```bash
   ./scripts/backup-postgres.sh --output-dir ./backups
   ```
2. Verify `NEUROUTE_MASTER_KEY_FILE` is backed up in your external secret manager.
3. Update your image tag to `NEUROUTE_IMAGE_TAG=1.0.0` (or pull `v1.0.0` release binaries from GitHub Releases and verify `SHA256SUMS.txt`).
4. Review new optional environment variables in `.env.example` (`NEUROUTE_METRICS_TOKEN`, `NEUROUTE_OTEL_ENABLED`, `NEUROUTE_SHUTDOWN_STREAM_GRACE_SECS`).
5. Restart services (`docker compose -f deploy/docker/docker-compose.prod.yml up -d --build`) and verify `GET /health` (`version: "1.0.0"`), `GET /ready` (`status: "ready"`), and `GET /metrics`.
