use std::sync::atomic::{AtomicBool, Ordering};
use tracing::{error, warn};

use crate::config::Config;
use crate::state::position_store::PositionStore;

/// Circuit breaker: halts trading when daily loss limits are exceeded.
/// Uses atomic interior mutability so it can be shared via Arc.
pub struct CircuitBreaker {
    max_daily_loss_lamports: u64,
    max_positions: usize,
    tripped: AtomicBool,
}

impl CircuitBreaker {
    pub fn new(config: &Config) -> Self {
        Self {
            max_daily_loss_lamports: config.max_daily_loss_lamports(),
            max_positions: config.max_positions,
            tripped: AtomicBool::new(false),
        }
    }

    /// Check if trading should be allowed.
    /// Returns true if allowed, false if blocked.
    pub fn check(
        &self,
        position_store: &PositionStore,
    ) -> bool {
        if self.tripped.load(Ordering::Relaxed) {
            return false;
        }

        // Check daily loss
        let daily_pnl = position_store.daily_pnl_lamports();
        if daily_pnl < 0 && daily_pnl.unsigned_abs() >= self.max_daily_loss_lamports {
            error!(
                daily_loss = daily_pnl.unsigned_abs(),
                max = self.max_daily_loss_lamports,
                "CIRCUIT BREAKER TRIPPED — daily loss limit exceeded"
            );
            self.tripped.store(true, Ordering::Relaxed);
            return false;
        }

        // Check position count
        let active = position_store.active_count();
        if active >= self.max_positions {
            warn!(
                active,
                max = self.max_positions,
                "Max concurrent positions reached"
            );
            return false;
        }

        true
    }

    /// Reset the circuit breaker (call at start of new trading day).
    pub fn reset(&self) {
        self.tripped.store(false, Ordering::Relaxed);
    }

    pub fn is_tripped(&self) -> bool {
        self.tripped.load(Ordering::Relaxed)
    }
}
