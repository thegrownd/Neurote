use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::error::AgentError;

/// Strict workspace boundary guard preventing path traversal (`../`), external absolute paths,
/// Windows UNC escapes, and symlink/junction escapes outside the active workspace directory.
#[derive(Debug, Clone)]
pub struct WorkspaceSandbox {
    canonical_root: PathBuf,
    display_root: String,
}

impl WorkspaceSandbox {
    /// Creates a new sandbox anchored at the canonical form of `root`.
    ///
    /// # Errors
    /// Returns [`AgentError::Config`] if `root` does not exist or is not a directory.
    pub fn new(root: impl AsRef<Path>) -> Result<Self, AgentError> {
        let root_ref = root.as_ref();
        if !root_ref.exists() {
            return Err(AgentError::Config(format!(
                "Direktori workspace '{}' tidak ditemukan.",
                root_ref.display()
            )));
        }
        if !root_ref.is_dir() {
            return Err(AgentError::Config(format!(
                "Path workspace '{}' bukan sebuah direktori.",
                root_ref.display()
            )));
        }
        let canonical_root = fs::canonicalize(root_ref).map_err(|err| {
            AgentError::Config(format!(
                "Gagal menyelesaikan path kanonis workspace '{}': {err}",
                root_ref.display()
            ))
        })?;
        let display_root = strip_windows_verbatim_prefix(&canonical_root);
        Ok(Self {
            canonical_root,
            display_root,
        })
    }

    /// Returns the canonical workspace root path.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.canonical_root
    }

    /// Returns a human-friendly workspace root path (without Windows `\\?\` verbatim prefix).
    #[must_use]
    pub fn display_root(&self) -> &str {
        &self.display_root
    }

    /// Resolves an existing file or directory strictly inside the workspace boundary.
    ///
    /// # Errors
    /// Returns [`AgentError::PathViolation`] if the path is invalid, does not exist, or resolves
    /// outside the canonical workspace root (including via symlinks/junctions).
    pub fn resolve_existing(&self, requested: &str) -> Result<PathBuf, AgentError> {
        let candidate = self.build_candidate_path(requested)?;
        if !candidate.exists() {
            return Err(AgentError::PathViolation(format!(
                "Path '{}' tidak ditemukan di dalam workspace.",
                requested.trim()
            )));
        }
        let canonical = fs::canonicalize(&candidate).map_err(|err| {
            AgentError::PathViolation(format!(
                "Gagal memverifikasi path '{}': {err}",
                requested.trim()
            ))
        })?;
        if !canonical.starts_with(&self.canonical_root) {
            return Err(AgentError::PathViolation(format!(
                "Path '{}' mengarah ke luar batas workspace.",
                requested.trim()
            )));
        }
        if Self::is_neuroute_internal_secret_path(&canonical) {
            return Err(AgentError::PathViolation(
                "Akses ke file kunci rahasia internal NEUROUTE diblokir demi keamanan.".to_owned(),
            ));
        }
        Ok(canonical)
    }

    /// Resolves a target path for creating or overwriting a file strictly inside the workspace.
    ///
    /// Walks up to the nearest existing ancestor, canonicalizes it to defeat symlink/junction
    /// escapes, verifies it lies within `canonical_root`, and ensures all remaining segments are
    /// plain normal path components (never `..`, root, or Windows prefix).
    ///
    /// # Errors
    /// Returns [`AgentError::PathViolation`] if the path escapes or would escape the workspace.
    pub fn resolve_for_write(&self, requested: &str) -> Result<PathBuf, AgentError> {
        let candidate = self.build_candidate_path(requested)?;

        if candidate.exists() {
            let canonical = fs::canonicalize(&candidate).map_err(|err| {
                AgentError::PathViolation(format!(
                    "Gagal memverifikasi target tulis '{}': {err}",
                    requested.trim()
                ))
            })?;
            if !canonical.starts_with(&self.canonical_root) {
                return Err(AgentError::PathViolation(format!(
                    "Target tulis '{}' berada di luar workspace.",
                    requested.trim()
                )));
            }
            if Self::is_neuroute_internal_secret_path(&canonical) {
                return Err(AgentError::PathViolation(
                    "Modifikasi file kunci rahasia internal NEUROUTE diblokir demi keamanan."
                        .to_owned(),
                ));
            }
            return Ok(canonical);
        }

        // Walk upward until we locate an existing ancestor directory, collecting trailing names.
        let mut cursor: &Path = &candidate;
        let mut trailing_names = Vec::new();
        while !cursor.exists() {
            let file_name = cursor.file_name().ok_or_else(|| {
                AgentError::PathViolation(format!(
                    "Target tulis '{}' berada di luar workspace.",
                    requested.trim()
                ))
            })?;
            trailing_names.push(file_name.to_os_string());
            cursor = cursor.parent().ok_or_else(|| {
                AgentError::PathViolation(format!(
                    "Target tulis '{}' tidak memiliki parent valid di dalam workspace.",
                    requested.trim()
                ))
            })?;
        }

        let canonical_ancestor = fs::canonicalize(cursor).map_err(|err| {
            AgentError::PathViolation(format!(
                "Gagal memverifikasi direktori tujuan untuk '{}': {err}",
                requested.trim()
            ))
        })?;
        if !canonical_ancestor.starts_with(&self.canonical_root) {
            return Err(AgentError::PathViolation(format!(
                "Direktori tujuan untuk '{}' mengarah ke luar workspace.",
                requested.trim()
            )));
        }

        trailing_names.reverse();
        let mut resolved = canonical_ancestor;
        for name in trailing_names {
            if name == "." || name == ".." {
                return Err(AgentError::PathViolation(format!(
                    "Segmen path tidak diizinkan pada '{}'.",
                    requested.trim()
                )));
            }
            resolved.push(name);
        }

        if Self::is_neuroute_internal_secret_path(&resolved) {
            return Err(AgentError::PathViolation(
                "Modifikasi file kunci rahasia internal NEUROUTE diblokir demi keamanan."
                    .to_owned(),
            ));
        }

        Ok(resolved)
    }

    /// Formats a resolved path cleanly relative to the workspace root for user-facing previews.
    #[must_use]
    pub fn relative_display(&self, resolved: &Path) -> String {
        if let Ok(rel) = resolved.strip_prefix(&self.canonical_root) {
            let text = rel.to_string_lossy().replace('\\', "/");
            if text.is_empty() {
                ".".to_owned()
            } else {
                text
            }
        } else {
            strip_windows_verbatim_prefix(resolved)
        }
    }

    /// Hard-blocks reading or modifying NEUROUTE Desktop's own internal cryptographic secret
    /// files (`master.key`, `local-session.secret`, `pg-local.secret`, `pg-init.pwfile`) inside
    /// `io.neuroute.desktop`, regardless of approval mode or workspace selection.
    #[must_use]
    pub fn is_neuroute_internal_secret_path(path: &Path) -> bool {
        let normalized = path
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        if !normalized.contains("io.neuroute.desktop") {
            return false;
        }
        let Some(file_name) = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_ascii_lowercase)
        else {
            return false;
        };
        matches!(
            file_name.as_str(),
            "master.key" | "local-session.secret" | "pg-local.secret" | "pg-init.pwfile"
        )
    }

    /// Returns `true` when `path` matches common credential, private key, or secret filenames that
    /// should always require explicit human approval before reading or writing.
    #[must_use]
    pub fn is_sensitive_path(path: &Path) -> bool {
        let Some(raw_name) = path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        let lower = raw_name.to_ascii_lowercase();

        if lower == ".env"
            || (lower.starts_with(".env.")
                && !matches!(
                    lower.as_str(),
                    ".env.example" | ".env.sample" | ".env.template"
                ))
        {
            return true;
        }

        if matches!(
            lower.as_str(),
            "master.key"
                | "dev-master.key"
                | "pg-local.secret"
                | "local-session.secret"
                | "pg-init.pwfile"
                | "id_rsa"
                | "id_ed25519"
                | "id_ecdsa"
                | "id_dsa"
                | ".npmrc"
                | ".netrc"
                | ".pgpass"
                | "credentials.json"
                | "service-account.json"
        ) {
            return true;
        }

        matches!(
            path.extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("pem" | "key" | "p12" | "pfx" | "kdbx" | "jks")
        )
    }

    fn build_candidate_path(&self, requested: &str) -> Result<PathBuf, AgentError> {
        let trimmed = requested.trim();
        if trimmed.is_empty() {
            return Err(AgentError::PathViolation(
                "Path tidak boleh kosong.".to_owned(),
            ));
        }
        if trimmed.contains('\0') {
            return Err(AgentError::PathViolation(
                "Path mengandung karakter null yang tidak valid.".to_owned(),
            ));
        }
        // Reject Windows UNC / verbatim / device namespace escapes upfront.
        if trimmed.starts_with(r"\\") || trimmed.starts_with("//") {
            return Err(AgentError::PathViolation(format!(
                "Path UNC/device '{trimmed}' tidak diizinkan."
            )));
        }

        let req_path = Path::new(trimmed);
        if req_path.is_absolute() {
            // Normalize `.` and reject `..` segments; canonicalization checks root membership.
            let mut clean = PathBuf::new();
            for comp in req_path.components() {
                match comp {
                    Component::Prefix(p) => clean.push(p.as_os_str()),
                    Component::RootDir => clean.push(comp.as_os_str()),
                    Component::CurDir => {}
                    Component::Normal(seg) => clean.push(seg),
                    Component::ParentDir => {
                        return Err(AgentError::PathViolation(format!(
                            "Traversal '..' pada path absolut '{trimmed}' ditolak."
                        )));
                    }
                }
            }
            return Ok(clean);
        }

        // Relative path: normalize on a bounded segment stack so `..` can never climb above root.
        let mut stack = Vec::new();
        for comp in req_path.components() {
            match comp {
                Component::CurDir => {}
                Component::Normal(seg) => stack.push(seg),
                Component::ParentDir => {
                    if stack.pop().is_none() {
                        return Err(AgentError::PathViolation(format!(
                            "Path '{trimmed}' mencoba keluar dari direktori workspace."
                        )));
                    }
                }
                Component::RootDir | Component::Prefix(_) => {
                    return Err(AgentError::PathViolation(format!(
                        "Komponen path tidak valid pada '{trimmed}'."
                    )));
                }
            }
        }

        let mut full = self.canonical_root.clone();
        for seg in stack {
            full.push(seg);
        }
        Ok(full)
    }
}

fn strip_windows_verbatim_prefix(path: &Path) -> String {
    let raw = path.to_string_lossy();
    raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_owned()
}
