# Contributing to NEUROUTE (`AC-053`)

Thank you for contributing to **NEUROUTE** (*Intelligent AI Model Router & Gateway*, Apache License 2.0). All engineering decisions follow our approved baseline specification (`NR-SRS-001` / [AGENTS.md](AGENTS.md)).

---

## 1. Branching Strategy (`NR-SRS-001 §18.1`)

| Branch | Purpose |
| :--- | :--- |
| `main` | Stable, release-ready branch (`v1.0.0`+) |
| `develop` | Integration branch for next minor release |
| `feature/*` | New backward-compatible features |
| `fix/*` | Non-urgent bug fixes |
| `hotfix/*` | Urgent security or production fixes against `main` |
| `release/*` | Release freeze & preparation |

---

## 2. RFC Requirement (`NR-SRS-001 §21.1`)

Before writing code that modifies any of the following, open a documented specification change or **RFC** issue/PR for architectural review:
1. Core Modular Monolith architecture or crate dependency boundaries (`SRS §3.5`)
2. PostgreSQL database schema or migration strategy (`SRS §9`)
3. Public `/v1/*` API contracts or canonical error envelope (`SRS §8`, `§12`)
4. Security, encryption, SSRF, RBAC, or session model (`SRS §14`)
5. Deterministic routing, capability semantics, or safe failover behavior (`SRS §13`)

---

## 3. Non-Negotiable Engineering Rules

- **Strict Crate Boundaries (`SRS §3.5`)**:
  - `neuroute-core` MUST NEVER depend on `axum`, `hyper`, `reqwest`, `sqlx`, `prometheus`, or `opentelemetry`.
  - Domain crates (`neuroute-router`, `neuroute-failover`, `neuroute-auth`, `neuroute-usage`) MUST depend on traits, never concrete DB/HTTP implementations.
  - Zero circular dependencies and zero unnecessary global mutable state.
- **Safety & Lints**:
  - `unsafe_code = "forbid"` across the entire workspace.
  - Zero `unwrap()`, `expect()`, or `dbg!()` in production library/binary code (`clippy::unwrap_used`, `clippy::expect_used`, `clippy::dbg_macro`).
- **Safety Invariants (`AGENTS.md §4`)**:
  - Never silently substitute models without explicit policy authorization.
  - Never treat `CapabilityState::Unknown` as `Supported`.
  - Never fabricate token counts or overwrite historical `model_pricing` rows.
  - Never store or log user prompts, completions, plaintext provider credentials, or raw Virtual API keys.

---

## 4. Local Pre-PR Verification Checklist

Run all checks locally before opening a Pull Request:

```bash
# Rust formatting, clippy, and benchmark compilation
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --benches --no-run

# Rust unit, contract, integration, upgrade-migration, security & compatibility tests
docker compose up -d postgres
export DATABASE_URL="postgresql://neuroute:neuroute_dev_password@127.0.0.1:5432/neuroute"
export NEUROUTE_REQUIRE_DB_TESTS=1
cargo test --workspace -- --nocapture

# Security audits
cargo audit
(cd apps/dashboard && npm audit --omit=dev --audit-level=moderate)

# Frontend Admin Dashboard
(cd apps/dashboard && npm run typecheck && npm run lint && npm run test && npm run build)
```

---

## 5. Definition of Done (`NR-SRS-001 §20`)

A Pull Request is ready to merge only when:
1. Requirement / Acceptance Criteria IDs (`FR-*`, `NFR-*`, `AC-*`) are linked in the PR description.
2. Code respects Modular Monolith boundaries (`SRS §3.5`).
3. Unit, integration, and (for adapters) contract tests pass with 0 warnings.
4. Error handling uses the canonical `ErrorEnvelope` without leaking internals.
5. Security and log-redaction impact has been verified.
6. Relevant `docs/` and `docs/api/openapi.yaml` updates are included.
7. All GitHub Actions CI jobs are green and PR review is approved.

---

## 6. Licensing

By submitting a Pull Request, you agree that your contributions will be licensed under the **Apache License, Version 2.0** ([LICENSE](LICENSE)).
