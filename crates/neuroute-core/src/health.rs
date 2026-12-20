use std::fmt::Debug;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// Health state of an individual runtime dependency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DependencyState {
    Up,
    Down,
}

/// Result of checking a single readiness dependency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyCheck {
    pub status: DependencyState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl DependencyCheck {
    #[must_use]
    pub const fn up(latency_ms: u64) -> Self {
        Self {
            status: DependencyState::Up,
            latency_ms: Some(latency_ms),
            error: None,
        }
    }

    #[must_use]
    pub fn down(error_code: impl Into<String>) -> Self {
        Self {
            status: DependencyState::Down,
            latency_ms: None,
            error: Some(error_code.into()),
        }
    }

    #[must_use]
    pub const fn is_up(&self) -> bool {
        matches!(self.status, DependencyState::Up)
    }
}

/// Aggregated readiness state returned by [`ReadinessChecker`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadinessReport {
    pub ready: bool,
    pub database: DependencyCheck,
}

impl ReadinessReport {
    #[must_use]
    pub const fn from_database(database: DependencyCheck) -> Self {
        let ready = database.is_up();
        Self { ready, database }
    }
}

/// Abstraction for verifying whether critical backend dependencies are ready to serve traffic.
///
/// Implemented by `neuroute-storage` and consumed by `neuroute-gateway` so the HTTP layer does not
/// depend directly on any concrete database driver (NR-SRS-001 Section 3.5).
#[async_trait]
pub trait ReadinessChecker: Send + Sync + Debug {
    async fn check_readiness(&self) -> ReadinessReport;
}
