# NEUROUTE Security Architecture & Review (`v1.0.0`, `AC-039`, `AC-048`)

This document captures NEUROUTE's security controls, threat model (`NR-SRS-001 §14.4`), and production security verification checklist.

---

## 1. Non-Negotiable Security & Privacy Controls

1. **Authenticated Encryption for Provider Credentials (`NFR-SEC-002`, `SRS §14.1`)**:
   - Provider secrets are encrypted using **AES-256-GCM** (`ciphertext`, `nonce`, `key_version`) inside `neuroute-providers::crypto`.
   - Master encryption keys reside strictly outside PostgreSQL (`NEUROUTE_MASTER_KEY_FILE`) and support multi-version keyring files (`v1:<key>`, `v2:<key>`) for zero-downtime key rotation.
   - Plaintext provider credentials are decrypted only inside the provider execution layer and are **never** serialized in API responses, metrics, traces, or audit logs.
2. **Virtual API Key Security (`FR-AUTH-002`, `NFR-SEC-003/004`)**:
   - Keys (`nrk_*`) are generated using OS CSPRNG (`getrandom`), returned **once** upon creation, and persisted exclusively as SHA-256 hashes alongside a non-secret display prefix (`key_prefix`).
   - Supports immediate revocation, expiration (`expires_at`), per-key RPM rate limits, and provider/model/endpoint scope restrictions.
   - In `staging` and `production`, `NEUROUTE_REQUIRE_API_KEY=true` is enforced at startup and cannot be disabled.
3. **SSRF Protection (`NFR-SEC-009`, `SRS §14.2`)**:
   - Every provider `base_url` is validated against `SsrfPolicy`: production forbids cleartext HTTP (`NEUROUTE_SSRF_ALLOW_HTTP=false`), blocks loopback/private/link-local/cloud-metadata IPs (`127.0.0.0/8`, `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `169.254.169.254`, `::1`, `fc00::/7`, `fe80::/10`), checks resolved DNS addresses, and controls HTTP redirects (`reqwest::redirect::Policy::none()`).
4. **Backend RBAC & Cross-Organization Isolation (`NFR-SEC-007`)**:
   - Five canonical roles (`system_admin`, `org_admin`, `developer`, `viewer`, `anonymous_api_client`) are enforced strictly inside backend handlers — never solely in the frontend UI.
   - Organization-scoped resources (`api_keys`, `routing_policies`, `projects`, `usage_records`, `request_records`, `audit_logs`) strictly enforce tenant boundaries (`403 FORBIDDEN` on cross-org access).
5. **Dashboard Session & CSRF Hardening (`NFR-SEC-010/011`)**:
   - Passwords are hashed with **Argon2id**.
   - Browser sessions use `HttpOnly; SameSite=Lax` cookies (plus mandatory `Secure` when `NEUROUTE_ENV=production`).
   - Zero session tokens or secrets are stored in `localStorage` or `sessionStorage`; the per-session `X-CSRF-Token` is kept strictly in JavaScript memory and required on every mutating cookie-authenticated request.
   - Login brute-force protection enforces per-IP rate limits (`NEUROUTE_LOGIN_RATE_LIMIT_RPM`).
6. **Privacy by Default & Deep Redaction (`NFR-PRIV-001/002`, `FR-OBS-004`)**:
   - User prompts and model completions are **never** persisted to PostgreSQL or logged by default.
   - `neuroute-observability::redaction` scrubs credentialed URLs, `Bearer`/`Basic` tokens, `nrk_*`/`sk-*`/`AIza*` keys, and inline `key=value` secrets in linear time without regex ReDoS exposure.
   - Prometheus metric labels are bounded to Axum `MatchedPath` templates and sanitized enums — never raw request IDs, UUIDs, prompts, or secrets.

---

## 2. Threat Model Verification Matrix (`NR-SRS-001 §14.4`)

All 10 threat classes are covered by automated regression tests in `apps/server/tests/security_threat_model.rs`:

| # | Threat (`SRS §14.4`) | Mitigation Implemented | Automated Test Coverage |
| :---: | :--- | :--- | :--- |
| 1 | Credential leakage | Secret-free `ProviderView`, `SecretString` redacted `Debug`/`Display`, redaction scrubber | `security_threat_model.rs`, `neuroute-observability` unit tests |
| 2 | Unauthorized API access | Mandatory Virtual API key middleware, expiry/revocation/scope enforcement | `security_threat_model.rs`, `end_to_end_phase4.rs` |
| 3 | Cross-organization data exposure | Backend `authorize(principal, perm, target_org_id)` + SQL `organization_id` filters | `security_threat_model.rs`, `end_to_end_phase4.rs` |
| 4 | SSRF | `SsrfPolicy` scheme/CIDR/DNS/redirect validation + production startup guard | `security_threat_model.rs`, `neuroute-providers::ssrf` tests |
| 5 | Request abuse | `RequestBodyLimitLayer`, strict JSON schema validation, per-key RPM limiter (`429` + `Retry-After`) | `security_threat_model.rs`, `neuroute-gateway` tests |
| 6 | Malicious provider endpoint | Upstream timeouts, normalized error envelope (no stack traces/HTML leaks) | `security_threat_model.rs`, `api_compatibility.rs` |
| 7 | Database compromise | AES-256-GCM encrypted `provider_credentials` (external master key), SHA-256 hash-only `api_keys` & `sessions`, Argon2id `users` | `security_threat_model.rs`, `end_to_end_phase2.rs` |
| 8 | Dashboard session compromise | `HttpOnly`+`Secure`+`SameSite=Lax` cookies, CSRF header check, session revocation on logout, login RPM limit | `security_threat_model.rs`, `apps/dashboard/src/lib/api.test.ts` |
| 9 | Sensitive info leakage in logs/traces | Zero prompt storage/logging, `redact_sensitive_text`, secret-free audit logs & Prometheus labels | `security_threat_model.rs`, `observability_and_failure.rs` |
| 10 | Denial of service | Per-provider concurrency limits (`LoadBalancer`), circuit breaker isolation, bounded graceful shutdown | `security_threat_model.rs`, `graceful_shutdown.rs`, `end_to_end_phase3.rs` |

---

## 3. Production Security Sign-Off Checklist (`v1.0.0`, `AC-039`, `AC-048`)

- [x] `unsafe_code = "forbid"` enforced across all 12 Rust crates; static audit verified **0 `unsafe` blocks** and **0 `dbg!` macros** in production sources.
- [x] Startup fail-fast validation rejects insecure production settings (`NEUROUTE_SSRF_ALLOW_HTTP=true`, `NEUROUTE_REQUIRE_API_KEY=false`, `NEUROUTE_SESSION_COOKIE_SECURE=false`, missing/weak `NEUROUTE_ADMIN_BOOTSTRAP_TOKEN`).
- [x] Container images run as non-root (`uid 10001` for `neuroute-server`, `nginxinc/nginx-unprivileged` for `neuroute-dashboard`) with `no-new-privileges:true` and read-only root filesystem in production Compose.
- [x] `GET /metrics` supports optional constant-time bearer authentication (`NEUROUTE_METRICS_TOKEN`) and is never proxied by `apps/dashboard/nginx.conf`.
- [x] **RustSec Dependency Audit (`cargo audit`)**: Scanned `Cargo.lock` against 1,667 advisories — **0 compiled vulnerabilities**. Two disabled optional `sqlx 0.8` driver advisories (`RUSTSEC-2023-0071` `rsa` via uncompiled `sqlx-mysql`; `RUSTSEC-2026-0459` `libsqlite3-sys` via uncompiled `sqlx-sqlite`, verified uncompiled via `cargo tree --target all -e all`) are explicitly documented in `.cargo/audit.toml`. Two upstream maintenance notices (`chrono`, `unsafe-libyaml` via `serde_yaml_ng`) carry zero active CVEs.
- [x] **Frontend Production Dependency Audit (`npm audit --omit=dev`)**: Upgraded `zod` to `^4.6.7` (remediating `GHSA-mrhx-c7xc-m3w5`) — **0 production vulnerabilities**.
- [x] **Log & Error Redaction Verified**: Docker full-stack tests and `security_threat_model.rs` confirm zero plaintext DB passwords, admin passwords, Virtual API keys, provider credentials, or user prompts in server logs, audit logs, routing traces, or Prometheus metrics.
- [x] **CI Security Gates**: RustSec `cargo audit` and `npm audit --omit=dev --audit-level=moderate` enforced in `.github/workflows/ci.yml`.
