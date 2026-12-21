use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use neuroute_core::auth::RateLimitDecision;

const WINDOW_SECS: u64 = 60;
const EVICT_THRESHOLD: usize = 4_096;

/// Injectable clock for deterministic rate-limiter unit tests without real sleeps.
pub trait Clock: Send + Sync + fmt::Debug {
    fn now_unix_secs(&self) -> u64;
}

/// Production wall-clock backed by [`SystemTime`].
#[derive(Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_unix_secs(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    }
}

/// Deterministic controllable clock for unit tests.
#[derive(Debug)]
pub struct MockClock {
    now_secs: AtomicU64,
}

impl MockClock {
    #[must_use]
    pub const fn new(initial_secs: u64) -> Self {
        Self {
            now_secs: AtomicU64::new(initial_secs),
        }
    }

    pub fn advance(&self, delta_secs: u64) {
        self.now_secs.fetch_add(delta_secs, Ordering::SeqCst);
    }
}

impl Clock for MockClock {
    fn now_unix_secs(&self) -> u64 {
        self.now_secs.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Clone, Copy)]
struct WindowBucket {
    window_id: u64,
    count: u32,
}

/// Thread-safe in-memory per-minute rate limiter for Virtual API Keys and login brute-force defense
/// (`FR-AUTH-006`, `NFR-SEC-011`, `AC-026`).
#[derive(Debug)]
pub struct RateLimiter {
    clock: Arc<dyn Clock>,
    buckets: Mutex<HashMap<String, WindowBucket>>,
}

impl RateLimiter {
    #[must_use]
    pub fn with_system_clock() -> Self {
        Self::new(Arc::new(SystemClock))
    }

    #[must_use]
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    /// Evaluates and consumes 1 token from `bucket_key`'s 60-second window.
    #[must_use]
    pub fn check_and_consume(&self, bucket_key: &str, limit_per_minute: u32) -> RateLimitDecision {
        let effective_limit = limit_per_minute.max(1);
        let now = self.clock.now_unix_secs();
        let window_id = now / WINDOW_SECS;
        let reset_after_secs = WINDOW_SECS.saturating_sub(now % WINDOW_SECS).max(1);

        let mut guard = match self.buckets.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };

        if guard.len() >= EVICT_THRESHOLD {
            guard.retain(|_, b| b.window_id == window_id);
        }

        let entry = guard.entry(bucket_key.to_owned()).or_insert(WindowBucket {
            window_id,
            count: 0,
        });

        if entry.window_id != window_id {
            entry.window_id = window_id;
            entry.count = 0;
        }

        if entry.count >= effective_limit {
            return RateLimitDecision {
                allowed: false,
                limit: effective_limit,
                remaining: 0,
                reset_after_secs,
            };
        }

        entry.count = entry.count.saturating_add(1);
        let remaining = effective_limit.saturating_sub(entry.count);

        RateLimitDecision {
            allowed: true,
            limit: effective_limit,
            remaining,
            reset_after_secs,
        }
    }
}
