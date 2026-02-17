use std::collections::VecDeque;
use std::sync::RwLock;

use anyhow::Result;
use solana_client::rpc_client::RpcClient;
use tracing::debug;

use crate::constants::DEFAULT_PRIORITY_FEE_MICRO_LAMPORTS;

/// Manages priority fee estimation based on recent network conditions.
pub struct FeeManager {
    /// Rolling window of recent priority fees observed
    recent_fees: RwLock<VecDeque<u64>>,
    max_window: usize,
}

impl FeeManager {
    pub fn new(window_size: usize) -> Self {
        Self {
            recent_fees: RwLock::new(VecDeque::with_capacity(window_size)),
            max_window: window_size,
        }
    }

    /// Get the recommended priority fee in micro-lamports per compute unit.
    /// Uses the 75th percentile of recent fees, with a floor.
    pub fn recommend_fee(&self) -> u64 {
        let fees = self.recent_fees.read().unwrap();
        if fees.is_empty() {
            return DEFAULT_PRIORITY_FEE_MICRO_LAMPORTS;
        }

        let mut sorted: Vec<u64> = fees.iter().copied().collect();
        sorted.sort_unstable();

        // 75th percentile
        let idx = (sorted.len() * 75) / 100;
        let p75 = sorted.get(idx).copied().unwrap_or(DEFAULT_PRIORITY_FEE_MICRO_LAMPORTS);

        // Clamp to reasonable range
        p75.max(10_000).min(5_000_000)
    }

    /// Record an observed priority fee (from own or observed transactions).
    pub fn record_fee(&self, fee_micro_lamports: u64) {
        let mut fees = self.recent_fees.write().unwrap();
        if fees.len() >= self.max_window {
            fees.pop_front();
        }
        fees.push_back(fee_micro_lamports);
    }

    /// Fetch recent priority fee levels from the RPC.
    pub fn refresh_from_rpc(&self, rpc: &RpcClient) -> Result<()> {
        // Use getRecentPrioritizationFees RPC method
        match rpc.get_recent_prioritization_fees(&[]) {
            Ok(fees) => {
                let mut fee_lock = self.recent_fees.write().unwrap();
                for fee_entry in fees.iter().take(20) {
                    if fee_lock.len() >= self.max_window {
                        fee_lock.pop_front();
                    }
                    fee_lock.push_back(fee_entry.prioritization_fee);
                }
                debug!(
                    count = fees.len(),
                    recommended = self.recommend_fee(),
                    "Updated priority fees from RPC"
                );
                Ok(())
            }
            Err(e) => {
                debug!(error = %e, "Failed to fetch priority fees, using defaults");
                Ok(())
            }
        }
    }
}

impl Default for FeeManager {
    fn default() -> Self {
        Self::new(100)
    }
}
