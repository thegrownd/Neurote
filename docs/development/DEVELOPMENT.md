# NEUROUTE Developer Guide (`v0.8.0`)

---

## 1. Prerequisites

- **Rust**: Stable toolchain `>= 1.85` (pinned via `rust-toolchain.toml`) with `rustfmt` and `clippy`.
- **PostgreSQL**: PostgreSQL 16 (or Docker Compose `docker compose up -d postgres`).
- **Node.js** (for Admin Dashboard): Node `>= 22` and `npm`.
- **Docker** (optional for full-stack smoke tests, `k6` load testing, and backup/restore drills).

---

## 2. Local Development Setup

```bash
# 1. Start PostgreSQL
docker compose up -d postgres

# 2. Generate a local 32-byte development master key (NEVER commit this file)
mkdir -p .local
openssl rand -hex 32 > .local/dev-master.key   # or 64 random hex chars

# 3. Copy environment template
cp .env.example .env

# 4. Run the Rust gateway server (runs SQL migrations automatically by default)
cargo run --bin neuroute-server
```

Run the Admin Dashboard dev server (same-origin Vite proxy to `http://127.0.0.1:8080`):
```bash
cd apps/dashboard
npm ci
npm run dev
```

---

## 3. Testing Pyramid (`NR-SRS-001 §11`)

### Formatting & Static Analysis (Zero-Warning Gate)
```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

### Unit, Contract, Graceful Shutdown & API Compatibility Tests (No DB Required)
```bash
cargo test --workspace --lib --bins
cargo test -p neuroute-server --test graceful_shutdown --test api_compatibility
```

### Full Live PostgreSQL Integration, Failure & Security Threat Model Suites
```bash
export DATABASE_URL="postgresql://neuroute:neuroute_dev_password@127.0.0.1:5432/neuroute"
export NEUROUTE_REQUIRE_DB_TESTS=1
cargo test --workspace -- --nocapture
```

### Frontend Dashboard Checks
```bash
cd apps/dashboard
npm run typecheck
npm run lint
npm run test
npm run build
```

### Micro-Benchmarks (Criterion)
```bash
cargo bench -p neuroute-router --bench routing_bench
cargo bench -p neuroute-gateway --bench gateway_overhead
```

---

## 4. Architecture & Governance Rules

- **Strict Crate Boundaries (`SRS §3.5`)**: Verify periodically with `cargo tree -p neuroute-core` that `neuroute-core` remains free of `axum`, `sqlx`, `reqwest`, `prometheus`, and `opentelemetry`.
- **Zero `unsafe` Code**: `[workspace.lints.rust] unsafe_code = "forbid"` is enforced across all 12 crates.
- **RFC Policy (`SRS §18`)**: Changes to core architecture, database schema, public API contracts, security models, or routing semantics require an explicit spec/RFC review before implementation.
- **Branch Strategy**: `main` (stable), `develop` (integration), `feature/*`, `fix/*`, `hotfix/*`, `release/*`. Never merge on failing CI.
