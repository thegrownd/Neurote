use std::fs;
use std::path::Path;
use std::time::Duration;

use postgresql_embedded::{PostgreSQL, Settings, VersionReq};

const DATABASE_NAME: &str = "neuroute";
const POSTGRES_SUPERUSER: &str = "postgres";
const POSTGRES_VERSION: &str = "16.6.0";

/// Manages a private, persistent local PostgreSQL 16 engine inside `%LOCALAPPDATA%\io.neuroute.desktop\`
/// so everyday desktop users never have to install Docker or PostgreSQL manually while preserving
/// 100% SQLx + PostgreSQL parity with the server edition (`AGENTS.md §2`).
pub struct ManagedPostgres {
    instance: PostgreSQL,
    database_url: String,
}

impl ManagedPostgres {
    /// Initializes (downloading the official runtime once into `pg-runtime/` if needed), starts
    /// the local PostgreSQL instance on a free localhost port, ensures the `neuroute` database
    /// exists, and returns the live handle + connection URL.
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

        let first_download = !install_dir.join(POSTGRES_VERSION).exists();

        if first_download {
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
