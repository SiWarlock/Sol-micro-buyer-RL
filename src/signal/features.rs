use crate::state::types::TokenState;
use super::types::TokenFeatures;

/// Compute features from token state for signal scoring.
pub struct FeatureBuilder;

impl FeatureBuilder {
    pub fn compute(state: &TokenState) -> TokenFeatures {
        let age_secs = (chrono::Utc::now() - state.created_at)
            .num_seconds()
            .max(0) as u64;

        TokenFeatures {
            buy_sell_ratio: state.buy_sell_ratio(),
            recent_buys: state.total_buys,
            recent_volume_sol: state.total_sol_volume,
            price_change_bps: 0, // TODO: track initial price for comparison
            market_cap_lamports: state.market_cap_lamports(),
            age_secs,
            unique_buyers: state.unique_buyers,
            risk_score: if state.risk_passed { 1.0 } else { 0.0 },
        }
    }
}
