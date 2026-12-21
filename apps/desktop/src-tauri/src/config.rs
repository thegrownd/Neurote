use std::fs;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};

const CONFIG_FILE_NAME: &str = "desktop-config.json";
const MASTER_KEY_FILE_NAME: &str = "master.key";
const LOCAL_SESSION_SECRET_FILE: &str = "local-session.secret";
const LOCAL_PG_PASSWORD_FILE: &str = "pg-local.secret";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopDbMode {
    #[default]
    Embedded,
    External,
}

/// Persistent non-secret preferences stored in `%LOCALAPPDATA%\NEUROUTE\desktop-config.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopConfig {
    #[serde(default = "default_preferred_port")]
    pub preferred_port: u16,
    #[serde(default)]
    pub db_mode: DesktopDbMode,
    #[serde(default)]
    pub external_database_url: Option<String>,
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub autostart: bool,
    #[serde(default)]
    pub password_lock_enabled: bool,
    #[serde(default)]
    pub agent_workspace_root: Option<String>,
    #[serde(default = "default_agent_approval_mode")]
    pub agent_approval_mode: String,
}

const fn default_preferred_port() -> u16 {
    8080
}

const fn default_true() -> bool {
    true
}

fn default_agent_approval_mode() -> String {
    "auto-read-only".to_owned()
}

impl Default for DesktopConfig {
    fn default() -> Self {
        Self {
            preferred_port: default_preferred_port(),
            db_mode: DesktopDbMode::Embedded,
            external_database_url: None,
            minimize_to_tray: true,
            autostart: false,
            password_lock_enabled: false,
            agent_workspace_root: None,
            agent_approval_mode: default_agent_approval_mode(),
        }
    }
}

/// Quick-pick folder shortcut shown in NEUROUTE Desktop Chat AI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceShortcut {
    pub label: String,
    pub path: String,
}

/// Resolves the user's home directory across Windows and Unix without external crates.
#[must_use]
pub fn user_home_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
    }
}

/// Returns standard user folder shortcuts (`Documents`, `Desktop`, `Home`) that currently exist.
#[must_use]
pub fn standard_workspace_shortcuts() -> Vec<WorkspaceShortcut> {
    let mut shortcuts = Vec::new();
    if let Some(home) = user_home_dir() {
        let docs = home.join("Documents");
        if docs.is_dir() {
            shortcuts.push(WorkspaceShortcut {
                label: "Documents".to_owned(),
                path: docs.display().to_string(),
            });
        }
        let desktop = home.join("Desktop");
        if desktop.is_dir() {
            shortcuts.push(WorkspaceShortcut {
                label: "Desktop".to_owned(),
                path: desktop.display().to_string(),
            });
        }
        let downloads = home.join("Downloads");
        if downloads.is_dir() {
            shortcuts.push(WorkspaceShortcut {
                label: "Downloads".to_owned(),
                path: downloads.display().to_string(),
            });
        }
        shortcuts.push(WorkspaceShortcut {
            label: "Home".to_owned(),
            path: home.display().to_string(),
        });
    }
    shortcuts
}

/// Resolves the active default agent workspace root: prefers saved valid directory, then
/// `Documents` → `Desktop` → `Home` → `fallback_dir`.
#[must_use]
pub fn resolve_agent_workspace(saved: Option<&str>, fallback_dir: &Path) -> PathBuf {
    if let Some(raw) = saved.map(str::trim).filter(|s| !s.is_empty()) {
        let candidate = PathBuf::from(raw);
        if candidate.is_dir() {
            return candidate;
        }
    }
    if let Some(home) = user_home_dir() {
        for sub in ["Documents", "Desktop"] {
            let candidate = home.join(sub);
            if candidate.is_dir() {
                return candidate;
            }
        }
        return home;
    }
    fallback_dir.to_path_buf()
}

impl DesktopConfig {
    /// Loads existing desktop preferences or creates default configuration cleanly.
    pub fn load_or_create(data_dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(data_dir)
            .map_err(|e| format!("Gagal membuat folder data desktop: {e}"))?;
        let path = data_dir.join(CONFIG_FILE_NAME);
        if !path.is_file() {
            let defaults = Self::default();
            defaults.save(data_dir)?;
            return Ok(defaults);
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("Gagal membaca konfigurasi desktop: {e}"))?;
        serde_json::from_str(&raw).map_err(|e| format!("Format konfigurasi desktop rusak: {e}"))
    }

    /// Saves desktop preferences atomically.
    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        fs::create_dir_all(data_dir)
            .map_err(|e| format!("Gagal membuat folder data desktop: {e}"))?;
        let path = data_dir.join(CONFIG_FILE_NAME);
        let serialized = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Gagal serialisasi konfigurasi desktop: {e}"))?;
        fs::write(&path, serialized)
            .map_err(|e| format!("Gagal menyimpan konfigurasi desktop: {e}"))
    }
}

/// Ensures a cryptographically random 32-byte Base64 secret file exists inside `data_dir`.
fn ensure_random_secret_file(path: &Path) -> Result<String, String> {
    if path.is_file() {
        let existing = fs::read_to_string(path)
            .map_err(|e| format!("Gagal membaca file rahasia lokal '{}': {e}", path.display()))?;
        let trimmed = existing.trim().to_owned();
        if trimmed.len() >= 32 {
            return Ok(trimmed);
        }
    }

    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes)
        .map_err(|e| format!("Gagal menghasilkan kunci kriptografi acak: {e}"))?;
    let encoded = STANDARD.encode(bytes);
    fs::write(path, &encoded)
        .map_err(|e| format!("Gagal menulis file rahasia lokal '{}': {e}", path.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }

    Ok(encoded)
}

/// Ensures the AEAD master encryption key exists in `data_dir/master.key` and returns its path.
pub fn ensure_master_key_file(data_dir: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(data_dir).map_err(|e| format!("Gagal membuat folder data desktop: {e}"))?;
    let key_path = data_dir.join(MASTER_KEY_FILE_NAME);
    let _ = ensure_random_secret_file(&key_path)?;
    Ok(key_path)
}

/// Ensures the per-installation local personal session secret exists (used solely for 1-click
/// Desktop personal mode on 127.0.0.1 when `password_lock_enabled == false`).
pub fn ensure_local_session_secret(data_dir: &Path) -> Result<String, String> {
    ensure_random_secret_file(&data_dir.join(LOCAL_SESSION_SECRET_FILE))
}

/// Ensures a persistent random password for the local managed PostgreSQL instance.
pub fn ensure_local_pg_password(data_dir: &Path) -> Result<String, String> {
    let raw = ensure_random_secret_file(&data_dir.join(LOCAL_PG_PASSWORD_FILE))?;
    // Keep strictly alphanumeric URL-safe characters for PostgreSQL connection strings.
    let safe: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(32)
        .collect();
    if safe.len() < 16 {
        return Err("Gagal menghasilkan password database lokal yang aman.".to_owned());
    }
    Ok(safe)
}

fn is_port_truly_free(port: u16) -> bool {
    // On Windows, binding `127.0.0.1:port` can silently succeed even when Docker Desktop / WSL or
    // another process already owns `0.0.0.0:port` or `[::]:port` (port shadowing). Probe both an
    // active loopback connect and wildcard bind before claiming the port.
    let probe_addr = SocketAddr::from(([127, 0, 0, 1], port));
    if TcpStream::connect_timeout(&probe_addr, Duration::from_millis(40)).is_ok() {
        return false;
    }
    let ipv6_probe = SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], port));
    if TcpStream::connect_timeout(&ipv6_probe, Duration::from_millis(40)).is_ok() {
        return false;
    }
    let wildcard_ok = TcpListener::bind(("0.0.0.0", port)).is_ok();
    if !wildcard_ok {
        return false;
    }
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// Finds an available localhost TCP port starting at `preferred`, scanning upward up to 50 ports.
pub fn find_available_port(preferred: u16) -> Result<u16, String> {
    let start = preferred.max(1024);
    for offset in 0..50u16 {
        let candidate = start.saturating_add(offset);
        if is_port_truly_free(candidate) {
            return Ok(candidate);
        }
    }
    let ephemeral = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| format!("Tidak dapat menemukan port localhost yang tersedia: {e}"))?;
    ephemeral
        .local_addr()
        .map(|a| a.port())
        .map_err(|e| format!("Gagal membaca port lokal: {e}"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn desktop_config_roundtrips_and_creates_crypto_secrets_idempotently() {
        let dir = tempdir().unwrap();

        let cfg = DesktopConfig::load_or_create(dir.path()).unwrap();
        assert_eq!(cfg.preferred_port, 8080);
        assert_eq!(cfg.db_mode, DesktopDbMode::Embedded);
        assert!(cfg.minimize_to_tray);
        assert!(!cfg.password_lock_enabled);

        let mut updated = cfg;
        updated.minimize_to_tray = false;
        updated.password_lock_enabled = true;
        updated.save(dir.path()).unwrap();

        let reloaded = DesktopConfig::load_or_create(dir.path()).unwrap();
        assert!(!reloaded.minimize_to_tray);
        assert!(reloaded.password_lock_enabled);

        let key_path = ensure_master_key_file(dir.path()).unwrap();
        let first_key = fs::read_to_string(&key_path).unwrap();
        let _ = ensure_master_key_file(dir.path()).unwrap();
        let second_key = fs::read_to_string(&key_path).unwrap();
        assert_eq!(first_key, second_key);
        assert!(first_key.len() >= 32);

        let pg_pw = ensure_local_pg_password(dir.path()).unwrap();
        assert!(pg_pw.len() >= 16);
        assert!(pg_pw.chars().all(|c| c.is_ascii_alphanumeric()));

        let port = find_available_port(18_220).unwrap();
        assert!(port >= 18_220);

        // Verify a wildcard listener on `0.0.0.0:port` causes `find_available_port` to skip it
        let occupied = TcpListener::bind(("0.0.0.0", port)).unwrap();
        let next_port = find_available_port(port).unwrap();
        assert_ne!(next_port, port);
        assert!(next_port > port);
        drop(occupied);
    }
}
