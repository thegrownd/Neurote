# NEUROUTE `v1.2.0` — Native Desktop App, Simple Mode & Local AI Agent CLI

**Author:** Mochamad Yazid Firdaus ([@thegrownd](https://github.com/thegrownd))  
**License:** Apache-2.0

---

## Highlights

### 1. NEUROUTE Desktop (`apps/desktop` — Tauri v2 + Rust)
- **Native Windows Installers:** `NEUROUTE_1.2.0_x64-setup.exe` (NSIS, ~5.86 MB) and `NEUROUTE_1.2.0_x64_en-US.msi` (WiX, ~8.86 MB) with custom NEUROUTE icon and System Tray integration — zero Electron, zero Docker required.
- **Managed Local PostgreSQL 16 (`postgresql_embedded`):** Automatically downloads once and persists a private local PostgreSQL 16 engine inside `%LOCALAPPDATA%\io.neuroute.desktop\`, complete with an auto-generated local AES-256-GCM master key, automatic Windows port-shadowing avoidance (`8080`+), and an optional switch to External PostgreSQL.
- **1-Click Local Personal Mode:** Instant local session cookie (`HttpOnly` + `X-CSRF-Token`) via `POST /api/desktop/quick-enter` with toggleable Password Lock, Minimize-to-Tray background gateway mode, and optional Windows Autostart.

### 2. Mode Sederhana (Simple Mode) + Pro Mode + Dark/Light Theme (`apps/dashboard`)
- Beginner-friendly Indonesian default experience (**Beranda**, **Chat AI**, **Pasang AI**, **Atur Pintar**, **Hubungkan Aplikasi**) with 1-click switching to full **Mode Pro / Admin** (10 management screens), instant **Dark / Light Theme** toggle, and plain-language error guidance.

### 3. NEUROUTE Local AI Agent CLI (`RFC-001` — `crates/neuroute-agent` & `apps/cli`)
- Standalone 100% Rust local workspace agent (`neuroute-cli`, ~5.49 MB on Windows) connecting your PC to any tool-capable AI model registered in NEUROUTE (Gemini Free Tier, Groq, DeepSeek, OpenAI, Anthropic, Ollama).
- **Defense-in-Depth Safety:** Canonical workspace sandbox blocking path traversal (`../`), external absolute paths, UNC prefixes, and symlink escapes; sensitive-file protection (`.env`, `master.key`, `*.pem`, `*.key`); bounded PowerShell/`sh` command timeout + `kill_on_drop`; in-memory-only privacy; and interactive `[y/N]` confirmation by default (`AutoReadOnly`).
- **Multi-Turn Parallel Tool Calling Hardening:** `GeminiAdapter` and `AnthropicAdapter` now coalesce consecutive `MessageRole::Tool` responses into a single `"user"` turn for seamless multi-tool agent loops.

---

## Included Release Artifacts

| Artifact | Description |
| :--- | :--- |
| `NEUROUTE_1.2.0_x64-setup.exe` | Windows 10/11 x64 Desktop Installer (NSIS — Recommended) |
| `NEUROUTE_1.2.0_x64_en-US.msi` | Windows 10/11 x64 Desktop Installer (MSI) |
| `neuroute-cli-v1.2.0-windows-x86_64.exe` | Windows x64 Local AI Agent CLI (Portable) |
| `neuroute-cli-v1.2.0-linux-x86_64.tar.gz` | Linux x86_64 Local AI Agent CLI |
| `neuroute-server-v1.2.0-windows-x86_64.zip` | Windows x64 Gateway Server + SQL Migrations |
| `neuroute-server-v1.2.0-linux-x86_64.tar.gz` | Linux x86_64 Gateway Server + SQL Migrations |
| `neuroute-dashboard-v1.2.0-dist.tar.gz` | Prebuilt Admin Dashboard Static SPA Bundle |
| `neuroute-openapi-v1.2.0.yaml` | OpenAPI 3.1.0 Specification |
| `SHA256SUMS.txt` | SHA-256 Verification Checksums for all artifacts |
