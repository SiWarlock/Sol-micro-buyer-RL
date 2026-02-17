use tracing::{info, warn, error};

use crate::execution::order_manager::OrderManager;
use crate::position::manager::PositionManager;
use crate::position::types::PositionAction;
use crate::signal::features::FeatureBuilder;
use crate::state::position_store::PositionStore;
use crate::state::token_store::TokenStore;
use crate::state::types::PositionStatus;

/// Periodically evaluates open positions and executes exits (TP/SL/moonbag/time).
pub struct ExitExecutor;

impl ExitExecutor {
    /// Run one evaluation cycle across all active positions.
    pub async fn tick(
        order_manager: &OrderManager,
        position_manager: &PositionManager,
        position_store: &PositionStore,
        token_store: &TokenStore,
    ) {
        let positions = position_store.active_positions();

        for mut position in positions {
            // Update current price from token store
            let features = if let Some(state) = token_store.get(&position.mint) {
                position.current_price_lamports = state.current_price_lamports();
                // Sync updated price into the store
                position_store.update(&position.id, |p| {
                    p.current_price_lamports = state.current_price_lamports();
                });
                Some(FeatureBuilder::compute(&state))
            } else {
                None
            };

            // Evaluate what to do
            let (action, reason) = position_manager.evaluate(&position);

            match action {
                PositionAction::Hold => {} // Nothing to do

                PositionAction::FullExit => {
                    let reason_str = reason.map(|r| format!("{:?}", r))
                        .unwrap_or_else(|| "unknown".to_string());
                    let pnl_bps = position.unrealized_pnl_bps();

                    warn!(
                        id = %position.id,
                        mint = %position.mint,
                        pnl_bps,
                        reason = %reason_str,
                        "🔴 Full exit triggered — selling"
                    );
                    if let Err(e) = order_manager.execute_sell(
                        &position,
                        features.as_ref(),
                    ).await {
                        error!(id = %position.id, error = %e, "Exit sell failed");
                    }
                }

                PositionAction::SellPct(pct) => {
                    let pnl_bps = position.unrealized_pnl_bps();
                    let reason_str = reason.map(|r| format!("{:?}", r))
                        .unwrap_or_else(|| "partial".to_string());

                    info!(
                        id = %position.id,
                        mint = %position.mint,
                        pnl_bps,
                        sell_pct = pct,
                        reason = %reason_str,
                        "🌙 Partial sell triggered"
                    );

                    // Update position for partial sell (moonbag)
                    position_store.update(&position.id, |p| {
                        p.status = PositionStatus::Moonbag;
                        let sell_tokens = p.tokens_held * pct / 100;
                        p.tokens_held -= sell_tokens;
                        p.partial_sells += 1;
                        if p.current_price_lamports > 0 {
                            let recovered = (sell_tokens as u128
                                * p.current_price_lamports as u128
                                / 1_000_000u128) as u64;
                            p.sol_recovered += recovered;
                        }
                    });
                    info!(id = %position.id, sell_pct = pct, "Partial sell complete, holding remainder");
                }
            }
        }
    }
}
