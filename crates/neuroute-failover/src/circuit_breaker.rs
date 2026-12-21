use std::collections::{HashMap, HashSet};
use std::fmt::Debug;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use neuroute_core::failover::{CircuitBreakerConfig, CircuitState, FailureClass};
use uuid::Uuid;

/// Injectable monotonic clock enabling deterministic circuit-breaker tests without real sleeps.
pub trait Clock: Send + Sync + Debug {
    fn now(&self) -> Instant;
}

/// Production monotonic system clock.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

#[derive(Debug, Clone)]
struct ProviderCircuit {
    state: CircuitState,
    consecutive_failures: u32,
    consecutive_successes: u32,
    opened_at: Option<Instant>,
    half_open_in_flight: u32,
}

impl Default for ProviderCircuit {
    fn default() -> Self {
        Self {
            state: CircuitState::Closed,
            consecutive_failures: 0,
            consecutive_successes: 0,
            opened_at: None,
            half_open_in_flight: 0,
        }
    }
}

/// Per-provider circuit breaker state machine (`Closed` / `Open` / `HalfOpen`; `FR-FAIL-002`, `AC-021`).
#[derive(Debug)]
pub struct CircuitBreakerRegistry {
    config: RwLock<CircuitBreakerConfig>,
    clock: Arc<dyn Clock>,
    entries: Mutex<HashMap<Uuid, ProviderCircuit>>,
}

impl CircuitBreakerRegistry {
    #[must_use]
    pub fn new(config: CircuitBreakerConfig, clock: Arc<dyn Clock>) -> Self {
        Self {
            config: RwLock::new(config),
            clock,
            entries: Mutex::new(HashMap::new()),
        }
    }

    #[must_use]
    pub fn with_system_clock(config: CircuitBreakerConfig) -> Self {
        Self::new(config, Arc::new(SystemClock))
    }

    /// Hot-reloads circuit breaker thresholds live without discarding active breaker state (`v1.1.0`).
    pub fn update_config(&self, config: CircuitBreakerConfig) {
        let mut guard = self
            .config
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = config;
    }

    #[must_use]
    pub fn current_config(&self) -> CircuitBreakerConfig {
        *self
            .config
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn open_duration(&self) -> Duration {
        Duration::from_secs(self.current_config().open_duration_secs)
    }

    /// Returns the effective current [`CircuitState`] for `provider_id`.
    #[must_use]
    pub fn state(&self, provider_id: Uuid) -> CircuitState {
        let now = self.clock.now();
        let mut map = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(entry) = map.get_mut(&provider_id) else {
            return CircuitState::Closed;
        };

        if entry.state == CircuitState::Open
            && entry
                .opened_at
                .is_some_and(|opened| now.saturating_duration_since(opened) >= self.open_duration())
        {
            entry.state = CircuitState::HalfOpen;
            entry.consecutive_successes = 0;
            entry.half_open_in_flight = 0;
        }

        entry.state
    }

    /// Returns the set of provider IDs currently in `Open` state (excluded from routing).
    #[must_use]
    pub fn open_providers(&self) -> HashSet<Uuid> {
        let now = self.clock.now();
        let mut map = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        let mut open = HashSet::new();
        for (&provider_id, entry) in map.iter_mut() {
            if entry.state == CircuitState::Open {
                if entry.opened_at.is_some_and(|opened| {
                    now.saturating_duration_since(opened) >= self.open_duration()
                }) {
                    entry.state = CircuitState::HalfOpen;
                    entry.consecutive_successes = 0;
                    entry.half_open_in_flight = 0;
                } else {
                    open.insert(provider_id);
                }
            }
        }
        open
    }

    /// Checks whether a request to `provider_id` is permitted to proceed right now.
    ///
    /// Transitions `Open -> HalfOpen` once the cooldown expires and enforces `half_open_max_probes`.
    #[must_use]
    pub fn try_allow(&self, provider_id: Uuid) -> bool {
        let now = self.clock.now();
        let mut map = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = map.entry(provider_id).or_default();

        match entry.state {
            CircuitState::Closed => true,
            CircuitState::Open => {
                let expired = entry.opened_at.is_some_and(|opened| {
                    now.saturating_duration_since(opened) >= self.open_duration()
                });
                if expired {
                    entry.state = CircuitState::HalfOpen;
                    entry.consecutive_successes = 0;
                    entry.half_open_in_flight = 1;
                    true
                } else {
                    false
                }
            }
            CircuitState::HalfOpen => {
                if entry.half_open_in_flight < self.current_config().half_open_max_probes {
                    entry.half_open_in_flight += 1;
                    true
                } else {
                    false
                }
            }
        }
    }

    /// Records a successful upstream response for `provider_id`.
    pub fn record_success(&self, provider_id: Uuid) {
        let mut map = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = map.entry(provider_id).or_default();

        match entry.state {
            CircuitState::Closed => {
                entry.consecutive_failures = 0;
            }
            CircuitState::HalfOpen => {
                entry.half_open_in_flight = entry.half_open_in_flight.saturating_sub(1);
                entry.consecutive_successes += 1;
                if entry.consecutive_successes >= self.current_config().success_threshold {
                    entry.state = CircuitState::Closed;
                    entry.consecutive_failures = 0;
                    entry.consecutive_successes = 0;
                    entry.opened_at = None;
                }
            }
            CircuitState::Open => {
                entry.state = CircuitState::Closed;
                entry.consecutive_failures = 0;
                entry.consecutive_successes = 0;
                entry.opened_at = None;
            }
        }
    }

    /// Records a failed upstream attempt for `provider_id`.
    ///
    /// Client-side errors (`InvalidRequest`, `ContextLimit`) do NOT trip the circuit breaker.
    pub fn record_failure(&self, provider_id: Uuid, failure_class: FailureClass) {
        let now = self.clock.now();
        let mut map = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = map.entry(provider_id).or_default();

        if !failure_class.counts_for_circuit_breaker() {
            if entry.state == CircuitState::HalfOpen {
                entry.half_open_in_flight = entry.half_open_in_flight.saturating_sub(1);
            }
            return;
        }

        match entry.state {
            CircuitState::Closed => {
                entry.consecutive_failures += 1;
                if entry.consecutive_failures >= self.current_config().failure_threshold {
                    entry.state = CircuitState::Open;
                    entry.opened_at = Some(now);
                    entry.consecutive_successes = 0;
                    entry.half_open_in_flight = 0;
                }
            }
            CircuitState::HalfOpen => {
                entry.half_open_in_flight = entry.half_open_in_flight.saturating_sub(1);
                entry.state = CircuitState::Open;
                entry.opened_at = Some(now);
                entry.consecutive_successes = 0;
            }
            CircuitState::Open => {
                entry.opened_at = Some(now);
            }
        }
    }
}
