use serde::{Deserialize, Serialize};
use solana_sdk::pubkey::Pubkey;

/// Computed features for a token signal.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TokenFeatures {
    /// Buy/sell ratio in recent window
    pub buy_sell_ratio: f64,
    /// Number of buys in recent window
    pub recent_buys: u64,
    /// SOL volume in recent window (lamports)
    pub recent_volume_sol: u64,
    /// Price change in BPS since creation
    pub price_change_bps: i64,
    /// Market cap in lamports
    pub market_cap_lamports: u64,
    /// Token age in seconds
    pub age_secs: u64,
    /// Number of unique buyers (approximated)
    pub unique_buyers: u32,
    /// Risk score from risk gate (0.0-1.0)
    pub risk_score: f64,
}

/// A trading signal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Signal {
    pub mint: Pubkey,
    pub symbol: String,
    pub score: f64,          // 0.0 - 1.0 (higher = better)
    pub confidence: f64,     // 0.0 - 1.0
    pub features: TokenFeatures,
    pub reason: String,
}

/// Signal decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalDecision {
    Buy,
    Skip,
}
