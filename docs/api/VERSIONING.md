# NEUROUTE API Stability & Versioning Policy (`v1.0.0`)

This document defines the Semantic Versioning and public API stability guarantees for NEUROUTE (`NR-SRS-001 §16.1`–`§16.3`).

---

## 1. Semantic Versioning (`MAJOR.MINOR.PATCH`)

Starting with **`v1.0.0`**:
- **MAJOR (`X.0.0`)**: Breaking changes to public `/v1/*` request/response schemas, removal of endpoints or canonical error codes, or breaking database/security model changes. Requires a documented RFC (`NR-SRS-001 §21.1`) and migration guide.
- **MINOR (`1.Y.0`)**: Backward-compatible feature additions (new optional fields, new P1/P2 provider adapters, new routing strategies, new optional headers, additive Admin API endpoints, forward-compatible SQL migrations).
- **PATCH (`1.0.Z`)**: Backward-compatible bug fixes, security patches, dependency updates, and documentation improvements.

---

## 2. Frozen `v1.0.0` Public API Guarantees

Within the `1.x` release line, NEUROUTE guarantees backward compatibility for:
1. **Operations Endpoints**:
   - `GET /health` (`status`, `service`, `version`)
   - `GET /ready` (`status`: `"ready"` / `"not_ready"` / `"draining"`, `request_id`, `checks.database`)
   - `GET /metrics` (Prometheus text exposition `0.0.4`; metric names are never renamed or removed without a major bump)
2. **OpenAI-Compatible Public Gateway (`/v1/*`)**:
   - `GET /v1/models` (`object: "list"`, `data[].{id, object, created, owned_by, neuroute}`)
   - `POST /v1/chat/completions` (JSON `chat.completion` and incremental SSE `chat.completion.chunk` ending in `data: [DONE]`)
   - Correlation & routing headers: `x-request-id`, `x-neuroute-policy`, `x-neuroute-allow-fallback`, `idempotency-key`, `x-neuroute-provider`, `x-neuroute-model`, `x-neuroute-model-substituted`
3. **Canonical Error Envelope (`NR-SRS-001 §8.4`, `§12.1`)**:
   - Shape: `{"error": {"code", "message", "request_id", "details"}}`
   - All 11 canonical error codes (`INVALID_REQUEST`, `UNAUTHORIZED`, `FORBIDDEN`, `MODEL_NOT_FOUND`, `MODEL_UNAVAILABLE`, `PROVIDER_UNAVAILABLE`, `PROVIDER_TIMEOUT`, `RATE_LIMITED`, `ROUTING_FAILED`, `UPSTREAM_ERROR`, `INTERNAL_ERROR`) remain stable.

---

## 3. Deprecation & Breaking Change Process

1. Any breaking change requires an approved RFC in the repository before implementation (`SRS §21.1`).
2. Deprecated fields or endpoints are announced in `CHANGELOG.md` and release notes at least one minor version before removal in the next major version.
3. Database schema changes always follow a **forward-recovery** migration strategy tested against both empty databases and upgrades from `v0.1.0` (`migrations_integration.rs`).
