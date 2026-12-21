# NEUROUTE `v1.0.0` Acceptance Criteria Traceability Matrix (`AC-001` – `AC-054`)

Full verification traceability from `NR-SRS-001 §10` & `§17` to shipped `v1.0.0` implementation and automated verification evidence (`AC-045`).

| AC ID | Phase | Criteria (`NR-SRS-001 §10`) | Primary Implementation | Automated Verification Evidence | Status |
| :---: | :---: | :--- | :--- | :--- | :---: |
| **AC-001** | P1 `v0.1.0` | Server starts with valid config & fails fast on invalid config | `crates/neuroute-config`, `apps/server` | `neuroute-config` unit tests (7/7) | Verified |
| **AC-002** | P1 `v0.1.0` | `GET /health` & `GET /ready` distinct semantics | `crates/neuroute-gateway/src/handlers.rs` | `neuroute-gateway` unit tests + `observability_and_failure.rs` | Verified |
| **AC-003** | P1 `v0.1.0` | Migrations run cleanly on empty PostgreSQL DB | `migrations/0001..0006_*.sql`, `neuroute-storage` | `migrations_integration.rs` (empty DB + idempotent re-run) | Verified |
| **AC-004** | P1 `v0.1.0` | `/ready` checks live PostgreSQL connectivity | `crates/neuroute-storage/src/lib.rs` | `migrations_integration.rs`, `observability_and_failure.rs` | Verified |
| **AC-005** | P1 `v0.1.0` | Structured logging with `request_id` & redaction | `crates/neuroute-observability` | `neuroute-observability` unit tests (6/6) | Verified |
| **AC-006** | P1 `v0.1.0` | Docker multi-stage build & Compose stack runs | `Dockerfile`, `docker-compose.yml` | Docker Compose `v1.0.0` full-stack smoke test | Verified |
| **AC-007** | P1 `v0.1.0` | CI pipeline (`fmt`, `clippy`, `test`, `audit`, Docker) | `.github/workflows/ci.yml` | Full local CI parity execution | Verified |
| **AC-008** | P1 `v0.1.0` | Strict crate dependency boundaries (`SRS §3.5`) | 12-member Cargo Workspace | `cargo tree` boundary audit | Verified |
| **AC-009** | P2 `v0.2.0` | OpenAI adapter contract tests pass | `crates/neuroute-providers/src/adapters/openai.rs` | `openai_contract.rs` (5/5) | Verified |
| **AC-010** | P2 `v0.2.0` | Anthropic adapter contract tests pass | `crates/neuroute-providers/src/adapters/anthropic.rs` | `anthropic_contract.rs` (4/4) | Verified |
| **AC-011** | P2 `v0.2.0` | Google Gemini adapter contract tests pass | `crates/neuroute-providers/src/adapters/gemini.rs` | `gemini_contract.rs` (4/4) | Verified |
| **AC-012** | P2 `v0.2.0` | AEAD encrypted provider credentials (`NEUROUTE_MASTER_KEY_FILE`) | `crates/neuroute-providers/src/crypto.rs` | `crypto` unit tests (3/3), `end_to_end_phase2.rs`, `security_threat_model.rs` | Verified |
| **AC-013** | P2 `v0.2.0` | Provider connection test & health event recording | `POST /api/admin/providers/{id}/test` | `end_to_end_phase2.rs`, contract tests | Verified |
| **AC-014** | P2 `v0.2.0` | Model Registry + strict capabilities + immutable pricing | `crates/neuroute-storage/src/models.rs` | `providers_models_integration.rs`, `end_to_end_phase2.rs` | Verified |
| **AC-015** | P2 `v0.2.0` | `/v1/chat/completions` JSON & incremental SSE streaming | `crates/neuroute-gateway/src/v1.rs` | `end_to_end_phase2.rs`, `api_compatibility.rs`, `k6` `streaming_load.js` | Verified |
| **AC-016** | P3 `v0.3.0` | Deterministic routing across all 8 strategies | `crates/neuroute-router/src/engine.rs` | `neuroute-router` unit tests (5/5), `end_to_end_phase3.rs` | Verified |
| **AC-017** | P3 `v0.3.0` | Strict capability filtering (`Unknown ≠ Supported`) | `crates/neuroute-core/src/chat.rs`, `neuroute-router` | `neuroute-core` & `neuroute-router` unit tests | Verified |
| **AC-018** | P3 `v0.3.0` | Routing Policy CRUD & versioning | `/api/admin/routing-policies*`, `neuroute-storage` | `routing_storage_integration.rs`, `end_to_end_phase3.rs` | Verified |
| **AC-019** | P3 `v0.3.0` | Prompt/secret-free routing decision trace persisted | `migrations/0005_*`, `neuroute-failover` | `neuroute-router` tests, `end_to_end_phase3.rs` | Verified |
| **AC-020** | P3 `v0.3.0` | Zero silent model substitution (explicit fallback only) | `crates/neuroute-router/src/engine.rs` | `neuroute-router` tests, `end_to_end_phase3.rs` | Verified |
| **AC-021** | P3 `v0.3.0` | Failover engine & per-provider circuit breaker | `crates/neuroute-failover/src/circuit_breaker.rs` | `neuroute-failover` unit tests (3/3), `end_to_end_phase3.rs` | Verified |
| **AC-022** | P3 `v0.3.0` | Safe retry (blocks duplicate tool-calling without idempotency) | `crates/neuroute-failover/src/retry.rs` | `neuroute-failover` unit tests, `end_to_end_phase3.rs` | Verified |
| **AC-023** | P4 `v0.4.0` | Hash-only Virtual API keys (`nrk_*`, shown once) | `crates/neuroute-auth`, `POST/GET/DELETE /api/admin/api-keys` | `neuroute-auth` unit tests (5/5), `end_to_end_phase4.rs` | Verified |
| **AC-024** | P4 `v0.4.0` | AuthN/AuthZ enforcement (revocation, expiry, scopes) | `crates/neuroute-gateway/src/auth.rs`, `neuroute-auth` | `end_to_end_phase4.rs`, `security_threat_model.rs` | Verified |
| **AC-025** | P4 `v0.4.0` | 5-role backend RBAC & cross-organization isolation | `crates/neuroute-auth/src/rbac.rs`, `admin.rs` | `neuroute-auth` tests, `end_to_end_phase4.rs`, `security_threat_model.rs` | Verified |
| **AC-026** | P4 `v0.4.0` | Per-key & login rate limiting (`429` + `Retry-After`) | `crates/neuroute-auth/src/rate_limit.rs` | `neuroute-auth` tests, `end_to_end_phase4.rs`, `security_threat_model.rs` | Verified |
| **AC-027** | P4 `v0.4.0` | Honest usage recording (`complete`/`partial`/`missing`) | `crates/neuroute-usage/src/calculator.rs` | `neuroute-usage` unit tests (4/4), `end_to_end_phase4.rs` | Verified |
| **AC-028** | P4 `v0.4.0` | Historical pricing cost calculation & CSV/JSON export | `crates/neuroute-usage`, `GET /api/admin/usage` | `neuroute-usage` tests, `security_usage_storage_integration.rs`, `end_to_end_phase4.rs` | Verified |
| **AC-029** | P4 `v0.4.0` | Redacted `audit_logs` on all admin mutations | `crates/neuroute-auth/src/audit.rs`, `admin.rs` | `neuroute-auth` tests, `end_to_end_phase4.rs`, `security_threat_model.rs` | Verified |
| **AC-030** | P5 `v0.5.0` | Secure Dashboard login (`HttpOnly`/`Secure`/`SameSite`/CSRF) | `apps/dashboard/src/lib/api.ts`, `LoginPage.tsx` | `api.test.ts` (4/4), Docker Compose proxy smoke test | Verified |
| **AC-031** | P5 `v0.5.0` | Providers UI (CRUD + test connection, zero secret leak) | `apps/dashboard/src/pages/ProvidersPage.tsx` | Typecheck/lint/build + live API integration | Verified |
| **AC-032** | P5 `v0.5.0` | Models & Historical Pricing UI | `apps/dashboard/src/pages/ModelsPage.tsx` | Typecheck/lint/build + `active_pricing` storage join | Verified |
| **AC-033** | P5 `v0.5.0` | Routing Policies UI | `apps/dashboard/src/pages/RoutingPoliciesPage.tsx` | Typecheck/lint/build + Zod validation | Verified |
| **AC-034** | P5 `v0.5.0` | Virtual API Keys UI (one-time reveal & revoke) | `apps/dashboard/src/pages/ApiKeysPage.tsx` | Typecheck/lint/build + live `/api/admin/api-keys` | Verified |
| **AC-035** | P5 `v0.5.0` | Usage Analytics (Recharts + CSV) & Request/Audit Logs UI | `UsagePage.tsx`, `LogsPage.tsx` | Typecheck/lint/build + `end_to_end_phase4.rs` | Verified |
| **AC-036** | P5 `v0.5.0` | Monitoring UI & backend RBAC enforcement | `MonitoringPage.tsx`, `GET /api/admin/monitoring` | Typecheck/lint/test/build + `end_to_end_phase4.rs` | Verified |
| **AC-037** | P6 `v0.8.0` | Integration & failure test suite passes | `apps/server/tests/*`, `crates/*/tests/*` | All Rust unit, contract & live PostgreSQL integration tests | Verified |
| **AC-038** | P6 `v0.8.0` | Load tests & honest benchmarks documented | `benches/*`, `benchmarks/k6/*`, `BENCHMARK_REPORT.md` | Criterion + live `grafana/k6` runs documented with CPU/RAM/Rust specs | Verified |
| **AC-039** | P6 `v0.8.0` | Security review & 10-category threat model tested | `security_threat_model.rs`, `docs/security/SECURITY.md` | `security_threat_model.rs` (all 10 SRS §14.4 threats) | Verified |
| **AC-040** | P6 `v0.8.0` | PostgreSQL backup & restore scripts tested | `scripts/backup-postgres.*`, `scripts/restore-postgres.*` | Live backup → SHA-256 verify → clean DB restore drill | Verified |
| **AC-041** | P6 `v0.8.0` | Graceful shutdown (HTTP + SSE) tested | `crates/neuroute-gateway/src/shutdown.rs`, `apps/server/src/main.rs` | `graceful_shutdown.rs` + Docker `SIGTERM` (`ExitCode=0`) | Verified |
| **AC-042** | P6 `v0.8.0` | Observability (redacted logs, Prometheus `/metrics`, OTel) | `crates/neuroute-observability`, `handlers::metrics` | `neuroute-observability` tests (6/6), `observability_and_failure.rs` | Verified |
| **AC-043** | P6 `v0.8.0` | Deployment guide & hardened production Docker stack | `deploy/docker/*`, `docs/user-guide/DEPLOYMENT.md` | `docker compose -f deploy/docker/docker-compose.prod.yml config` | Verified |
| **AC-044** | P6 `v0.8.0` | OpenAI API & canonical error envelope compatibility tests | `apps/server/tests/api_compatibility.rs` | `api_compatibility.rs` (JSON + SSE + 11 error codes) | Verified |
| **AC-045** | P7 `v1.0.0` | All P0 requirements complete | Workspace `v1.0.0` | This Traceability Matrix (`AC-001`–`AC-054`) | Verified |
| **AC-046** | P7 `v1.0.0` | All release-blocking bugs & high advisories closed | `zod@^4.6.7`, `openapi.yaml` parity, `413` fix | 0 clippy warnings, 0 ESLint warnings, 0 test failures | Verified |
| **AC-047** | P7 `v1.0.0` | Complete API documentation (`OpenAPI 3.1.0` + Versioning) | `docs/api/openapi.yaml`, `API_REFERENCE.md`, `VERSIONING.md` | OpenAPI YAML validation + `v1_0_0_public_contract_and_openapi_parity` | Verified |
| **AC-048** | P7 `v1.0.0` | Security checklist signed off (`cargo audit`, `npm audit`) | `docs/security/SECURITY.md` | Live `cargo audit` + `npm audit --omit=dev` (0 vulns) + log redaction check | Verified |
| **AC-049** | P7 `v1.0.0` | Migration strategy validated (empty DB + `v0.1.0 → v1.0.0` upgrade) | `migrations/0001..0006_*.sql` | `migrations_integration.rs` (empty DB + live upgrade with data) | Verified |
| **AC-050** | P7 `v1.0.0` | Docker `v1.0.0` deployment verified | `Dockerfile`, `apps/dashboard/Dockerfile`, `deploy/docker/*` | Docker Compose `v1.0.0` build + end-to-end smoke test | Verified |
| **AC-051** | P7 `v1.0.0` | Release artifacts & automation pipeline ready | `scripts/build-release.{ps1,sh}`, `.github/workflows/release.yml` | Verified local `v1.0.0` release bundle + `SHA256SUMS.txt` | Verified |
| **AC-052** | P7 `v1.0.0` | `CHANGELOG.md` and `v1.0.0` Release Notes available | `CHANGELOG.md`, `docs/release/RELEASE_NOTES_v1.0.0.md` | Covers all 8 items in `NR-SRS-001 §16.2` | Verified |
| **AC-053** | P7 `v1.0.0` | Contributors can follow `CONTRIBUTING.md` & PR template | `CONTRIBUTING.md`, `.github/pull_request_template.md` | Aligned with `NR-SRS-001 §18`, `§20`, `§21.1` | Verified |
| **AC-054** | P7 `v1.0.0` | Every compatibility claim backed by automated tests | `api_compatibility.rs`, 4 provider contract test suites | Automated OpenAPI + wire contract parity verification | Verified |
