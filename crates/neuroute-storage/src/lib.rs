pub mod api_keys;
pub mod audit;
pub mod auth;
pub mod models;
pub mod providers;
pub mod routing;
pub mod settings;
pub mod usage;

use std::fmt;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use neuroute_core::health::{DependencyCheck, ReadinessChecker, ReadinessReport};
use sqlx::migrate::Migrator;
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;
use thiserror::Error;

/// Embedded SQLx migrator pointing to workspace-level `migrations/`.
pub static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");

/// Configuration options for establishing a PostgreSQL connection pool.
#[derive(Debug, Clone)]
pub struct PoolConfig {
    pub max_connections: u32,
    pub acquire_timeout: Duration,
    pub readiness_timeout: Duration,
}

impl Default for PoolConfig {
    fn default() -> Self {
        Self {
            max_connections: 10,
            acquire_timeout: Duration::from_secs(5),
            readiness_timeout: Duration::from_secs(2),
        }
    }
}

/// Errors produced by storage connection, migration, or query operations.
#[derive(Debug, Error)]
pub enum StorageError {
    #[error("failed to connect to PostgreSQL: {0}")]
    Connection(#[source] sqlx::Error),

    #[error("database migration failed: {0}")]
    Migration(#[source] sqlx::migrate::MigrateError),

    #[error("database health check timed out after {0:?}")]
    Timeout(Duration),

    #[error("database query failed: {0}")]
    Query(#[source] sqlx::Error),
}

/// PostgreSQL connection pool wrapper implementing domain storage and health traits.
#[derive(Clone)]
pub struct DatabasePool {
    pool: PgPool,
    readiness_timeout: Duration,
}

impl fmt::Debug for DatabasePool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DatabasePool")
            .field("size", &self.pool.size())
            .field("num_idle", &self.pool.num_idle())
            .field("readiness_timeout", &self.readiness_timeout)
            .finish()
    }
}

impl DatabasePool {
    /// Connects to PostgreSQL and verifies initial connectivity.
    ///
    /// # Errors
    /// Returns [`StorageError::Connection`] if the pool cannot establish a connection.
    pub async fn connect(database_url: &str, config: &PoolConfig) -> Result<Self, StorageError> {
        let pool = PgPoolOptions::new()
            .max_connections(config.max_connections)
            .acquire_timeout(config.acquire_timeout)
            .connect(database_url)
            .await
            .map_err(StorageError::Connection)?;

        Ok(Self {
            pool,
            readiness_timeout: config.readiness_timeout,
        })
    }

    /// Runs all pending versioned SQL migrations from `migrations/`.
    ///
    /// # Errors
    /// Returns [`StorageError::Migration`] if any migration fails.
    pub async fn run_migrations(&self) -> Result<(), StorageError> {
        MIGRATOR
            .run(&self.pool)
            .await
            .map_err(StorageError::Migration)
    }

    /// Executes a lightweight `SELECT 1` connectivity probe with a bounded timeout.
    ///
    /// # Errors
    /// Returns [`StorageError::Timeout`] or [`StorageError::Query`] if the database is unreachable.
    pub async fn ping(&self, timeout: Duration) -> Result<u64, StorageError> {
        let start = Instant::now();
        let result = tokio::time::timeout(
            timeout,
            sqlx::query_scalar::<_, i32>("SELECT 1").fetch_one(&self.pool),
        )
        .await
        .map_err(|_| StorageError::Timeout(timeout))?;

        let _ = result.map_err(StorageError::Query)?;
        let elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        Ok(elapsed_ms)
    }

    /// Returns a reference to the underlying [`PgPool`].
    #[must_use]
    pub const fn inner(&self) -> &PgPool {
        &self.pool
    }

    /// Gracefully closes all pooled connections.
    pub async fn close(&self) {
        self.pool.close().await;
    }
}

#[async_trait]
impl ReadinessChecker for DatabasePool {
    async fn check_readiness(&self) -> ReadinessReport {
        match self.ping(self.readiness_timeout).await {
            Ok(latency_ms) => ReadinessReport::from_database(DependencyCheck::up(latency_ms)),
            Err(err) => {
                // Log full diagnostic internally, return only safe error code to HTTP callers.
                tracing::warn!(error = %err, "database readiness probe failed");
                ReadinessReport::from_database(DependencyCheck::down("database_unavailable"))
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn embedded_migrator_contains_initial_core_migrations() {
        assert!(
            MIGRATOR.migrations.len() >= 6,
            "expected at least 6 embedded SQL migrations, found {}",
            MIGRATOR.migrations.len()
        );
        assert_eq!(MIGRATOR.migrations[0].version, 1);
        assert_eq!(MIGRATOR.migrations[1].version, 2);
        assert_eq!(MIGRATOR.migrations[2].version, 3);
        assert_eq!(MIGRATOR.migrations[3].version, 4);
        assert_eq!(MIGRATOR.migrations[4].version, 5);
        assert_eq!(MIGRATOR.migrations[5].version, 6);
    }
}
