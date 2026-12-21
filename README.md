# NEUROUTE

**Intelligent AI Model Router & Gateway**  
*One API. Multiple AI providers. Intelligent routing.*

NEUROUTE is an open-source, self-hosted AI infrastructure platform written in Rust (Modular Monolith) with PostgreSQL and a React + TypeScript Admin Dashboard, licensed under Apache-2.0.

## Latest Release: `v1.1.0` — Soft-Code & Plug-and-Play App Experience

- **1-Click App Launcher & Single-Port Mode**: Double-click `NEUROUTE.bat` (Windows) or run `./scripts/start-neuroute.sh` (Linux/macOS) — automatically prepares local keys/config, launches NEUROUTE, and opens the app window. Optional `NEUROUTE_DASHBOARD_DIR` serves both Dashboard UI and `/v1/*` API on one port (`http://127.0.0.1:8080`).
- **Zero-Hardcode Visual Control Plane**: First-Run Admin Setup in the browser, 1-Click Provider Presets (OpenAI, Anthropic, Gemini, Groq, DeepSeek, Mistral, OpenRouter, Ollama), live SSRF-safe Auto-Discover Models + Curated Catalog Batch Import, Visual No-Code Routing Policy Builder, Visual Virtual API Key Scopes + Copy-Paste SDK Snippets (`.env`, JS/TS, Python, cURL, Cursor/IDE), Built-in Live Chat Playground (streaming SSE + Execution Inspector), Live Hot-Reload Runtime Settings, Team/RBAC UI, and Secret-Free Config Export/Import.
- **Built on Frozen `v1.0.0` Core (`AC-001` – `AC-054`)**:

- **Rust Modular Monolith (12 Workspace Members)**: `apps/server`, `neuroute-core`, `neuroute-config`, `neuroute-observability`, `neuroute-storage`, `neuroute-providers`, `neuroute-load-balancer`, `neuroute-router`, `neuroute-failover`, `neuroute-auth`, `neuroute-usage`, `neuroute-gateway` (strict `NR-SRS-001 §3.5` dependency boundaries, `unsafe_code = "forbid"`)
- **Unified OpenAI-Compatible API (`v1` Frozen Stable)**: `POST /v1/chat/completions` (JSON & incremental SSE streaming), `GET /v1/models`, `GET /health`, `GET /ready`, `GET /metrics` with canonical 11-code error envelope
- **4 Contract-Tested P0 Providers**: OpenAI, Anthropic, Google Gemini, and OpenAI-compatible endpoints with AES-256-GCM AEAD credential encryption (`NEUROUTE_MASTER_KEY_FILE` + multi-version keyring rotation) and strict SSRF protection
- **Deterministic Routing & Safe Failover**: 10-step candidate filtering across 8 strategies, strict capabilities (`Unknown ≠ Supported`), zero silent model substitution, 9 failure classes, safe retry with tool-calling duplication guard, and per-provider circuit breakers
- **Security, Virtual API Keys & Honest Accounting**: Hash-only Virtual API keys (`nrk_*`), 5-role backend RBAC with cross-organization isolation, Argon2id user sessions (`HttpOnly`/`Secure`/`SameSite`/CSRF), rate limiting, redacted `audit_logs`, honest token accounting, and immutable historical `model_pricing`
- **Admin Dashboard (`apps/dashboard`)**: React 19 + TypeScript + Vite + Tailwind CSS + shadcn/ui + TanStack Query + Recharts + Zod behind unprivileged Nginx same-origin reverse proxy (`0` production npm vulnerabilities)
- **Production Operations & Observability**: Deep linear-time secret/prompt redaction, Prometheus `GET /metrics`, W3C `traceparent` + optional OpenTelemetry OTLP over Rustls, graceful HTTP + SSE shutdown, verified PostgreSQL backup/restore scripts, hardened production Compose + Prometheus/Grafana stack, and reproducible Criterion/`k6` benchmarks

## Complete Documentation (`NR-SRS-001 §18.4`)

| Guide | Path |
| :--- | :--- |
| Architecture Overview | [docs/architecture/ARCHITECTURE.md](docs/architecture/ARCHITECTURE.md) |
| API Reference & OpenAPI 3.1.0 | [docs/api/API_REFERENCE.md](docs/api/API_REFERENCE.md) & [docs/api/openapi.yaml](docs/api/openapi.yaml) |
| API Stability & Versioning Policy | [docs/api/VERSIONING.md](docs/api/VERSIONING.md) |
| Providers & Intelligent Routing Guide | [docs/user-guide/PROVIDERS_AND_ROUTING.md](docs/user-guide/PROVIDERS_AND_ROUTING.md) |
| Deployment & Operations Guide | [docs/user-guide/DEPLOYMENT.md](docs/user-guide/DEPLOYMENT.md) |
| PostgreSQL Backup & Restore Runbook | [docs/user-guide/BACKUP_RESTORE.md](docs/user-guide/BACKUP_RESTORE.md) |
| Troubleshooting Guide | [docs/user-guide/TROUBLESHOOTING.md](docs/user-guide/TROUBLESHOOTING.md) |
| Security Architecture & Checklist | [docs/security/SECURITY.md](docs/security/SECURITY.md) |
| Developer Setup & Testing Guide | [docs/development/DEVELOPMENT.md](docs/development/DEVELOPMENT.md) |
| Honest Benchmark Report | [benchmarks/BENCHMARK_REPORT.md](benchmarks/BENCHMARK_REPORT.md) |
| Release Notes & Changelog | [docs/release/RELEASE_NOTES_v1.0.0.md](docs/release/RELEASE_NOTES_v1.0.0.md) & [CHANGELOG.md](CHANGELOG.md) |
| Full Traceability Matrix (`AC-001`–`054`) | [docs/release/TRACEABILITY_MATRIX.md](docs/release/TRACEABILITY_MATRIX.md) |
| Contributing Guide | [CONTRIBUTING.md](CONTRIBUTING.md) |

## Quick Start (1-Click App Launcher or Docker Compose)

**Option 1 — 1-Click Local App Launcher (Recommended):**

```powershell
# Windows: double-click NEUROUTE.bat or run:
.\scripts\start-neuroute.ps1

# Linux / macOS:
./scripts/start-neuroute.sh
```

**Option 2 — Manual Docker Compose:**

```bash
docker compose up -d --build
curl http://127.0.0.1:8080/health
curl http://127.0.0.1:8080/ready
curl http://127.0.0.1:8080/metrics
```

Production stack with optional Prometheus + Grafana (`127.0.0.1:9090`, `127.0.0.1:3001`):

```bash
docker compose -f deploy/docker/docker-compose.prod.yml --profile monitoring up -d --build
```

## Release Packaging & Verification

```bash
# Package local v1.0.0 release artifacts + SHA256SUMS.txt
./scripts/build-release.sh 1.0.0         # Linux / macOS
.\scripts\build-release.ps1 -Version 1.0.0  # Windows PowerShell
```

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
