use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use postgresql_embedded::{PostgreSQL, Settings, VersionReq};

const DATABASE_NAME: &str = "neuroute";
const POSTGRES_SUPERUSER: &str = "postgres";
const POSTGRES_VERSION: &str = "16.6.0";

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(target_os = "windows")]
const REQUIRED_RUNTIME_FILES: &[&str] = &[
    "bin/initdb.exe",
    "bin/pg_ctl.exe",
    "bin/postgres.exe",
    "bin/psql.exe",
    "share/postgres.bki",
];

#[cfg(not(target_os = "windows"))]
const REQUIRED_RUNTIME_FILES: &[&str] = &[
    "bin/initdb",
    "bin/pg_ctl",
    "bin/postgres",
    "bin/psql",
    "share/postgres.bki",
];

/// Returns `true` only when every critical PostgreSQL binary and bootstrap asset exists inside
/// `version_dir`. Prevents `postgresql_embedded::setup()` from skipping download on an empty or
/// partially extracted directory (`os error 2`).
#[must_use]
pub fn is_pg_runtime_complete(version_dir: &Path) -> bool {
    version_dir.is_dir()
        && REQUIRED_RUNTIME_FILES
            .iter()
            .all(|rel| version_dir.join(rel).is_file())
}

/// Gracefully and safely stops ONLY orphaned `postgres.exe` processes launched from NEUROUTE's
/// own private `<data_dir>/pg-runtime/` directory (never touching system or Docker PostgreSQL),
/// and cleans up any stale `postmaster.pid` left behind by a prior crash or forced upgrade kill.
pub fn stop_orphaned_local_postgres(data_dir: &Path) {
    let install_dir = data_dir.join("pg-runtime");
    let version_dir = install_dir.join(POSTGRES_VERSION);
    let pg_data_dir = data_dir.join("pgdata");
    let pid_file = pg_data_dir.join("postmaster.pid");

    // 1. Try graceful `pg_ctl stop -m fast` if both `pg_ctl` and `postmaster.pid` exist.
    #[cfg(target_os = "windows")]
    let pg_ctl_path = version_dir.join("bin/pg_ctl.exe");
    #[cfg(not(target_os = "windows"))]
    let pg_ctl_path = version_dir.join("bin/pg_ctl");

    if pg_ctl_path.is_file() && pid_file.is_file() {
        let mut cmd = Command::new(&pg_ctl_path);
        cmd.arg("-D")
            .arg(&pg_data_dir)
            .args(["stop", "-m", "fast"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let _ = cmd.status();
    }

    // 2. On Windows, terminate any lingering `postgres.exe` whose ExecutablePath is strictly
    //    inside NEUROUTE's own `pg-runtime` folder (zero impact on external PostgreSQL).
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let runtime_prefix = install_dir.to_string_lossy().replace('/', "\\");
        let ps_script = "$p = $env:NEUROUTE_PG_RUNTIME_PREFIX.ToLowerInvariant(); \
            $procs = Get-CimInstance Win32_Process -Filter \"Name = 'postgres.exe'\" -ErrorAction SilentlyContinue | \
            Where-Object { $_.ExecutablePath -and $_.ExecutablePath.ToLowerInvariant().StartsWith($p) }; \
            if ($procs) { \
                $procs | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }; \
                Start-Sleep -Milliseconds 400; \
            }";
        let _ = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", ps_script])
            .env("NEUROUTE_PG_RUNTIME_PREFIX", runtime_prefix)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    // 3. Remove any stale `postmaster.pid` remaining after orphan cleanup so `pg.start()` succeeds.
    clean_stale_pid_file(&pg_data_dir);
}

/// Removes a stale `postmaster.pid` file inside `pg_data_dir` if present.
pub fn clean_stale_pid_file(pg_data_dir: &Path) {
    let pid_file = pg_data_dir.join("postmaster.pid");
    if pid_file.is_file() {
        let _ = fs::remove_file(&pid_file);
    }
}

fn make_path_writable(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let extra = if meta.is_dir() { 0o700 } else { 0o200 };
                perms.set_mode(perms.mode() | extra);
            }
            #[cfg(windows)]
            {
                // On Windows this clears only the DOS FILE_ATTRIBUTE_READONLY bit right before
                // removing a broken NEUROUTE-owned directory (no Unix world-writable mode bit).
                #[allow(clippy::permissions_set_readonly_false)]
                perms.set_readonly(false);
            }
            let _ = fs::set_permissions(path, perms);
        }
    }
}

fn clear_readonly_recursive(path: &Path) {
    make_path_writable(path);
    if path.is_dir() {
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                clear_readonly_recursive(&entry.path());
            }
        }
    }
}

/// Removes a directory with read-only clearing and short retry backoff so recently exited
/// Windows processes or antivirus scanners finish releasing handles cleanly.
pub fn remove_dir_all_with_retry(target: &Path) -> Result<(), String> {
    if !target.exists() {
        return Ok(());
    }
    let mut last_err = String::new();
    for attempt in 0..8u8 {
        clear_readonly_recursive(target);
        match fs::remove_dir_all(target) {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => {
                last_err = err.to_string();
                if attempt < 7 {
                    thread::sleep(Duration::from_millis(250));
                }
            }
        }
    }
    Err(last_err)
}

/// Checks `install_dir/<POSTGRES_VERSION>` and automatically stops any orphaned local PostgreSQL
/// process and removes an incomplete/corrupted extraction so `postgresql_embedded::setup()`
/// cleanly re-downloads the official archive.
///
/// Returns `Ok(true)` if an incomplete runtime was detected and cleaned up, `Ok(false)` otherwise.
pub fn verify_or_heal_pg_runtime(data_dir: &Path, install_dir: &Path) -> Result<bool, String> {
    let version_dir = install_dir.join(POSTGRES_VERSION);
    if !version_dir.exists() || is_pg_runtime_complete(&version_dir) {
        return Ok(false);
    }

    stop_orphaned_local_postgres(data_dir);
    remove_dir_all_with_retry(&version_dir).map_err(|err| {
        format!(
            "Folder runtime PostgreSQL '{}' tidak lengkap dan gagal dibersihkan otomatis ({err}). \
             Pastikan tidak ada proses 'postgres.exe' lama yang masih berjalan lalu klik Coba Lagi.",
            version_dir.display()
        )
    })?;
    Ok(true)
}

/// Cleans up a partial `pgdata` directory left behind by an interrupted `initdb` ONLY when both
/// `PG_VERSION` and `postgresql.conf` are absent. Never touches a valid initialized database.
pub fn verify_or_heal_pg_data(pg_data_dir: &Path) -> Result<bool, String> {
    if !pg_data_dir.exists() {
        return Ok(false);
    }
    if pg_data_dir.join("PG_VERSION").is_file() || pg_data_dir.join("postgresql.conf").is_file() {
        return Ok(false);
    }
    let has_entries = fs::read_dir(pg_data_dir)
        .map(|mut entries| entries.next().is_some())
        .unwrap_or(false);
    if !has_entries {
        return Ok(false);
    }

    remove_dir_all_with_retry(pg_data_dir).map_err(|err| {
        format!(
            "Folder data lokal '{}' belum selesai diinisialisasi dan gagal dibersihkan otomatis ({err}).",
            pg_data_dir.display()
        )
    })?;
    Ok(true)
}

/// Manages a private, persistent local PostgreSQL 16 engine inside `%LOCALAPPDATA%\io.neuroute.desktop\`
/// so everyday desktop users never have to install Docker or PostgreSQL manually while preserving
/// 100% SQLx + PostgreSQL parity with the server edition (`AGENTS.md §2`).
pub struct ManagedPostgres {
    instance: PostgreSQL,
    database_url: String,
}

impl ManagedPostgres {
    /// Initializes (downloading the official runtime once into `pg-runtime/` if needed, stopping
    /// any orphaned NEUROUTE `postgres.exe`, and self-healing incomplete extractions), starts the
    /// local PostgreSQL instance on a free localhost port, ensures the `neuroute` database exists,
    /// and returns the live handle + connection URL.
    pub async fn start<F>(
        data_dir: &Path,
        password: String,
        mut on_progress: F,
    ) -> Result<Self, String>
    where
        F: FnMut(u8, &str, &str),
    {
        let install_dir = data_dir.join("pg-runtime");
        let pg_data_dir = data_dir.join("pgdata");
        let pwfile_path = data_dir.join("pg-init.pwfile");
        fs::create_dir_all(&install_dir)
            .map_err(|e| format!("Gagal menyiapkan folder runtime PostgreSQL: {e}"))?;

        // Ensure zero orphaned local `postgres.exe` processes from a forced upgrade or crash lock
        // either `pg-runtime` or `pgdata` before validating/starting PostgreSQL.
        stop_orphaned_local_postgres(data_dir);

        let healed_runtime = verify_or_heal_pg_runtime(data_dir, &install_dir)?;
        let _healed_data = verify_or_heal_pg_data(&pg_data_dir)?;

        let needs_download = !is_pg_runtime_complete(&install_dir.join(POSTGRES_VERSION));

        if healed_runtime {
            on_progress(
                24,
                "Memperbaiki mesin database PostgreSQL lokal yang tidak lengkap...",
                "Mengunduh ulang komponen PostgreSQL resmi secara otomatis (~35 MB, sekali saja).",
            );
        } else if needs_download {
            on_progress(
                28,
                "Mengunduh mesin database PostgreSQL lokal (sekali saja)...",
                "Mohon pastikan internet aktif saat pembukaan pertama (~35 MB). Setelah selesai, NEUROUTE berjalan 100% lokal.",
            );
        } else {
            on_progress(
                35,
                "Menyiapkan mesin database PostgreSQL lokal...",
                "Memeriksa penyimpanan lokal aman di folder aplikasi Anda.",
            );
        }

        let version = VersionReq::parse(&format!("={POSTGRES_VERSION}"))
            .map_err(|e| format!("Versi PostgreSQL tidak valid: {e}"))?;

        let mut settings = Settings::new();
        settings.version = version;
        settings.installation_dir = install_dir;
        settings.data_dir = pg_data_dir;
        settings.password_file = pwfile_path;
        settings.host = "127.0.0.1".to_owned();
        settings.port = 0; // Automatically picks a free localhost port without colliding with 5432
        settings.username = POSTGRES_SUPERUSER.to_owned();
        settings.password = password;
        settings.temporary = false; // Persist user data safely across desktop restarts!
        settings.timeout = Some(Duration::from_secs(60));

        let mut pg = PostgreSQL::new(settings);
        pg.setup().await.map_err(|e| {
            format!(
                "Gagal menyiapkan database PostgreSQL lokal: {e}. Pastikan koneksi internet tersedia pada pembukaan pertama, atau aktifkan Mode Database Eksternal."
            )
        })?;

        on_progress(
            58,
            "Menyalakan database lokal NEUROUTE...",
            "Menghidupkan layanan PostgreSQL privat di localhost.",
        );
        pg.start()
            .await
            .map_err(|e| format!("Gagal menyalakan PostgreSQL lokal: {e}"))?;

        let exists = pg
            .database_exists(DATABASE_NAME)
            .await
            .map_err(|e| format!("Gagal memeriksa database NEUROUTE: {e}"))?;
        if !exists {
            pg.create_database(DATABASE_NAME)
                .await
                .map_err(|e| format!("Gagal membuat database 'neuroute': {e}"))?;
        }

        let database_url = pg.settings().url(DATABASE_NAME);
        Ok(Self {
            instance: pg,
            database_url,
        })
    }

    #[must_use]
    pub fn database_url(&self) -> &str {
        &self.database_url
    }

    /// Gracefully stops the managed PostgreSQL process so zero orphaned `postgres.exe` processes
    /// remain and all transactions flush cleanly.
    pub async fn stop(self) {
        if let Err(err) = self.instance.stop().await {
            tracing::warn!(error = %err, "failed to stop managed local PostgreSQL cleanly");
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn heals_incomplete_pg_runtime_missing_initdb_and_preserves_complete_runtime() {
        let dir = tempdir().unwrap();
        let install_dir = dir.path().join("pg-runtime");
        let version_dir = install_dir.join(POSTGRES_VERSION);

        // Simulate corrupted/partial runtime (has postgres binary only, missing initdb/pg_ctl/bki)
        fs::create_dir_all(version_dir.join("bin")).unwrap();
        fs::write(version_dir.join(REQUIRED_RUNTIME_FILES[2]), b"stub").unwrap();
        assert!(!is_pg_runtime_complete(&version_dir));

        let healed = verify_or_heal_pg_runtime(dir.path(), &install_dir).unwrap();
        assert!(healed);
        assert!(!version_dir.exists());

        // Now populate all required runtime files -> must be preserved untouched
        for rel in REQUIRED_RUNTIME_FILES {
            let full = version_dir.join(rel);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&full, b"ok").unwrap();
        }
        assert!(is_pg_runtime_complete(&version_dir));
        let healed_again = verify_or_heal_pg_runtime(dir.path(), &install_dir).unwrap();
        assert!(!healed_again);
        assert!(version_dir.exists());
    }

    #[test]
    fn heals_partial_pgdata_without_touching_initialized_database() {
        let dir = tempdir().unwrap();
        let pgdata = dir.path().join("pgdata");

        // Partial directory with stray file but neither PG_VERSION nor postgresql.conf
        fs::create_dir_all(&pgdata).unwrap();
        fs::write(pgdata.join("partial.tmp"), b"incomplete").unwrap();
        assert!(verify_or_heal_pg_data(&pgdata).unwrap());
        assert!(!pgdata.exists());

        // Valid initialized database with PG_VERSION -> NEVER removed
        fs::create_dir_all(&pgdata).unwrap();
        fs::write(pgdata.join("PG_VERSION"), b"16\n").unwrap();
        fs::write(pgdata.join("important.dat"), b"user-data").unwrap();
        assert!(!verify_or_heal_pg_data(&pgdata).unwrap());
        assert!(pgdata.join("important.dat").is_file());
    }

    #[test]
    fn removes_readonly_files_with_retry_and_cleans_stale_pid() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("readonly-dir");
        fs::create_dir_all(&target).unwrap();
        let ro_file = target.join("locked.dll");
        fs::write(&ro_file, b"dll").unwrap();
        let mut perms = fs::metadata(&ro_file).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&ro_file, perms).unwrap();

        remove_dir_all_with_retry(&target).unwrap();
        assert!(!target.exists());

        let pgdata = dir.path().join("pgdata");
        fs::create_dir_all(&pgdata).unwrap();
        let pid_file = pgdata.join("postmaster.pid");
        fs::write(&pid_file, b"99999\n").unwrap();
        clean_stale_pid_file(&pgdata);
        assert!(!pid_file.exists());
    }
}
