# NEUROUTE `v1.2.3` — Desktop Upgrade Safety, Orphan PostgreSQL Auto-Cleanup & NSIS Hooks

**Author:** Mochamad Yazid Firdaus ([@thegrownd](https://github.com/thegrownd))  
**License:** Apache-2.0

---

## What's Fixed in `v1.2.3`

1. **Zero `Access is denied (os error 5)` on Upgrades & Recovery (`apps/desktop/src-tauri/src/postgres.rs`):**
   - If a previous NEUROUTE Desktop process was terminated abruptly (such as during an in-place Windows upgrade or forced close), an orphaned `postgres.exe` from `%LOCALAPPDATA%\io.neuroute.desktop\pg-runtime` could keep DLLs locked and block runtime self-healing.
   - NEUROUTE now automatically stops **only** orphaned `postgres.exe` processes strictly inside `%LOCALAPPDATA%\io.neuroute.desktop\pg-runtime\` (external/Docker/system PostgreSQL installations are never touched), clears stale `postmaster.pid` locks, resets read-only file flags, and retries cleanup smoothly before re-initializing.
2. **Clean Windows NSIS Upgrade & Uninstall Hooks (`apps/desktop/src-tauri/nsis/hooks.nsh`):**
   - Added `NSIS_HOOK_PREINSTALL` and `NSIS_HOOK_PREUNINSTALL` hooks so upgrading from one NEUROUTE Desktop version to the next gracefully shuts down the private embedded PostgreSQL instance before touching files.
3. **Graceful OS / Installer Exit Shutdown (`apps/desktop/src-tauri/src/lib.rs`):**
   - Handled `tauri::RunEvent::Exit` so closing the app from OS signals or installers runs the same graceful gateway & database shutdown as the System Tray **Keluar** action.

---

## Included Release Artifacts

| Artifact | Description |
| :--- | :--- |
| `NEUROUTE_1.2.3_x64-setup.exe` | Windows 10/11 x64 Desktop Installer (NSIS — Recommended) |
| `NEUROUTE_1.2.3_x64_en-US.msi` | Windows 10/11 x64 Desktop Installer (MSI) |
| `neuroute-cli-v1.2.3-windows-x86_64.exe` | Windows x64 Local AI Agent CLI (Portable) |
| `neuroute-cli-v1.2.3-linux-x86_64.tar.gz` | Linux x86_64 Local AI Agent CLI |
| `neuroute-server-v1.2.3-windows-x86_64.zip` | Windows x64 Gateway Server + SQL Migrations |
| `neuroute-server-v1.2.3-linux-x86_64.tar.gz` | Linux x86_64 Gateway Server + SQL Migrations |
| `neuroute-dashboard-v1.2.3-dist.tar.gz` | Prebuilt Admin Dashboard Static SPA Bundle |
| `neuroute-openapi-v1.2.3.yaml` | OpenAPI 3.1.0 Specification |
| `SHA256SUMS.txt` | SHA-256 Verification Checksums for all artifacts |
