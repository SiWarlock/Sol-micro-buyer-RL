use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use solana_sdk::pubkey::Pubkey;

use crate::ingest::types::TokenLifecycle;

/// Complete state for a tracked token.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenState {
    pub mint: Pubkey,
    pub name: String,
    pub symbol: String,
    pub creator: Pubkey,
    pub lifecycle: TokenLifecycle,
    pub created_at: DateTime<Utc>,
    pub last_updated: DateTime<Utc>,

    // Bonding curve state
    pub bonding_curve: Option<Pubkey>,
    pub virtual_sol_reserves: u64,
    pub virtual_token_reserves: u64,
    pub real_sol_reserves: u64,
    pub real_token_reserves: u64,

    // PumpSwap state (after migration)
    pub pool: Option<Pubkey>,
    pub pool_sol_reserve: u64,
    pub pool_token_reserve: u64,

    // Trade stats
    pub total_buys: u64,
    pub total_sells: u64,
    pub total_sol_volume: u64,
    pub unique_buyers: u32,
    pub unique_sellers: u32,

    // Recent trade window (for feature computation)
    pub recent_buy_sol: u64,   // SOL bought in last N slots
    pub recent_sell_sol: u64,  // SOL sold in last N slots
    pub recent_window_slot: u64,

    // Risk assessment (cached)
    pub risk_checked: bool,
    pub risk_passed: bool,
    pub risk_reasons: Vec<String>,
}

impl TokenState {
    /// Create a new token state from a creation event.
    pub fn new(
        mint: Pubkey,
        name: String,
        symbol: String,
        creator: Pubkey,
        bonding_curve: Pubkey,
        virtual_sol_reserves: u64,
        virtual_token_reserves: u64,
        created_at: DateTime<Utc>,
    ) -> Self {
        Self {
            mint,
            name,
            symbol,
            creator,
            lifecycle: TokenLifecycle::BondingCurve,
            created_at,
            last_updated: created_at,
            bonding_curve: Some(bonding_curve),
            virtual_sol_reserves,
            virtual_token_reserves,
            real_sol_reserves: 0,
            real_token_reserves: 0,
            pool: None,
            pool_sol_reserve: 0,
            pool_token_reserve: 0,
            total_buys: 0,
            total_sells: 0,
            total_sol_volume: 0,
            unique_buyers: 0,
            unique_sellers: 0,
            recent_buy_sol: 0,
            recent_sell_sol: 0,
            recent_window_slot: 0,
            risk_checked: false,
            risk_passed: false,
            risk_reasons: Vec::new(),
        }
    }

    /// Current price in lamports per token (using reserves).
    pub fn current_price_lamports(&self) -> u64 {
        match self.lifecycle {
            TokenLifecycle::BondingCurve => {
                if self.virtual_token_reserves == 0 {
                    return 0;
                }
                // price = virtual_sol_reserves / virtual_token_reserves
                ((self.virtual_sol_reserves as u128 * 1_000_000u128)
                    / self.virtual_token_reserves as u128) as u64
            }
            TokenLifecycle::PumpSwap | TokenLifecycle::ExternalDex => {
                if self.pool_token_reserve == 0 {
                    return 0;
                }
                ((self.pool_sol_reserve as u128 * 1_000_000u128)
                    / self.pool_token_reserve as u128) as u64
            }
            TokenLifecycle::Migrating => 0,
        }
    }

    /// Estimated market cap in lamports.
    pub fn market_cap_lamports(&self) -> u64 {
        let price = self.current_price_lamports();
        // total supply is typically 1B tokens with 6 decimals = 1_000_000_000_000_000
        ((price as u128 * crate::constants::PUMP_TOTAL_TOKEN_SUPPLY as u128) / 1_000_000u128)
            as u64
    }

    /// Buy/sell ratio in the recent window (>1 = more buys).
    pub fn buy_sell_ratio(&self) -> f64 {
        if self.recent_sell_sol == 0 {
            if self.recent_buy_sol > 0 {
                return f64::MAX;
            }
            return 1.0;
        }
        self.recent_buy_sol as f64 / self.recent_sell_sol as f64
    }
}

/// State for an open position.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PositionState {
    pub id: String,
    pub mint: Pubkey,
    pub symbol: String,
    pub venue: PositionVenue,
    pub entry_slot: u64,
    pub entry_time: DateTime<Utc>,
    pub entry_price_lamports: u64,
    pub entry_sol_spent: u64,
    pub tokens_held: u64,
    pub current_price_lamports: u64,
    pub status: PositionStatus,
    /// How many partial sells have occurred
    pub partial_sells: u32,
    /// SOL recovered from partial sells
    pub sol_recovered: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PositionVenue {
    BondingCurve,
    PumpSwap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PositionStatus {
    /// Position is open and being monitored
    Active,
    /// Sell order is pending
    Selling,
    /// Position fully closed
    Closed,
    /// Moonbag: partial sell done, holding remainder
    Moonbag,
}

impl PositionState {
    /// Unrealized P&L in lamports (current value - entry cost + recovered).
    pub fn unrealized_pnl_lamports(&self) -> i64 {
        let current_value = if self.current_price_lamports > 0 {
            (self.tokens_held as u128 * self.current_price_lamports as u128 / 1_000_000u128) as u64
        } else {
            0
        };
        (current_value as i64 + self.sol_recovered as i64) - self.entry_sol_spent as i64
    }

    /// Unrealized P&L in basis points.
    pub fn unrealized_pnl_bps(&self) -> i64 {
        if self.entry_sol_spent == 0 {
            return 0;
        }
        let current_value = if self.current_price_lamports > 0 {
            (self.tokens_held as u128 * self.current_price_lamports as u128 / 1_000_000u128) as u64
        } else {
            0
        };
        let total_value = current_value + self.sol_recovered;
        crate::utils::math::pct_change_bps(self.entry_sol_spent, total_value)
    }

    /// Time held in seconds.
    pub fn hold_time_secs(&self) -> i64 {
        (Utc::now() - self.entry_time).num_seconds()
    }
}

/// Daily trading statistics for circuit breaker.
#[derive(Debug, Clone, Default)]
pub struct DailyStats {
    pub date: String,
    pub trades_executed: u32,
    pub wins: u32,
    pub losses: u32,
    pub total_pnl_lamports: i64,
    pub total_fees_lamports: u64,
    pub max_drawdown_lamports: i64,
    pub peak_pnl_lamports: i64,
}
