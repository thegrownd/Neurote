# NEUROUTE `v1.3.0` — Desktop Local AI Agent Skills (All Cloud & Free AIs) + Persistent Multi-Thread Chat History

**Author:** Mochamad Yazid Firdaus ([@thegrownd](https://github.com/thegrownd))  
**License:** Apache-2.0

---

## What's New in `v1.3.0`

1. **Skill Akses Laptop Langsung di Menu *Chat AI* (NEUROUTE Desktop):**
   - Tidak perlu lagi membuka CLI terpisah! Aktifkan toggle **Akses Laptop (Skill Agen Lokal)** di *Chat AI* untuk memberi AI **7 skill lokal** (`system_info`, `list_dir`, `read_file`, `search_files`, `write_file`, `edit_file`, dan `run_command` PowerShell/Terminal).
   - Dilengkapi tombol 1-klik **Pilih Folder** (dialog Windows Explorer native) + shortcut cepat (`Documents`, `Desktop`, `Downloads`, `Home`) dan **Kartu Persetujuan Interaktif (`Izinkan Aksi Ini` / `Tolak`)** sebelum setiap perintah terminal, perubahan file, atau pembacaan file sensitif dijalankan.
   - File kunci privat internal NEUROUTE (`master.key`, `*.secret`) diblokir keras agar tidak pernah bisa diakses agen.
2. **Mode Skill Universal — Kompatibel dengan Semua AI Cloud Gratisan (`ToolProtocol::Auto`):**
   - Bahkan jika Anda menggunakan model AI cloud gratisan yang belum mendeklarasikan `tool_calling = Supported` (seperti model gratis hasil *Auto-Discover* dari OpenRouter, DeepSeek, Groq, Gemini Free Tier, atau Ollama), NEUROUTE otomatis beralih ke **Mode Skill Universal** tanpa melanggar kebijakan kapabilitas ketat router (`FR-MOD-002`).
3. **Riwayat Percakapan Multi-Thread Persisten (Tidak Hilang Saat Ganti Halaman maupun Restart):**
   - State chat dan sesi agen yang sedang berjalan kini dikelola pada level atas aplikasi (`ChatSessionProvider`) sehingga berpindah menu (*Pasang AI*, *Beranda*, *Atur Pintar*, *Mode Pro*) tidak pernah menghapus pesan maupun memutus proses agen.
   - Mendukung daftar banyak percakapan (**`+ Chat Baru`**, pindah percakapan, hapus per percakapan, hapus semua, serta toggle simpan lokal) yang disimpan hanya di perangkat Anda (`%LOCALAPPDATA%\io.neuroute.desktop\local-chat-history.json`) — **nol prompt masuk ke database maupun log server (`NFR-PRIV-001`)**.

---

## Included Release Artifacts

| Artifact | Description |
| :--- | :--- |
| `NEUROUTE_1.3.0_x64-setup.exe` | Windows 10/11 x64 Desktop Installer (NSIS — Recommended) |
| `NEUROUTE_1.3.0_x64_en-US.msi` | Windows 10/11 x64 Desktop Installer (MSI) |
| `neuroute-cli-v1.3.0-windows-x86_64.exe` | Windows x64 Local AI Agent CLI (Portable) |
| `neuroute-cli-v1.3.0-linux-x86_64.tar.gz` | Linux x86_64 Local AI Agent CLI |
| `neuroute-server-v1.3.0-windows-x86_64.zip` | Windows x64 Gateway Server + SQL Migrations |
| `neuroute-server-v1.3.0-linux-x86_64.tar.gz` | Linux x86_64 Gateway Server + SQL Migrations |
| `neuroute-dashboard-v1.3.0-dist.tar.gz` | Prebuilt Admin Dashboard Static SPA Bundle |
| `neuroute-openapi-v1.3.0.yaml` | OpenAPI 3.1.0 Specification |
| `SHA256SUMS.txt` | SHA-256 Verification Checksums for all artifacts |
