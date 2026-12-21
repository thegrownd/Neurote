## Description
<!-- Summarize what changed and why. -->

## Related Issue / Traceability IDs
- Issue: #
- SRS / Acceptance Criteria IDs (`FR-*`, `NFR-*`, `AC-*`):

## Scope of Changes
- [ ] Backend Rust crates (`crates/*` / `apps/server`)
- [ ] Database migrations (`migrations/*` — forward-recovery tested on empty DB & upgrade)
- [ ] Admin Dashboard (`apps/dashboard`)
- [ ] Documentation / OpenAPI (`docs/*`)
- [ ] Deployment / CI (`deploy/*`, `.github/*`, `scripts/*`)

## Test Evidence
<!-- Paste commands run and summary of results (unit, integration, contract, frontend, audit). -->
- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace` (with `NEUROUTE_REQUIRE_DB_TESTS=1`)
- [ ] `cd apps/dashboard && npm run typecheck && npm run lint && npm run test && npm run build`

## Documentation Updates
- [ ] Updated relevant files under `docs/` and `docs/api/openapi.yaml` (or N/A)

## Breaking Change Declaration
- [ ] No breaking changes
- [ ] Breaking change (RFC link required per `NR-SRS-001 §21.1`: )

## Security & Privacy Impact
- [ ] Confirmed zero prompts, completions, raw API keys, or plaintext credentials are logged, persisted, or returned in API responses
- [ ] Confirmed RBAC & cross-organization isolation remain enforced strictly in the backend
- [ ] Confirmed `cargo audit` & `npm audit --omit=dev` introduce no new vulnerabilities
