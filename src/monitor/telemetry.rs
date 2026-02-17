use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use super::types::TelemetrySnapshot;

/// Lightweight, lock-free telemetry counters.
pub struct Telemetry {
    start_time: Instant,
    events_processed: AtomicU64,
    signals_generated: AtomicU64,
    trades_executed: AtomicU64,
    trades_landed: AtomicU64,
    total_latency_ms: AtomicU64,
    latency_count: AtomicU64,
}

impl Telemetry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            start_time: Instant::now(),
            events_processed: AtomicU64::new(0),
            signals_generated: AtomicU64::new(0),
            trades_executed: AtomicU64::new(0),
            trades_landed: AtomicU64::new(0),
            total_latency_ms: AtomicU64::new(0),
            latency_count: AtomicU64::new(0),
        })
    }

    pub fn inc_events(&self) {
        self.events_processed.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_signals(&self) {
        self.signals_generated.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_trades(&self) {
        self.trades_executed.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_landed(&self) {
        self.trades_landed.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_latency(&self, ms: u64) {
        self.total_latency_ms.fetch_add(ms, Ordering::Relaxed);
        self.latency_count.fetch_add(1, Ordering::Relaxed);
    }

    pub fn snapshot(
        &self,
        tokens_tracked: usize,
        active_positions: usize,
        daily_pnl: i64,
        total_pnl: i64,
        circuit_breaker: bool,
        paper_trade: bool,
    ) -> TelemetrySnapshot {
        let executed = self.trades_executed.load(Ordering::Relaxed);
        let landed = self.trades_landed.load(Ordering::Relaxed);
        let total_lat = self.total_latency_ms.load(Ordering::Relaxed);
        let lat_count = self.latency_count.load(Ordering::Relaxed);

        TelemetrySnapshot {
            uptime_secs: self.start_time.elapsed().as_secs(),
            tokens_tracked,
            events_processed: self.events_processed.load(Ordering::Relaxed),
            signals_generated: self.signals_generated.load(Ordering::Relaxed),
            trades_executed: executed,
            trades_landed: landed,
            active_positions,
            daily_pnl_lamports: daily_pnl,
            total_pnl_lamports: total_pnl,
            avg_latency_ms: if lat_count > 0 {
                total_lat as f64 / lat_count as f64
            } else {
                0.0
            },
            p95_latency_ms: 0.0, // TODO: implement percentile tracking
            landing_rate_pct: if executed > 0 {
                (landed as f64 / executed as f64) * 100.0
            } else {
                0.0
            },
            circuit_breaker_tripped: circuit_breaker,
            paper_trade,
        }
    }
}
