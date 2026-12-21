# NEUROUTE Deployment & Operations Guide (`v0.8.0`, `AC-043`)

NEUROUTE supports three deployment topologies defined in `NR-SRS-001 §15.1`: **Development**, **Single-Instance Production**, and **Multi-Instance Production**.

---

## 1. Deployment Topologies

### A. Local Development (Docker Compose)
```bash
docker compose up -d --build
curl http://127.0.0.1:8080/health
curl http://127.0.0.1:8080/ready
curl http://127.0.0.1:8080/metrics
```
- Gateway API: `http://127.0.0.1:8080`
- Admin Dashboard UI: `http://127.0.0.1:3000` (default dev credentials in `docker-compose.yml`: `admin@neuroute.local` / `neuroute_dev_admin` — **never** use in production!)

### B. Single-Instance Production (`deploy/docker/docker-compose.prod.yml`)
Recommended architecture:
`Internet TLS (Reverse Proxy: Caddy / Nginx / Traefik)` → `neuroute-dashboard (127.0.0.1:3000)` & `neuroute-server (127.0.0.1:8080)` → `PostgreSQL 16 (internal bridge network)`

1. **Generate & protect the external master key** (32+ bytes, readable only by `uid 10001`):
   ```bash
   sudo mkdir -p /etc/neuroute/secrets
   openssl rand -hex 32 | sudo tee /etc/neuroute/secrets/master-key >/dev/null
   sudo chown 10001:10001 /etc/neuroute/secrets/master-key
   sudo chmod 0400 /etc/neuroute/secrets/master-key
   ```
2. **Export required production secrets** (or inject via systemd / Docker secrets / Vault — never commit `.env`):
   ```bash
   export POSTGRES_PASSWORD="$(openssl rand -base64 32)"
   export NEUROUTE_ADMIN_BOOTSTRAP_TOKEN="$(openssl rand -hex 24)"
   export NEUROUTE_METRICS_TOKEN="$(openssl rand -hex 24)"
   export NEUROUTE_MASTER_KEY_HOST_PATH="/etc/neuroute/secrets/master-key"
   ```
3. **Launch hardened stack** (add `--profile monitoring` for Prometheus + Grafana):
   ```bash
   docker compose -f deploy/docker/docker-compose.prod.yml up -d --build
   # Or with Prometheus (127.0.0.1:9090) + Grafana (127.0.0.1:3001):
   docker compose -f deploy/docker/docker-compose.prod.yml --profile monitoring up -d --build
   ```
4. **Terminate TLS at your reverse proxy** (`HTTPS -> 127.0.0.1:8080` for `/v1/*` and `HTTPS -> 127.0.0.1:3000` for Dashboard):
   - Disable proxy buffering (`proxy_buffering off;` / `X-Accel-Buffering: no`) on `/v1/chat/completions` so SSE streaming stays incremental.
   - Do **not** expose `GET /metrics` publicly; restrict `/metrics` to internal Prometheus scraping + `NEUROUTE_METRICS_TOKEN`.

### C. Multi-Instance Deployment (`NR-SRS-001 §15.1`)
- Run multiple stateless `neuroute-server` instances behind an L7 load balancer using `GET /ready` for active health checks.
- Share a managed PostgreSQL instance (`NEUROUTE_DB_RUN_MIGRATIONS=false` on replicas; run migrations from a controlled release job first) and mount identical read-only `NEUROUTE_MASTER_KEY_FILE` contents across all replicas.
- Scrape `/metrics` per replica with Prometheus and export traces to a shared OpenTelemetry Collector. *(Note: Redis-backed distributed rate limiting and Kubernetes manifests are tracked under P2 Enterprise.)*

---

## 2. Startup Validation & Environment Reference (`NR-SRS-001 §15.2`)

Precedence order: **Safe Defaults < Config File (`NEUROUTE_CONFIG_FILE`, TOML/YAML) < Environment Variables**.

| Variable | Default | Production Requirement / Notes |
| :--- | :--- | :--- |
| `NEUROUTE_ENV` | `development` | Set `production` (enforces strict security checks & JSON structured logs) |
| `NEUROUTE_HOST` / `NEUROUTE_PORT` | `127.0.0.1` / `8080` | Use `0.0.0.0` inside containers |
| `DATABASE_URL` | *(required)* | `postgresql://...` (never logged unredacted) |
| `NEUROUTE_MASTER_KEY_FILE` | *(required)* | External file with ≥32 bytes (raw, hex, base64, or `v1:<key>` lines) |
| `NEUROUTE_MASTER_KEY_VERSION` | `v1` | Active key version for new encryptions |
| `NEUROUTE_ADMIN_BOOTSTRAP_TOKEN` | *(none)* | **Mandatory ≥16 chars** in `staging`/`production` |
| `NEUROUTE_REQUIRE_API_KEY` | `false` (dev) / `true` (prod) | Cannot be `false` in `staging`/`production` |
| `NEUROUTE_SESSION_COOKIE_SECURE` | `false` (dev) / `true` (prod) | Cannot be `false` in `production` |
| `NEUROUTE_SSRF_ALLOW_HTTP` | `false` | Cannot be `true` in `production` |
| `NEUROUTE_SSRF_ALLOW_PRIVATE_NETWORKS` | `false` | Keep `false`; allowlist specific internal hosts via `NEUROUTE_SSRF_ALLOWED_HOSTS` if needed |
| `NEUROUTE_SHUTDOWN_TIMEOUT_SECS` | `30` | Maximum wall-clock drain deadline (`stop_grace_period` should exceed this by ≥5s) |
| `NEUROUTE_SHUTDOWN_STREAM_GRACE_SECS` | `5` | Grace window for open SSE streams before sending graceful termination event |
| `NEUROUTE_METRICS_ENABLED` | `true` | Enables `GET /metrics` Prometheus exposition |
| `NEUROUTE_METRICS_TOKEN` | *(none)* | Optional ≥16 char Bearer token protecting `GET /metrics` |
| `NEUROUTE_OTEL_ENABLED` | `false` | Enables OpenTelemetry OTLP HTTP/protobuf tracing over Rustls |
| `NEUROUTE_OTEL_EXPORTER_OTLP_ENDPOINT` | *(none)* | Required when `NEUROUTE_OTEL_ENABLED=true`, e.g. `http://otel-collector:4318/v1/traces` |
| `NEUROUTE_OTEL_SERVICE_NAME` | `neuroute-gateway` | OpenTelemetry `service.name` resource attribute |
| `NEUROUTE_OTEL_SAMPLE_RATIO` | `1.0` | Parent-based trace sampling ratio (`0.0`–`1.0`) |

---

## 3. Observability & Graceful Shutdown Operations

- **Liveness vs Readiness (`FR-OBS-005`)**:
  - Configure container liveness probes on `GET /health`.
  - Configure load balancer traffic routing on `GET /ready`. Upon `SIGTERM`/`SIGINT`, `GET /ready` immediately switches to `503 Service Unavailable` (`status: "draining"`), allowing load balancers to shift traffic away while in-flight requests finish cleanly.
- **Prometheus & Grafana**:
  - Pre-configured scrape config: `deploy/docker/prometheus.yml`
  - Pre-provisioned Grafana dashboard: `deploy/docker/grafana-dashboard.json` (Request rate, Gateway P95 ms, Active HTTP & SSE gauges, Provider latency P95, Routing/Failover rates, Token & Cost volume).
- **Backup & Restore**: See [BACKUP_RESTORE.md](BACKUP_RESTORE.md).
