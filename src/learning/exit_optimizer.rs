use std::sync::RwLock;

use serde::{Deserialize, Serialize};
use tracing::{debug, info};

/// Maximum outcomes to retain in the window.
const MAX_OUTCOMES: usize = 500;
/// Minimum outcomes before recomputing thresholds.
const MIN_OUTCOMES_FOR_UPDATE: usize = 50;
/// Exponential decay rate per trade (older trades matter less).
const TRADE_DECAY: f64 = 0.995;

/// Adapts TP/SL/hold time thresholds from observed trade distributions.
pub struct ExitOptimizer {
    outcomes: RwLock<Vec<ExitOutcome>>,
    params: RwLock<ExitParams>,
}

/// Observed exit characteristics for a single trade.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExitOutcome {
    /// P&L in BPS at exit.
    pub pnl_bps: i64,
    /// Maximum unrealized P&L during the trade (BPS).
    pub max_unrealized_pnl_bps: i64,
    /// Maximum drawdown during the trade (BPS, negative).
    pub max_drawdown_bps: i64,
    /// Hold duration in seconds.
    pub hold_secs: u64,
    /// Whether the trade was profitable.
    pub profitable: bool,
    /// Timestamp (for decay calculation).
    pub timestamp: i64,
}

/// Optimized exit parameters.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExitParams {
    pub scalp_target_bps: u64,
    pub stop_loss_bps: i64,
    pub max_hold_time_secs: u64,
    pub moonbag_trigger_bps: u64,
}

impl Default for ExitParams {
    fn default() -> Self {
        Self {
            scalp_target_bps: 1000,      // +10%
            stop_loss_bps: -3000,        // -30%
            max_hold_time_secs: 1800,    // 30 min
            moonbag_trigger_bps: 10000,  // +100%
        }
    }
}

impl ExitOptimizer {
    pub fn new() -> Self {
        Self {
            outcomes: RwLock::new(Vec::with_capacity(MAX_OUTCOMES)),
            params: RwLock::new(ExitParams::default()),
        }
    }

    /// Load from persisted state.
    pub fn from_state(outcomes: Vec<ExitOutcome>, params: ExitParams) -> Self {
        Self {
            outcomes: RwLock::new(outcomes),
            params: RwLock::new(params),
        }
    }

    /// Get current optimized exit parameters.
    ///
    /// **HOT PATH** — just reads through RwLock.
    pub fn current_params(&self) -> ExitParams {
        self.params.read().unwrap().clone()
    }

    /// Record a trade outcome and recompute thresholds if enough data.
    ///
    /// **BACKGROUND** — called async after trade close.
    pub fn record_and_optimize(&self, outcome: ExitOutcome) {
        let mut outcomes = self.outcomes.write().unwrap();

        // Add the new outcome
        outcomes.push(outcome);

        // Trim to max window
        if outcomes.len() > MAX_OUTCOMES {
            let excess = outcomes.len() - MAX_OUTCOMES;
            outcomes.drain(0..excess);
        }

        // Only recompute if we have enough data
        if outcomes.len() < MIN_OUTCOMES_FOR_UPDATE {
            debug!(
                count = outcomes.len(),
                needed = MIN_OUTCOMES_FOR_UPDATE,
                "Not enough outcomes for optimization"
            );
            return;
        }

        // Recompute thresholds
        let new_params = Self::compute_params(&outcomes);
        drop(outcomes);

        let mut params = self.params.write().unwrap();
        let old = params.clone();
        *params = new_params.clone();

        info!(
            scalp = format!("{}→{}", old.scalp_target_bps, new_params.scalp_target_bps),
            sl = format!("{}→{}", old.stop_loss_bps, new_params.stop_loss_bps),
            hold = format!("{}s→{}s", old.max_hold_time_secs, new_params.max_hold_time_secs),
            "Exit params optimized"
        );
    }

    /// Compute optimal params from outcome distribution.
    fn compute_params(outcomes: &[ExitOutcome]) -> ExitParams {
        let _now = chrono::Utc::now().timestamp();

        // Separate winning and losing trades with decay weights
        let mut win_pnls: Vec<(f64, i64)> = Vec::new();     // (weight, max_unrealized_pnl)
        let mut loss_dds: Vec<(f64, i64)> = Vec::new();      // (weight, max_drawdown)
        let mut win_holds: Vec<(f64, u64)> = Vec::new();     // (weight, hold_secs)

        for (i, o) in outcomes.iter().enumerate() {
            let age_trades = (outcomes.len() - i) as f64;
            let weight = TRADE_DECAY.powf(age_trades);

            if o.profitable {
                win_pnls.push((weight, o.max_unrealized_pnl_bps));
                win_holds.push((weight, o.hold_secs));
            } else {
                loss_dds.push((weight, o.max_drawdown_bps));
            }
        }

        let default = ExitParams::default();

        // Scalp target: weighted 75th percentile of max unrealized PnL on winners
        let scalp_target = if win_pnls.len() >= 10 {
            weighted_percentile(&win_pnls, 75) as u64
        } else {
            default.scalp_target_bps
        };

        // Stop loss: weighted 25th percentile of max drawdown on losers
        let stop_loss = if loss_dds.len() >= 10 {
            weighted_percentile(&loss_dds, 25)
        } else {
            default.stop_loss_bps
        };

        // Max hold time: weighted 90th percentile of hold time on winners
        let max_hold = if win_holds.len() >= 10 {
            weighted_percentile_u64(&win_holds, 90)
        } else {
            default.max_hold_time_secs
        };

        // Moonbag: 2× the scalp target (but minimum 5000 bps = 50%)
        let moonbag = (scalp_target * 2).max(5000);

        // Safety clamps
        ExitParams {
            scalp_target_bps: scalp_target.clamp(300, 5000),    // 3% to 50%
            stop_loss_bps: stop_loss.clamp(-8000, -500),         // -80% to -5%
            max_hold_time_secs: max_hold.clamp(60, 7200),       // 1min to 2hr
            moonbag_trigger_bps: moonbag.clamp(5000, 30000),    // 50% to 300%
        }
    }

    /// Get outcomes snapshot for persistence.
    pub fn outcomes_snapshot(&self) -> Vec<ExitOutcome> {
        self.outcomes.read().unwrap().clone()
    }

    pub fn params_snapshot(&self) -> ExitParams {
        self.params.read().unwrap().clone()
    }
}

impl Default for ExitOptimizer {
    fn default() -> Self {
        Self::new()
    }
}

/// Weighted percentile for (weight, i64_value) pairs.
fn weighted_percentile(data: &[(f64, i64)], percentile: usize) -> i64 {
    let mut sorted: Vec<_> = data.to_vec();
    sorted.sort_by(|a, b| a.1.cmp(&b.1));

    let total_weight: f64 = sorted.iter().map(|(w, _)| w).sum();
    let target = total_weight * percentile as f64 / 100.0;

    let mut cumulative = 0.0;
    for (w, v) in &sorted {
        cumulative += w;
        if cumulative >= target {
            return *v;
        }
    }
    sorted.last().map(|(_, v)| *v).unwrap_or(0)
}

/// Weighted percentile for (weight, u64_value) pairs.
fn weighted_percentile_u64(data: &[(f64, u64)], percentile: usize) -> u64 {
    let mut sorted: Vec<_> = data.to_vec();
    sorted.sort_by(|a, b| a.1.cmp(&b.1));

    let total_weight: f64 = sorted.iter().map(|(w, _)| w).sum();
    let target = total_weight * percentile as f64 / 100.0;

    let mut cumulative = 0.0;
    for (w, v) in &sorted {
        cumulative += w;
        if cumulative >= target {
            return *v;
        }
    }
    sorted.last().map(|(_, v)| *v).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_params() {
        let optimizer = ExitOptimizer::new();
        let params = optimizer.current_params();
        assert_eq!(params.scalp_target_bps, 1000);
        assert_eq!(params.stop_loss_bps, -3000);
    }

    #[test]
    fn test_optimization_with_enough_data() {
        let optimizer = ExitOptimizer::new();
        let now = chrono::Utc::now().timestamp();

        // Generate 60 winning trades with ~800 bps max PnL
        for i in 0..40 {
            optimizer.record_and_optimize(ExitOutcome {
                pnl_bps: 500 + i * 20,
                max_unrealized_pnl_bps: 800 + i * 15,
                max_drawdown_bps: -200,
                hold_secs: 60 + i as u64 * 5,
                profitable: true,
                timestamp: now - i as i64,
            });
        }

        // Generate 20 losing trades with ~-2000 bps drawdown
        for i in 0..20 {
            optimizer.record_and_optimize(ExitOutcome {
                pnl_bps: -1500 - i * 30,
                max_unrealized_pnl_bps: 100,
                max_drawdown_bps: -2000 - i * 50,
                hold_secs: 300 + i as u64 * 10,
                profitable: false,
                timestamp: now - i as i64,
            });
        }

        let params = optimizer.current_params();
        // Should have adapted from defaults
        assert_ne!(params.scalp_target_bps, 1000, "Scalp target should have changed");
    }
}
