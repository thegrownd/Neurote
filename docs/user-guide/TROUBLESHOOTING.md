# NEUROUTE Troubleshooting Guide (`v1.0.0`)

Common operational issues, root causes, and verified resolutions.

---

## 1. Server Refuses to Start (Configuration Validation Failure)

| Error Message | Cause & Fix |
| :--- | :--- |
| `NEUROUTE_MASTER_KEY_FILE ... must contain at least 32 bytes` | Generate a 32-byte key (`openssl rand -hex 32 > /etc/neuroute/secrets/master-key`), set `chmod 0400` and owner `10001:10001`. |
| `NEUROUTE_ADMIN_BOOTSTRAP_TOKEN is required when NEUROUTE_ENV=production` | Export a random token ≥16 characters via `NEUROUTE_ADMIN_BOOTSTRAP_TOKEN`. |
| `NEUROUTE_SSRF_ALLOW_HTTP=true is forbidden when NEUROUTE_ENV=production` | Remove `NEUROUTE_SSRF_ALLOW_HTTP=true` in production; terminate TLS on internal endpoints or use HTTPS. |
| `NEUROUTE_SESSION_COOKIE_SECURE=false is forbidden when NEUROUTE_ENV=production` | Keep `NEUROUTE_SESSION_COOKIE_SECURE=true` and serve Dashboard over HTTPS reverse proxy. |
| `NEUROUTE_OTEL_EXPORTER_OTLP_ENDPOINT is required when NEUROUTE_OTEL_ENABLED=true` | Set `NEUROUTE_OTEL_EXPORTER_OTLP_ENDPOINT=http://otel-collector:4318/v1/traces` or disable OTel. |

---

## 2. `400 INVALID_REQUEST` When Registering Custom Provider URL (SSRF Blocked)

- By default, NEUROUTE blocks cleartext HTTP, loopback (`127.0.0.1`, `::1`), RFC1918 private networks (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`), and cloud metadata (`169.254.169.254`).
- To connect to a trusted private self-hosted model server (e.g. Ollama / vLLM on an internal host):
  1. Prefer HTTPS on the internal endpoint.
  2. Explicitly allowlist ONLY the required internal hostname via `NEUROUTE_SSRF_ALLOWED_HOSTS=vllm.internal` (rather than enabling broad `NEUROUTE_SSRF_ALLOW_PRIVATE_NETWORKS=true`).

---

## 3. `400 INVALID_REQUEST` on Streaming or Tool Calling (`Unsupported capability`)

- Newly registered models default all capabilities to `unknown`, which is strictly rejected when `"stream": true` or `"tools"` are requested (`FR-MOD-002`).
- Fix: Update the model via `PATCH /api/admin/models/{id}` or the **Models** page in the Admin Dashboard and explicitly set `streaming: "supported"` / `tool_calling: "supported"`.

---

## 4. SSE Responses Arrive All at Once Instead of Incrementally

- NEUROUTE sends `Cache-Control: no-cache, no-transform` and `X-Accel-Buffering: no`.
- If an external reverse proxy (Nginx, Cloudflare, ALB) buffers the stream, explicitly disable proxy response buffering (`proxy_buffering off;` in Nginx) on `/v1/chat/completions`.

---

## 5. Dashboard Mutations Return `403 FORBIDDEN`

- Check 1: Cookie-authenticated mutations require the `X-CSRF-Token` header (automatically sent by `apps/dashboard`; verify reverse proxy preserves custom `X-CSRF-Token` header and `Cookie` header on same-origin `/api/*`).
- Check 2: Verify the signed-in user's RBAC role (`viewer` cannot mutate; `org_admin`/`developer` cannot access resources belonging to another organization).

---

## 6. `GET /ready` Returns `503 Service Unavailable`

- `"status": "draining"`: Normal during graceful shutdown; wait for rollout to finish or check `NEUROUTE_SHUTDOWN_TIMEOUT_SECS`.
- `"status": "not_ready"`, `"error": "database_unavailable"`: Verify PostgreSQL reachability, `DATABASE_URL`, and `NEUROUTE_DB_MAX_CONNECTIONS` / `NEUROUTE_DB_ACQUIRE_TIMEOUT_MS`.

---

## 7. `429 RATE_LIMITED` During Load Testing

- Default per-key rate limit is `NEUROUTE_RATE_LIMIT_DEFAULT_RPM=60` and login limit is `NEUROUTE_LOGIN_RATE_LIMIT_RPM=10`.
- For controlled staging benchmarks, raise `NEUROUTE_RATE_LIMIT_DEFAULT_RPM` or configure a custom `rpm_limit` scope on a dedicated benchmark Virtual API key.
