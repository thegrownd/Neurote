use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use neuroute_core::error::CoreError;
use uuid::Uuid;

/// RAII drop guard tracking an active in-flight request against a provider.
///
/// Automatically decrements the active connection count even on error, timeout, or SSE cancellation.
#[derive(Debug)]
pub struct ConnectionLease {
    provider_id: Uuid,
    counter: Arc<AtomicUsize>,
}

impl ConnectionLease {
    #[must_use]
    pub const fn provider_id(&self) -> Uuid {
        self.provider_id
    }
}

impl Drop for ConnectionLease {
    fn drop(&mut self) {
        let mut current = self.counter.load(Ordering::Acquire);
        while current > 0 {
            match self.counter.compare_exchange_weak(
                current,
                current - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(next) => current = next,
            }
        }
    }
}

/// Thread-safe load balancer supporting Round Robin, Weighted, Least Connections, and per-provider
/// concurrency limits with backpressure (`NR-SRS-001 §4.6`).
#[derive(Debug)]
pub struct LoadBalancer {
    max_concurrency_per_provider: RwLock<Option<usize>>,
    rr_counters: Mutex<HashMap<String, Arc<AtomicUsize>>>,
    in_flight: Mutex<HashMap<Uuid, Arc<AtomicUsize>>>,
}

impl Default for LoadBalancer {
    fn default() -> Self {
        Self::new(None)
    }
}

impl LoadBalancer {
    #[must_use]
    pub fn new(max_concurrency_per_provider: Option<usize>) -> Self {
        Self {
            max_concurrency_per_provider: RwLock::new(max_concurrency_per_provider),
            rr_counters: Mutex::new(HashMap::new()),
            in_flight: Mutex::new(HashMap::new()),
        }
    }

    /// Hot-reloads the per-provider concurrency cap without disturbing active in-flight leases (`v1.1.0`).
    pub fn set_max_concurrency(&self, max_concurrency_per_provider: Option<usize>) {
        let mut guard = self
            .max_concurrency_per_provider
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = max_concurrency_per_provider;
    }

    /// Returns the currently active per-provider concurrency cap.
    #[must_use]
    pub fn max_concurrency(&self) -> Option<usize> {
        *self
            .max_concurrency_per_provider
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn counter_for_key(&self, key: &str) -> Arc<AtomicUsize> {
        let mut map = self
            .rr_counters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.entry(key.to_owned())
            .or_insert_with(|| Arc::new(AtomicUsize::new(0)))
            .clone()
    }

    fn in_flight_counter(&self, provider_id: Uuid) -> Arc<AtomicUsize> {
        let mut map = self
            .in_flight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.entry(provider_id)
            .or_insert_with(|| Arc::new(AtomicUsize::new(0)))
            .clone()
    }

    /// Deterministically selects the next index in `0..count` via Round Robin (`FR-LB-001`).
    #[must_use]
    pub fn select_round_robin_index(&self, key: &str, count: usize) -> Option<usize> {
        if count == 0 {
            return None;
        }
        let counter = self.counter_for_key(key);
        let tick = counter.fetch_add(1, Ordering::Relaxed);
        Some(tick % count)
    }

    /// Deterministically selects an index proportionally to positive weights (`FR-LB-002`).
    #[must_use]
    pub fn select_weighted_index(&self, key: &str, weights: &[u32]) -> Option<usize> {
        if weights.is_empty() {
            return None;
        }
        let total: usize = weights
            .iter()
            .map(|&w| usize::try_from(w.max(1)).unwrap_or(1))
            .sum();
        if total == 0 {
            return Some(0);
        }

        let counter = self.counter_for_key(key);
        let mut slot = counter.fetch_add(1, Ordering::Relaxed) % total;

        for (idx, &w) in weights.iter().enumerate() {
            let effective = usize::try_from(w.max(1)).unwrap_or(1);
            if slot < effective {
                return Some(idx);
            }
            slot -= effective;
        }
        Some(0)
    }

    /// Returns the live in-flight request count for `provider_id`.
    #[must_use]
    pub fn active_connections(&self, provider_id: Uuid) -> usize {
        self.in_flight_counter(provider_id).load(Ordering::Acquire)
    }

    /// Selects the index whose provider currently holds the fewest active connections.
    #[must_use]
    pub fn select_least_connections_index(&self, provider_ids: &[Uuid]) -> Option<usize> {
        provider_ids
            .iter()
            .enumerate()
            .min_by_key(|&(_, pid)| self.active_connections(*pid))
            .map(|(idx, _)| idx)
    }

    /// Returns `true` if `provider_id` has reached the configured concurrency limit (`FR-LB-004`).
    #[must_use]
    pub fn is_at_capacity(&self, provider_id: Uuid) -> bool {
        self.max_concurrency()
            .is_some_and(|limit| self.active_connections(provider_id) >= limit)
    }

    /// Attempts to acquire an in-flight lease for `provider_id`, rejecting with backpressure when
    /// the configured concurrency limit is reached (`FR-LB-004`, `FR-LB-005`).
    ///
    /// # Errors
    /// Returns [`CoreError::RateLimited`] when the provider concurrency limit is reached.
    pub fn try_acquire_lease(&self, provider_id: Uuid) -> Result<ConnectionLease, CoreError> {
        let counter = self.in_flight_counter(provider_id);
        match self.max_concurrency() {
            Some(limit) => {
                let mut current = counter.load(Ordering::Acquire);
                loop {
                    if current >= limit {
                        return Err(CoreError::RateLimited(
                            "Provider concurrency limit reached; backpressure applied.".to_owned(),
                        ));
                    }
                    match counter.compare_exchange_weak(
                        current,
                        current + 1,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    ) {
                        Ok(_) => break,
                        Err(next) => current = next,
                    }
                }
            }
            None => {
                counter.fetch_add(1, Ordering::AcqRel);
            }
        }

        Ok(ConnectionLease {
            provider_id,
            counter,
        })
    }
}

/// Rolling EWMA latency tracker per provider feeding `LowestLatency` and `AvailabilityFirst` routing.
#[derive(Debug, Default)]
pub struct LatencyTracker {
    ewma_ms: Mutex<HashMap<Uuid, u64>>,
}

impl LatencyTracker {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a newly observed request latency sample in milliseconds (alpha = 0.3).
    pub fn record_sample(&self, provider_id: Uuid, latency_ms: u64) {
        let mut map = self
            .ewma_ms
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.entry(provider_id)
            .and_modify(|prev| {
                *prev = (latency_ms
                    .saturating_mul(3)
                    .saturating_add(prev.saturating_mul(7)))
                    / 10;
            })
            .or_insert(latency_ms);
    }

    #[must_use]
    pub fn observed_latency_ms(&self, provider_id: Uuid) -> Option<u64> {
        let map = self
            .ewma_ms
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.get(&provider_id).copied()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn round_robin_rotates_deterministically() {
        let lb = LoadBalancer::default();
        let seq: Vec<usize> = (0..6)
            .map(|_| lb.select_round_robin_index("gpt-4o", 3).unwrap())
            .collect();
        assert_eq!(seq, vec![0, 1, 2, 0, 1, 2]);
    }

    #[test]
    fn weighted_selection_respects_exact_proportions() {
        let lb = LoadBalancer::default();
        let weights = [3, 1];
        let mut counts = [0usize; 2];
        for _ in 0..8 {
            let idx = lb.select_weighted_index("weighted-pool", &weights).unwrap();
            counts[idx] += 1;
        }
        assert_eq!(counts, [6, 2]);
    }

    #[test]
    fn least_connections_and_backpressure_release_on_drop() {
        let lb = LoadBalancer::new(Some(1));
        let p1 = Uuid::new_v4();
        let p2 = Uuid::new_v4();

        let lease1 = lb.try_acquire_lease(p1).unwrap();
        assert_eq!(lb.active_connections(p1), 1);
        assert!(lb.is_at_capacity(p1));
        assert!(lb.try_acquire_lease(p1).is_err());

        // Least connections must select idle p2.
        assert_eq!(lb.select_least_connections_index(&[p1, p2]), Some(1));

        drop(lease1);
        assert_eq!(lb.active_connections(p1), 0);
        assert!(!lb.is_at_capacity(p1));
        assert!(lb.try_acquire_lease(p1).is_ok());
    }

    #[test]
    fn latency_tracker_computes_ewma() {
        let tracker = LatencyTracker::new();
        let provider = Uuid::new_v4();
        assert!(tracker.observed_latency_ms(provider).is_none());

        tracker.record_sample(provider, 100);
        assert_eq!(tracker.observed_latency_ms(provider), Some(100));

        tracker.record_sample(provider, 200);
        // (200 * 3 + 100 * 7) / 10 = 130
        assert_eq!(tracker.observed_latency_ms(provider), Some(130));
    }
}
