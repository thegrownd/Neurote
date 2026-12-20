# NEUROUTE

**Intelligent AI Model Router & Gateway**  
*One API. Multiple AI providers. Intelligent routing.*

NEUROUTE is an open-source, self-hosted AI infrastructure platform written in Rust (Modular Monolith) with PostgreSQL and a React + TypeScript admin dashboard, licensed under Apache-2.0.

## Current Milestone: Phase 1 — Foundation (`v0.1.0`)

- Rust Cargo Workspace (`apps/server`, `neuroute-core`, `neuroute-config`, `neuroute-observability`, `neuroute-storage`, `neuroute-gateway`)
- Startup-validated configuration via environment variables + YAML/TOML (`FR-CONFIG-001/002/005`)
- Axum HTTP server with distinct liveness (`GET /health`) and DB-backed readiness (`GET /ready`) endpoints, `X-Request-Id` correlation, standardized error envelope, and graceful shutdown
- PostgreSQL + SQLx pool with versioned migrations covering all 15 core tables and 8 baseline indexes (`NR-SRS-001 §9`)
- Docker multi-stage build, `docker-compose.yml`, and GitHub Actions CI pipeline

## Quick Start (Docker Compose)

```bash
docker compose up -d --build
curl http://127.0.0.1:8080/health
curl http://127.0.0.1:8080/ready
```

## Quick Start (Local Cargo)

1. Start PostgreSQL (e.g., `docker compose up -d postgres`).
2. Copy `.env.example` to `.env` and generate a local development master key file (`.local/dev-master.key`, at least 32 bytes; never commit secrets).
3. Run the server:
   ```bash
   cargo run -p neuroute-server
   ```

## Quality Checks

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --lib --bins
```

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
