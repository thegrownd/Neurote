# NEUROUTE API Reference (`v1.0.0`)

Machine-readable specification: [openapi.yaml](openapi.yaml) (`OpenAPI 3.1.0`)  
Stability & compatibility guarantee: [VERSIONING.md](VERSIONING.md)

---

## 1. Standard Error Envelope (`NR-SRS-001 §8.4`, `§12.1`)

Every error across `/v1/*`, `/api/auth/*`, `/api/admin/*`, and `/metrics` returns the canonical envelope (never stack traces or internal secrets):

```json
{
  "error": {
    "code": "PROVIDER_UNAVAILABLE",
    "message": "Human-safe diagnostic description",
    "request_id": "req_0193...",
    "details": null
  }
}
```

### Canonical Error Codes (11)

| Code | HTTP Status | Retryable | Meaning |
| :--- | :---: | :---: | :--- |
| `INVALID_REQUEST` | `400` / `404` / `409` | No | Invalid JSON, unsupported capability, or validation failure |
| `UNAUTHORIZED` | `401` | No | Missing, invalid, revoked, or expired API key / session |
| `FORBIDDEN` | `403` | No | Insufficient RBAC permission, cross-org denial, scope mismatch, or missing CSRF token |
| `MODEL_NOT_FOUND` | `404` | No | Requested model identifier or resource not found |
| `MODEL_UNAVAILABLE` | `503` | No | Model is disabled |
| `PROVIDER_UNAVAILABLE` | `503` | Yes (safe retry) | Upstream 5xx, open circuit breaker, or server draining |
| `PROVIDER_TIMEOUT` | `504` | Conditional | Upstream timeout (blocked on side-effecting tool calls without `Idempotency-Key`) |
| `RATE_LIMITED` | `429` | Yes | Virtual API key RPM, login RPM, or upstream rate limit (includes `Retry-After`) |
| `ROUTING_FAILED` | `503` | No | Zero eligible candidates satisfied policy/capabilities/health |
| `UPSTREAM_ERROR` | `502` | Conditional | Normalized malformed or unclassified provider error |
| `INTERNAL_ERROR` | `500` | No | Unexpected internal error (sanitized generic message) |

---

## 2. Public AI Gateway Examples (`/v1/*`)

### List Models
```bash
curl -s http://127.0.0.1:8080/v1/models \
  -H "Authorization: Bearer nrk_your_virtual_key"
```

### Non-Streaming Chat Completion with Policy & Idempotency Key
```bash
curl -s http://127.0.0.1:8080/v1/chat/completions \
  -H "Authorization: Bearer nrk_your_virtual_key" \
  -H "Content-Type: application/json" \
  -H "x-neuroute-policy: lowest-cost-prod" \
  -H "Idempotency-Key: order-9182" \
  -d '{
    "model": "gpt-4o-mini",
    "messages": [{"role": "user", "content": "Hello NEUROUTE!"}]
  }'
```

### Incremental SSE Streaming (`stream: true`)
```bash
curl -N http://127.0.0.1:8080/v1/chat/completions \
  -H "Authorization: Bearer nrk_your_virtual_key" \
  -H "Content-Type: application/json" \
  -d '{
    "model": "gpt-4o-mini",
    "messages": [{"role": "user", "content": "Count to 5"}],
    "stream": true
  }'
```

### Routing & Correlation Response Headers
- `x-request-id`: Correlation ID echoed on every response (and propagated upstream).
- `x-neuroute-provider`: Selected provider slug.
- `x-neuroute-model`: Selected model identifier.
- `x-neuroute-model-substituted`: Present (`true`) **only** when explicit fallback policy authorized a different fallback model.

---

## 3. Operations Endpoints

| Endpoint | Purpose | Auth |
| :--- | :--- | :--- |
| `GET /health` | Liveness probe (`200 ok` while process is alive) | None |
| `GET /ready` | Readiness probe (`200 ready` when DB is up; `503 draining` during graceful shutdown; `503 not_ready` if DB is down) | None |
| `GET /metrics` | Prometheus text exposition (`0.0.4`) | Optional `Authorization: Bearer $NEUROUTE_METRICS_TOKEN` |
