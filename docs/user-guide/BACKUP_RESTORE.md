# NEUROUTE PostgreSQL Backup & Restore Runbook (`FR-DEPLOY-005`, `AC-040`)

This runbook defines the standard operational procedures for backing up, verifying, and restoring NEUROUTE's PostgreSQL database and associated encryption key material.

> [!CAUTION]
> **Separate Secret Backup Requirement (`NFR-SEC-002`)**
> Provider API credentials stored in `provider_credentials` are encrypted using AES-256-GCM AEAD with keys loaded from `NEUROUTE_MASTER_KEY_FILE`.
> - A PostgreSQL backup **cannot** decrypt provider credentials without the matching `NEUROUTE_MASTER_KEY_FILE` (and all historical key versions referenced by `key_version`).
> - **Never** store `NEUROUTE_MASTER_KEY_FILE` inside the same backup bucket or archive as your SQL dump. Store it separately in a KMS/Vault/HSM with versioned retention.

---

## 1. What Is Backed Up

| Asset | Backup Location | Retention Policy |
| :--- | :--- | :--- |
| PostgreSQL database (`neuroute`) | Encrypted off-host backup storage (`.dump` + `.dump.sha256`) | Daily automated + pre-upgrade snapshots |
| `NEUROUTE_MASTER_KEY_FILE` (all versions) | Dedicated Secret Manager / KMS / offline vault | Immutable version retention (never delete old versions while rows reference them) |
| Configuration files (`config/*.toml`, Compose overrides) | Version-controlled IaC repo (zero plaintext secrets) | Git history |

*(Note: User prompts and model completions are never stored in PostgreSQL by default per `NFR-PRIV-001`.)*

---

## 2. Creating a Verified Backup

Both POSIX (`scripts/backup-postgres.sh`) and Windows PowerShell (`scripts/backup-postgres.ps1`) scripts produce compressed PostgreSQL custom-format archives (`pg_dump -Fc --no-owner --no-privileges`), verify readability with `pg_restore --list`, and generate a `.sha256` checksum file.

### Linux / macOS
```bash
# Auto-detects native pg_dump (if DATABASE_URL is set) or Docker Compose postgres container
./scripts/backup-postgres.sh --output-dir ./backups

# Explicit production Compose file
./scripts/backup-postgres.sh \
  --mode docker \
  --compose-file deploy/docker/docker-compose.prod.yml \
  --output-dir /var/backups/neuroute
```

### Windows PowerShell
```powershell
# Docker Compose mode (uses bit-exact container file copy; safe against PowerShell stdout encoding)
.\scripts\backup-postgres.ps1 -OutputDir .\backups -Mode docker

# Native pg_dump mode (when pg_dump is installed locally and $env:DATABASE_URL is set)
.\scripts\backup-postgres.ps1 -OutputDir .\backups -Mode native
```

---

## 3. Restoring a Backup

Restore scripts enforce two safeguards:
1. Automatic verification of the accompanying `.sha256` checksum before modifying any database.
2. Explicit confirmation flag (`--confirm` / `-ConfirmRestore`) to prevent accidental overwrites.

### Safe Restore Drill into a Fresh Database (Recommended Before Production Recovery)
```bash
# Linux / macOS
./scripts/restore-postgres.sh \
  --file ./backups/neuroute-neuroute-20261221T020000Z.dump \
  --mode docker \
  --target-db neuroute_restore_drill \
  --create-db \
  --no-clean \
  --confirm
```

```powershell
# Windows PowerShell
.\scripts\restore-postgres.ps1 `
  -BackupFile .\backups\neuroute-neuroute-20261221T020000Z.dump `
  -Mode docker `
  -TargetDatabase neuroute_restore_drill `
  -CreateDatabase `
  -NoClean `
  -ConfirmRestore
```

### Full Production Recovery Procedure
1. **Stop write traffic** to `neuroute-server` (graceful drain via `docker compose stop server` or scale replicas to 0).
2. **Verify `NEUROUTE_MASTER_KEY_FILE`** matches the key version(s) present when the backup was created.
3. **Run restore** into the target PostgreSQL instance:
   ```bash
   ./scripts/restore-postgres.sh --file /var/backups/neuroute/<archive>.dump --confirm
   ```
4. **Start `neuroute-server`** and verify:
   - `GET /health` returns `200 OK`
   - `GET /ready` returns `200 OK` (`database.status = "up"`)
   - `GET /api/admin/providers` lists restored providers (`has_credential = true`)
   - `POST /api/admin/providers/{id}/test` succeeds (proving `NEUROUTE_MASTER_KEY_FILE` decrypts restored AEAD credentials)
   - Existing Virtual API keys (`nrk_*`) authenticate cleanly on `GET /v1/models`

---

## 4. Schema Migration & Forward-Recovery Policy (`NR-SRS-001 §9.7`)

- Always take a verified backup **before** upgrading NEUROUTE to a version containing new SQL migrations.
- NEUROUTE follows a **forward-recovery** migration strategy: destructive schema rollbacks are never assumed safe in production. If an upgrade requires reverting, restore the pre-upgrade PostgreSQL snapshot taken in Step 2 alongside the matching application container tag.
- To disable automatic startup migrations during controlled maintenance windows, set `NEUROUTE_DB_RUN_MIGRATIONS=false` and run migrations on a single controlled instance first.
