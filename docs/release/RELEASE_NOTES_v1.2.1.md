# NEUROUTE `v1.2.1` — Desktop Self-Healing Boot & Splash Reliability Fix

**Author:** Mochamad Yazid Firdaus ([@thegrownd](https://github.com/thegrownd))  
**License:** Apache-2.0

---

## What's Fixed in `v1.2.1`

1. **Self-Healing Local PostgreSQL Runtime (`os error 2` fix):**
   - NEUROUTE Desktop now validates that every required local PostgreSQL 16 binary (`initdb.exe`, `pg_ctl.exe`, `postgres.exe`, `psql.exe`, `share/postgres.bki`) is present before booting.
   - If a prior interrupted download, antivirus quarantine, or uninstall left behind an incomplete `pg-runtime/16.6.0` folder (or an incomplete `pgdata` folder without `PG_VERSION`/`postgresql.conf`), NEUROUTE automatically repairs and re-downloads it cleanly while strictly preserving initialized user databases.
2. **Zero-Freeze Splash Screen & Working Retry (`BootState` Tauri IPC):**
   - Eliminated a WebView2 timing race where rapid boot errors or completions occurred before `splash/index.html` loaded, leaving the splash bar stuck at 18%.
   - Added live `get_boot_state` polling + push synchronization, automatic fallback navigation once ready, an active **Coba Lagi** (`retry_boot`) button that restarts the Rust boot sequence, and a 1-click **Buka Folder Log** (`open_boot_folder`) shortcut.

---

## Included Release Artifacts

| Artifact | Description |
| :--- | :--- |
| `NEUROUTE_1.2.1_x64-setup.exe` | Windows 10/11 x64 Desktop Installer (NSIS — Recommended) |
| `NEUROUTE_1.2.1_x64_en-US.msi` | Windows 10/11 x64 Desktop Installer (MSI) |
| `neuroute-cli-v1.2.1-windows-x86_64.exe` | Windows x64 Local AI Agent CLI (Portable) |
| `neuroute-cli-v1.2.1-linux-x86_64.tar.gz` | Linux x86_64 Local AI Agent CLI |
| `neuroute-server-v1.2.1-windows-x86_64.zip` | Windows x64 Gateway Server + SQL Migrations |
| `neuroute-server-v1.2.1-linux-x86_64.tar.gz` | Linux x86_64 Gateway Server + SQL Migrations |
| `neuroute-dashboard-v1.2.1-dist.tar.gz` | Prebuilt Admin Dashboard Static SPA Bundle |
| `neuroute-openapi-v1.2.1.yaml` | OpenAPI 3.1.0 Specification |
| `SHA256SUMS.txt` | SHA-256 Verification Checksums for all artifacts |
