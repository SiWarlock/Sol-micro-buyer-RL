use dashmap::DashMap;
use solana_sdk::pubkey::Pubkey;
use std::sync::Arc;
use tracing::{debug, info};

use crate::ingest::types::*;
use super::types::TokenState;

/// Thread-safe, lock-free token state store.
/// Uses DashMap for concurrent reads/writes from ingest + signal threads.
pub struct TokenStore {
    tokens: Arc<DashMap<Pubkey, TokenState>>,
}

impl TokenStore {
    pub fn new() -> Self {
        Self {
            tokens: Arc::new(DashMap::new()),
        }
    }

    /// Get a shared reference to the inner DashMap (for dashboard reads).
    pub fn inner(&self) -> Arc<DashMap<Pubkey, TokenState>> {
        Arc::clone(&self.tokens)
    }

    /// Number of tracked tokens.
    pub fn len(&self) -> usize {
        self.tokens.len()
    }

    /// Process a token creation event.
    pub fn handle_token_created(&self, event: &TokenCreatedEvent) {
        let state = TokenState::new(
            event.mint,
            event.name.clone(),
            event.symbol.clone(),
            event.creator,
            event.bonding_curve,
            event.virtual_sol_reserves,
            event.virtual_token_reserves,
            event.timestamp,
        );
        info!(
            mint = %event.mint,
            symbol = %event.symbol,
            "New token tracked"
        );
        self.tokens.insert(event.mint, state);
    }

    /// Process a trade event (bonding curve or PumpSwap).
    pub fn handle_trade(&self, event: &TradeEvent) {
        if let Some(mut state) = self.tokens.get_mut(&event.mint) {
            // Update reserves
            if let Some(vs) = event.virtual_sol_reserves {
                state.virtual_sol_reserves = vs;
            }
            if let Some(vt) = event.virtual_token_reserves {
                state.virtual_token_reserves = vt;
            }
            if let Some(rs) = event.real_sol_reserves {
                state.real_sol_reserves = rs;
            }
            if let Some(rt) = event.real_token_reserves {
                state.real_token_reserves = rt;
            }

            // Update trade stats
            match event.side {
                TradeSide::Buy => {
                    state.total_buys += 1;
                    state.recent_buy_sol = state
                        .recent_buy_sol
                        .saturating_add(event.sol_amount);
                }
                TradeSide::Sell => {
                    state.total_sells += 1;
                    state.recent_sell_sol = state
                        .recent_sell_sol
                        .saturating_add(event.sol_amount);
                }
            }
            state.total_sol_volume = state.total_sol_volume.saturating_add(event.sol_amount);
            state.last_updated = event.timestamp;

            debug!(
                mint = %event.mint,
                side = ?event.side,
                sol = event.sol_amount,
                "Trade processed"
            );
        }
    }

    /// Process a migration event.
    pub fn handle_migration(&self, event: &MigrationEvent) {
        if let Some(mut state) = self.tokens.get_mut(&event.mint) {
            state.lifecycle = TokenLifecycle::Migrating;
            state.pool = Some(event.pool);
            state.last_updated = event.timestamp;
            info!(
                mint = %event.mint,
                pool = %event.pool,
                "Token migrating"
            );
        }
    }

    /// Process a pool creation event.
    pub fn handle_pool_created(&self, event: &PoolCreatedEvent) {
        if let Some(mut state) = self.tokens.get_mut(&event.mint) {
            state.lifecycle = TokenLifecycle::PumpSwap;
            state.pool = Some(event.pool);
            state.pool_sol_reserve = event.sol_reserve;
            state.pool_token_reserve = event.token_reserve;
            state.last_updated = event.timestamp;
            info!(
                mint = %event.mint,
                pool = %event.pool,
                sol_reserve = event.sol_reserve,
                "PumpSwap pool created"
            );
        }
    }

    /// Get a snapshot of a token's state.
    pub fn get(&self, mint: &Pubkey) -> Option<TokenState> {
        self.tokens.get(mint).map(|r| r.clone())
    }

    /// Reset the recent trade window for all tokens at a new slot boundary.
    pub fn reset_recent_window(&self, current_slot: u64) {
        for mut entry in self.tokens.iter_mut() {
            if current_slot > entry.recent_window_slot + 10 {
                entry.recent_buy_sol = 0;
                entry.recent_sell_sol = 0;
                entry.recent_window_slot = current_slot;
            }
        }
    }

    /// Remove tokens older than the given age (seconds) that we don't hold positions in.
    pub fn evict_stale(&self, max_age_secs: i64, held_mints: &[Pubkey]) {
        let now = chrono::Utc::now();
        self.tokens.retain(|mint, state| {
            let age = (now - state.created_at).num_seconds();
            age < max_age_secs || held_mints.contains(mint)
        });
    }
    /// Update the cached risk assessment for a token.
    pub fn update_risk(&self, mint: &Pubkey, passed: bool, reasons: Vec<String>) {
        if let Some(mut state) = self.tokens.get_mut(mint) {
            state.risk_checked = true;
            state.risk_passed = passed;
            state.risk_reasons = reasons;
        }
    }
}

impl Default for TokenStore {
    fn default() -> Self {
        Self::new()
    }
}
