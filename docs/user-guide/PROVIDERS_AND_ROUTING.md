# Provider Integration & Intelligent Routing Guide (`v1.0.0`)

This guide explains how to configure NEUROUTE's 4 built-in P0 provider adapters, register model capabilities and historical pricing, and design deterministic routing & safe failover policies (`NR-SRS-001 §4.2`–`§4.5`, `§13`).

---

## 1. Built-In Provider Adapters (P0)

| `provider_type` | Default `base_url` | Default `auth_type` | Connection Test Endpoint (Zero-Cost) |
| :--- | :--- | :--- | :--- |
| `openai` | `https://api.openai.com/v1` | `bearer` (`Authorization: Bearer`) | `GET /v1/models` |
| `anthropic` | `https://api.anthropic.com` | `api_key_header` (`x-api-key`) | `GET /v1/models` |
| `gemini` | `https://generativelanguage.googleapis.com` | `api_key_header` (`x-goog-api-key`) | `GET /v1beta/models` |
| `openai_compatible` | *(custom HTTPS URL required)* | `bearer`, `api_key_header`, or `none` | `GET /models` |

### Registering a Provider & Testing Connectivity
```bash
curl -s -X POST http://127.0.0.1:8080/api/admin/providers \
  -H "Authorization: Bearer $NEUROUTE_ADMIN_BOOTSTRAP_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "name": "OpenAI Primary",
    "slug": "openai-primary",
    "provider_type": "openai",
    "api_key": "sk-..."
  }'

# Verify live connectivity and record a provider_health_events entry
curl -s -X POST http://127.0.0.1:8080/api/admin/providers/<PROVIDER_UUID>/test \
  -H "Authorization: Bearer $NEUROUTE_ADMIN_BOOTSTRAP_TOKEN"
```

---

## 2. Strict Capabilities & Immutable Historical Pricing (`FR-MOD-002`, `FR-MOD-004`)

- Every capability (`text_input`, `text_output`, `image_input`, `audio_input`, `audio_output`, `streaming`, `tool_calling`, `structured_output`) defaults to **`unknown`**.
- **`unknown` is NEVER treated as `supported`**. If a client sends `"stream": true` or `"tools": [...]`, only models explicitly marked `"streaming": "supported"` / `"tool_calling": "supported"` are eligible.
- Updating `pricing` via `PATCH /api/admin/models/{id}` closes the previous price row (`effective_until = NOW()`) and appends a new version so historical cost reports remain accurate.

---

## 3. Deterministic 10-Step Routing Pipeline (`NR-SRS-001 §13`)

Every `/v1/chat/completions` request executes in deterministic order:
1. Validate payload & required capabilities (`streaming`, `tool_calling`, `structured_output`, multimodal).
2. Load active models + active providers + latest health + EWMA latency + active pricing.
3. Exclude disabled providers/models.
4. Exclude providers with open circuit breakers or `unavailable` health.
5. Enforce strict capability matching (`Supported` only).
6. Enforce Virtual API key provider/model scope constraints.
7. Apply policy `provider_restriction` rules.
8. Enforce zero silent model substitution (`FR-ROUTE-007`): only match the requested model unless `fallback_enabled=true` **and** `fallback_models` rules explicitly authorize alternatives.
9. Rank candidates by strategy (`direct`, `priority`, `lowest_cost`, `lowest_latency`, `weighted`, `round_robin`, `availability_first`, `capability_match`).
10. Persist a prompt-free, secret-free `request_routing_decisions` trace.

---

## 4. Safe Retry & Circuit Breaker Semantics (`FR-FAIL-001`–`005`)

- **Safe Retry**: Pre-execution transient failures (`503`, `429`, network connect errors) retry with bounded exponential backoff (`NEUROUTE_RETRY_MAX_ATTEMPTS`, `NEUROUTE_RETRY_INITIAL_BACKOFF_MS`, `NEUROUTE_RETRY_MAX_BACKOFF_MS`).
- **Tool-Calling Duplication Guard**: On ambiguous failures (`Timeout`, `UnknownProviderError`), requests carrying `tools` are **never** retried or failed over unless the caller supplies an explicit `Idempotency-Key` header (or `NEUROUTE_ALLOW_UNSAFE_RETRY=true`).
- **Circuit Breaker**: Consecutive infrastructure failures (`NEUROUTE_CB_FAILURE_THRESHOLD`) trip `Closed → Open` for `NEUROUTE_CB_OPEN_SECS`, then probe via `HalfOpen`. Client `400`/`ContextLimit` errors never trip a provider's breaker.
