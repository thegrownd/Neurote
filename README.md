<div align="center">

<img src="apps/desktop/src-tauri/icons/icon.png" alt="NEUROUTE Logo" width="128" />

<h1>NEUROUTE</h1>

---

**One API. Multiple AI providers. Intelligent routing.**  
Self-hosted AI Model Router, Native Desktop App & Local AI Agent built in Rust: native, fast, and zero-bloat.

<p>
  <a href="https://github.com/thegrownd/Neurote/releases/latest">
    <img src="https://img.shields.io/badge/RELEASE-v1.3.0-E05D44?style=for-the-badge&logo=github&logoColor=white" alt="Release v1.3.0" />
  </a>
  <a href="https://github.com/thegrownd/Neurote/releases">
    <img src="https://img.shields.io/github/downloads/thegrownd/Neurote/total?style=for-the-badge&label=DOWNLOADS&color=007EC6" alt="Downloads" />
  </a>
  <a href="https://github.com/thegrownd/Neurote/actions/workflows/ci.yml">
    <img src="https://img.shields.io/github/actions/workflow/status/thegrownd/Neurote/ci.yml?branch=main&style=for-the-badge&label=BUILD" alt="Build Status" />
  </a>
  <a href="https://github.com/thegrownd">
    <img src="https://img.shields.io/badge/AUTHOR-MOCHAMAD%20YAZID%20FIRDAUS-5865F2?style=for-the-badge&logo=github&logoColor=white" alt="Author Mochamad Yazid Firdaus" />
  </a>
</p>

<p>
  <img src="https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-0078D6?style=flat-square" alt="Platform Windows Linux macOS" />
  <img src="https://img.shields.io/badge/made%20with-Rust-CE422B?style=flat-square&logo=rust&logoColor=white" alt="Made with Rust" />
  <img src="https://img.shields.io/badge/desktop-Tauri%20v2%20%C2%B7%20no%20Electron-6366F1?style=flat-square" alt="Tauri v2 no Electron" />
  <a href="LICENSE">
    <img src="https://img.shields.io/badge/license-Apache--2.0-4C566A?style=flat-square" alt="License Apache-2.0" />
  </a>
  <a href="https://github.com/thegrownd/Neurote/stargazers">
    <img src="https://img.shields.io/github/stars/thegrownd/Neurote?style=flat-square&color=EAB308&logo=github" alt="GitHub Stars" />
  </a>
</p>

<p>
  <a href="https://github.com/thegrownd/Neurote/releases/latest/download/NEUROUTE_1.3.0_x64-setup.exe"><strong>Download NEUROUTE Setup (.exe)</strong></a>
  &nbsp;&middot;&nbsp;
  <a href="https://github.com/thegrownd/Neurote/releases/latest/download/NEUROUTE_1.3.0_x64_en-US.msi">Download MSI</a>
  &nbsp;&middot;&nbsp;
  <a href="https://github.com/thegrownd/Neurote/releases/latest/download/neuroute-cli-v1.3.0-windows-x86_64.exe">Download Local Agent CLI</a>
  &nbsp;&middot;&nbsp;
  <a href="https://github.com/thegrownd/Neurote/releases">All Releases</a>
  &nbsp;&middot;&nbsp;
  <a href="#download--installation">Install</a>
  &nbsp;&middot;&nbsp;
  <a href="#whats-inside">What's inside</a>
  &nbsp;&middot;&nbsp;
  <a href="#benchmarks">Benchmarks</a>
  &nbsp;&middot;&nbsp;
  <a href="#complete-documentation">Docs</a>
</p>

</div>

---

## Download & Installation

### 1. NEUROUTE Desktop — Windows Installer (Zero Docker, Zero Terminal)

Cocok untuk pengguna biasa maupun developer yang ingin langsung pakai tanpa repot Docker atau terminal. Sudah termasuk **Rust Gateway**, **Mode Sederhana & Mode Pro**, serta **Managed Local PostgreSQL 16** privat yang otomatis aktif di komputer Anda.

| Package | Platform | Format | Size | Direct GitHub Download |
| :--- | :--- | :--- | :---: | :--- |
| **NEUROUTE Desktop Setup** *(Recommended)* | Windows 10 / 11 x64 | `.exe` (NSIS) | ~6.10 MB | [Download `NEUROUTE_1.3.0_x64-setup.exe`](https://github.com/thegrownd/Neurote/releases/latest/download/NEUROUTE_1.3.0_x64-setup.exe) |
| **NEUROUTE Desktop MSI** | Windows 10 / 11 x64 | `.msi` (WiX) | ~9.21 MB | [Download `NEUROUTE_1.3.0_x64_en-US.msi`](https://github.com/thegrownd/Neurote/releases/latest/download/NEUROUTE_1.3.0_x64_en-US.msi) |
| **NEUROUTE Local AI Agent CLI** | Windows x64 | `.exe` (Portable) | ~5.5 MB | [Download `neuroute-cli-v1.3.0-windows-x86_64.exe`](https://github.com/thegrownd/Neurote/releases/latest/download/neuroute-cli-v1.3.0-windows-x86_64.exe) |
| **NEUROUTE Server + CLI + Dashboard** | Linux / Windows | `.tar.gz` / `.zip` | — | [Browse All Release Artifacts (`v1.3.0`)](https://github.com/thegrownd/Neurote/releases/latest) |

> **Cara pakai Desktop dalam 3 langkah:** Install `NEUROUTE_1.3.0_x64-setup.exe` → klik **"Mulai Cepat (Masuk Langsung)"** → tempel API Key AI Anda di menu **Pasang AI** (OpenAI, Claude, Gemini Free Tier, OpenRouter, Groq, DeepSeek, Ollama) → langsung pakai di **Chat AI** dengan **Skill Akses Laptop (Terminal & File)** dan **Riwayat Chat Tersimpan**!

### 2. Self-Hosted Server (1-Click Launcher atau Docker Compose)

**Option A — 1-Click Local App Launcher:**

```powershell
# Windows: klik ganda NEUROUTE.bat atau jalankan:
.\scripts\start-neuroute.ps1

# Linux / macOS:
./scripts/start-neuroute.sh
```

**Option B — Docker Compose:**

```bash
docker compose up -d --build
curl http://127.0.0.1:8080/health
curl http://127.0.0.1:8080/ready
curl http://127.0.0.1:8080/metrics
```

Production stack dengan **Prometheus + Grafana** (`127.0.0.1:9090`, `127.0.0.1:3001`):

```bash
docker compose -f deploy/docker/docker-compose.prod.yml --profile monitoring up -d --build
```

---

## What's Inside

| Module | Highlights |
| :--- | :--- |
| **Native Desktop App (`apps/desktop`)** | Dibangun dengan **Tauri v2 + Rust** (tanpa Electron), **Managed Local PostgreSQL 16** (nol Docker), Splash Screen progres, System Tray background mode, Windows Autostart, 1-click Local Personal Mode + Kunci Password opsional, serta proteksi otomatis *port shadowing* Windows. |
| **Simple Mode + Pro Mode (`apps/dashboard`)** | Tampilan default ramah pemula (**5 menu** berbahasa Indonesia: *Beranda*, *Chat AI*, *Pasang AI*, *Atur Pintar*, *Hubungkan Aplikasi*), tombol 1-klik ke **Mode Pro / Admin** (10 layar kontrol penuh), toggle **Tema Terang / Gelap**, dan penerjemah error otomatis. |
| **Local AI Agent CLI (`crates/neuroute-agent`, `apps/cli`)** | Agen AI lokal 100% Rust (`RFC-001`) dengan 6 tool (`read_file`, `write_file`, `edit_file`, `list_dir`, `search_files`, `run_command`), sandbox path kanonis, deteksi file sensitif (`.env`, `*.key`), timeout shell, privasi *in-memory*, dan konfirmasi `[y/N]` sebelum mengubah file atau menjalankan terminal. |
| **Unified OpenAI-Compatible API (`v1` Frozen)** | `POST /v1/chat/completions` (JSON & SSE streaming incremental tanpa forced buffering), `GET /v1/models`, `GET /health`, `GET /ready`, `GET /metrics` dengan 11 kode error kanonik. |
| **4 Contract-Tested P0 Providers** | **OpenAI**, **Anthropic**, **Google Gemini**, dan **OpenAI-Compatible** (Groq, DeepSeek, Mistral, OpenRouter, Ollama) dengan enkripsi kredensial **AES-256-GCM AEAD** (`NEUROUTE_MASTER_KEY_FILE`), proteksi **SSRF**, live Auto-Discover Models, serta multi-turn *parallel tool calling*. |
| **Intelligent Routing & Safe Failover** | 8 strategi deterministik (`Direct`, `Priority`, `Lowest Cost`, `Lowest Latency`, `Weighted`, `Round Robin`, `Availability First`, `Capability Match`), strict capabilities (`Unknown ≠ Supported`), nol *silent model substitution*, 9 kelas error, safe retry, dan per-provider circuit breaker. |
| **Security & Honest Accounting** | Hash-only Virtual API Keys (`nrk_*`), 5 peran RBAC + isolasi organisasi di backend, sesi `HttpOnly`/`Secure`/`SameSite` + CSRF, Argon2id, deep redaction log (nol prompt/secret), pencatatan token jujur, dan histori harga `model_pricing` immutable. |

---

## Local AI Agent CLI (`neuroute-cli`)

Hubungkan terminal lokal Anda ke provider AI gratis maupun berbayar (Gemini Free Tier, Groq, DeepSeek, OpenAI, Claude, Ollama) melalui `neuroute-server` atau **NEUROUTE Desktop**:

```powershell
# Build dari source (atau unduh binary langsung di tabel Release di atas)
cargo build --release -p neuroute-cli

# Mode Single-Prompt (aksi baca otomatis; tulis file & perintah shell wajib konfirmasi [y/N])
.\target\release\neuroute-cli.exe --gateway-url http://127.0.0.1:8080 --model gemini-3.5-flash-lite "Lihat isi folder ini lalu buatkan file catatan.txt berisi ringkasannya"

# Mode Chat Interaktif (REPL: /help, /models, /model, /approval, /workspace, /clear, /exit)
.\target\release\neuroute-cli.exe --gateway-url http://127.0.0.1:8080
```

> **Catatan Tool Calling (`FR-MOD-002`):** Pastikan model yang dipilih memiliki capability `tool_calling = Supported` pada Model Registry di NEUROUTE Dashboard.

---

## Benchmarks

Pengukuran jujur dan dapat direproduksi (Intel Core i5-7200U 2C/4T, 11.9 GB RAM, `rustc 1.100.1`, PostgreSQL 16, `grafana/k6:0.54.0` — detail lengkap di [benchmarks/BENCHMARK_REPORT.md](benchmarks/BENCHMARK_REPORT.md)):

| Metric | Measured Result |
| :--- | :--- |
| **Pure Gateway Overhead** (`POST /v1/chat/completions`, Criterion `--release`) | **50.6 µs (0.051 ms)** *(target SRS P95 < 20 ms)* |
| **Deterministic Router Engine** (10 candidates / 50 candidates) | **28.5–30.4 µs** / **113–173 µs** |
| **Live Throughput (`k6` + Docker Server + PostgreSQL)** | **350.17 req/s** (`10,515` req, **0.00% error**, `/health` P95 **2.18 ms**) |
| **Live SSE Streaming (`k6` incremental pass-through)** | **121.12 streams/s** (`1,839` streams, **0.00% error**, TTFB delta **0.21 ms**) |
| **NEUROUTE Desktop Warm Startup** (Managed PostgreSQL 16 + 7 migrations + SPA) | **1.10 s** *(cold first-run initdb: 6.28 s)* |
| **Standalone Binaries Size** (`neuroute-desktop` NSIS / `neuroute-cli.exe`) | **5.86 MB** installer / **5.49 MB** CLI |

---

## Version History

| Version | Milestone | Highlights |
| :---: | :--- | :--- |
| **`v1.3.0`** *(Latest)* | **Desktop Local AI Agent Skills (All Cloud & Free AIs) + Persistent Multi-Thread Chat History** | Integrated 7 local laptop skills (`system_info`, `list_dir`, `read_file`, `write_file`, `edit_file`, `search_files`, `run_command` PowerShell/Terminal) directly into Desktop **Chat AI** with interactive **`Izinkan`/`Tolak`** approval cards, native OS folder picker, **Universal Cloud Skill Protocol** (works even on free cloud models without native `tools`), and multi-thread persistent local chat history across page switches & app restarts |
| **`v1.2.3`** | **Desktop Upgrade Safety, Orphan Postgres Auto-Cleanup & NSIS Hooks** | Automatic termination of orphaned NEUROUTE-owned `postgres.exe` locks (`os error 5` fix), retry directory cleanup, NSIS `PREINSTALL`/`PREUNINSTALL` hooks, and clean `RunEvent::Exit` shutdown |
| **`v1.2.2`** | **Gemini Active Model Presets, Upstream Error Fidelity & Interactive Model Picker** | Updated Google Gemini presets (`gemini-3.5-flash-lite`, `gemini-flash-latest`), honest upstream error display (including HTTP `402` balance & `404` deprecation), searchable model picker in *Pasang AI*, and auto-synced streaming toggle in *Chat AI* |
| **`v1.2.1`** | **Desktop Self-Healing Boot & Splash Reliability Fix** | Automatic repair of incomplete local PostgreSQL runtime/pgdata extractions, zero-race-condition `BootState` Tauri IPC splash screen, working active Retry & Open Log Folder actions |
| **`v1.2.0`** | **Native Desktop App, Simple Mode & Local AI Agent (`RFC-001`)** | Tauri v2 Windows `.exe`/`.msi` installers, Managed Local PostgreSQL 16, Mode Sederhana + Tema Gelap/Terang, plus `crates/neuroute-agent` & `apps/cli` (`neuroute-cli`) |
| **`v1.1.0`** | **Soft-Code & Plug-and-Play Experience** | 1-click launcher `NEUROUTE.bat`, Single-Port App Mode, First-Run Setup Wizard, 1-click Provider Presets, Auto-Discover Models, Visual Routing Builder, Built-in Playground, Hot-Reload Runtime Settings |
| **`v1.0.0`** | **Stable Release (`AC-001`–`AC-054`)** | Frozen `/v1` API contract, 12-crate Rust Modular Monolith, 4 P0 provider adapters, deterministic routing/failover, Virtual API keys, RBAC, Admin Dashboard, Prometheus/OTel, graceful shutdown, backup/restore |

Lihat riwayat lengkap di [CHANGELOG.md](CHANGELOG.md).

---

## Complete Documentation

| Guide | Path |
| :--- | :--- |
| Architecture Overview & Local Agent RFC | [docs/architecture/ARCHITECTURE.md](docs/architecture/ARCHITECTURE.md) & [RFC-001-local-agent.md](docs/architecture/RFC-001-local-agent.md) |
| API Reference & OpenAPI 3.1.0 | [docs/api/API_REFERENCE.md](docs/api/API_REFERENCE.md) & [docs/api/openapi.yaml](docs/api/openapi.yaml) |
| API Stability & Versioning Policy | [docs/api/VERSIONING.md](docs/api/VERSIONING.md) |
| Providers & Intelligent Routing Guide | [docs/user-guide/PROVIDERS_AND_ROUTING.md](docs/user-guide/PROVIDERS_AND_ROUTING.md) |
| Deployment & Operations Guide | [docs/user-guide/DEPLOYMENT.md](docs/user-guide/DEPLOYMENT.md) |
| PostgreSQL Backup & Restore Runbook | [docs/user-guide/BACKUP_RESTORE.md](docs/user-guide/BACKUP_RESTORE.md) |
| Troubleshooting Guide | [docs/user-guide/TROUBLESHOOTING.md](docs/user-guide/TROUBLESHOOTING.md) |
| Security Architecture & Checklist | [docs/security/SECURITY.md](docs/security/SECURITY.md) |
| Developer Setup & Testing Guide | [docs/development/DEVELOPMENT.md](docs/development/DEVELOPMENT.md) |
| Honest Benchmark Report | [benchmarks/BENCHMARK_REPORT.md](benchmarks/BENCHMARK_REPORT.md) |
| Release Notes & Changelog | [docs/release/RELEASE_NOTES_v1.3.0.md](docs/release/RELEASE_NOTES_v1.3.0.md) & [CHANGELOG.md](CHANGELOG.md) |
| Full Traceability Matrix (`AC-001`–`054`) | [docs/release/TRACEABILITY_MATRIX.md](docs/release/TRACEABILITY_MATRIX.md) |
| Contributing Guide | [CONTRIBUTING.md](CONTRIBUTING.md) |

---

## Author & Maintainer

Created and maintained by **Mochamad Yazid Firdaus** ([@thegrownd](https://github.com/thegrownd)) — `thegrownd17@gmail.com`.

Contributions, issues, and feature requests are welcome! See [CONTRIBUTING.md](CONTRIBUTING.md) to get started.

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
