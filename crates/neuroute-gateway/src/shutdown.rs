use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use neuroute_core::observability::{MetricsRecorder, NoopMetricsRecorder};
use tokio::sync::{watch, Notify};

/// Coordinates graceful server shutdown across readiness probes, HTTP draining, and active SSE
/// streaming connections (`FR-DEPLOY-004`, `NFR-REL-003`, `AC-041`).
#[derive(Debug)]
pub struct ShutdownCoordinator {
    draining: Arc<AtomicBool>,
    active_streams: Arc<AtomicUsize>,
    streams_drained: Arc<Notify>,
    stream_stop_tx: watch::Sender<bool>,
    stream_stop_rx: watch::Receiver<bool>,
    metrics: Arc<dyn MetricsRecorder>,
}

impl Default for ShutdownCoordinator {
    fn default() -> Self {
        Self::new(Arc::new(NoopMetricsRecorder))
    }
}

impl ShutdownCoordinator {
    /// Creates a new [`ShutdownCoordinator`] synchronized with the gateway [`MetricsRecorder`].
    #[must_use]
    pub fn new(metrics: Arc<dyn MetricsRecorder>) -> Self {
        let (stream_stop_tx, stream_stop_rx) = watch::channel(false);
        Self {
            draining: Arc::new(AtomicBool::new(false)),
            active_streams: Arc::new(AtomicUsize::new(0)),
            streams_drained: Arc::new(Notify::new()),
            stream_stop_tx,
            stream_stop_rx,
            metrics,
        }
    }

    /// Returns a cheaply clonable [`ShutdownHandle`] injected into [`crate::GatewayState`].
    #[must_use]
    pub fn handle(&self) -> ShutdownHandle {
        ShutdownHandle {
            draining: self.draining.clone(),
            active_streams: self.active_streams.clone(),
            streams_drained: self.streams_drained.clone(),
            stream_stop_rx: self.stream_stop_rx.clone(),
            metrics: self.metrics.clone(),
        }
    }

    /// Transitions the server into draining mode so `GET /ready` immediately returns `503` while
    /// in-flight HTTP requests and short streams finish cleanly.
    pub fn begin_drain(&self) {
        self.draining.store(true, Ordering::SeqCst);
    }

    /// Signals all still-open SSE streaming responses to emit a clean terminal event and close.
    pub fn signal_streams_stop(&self) {
        let _ = self.stream_stop_tx.send(true);
    }

    /// Returns the number of currently active SSE streaming connections.
    #[must_use]
    pub fn active_streams(&self) -> usize {
        self.active_streams.load(Ordering::SeqCst)
    }

    /// Waits up to `timeout` for all active SSE streams to finish naturally.
    ///
    /// Returns `true` if active streams reached zero before the deadline, `false` otherwise.
    pub async fn wait_for_streams_zero(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            let notified = self.streams_drained.notified();
            if self.active_streams.load(Ordering::SeqCst) == 0 {
                return true;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return self.active_streams.load(Ordering::SeqCst) == 0;
            }
            if tokio::time::timeout(remaining, notified).await.is_err() {
                return self.active_streams.load(Ordering::SeqCst) == 0;
            }
        }
    }
}

/// Clonable read/tracking handle shared across HTTP handlers and SSE streams.
#[derive(Debug, Clone)]
pub struct ShutdownHandle {
    draining: Arc<AtomicBool>,
    active_streams: Arc<AtomicUsize>,
    streams_drained: Arc<Notify>,
    stream_stop_rx: watch::Receiver<bool>,
    metrics: Arc<dyn MetricsRecorder>,
}

impl Default for ShutdownHandle {
    fn default() -> Self {
        ShutdownCoordinator::default().handle()
    }
}

impl ShutdownHandle {
    /// Returns `true` once shutdown draining has started.
    #[must_use]
    pub fn is_draining(&self) -> bool {
        self.draining.load(Ordering::SeqCst)
    }

    /// Returns the current number of active SSE streaming responses.
    #[must_use]
    pub fn active_streams(&self) -> usize {
        self.active_streams.load(Ordering::SeqCst)
    }

    /// Subscribes to the stream-stop broadcast channel used by active SSE responses.
    #[must_use]
    pub fn subscribe_stream_stop(&self) -> watch::Receiver<bool> {
        self.stream_stop_rx.clone()
    }

    /// Acquires an RAII [`ActiveStreamGuard`] that keeps `active_streams` and Prometheus gauges
    /// accurate even if a client disconnects unexpectedly.
    #[must_use]
    pub fn track_stream(&self) -> ActiveStreamGuard {
        self.active_streams.fetch_add(1, Ordering::SeqCst);
        self.metrics.inc_active_streams();
        ActiveStreamGuard {
            active_streams: self.active_streams.clone(),
            streams_drained: self.streams_drained.clone(),
            metrics: self.metrics.clone(),
        }
    }
}

/// RAII guard tracking an active SSE stream until completion, error, cancellation, or shutdown.
#[derive(Debug)]
pub struct ActiveStreamGuard {
    active_streams: Arc<AtomicUsize>,
    streams_drained: Arc<Notify>,
    metrics: Arc<dyn MetricsRecorder>,
}

impl Drop for ActiveStreamGuard {
    fn drop(&mut self) {
        let prev = self.active_streams.fetch_sub(1, Ordering::SeqCst);
        self.metrics.dec_active_streams();
        if prev == 1 {
            self.streams_drained.notify_waiters();
        }
    }
}
