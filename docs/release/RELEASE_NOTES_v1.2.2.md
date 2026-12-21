# NEUROUTE `v1.2.2` — Gemini Active Presets, Honest Upstream Errors & Interactive Model Picker

**Author:** Mochamad Yazid Firdaus ([@thegrownd](https://github.com/thegrownd))  
**License:** Apache-2.0

---

## What's Fixed & Improved in `v1.2.2`

1. **Updated Google Gemini Model Presets (`AIza...` & `AQ....` keys):**
   - Default Google Gemini presets now select current active & evergreen models (`gemini-3.5-flash-lite`, `gemini-flash-latest`, `gemini-3.5-flash`) instead of legacy models (`gemini-2.5-flash` / `2.0-flash`) retired by Google for new API keys.
2. **Honest Upstream Error Reporting (`404` Model Retirement & `402` Billing/Balance):**
   - `neuroute-providers` now preserves redacted upstream error messages across HTTP `401`/`402`/`403`/`404`/`5xx` and maps HTTP `402 Payment Required` (such as DeepSeek *Insufficient Balance*) to `FORBIDDEN` so empty balances never falsely trip outage circuit breakers.
   - `Chat AI` now shows the real provider reason (e.g. Google's exact recommended replacement model) alongside friendly Indonesian guidance and the `request_id` instead of hiding it behind a generic *"Model AI Belum Terpasang"*.
3. **Interactive Model Picker & Automatic Streaming Sync:**
   - **"Cari Model Lain"** in **Pasang AI** now opens a searchable checklist ranking standard chat models above specialty TTS/image/robotics previews, and active model badges include a quick `×` button to disable retired models cleanly.
   - **Chat AI** automatically switches to non-streaming mode when selecting custom discovered models whose `streaming` capability is `Unknown` (strictly upholding `FR-MOD-002`).

---

## Included Release Artifacts

| Artifact | Description |
| :--- | :--- |
| `NEUROUTE_1.2.2_x64-setup.exe` | Windows 10/11 x64 Desktop Installer (NSIS — Recommended) |
| `NEUROUTE_1.2.2_x64_en-US.msi` | Windows 10/11 x64 Desktop Installer (MSI) |
| `neuroute-cli-v1.2.2-windows-x86_64.exe` | Windows x64 Local AI Agent CLI (Portable) |
| `neuroute-cli-v1.2.2-linux-x86_64.tar.gz` | Linux x86_64 Local AI Agent CLI |
| `neuroute-server-v1.2.2-windows-x86_64.zip` | Windows x64 Gateway Server + SQL Migrations |
| `neuroute-server-v1.2.2-linux-x86_64.tar.gz` | Linux x86_64 Gateway Server + SQL Migrations |
| `neuroute-dashboard-v1.2.2-dist.tar.gz` | Prebuilt Admin Dashboard Static SPA Bundle |
| `neuroute-openapi-v1.2.2.yaml` | OpenAPI 3.1.0 Specification |
| `SHA256SUMS.txt` | SHA-256 Verification Checksums for all artifacts |
