use dashmap::DashMap;
use solana_sdk::pubkey::Pubkey;
use std::sync::Arc;
use tracing::info;

use super::types::{DailyStats, PositionState, PositionStatus};

/// Thread-safe position store.
pub struct PositionStore {
    positions: Arc<DashMap<String, PositionState>>,
    daily_stats: Arc<std::sync::RwLock<DailyStats>>,
}

impl PositionStore {
    pub fn new() -> Self {
        Self {
            positions: Arc::new(DashMap::new()),
            daily_stats: Arc::new(std::sync::RwLock::new(DailyStats::default())),
        }
    }

    /// Get shared inner maps for dashboard access.
    pub fn positions_inner(&self) -> Arc<DashMap<String, PositionState>> {
        Arc::clone(&self.positions)
    }

    /// Open a new position.
    pub fn open(&self, position: PositionState) {
        info!(
            id = %position.id,
            mint = %position.mint,
            symbol = %position.symbol,
            sol = position.entry_sol_spent,
            "Position opened"
        );
        self.positions.insert(position.id.clone(), position);
    }

    /// Get number of active (non-closed) positions.
    pub fn active_count(&self) -> usize {
        self.positions
            .iter()
            .filter(|p| p.status != PositionStatus::Closed)
            .count()
    }

    /// Get all active positions.
    pub fn active_positions(&self) -> Vec<PositionState> {
        self.positions
            .iter()
            .filter(|p| p.status != PositionStatus::Closed)
            .map(|p| p.clone())
            .collect()
    }

    /// Get mints of all active positions (for eviction protection).
    pub fn active_mints(&self) -> Vec<Pubkey> {
        self.positions
            .iter()
            .filter(|p| p.status != PositionStatus::Closed)
            .map(|p| p.mint)
            .collect()
    }

    /// Update a position by ID.
    pub fn update<F>(&self, id: &str, f: F)
    where
        F: FnOnce(&mut PositionState),
    {
        if let Some(mut pos) = self.positions.get_mut(id) {
            f(&mut pos);
        }
    }

    /// Close a position and record P&L.
    pub fn close(&self, id: &str, final_pnl_lamports: i64) {
        if let Some(mut pos) = self.positions.get_mut(id) {
            pos.status = PositionStatus::Closed;
            info!(
                id = %id,
                mint = %pos.mint,
                pnl = final_pnl_lamports,
                "Position closed"
            );
        }

        // Update daily stats
        if let Ok(mut stats) = self.daily_stats.write() {
            stats.trades_executed += 1;
            stats.total_pnl_lamports += final_pnl_lamports;
            if final_pnl_lamports > 0 {
                stats.wins += 1;
            } else {
                stats.losses += 1;
            }
            // Track peak and drawdown
            if stats.total_pnl_lamports > stats.peak_pnl_lamports {
                stats.peak_pnl_lamports = stats.total_pnl_lamports;
            }
            let current_dd = stats.peak_pnl_lamports - stats.total_pnl_lamports;
            if current_dd > stats.max_drawdown_lamports.unsigned_abs() as i64 {
                stats.max_drawdown_lamports = -current_dd;
            }
        }
    }

    /// Get current daily stats snapshot.
    pub fn daily_stats(&self) -> DailyStats {
        self.daily_stats.read().unwrap().clone()
    }

    /// Total realized P&L today in lamports.
    pub fn daily_pnl_lamports(&self) -> i64 {
        self.daily_stats.read().unwrap().total_pnl_lamports
    }

    /// Reset daily stats (call at start of new trading day).
    pub fn reset_daily(&self) {
        if let Ok(mut stats) = self.daily_stats.write() {
            *stats = DailyStats {
                date: chrono::Utc::now().format("%Y-%m-%d").to_string(),
                ..Default::default()
            };
        }
    }

    /// Remove closed positions older than the given duration.
    pub fn evict_closed(&self, max_age_secs: i64) {
        let now = chrono::Utc::now();
        self.positions.retain(|_, pos| {
            if pos.status == PositionStatus::Closed {
                (now - pos.entry_time).num_seconds() < max_age_secs
            } else {
                true
            }
        });
    }
}

impl Default for PositionStore {
    fn default() -> Self {
        Self::new()
    }
}
