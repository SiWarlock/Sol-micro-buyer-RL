use std::sync::Arc;

use tracing::{info, warn};

use crate::config::Config;
use crate::learning::exit_optimizer::ExitOptimizer;
use crate::state::types::PositionState;
use super::types::{ExitReason, PositionAction};

/// Position manager: evaluates open positions and decides TP/SL/moonbag/time exit actions.
/// Reads dynamically optimized exit parameters from ExitOptimizer when available.
#[derive(Clone)]
pub struct PositionManager {
    scalp_target_bps: u64,
    moonbag_trigger_bps: u64,
    moonbag_sell_pct: u64,
    max_hold_time_secs: u64,
    stop_loss_bps: i64,
    exit_optimizer: Option<Arc<ExitOptimizer>>,
}

impl PositionManager {
    pub fn new(config: &Config) -> Self {
        Self {
            scalp_target_bps: config.scalp_target_bps,
            moonbag_trigger_bps: config.moonbag_trigger_bps,
            moonbag_sell_pct: config.moonbag_sell_pct,
            max_hold_time_secs: config.max_hold_time_secs,
            stop_loss_bps: -3000,
            exit_optimizer: None,
        }
    }

    /// Set the exit optimizer for dynamic threshold updates.
    pub fn set_exit_optimizer(&mut self, optimizer: Arc<ExitOptimizer>) {
        self.exit_optimizer = Some(optimizer);
    }

    /// Get the effective exit parameters (optimizer overrides defaults if enough data).
    fn effective_params(&self) -> (u64, i64, u64, u64) {
        if let Some(ref optimizer) = self.exit_optimizer {
            let p = optimizer.current_params();
            (
                p.scalp_target_bps,
                p.stop_loss_bps,
                p.max_hold_time_secs,
                p.moonbag_trigger_bps,
            )
        } else {
            (
                self.scalp_target_bps,
                self.stop_loss_bps,
                self.max_hold_time_secs,
                self.moonbag_trigger_bps,
            )
        }
    }

    /// Evaluate a position and decide what action to take.
    pub fn evaluate(&self, pos: &PositionState) -> (PositionAction, Option<ExitReason>) {
        let pnl_bps = pos.unrealized_pnl_bps();
        let hold_secs = pos.hold_time_secs();
        let (scalp, stop_loss, max_hold, moonbag_trigger) = self.effective_params();

        // 1. Time exit: position held too long
        if hold_secs > max_hold as i64 {
            warn!(
                id = %pos.id,
                hold_secs,
                pnl_bps,
                "Time exit triggered"
            );
            return (PositionAction::FullExit, Some(ExitReason::TimeExit));
        }

        // 2. Stop loss
        if pnl_bps <= stop_loss {
            warn!(
                id = %pos.id,
                pnl_bps,
                stop = stop_loss,
                "Stop loss triggered"
            );
            return (PositionAction::FullExit, Some(ExitReason::StopLoss));
        }

        // 3. Moonbag trigger
        if pnl_bps >= moonbag_trigger as i64 && pos.partial_sells == 0 {
            info!(
                id = %pos.id,
                pnl_bps,
                "Moonbag trigger — selling {}%",
                self.moonbag_sell_pct
            );
            return (
                PositionAction::SellPct(self.moonbag_sell_pct),
                Some(ExitReason::MoonbagTrigger),
            );
        }

        // 4. Scalp target
        if pnl_bps >= scalp as i64 && pos.partial_sells == 0 {
            info!(
                id = %pos.id,
                pnl_bps,
                "Scalp target reached"
            );
            if self.moonbag_sell_pct >= 100 {
                return (PositionAction::FullExit, Some(ExitReason::ScalpTarget));
            }
        }

        (PositionAction::Hold, None)
    }
}
