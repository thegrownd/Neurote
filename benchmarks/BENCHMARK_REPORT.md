# NEUROUTE Benchmark Report (`v0.8.0`, `AC-038`)

This report documents **reproducible, honestly measured** performance benchmarks for **NEUROUTE `v0.8.0`** in accordance with `NR-SRS-001 §7.1` (`NFR-PERF-001`–`005`), `§11.5`, and `Manajemen Proyek BAB VII §7.1`. No performance numbers are extrapolated or fabricated.

---

## 1. Benchmark Environment & Hardware Specifications

| Parameter | Measured Environment |
| :--- | :--- |
| **NEUROUTE Version** | `v0.8.0` (`--release` profile, pure Rustls) |
| **Rust Toolchain** | `rustc 1.100.1 (20ddd0171 2026-11-25)` / `cargo 1.100.1` |
| **CPU** | Intel(R) Core(TM) i5-7200U @ 2.50 GHz (**2 physical cores / 4 logical threads**) |
| **Host RAM** | 11.9 GB (Docker Desktop WSL2 VM memory limit: `1.918 GiB`) |
| **Host OS** | Windows 11 (Criterion native) + Docker Engine `29.10.2` / WSL2 Linux containers (`k6`) |
| **Database** | PostgreSQL `16-alpine` (Docker container on same 2-core host, `max_connections=25`) |
| **Load Generator** | `grafana/k6:0.54.0` (Docker container on same bridge network `neuroute_default`) |
| **Mock Upstream** | `benchmarks/mock_upstream.py` (Python 3.12 `ThreadingHTTPServer`, `TCP_NODELAY`, JSON + SSE) |
| **Benchmark Config Overrides** | `NEUROUTE_LOG_LEVEL=warn`, `NEUROUTE_REQUIRE_API_KEY=true`, `NEUROUTE_RATE_LIMIT_DEFAULT_RPM=100000`, `NEUROUTE_DB_MAX_CONNECTIONS=25` |

---

## 2. Criterion Micro-Benchmarks (Pure Rust Overhead, Native `--release`)

Executed with:
```bash
cargo bench -p neuroute-router --bench routing_bench -- --warm-up-time 1 --measurement-time 2
cargo bench -p neuroute-gateway --bench gateway_overhead -- --warm-up-time 1 --measurement-time 2
```

### A. Deterministic Routing Engine (`neuroute-router`)

| Strategy | 10 Candidates (mean `[low, high]`) | 50 Candidates (mean `[low, high]`) |
| :--- | :---: | :---: |
| `direct` | **30.36 µs** `[30.15, 30.63]` | **172.57 µs** `[165.41, 181.31]` |
| `lowest_cost` | **30.06 µs** `[29.74, 30.46]` | **121.21 µs** `[120.10, 122.51]` |
| `lowest_latency` | **28.55 µs** `[28.34, 28.81]` | **117.60 µs** `[115.20, 120.73]` |
| `weighted` | **29.30 µs** `[28.71, 30.06]` | **118.56 µs** `[118.08, 119.15]` |
| `round_robin` | **29.78 µs** `[28.99, 30.71]` | **119.69 µs** `[117.64, 122.29]` |
| `availability_first` | **29.71 µs** `[29.38, 30.07]` | **113.25 µs** `[112.37, 114.35]` |

### B. Full Axum HTTP Gateway Overhead (`neuroute-gateway`, Zero-Latency Stub Upstream)

Includes `x-request-id` correlation middleware, `MatchedPath` capture, W3C `traceparent` extraction, Prometheus counter/histogram/gauge instrumentation, Virtual API key auth & rate-limit check, and JSON parsing/serialization:

| Benchmark | Measured Latency (mean `[low, high]`) | Equivalent (ms) |
| :--- | :---: | :---: |
| `GET /health` | **19.90 µs** `[19.73, 20.13]` | **0.020 ms** |
| `GET /v1/models` (authenticated) | **40.76 µs** `[39.67, 42.19]` | **0.041 ms** |
| `POST /v1/chat/completions` (authenticated, JSON) | **50.59 µs** `[50.35, 50.85]` | **0.051 ms** |

---

## 3. Live End-to-End `k6` Load & SSE Streaming Benchmarks (Docker Release Binary + PostgreSQL)

### A. Sustained Multi-Endpoint Load (`benchmarks/k6/gateway_load.js`)
- **Concurrency**: Ramping 5 → **25 VUs**, 20s sustained + 5s ramp-up + 5s ramp-down (30s total)
- **Total Requests**: **10,515 HTTP requests** (**350.17 req/s**), **3,505 iterations**
- **Checks Passed**: **24,535 / 24,535 (100.00%)**
- **Error Rate (`http_req_failed`)**: **0.00%** (`0` failed out of `10,515`)

| Endpoint | Min | Median (P50) | Avg | P90 | P95 | Max |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| `GET /health` | 0.18 ms | **0.53 ms** | 0.81 ms | 1.46 ms | **2.18 ms** | 16.80 ms |
| `GET /v1/models` (DB + Auth) | 1.83 ms | **8.36 ms** | 11.44 ms | 22.02 ms | **29.09 ms** | 234.75 ms |
| `POST /v1/chat/completions` (Full DB + AEAD + Mock Upstream + Usage Write) | 12.39 ms | **60.11 ms** | 118.70 ms | 282.74 ms | **304.39 ms** | 805.16 ms |

### B. Concurrent SSE Streaming Load (`benchmarks/k6/streaming_load.js`)
- **Concurrency**: **15 constant VUs** for 15s (`stream: true`, `Accept: text/event-stream`)
- **Total Streams Completed**: **1,839 SSE streams** (**121.12 streams/s**)
- **Checks Passed**: **7,356 / 7,356 (100.00%)** (including `Content-Type: text/event-stream`, `X-Accel-Buffering: no`, and `data: [DONE]`)
- **Error Rate**: **0.00%** (`0` failed out of `1,839`)

| Metric | Min | Median (P50) | Avg | P90 | P95 | Max |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| Stream TTFB (`neuroute_stream_ttfb_ms`) | 10.42 ms | **20.37 ms** | 71.59 ms | 232.10 ms | **241.95 ms** | 345.23 ms |
| Stream Total (`neuroute_stream_total_ms`) | 10.51 ms | **20.58 ms** | 71.85 ms | 232.30 ms | **242.10 ms** | 345.36 ms |

*(Note: The median delta between TTFB `20.37 ms` and total stream completion `20.58 ms` is only **0.21 ms**, confirming zero forced buffering on SSE pass-through per `NFR-PERF-003`.)*

---

## 4. Memory Consumption & Telemetry Exactness (`NFR-PERF-004`)

Measured via `docker stats --no-stream neuroute-bench-server`:

| Stage | Container Memory Usage | Active Requests / Streams After Stage |
| :--- | :---: | :---: |
| Idle baseline (post-startup & migrations) | **3.992 MiB** | `0` / `0` |
| Immediately after 10,515 HTTP requests (`25 VUs`) | **13.17 MiB** | `0` / `0` |
| Immediately after +1,839 SSE streams (`15 VUs`) | **13.34 MiB** | `0` / `0` |

Prometheus accounting verification at end of benchmark (`1` sanity + `3,505` non-stream + `1,839` SSE = `5,345` chat requests):
- `neuroute_http_requests_total{method="POST",route="/v1/chat/completions",status="200"}` = **`5345`** (exact)
- `neuroute_routing_decisions_total{outcome="selected",strategy="direct"}` = **`5345`** (exact)
- `neuroute_usage_tokens_total{token_type="prompt"}` = **`42760`** (`5345 × 8`, exact)
- `neuroute_usage_tokens_total{token_type="completion"}` = **`10690`** (`5345 × 2`, exact)
- `neuroute_active_streams` = **`0`** (zero leaked stream guards)

---

## 5. Honest Assessment Against `NFR-PERF-001` (`P95 < 20 ms` Gateway Overhead)

1. **Pure Gateway & Routing Engine Overhead**: **PASSES by >390×** — `50.6 µs` (`0.051 ms`) for full Axum HTTP pipeline + Prometheus + auth + JSON (`Criterion`), `28–173 µs` for deterministic routing (`10–50` candidates), and **`2.18 ms` P95** over Docker networking (`GET /health` under 25 VUs).
2. **Full Uncached PostgreSQL + Co-Located 2-Core End-to-End Path**: Under 25 concurrent VUs sharing **only 2 CPU cores** across PostgreSQL 16 + `neuroute-server` + `k6` + single-process GIL-bound Python `mock_upstream.py`, full DB-backed `POST /v1/chat/completions` measured **60.11 ms median / 304.39 ms P95** (and `GET /v1/models` **8.36 ms median / 29.09 ms P95**) with **0.00% errors**.
3. **Identified Production Optimization Opportunities (Post-`v0.8.0` / P1 Caching)**:
   - Currently, every chat completion performs multiple synchronous PostgreSQL round trips (API key lookup, candidate list query, synchronous `request_routing_decisions` INSERT, credential lookup, and post-call `request_records`/`usage_records` writes).
   - Adding short-TTL read-through caching (in-memory or optional Redis) for active API keys, models, and routing policies, plus asynchronous buffered writers for `request_routing_decisions` and `usage_records`, is expected to bring live DB-backed P95 gateway overhead below 20 ms even on modest multi-core servers.
