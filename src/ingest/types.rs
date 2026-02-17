use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use solana_sdk::pubkey::Pubkey;
use solana_sdk::signature::Signature;

/// Unique key for deduplicating events.
#[derive(Debug, Clone, Hash, Eq, PartialEq)]
pub struct EventKey {
    pub slot: u64,
    pub signature: Signature,
    pub instruction_index: u32,
}

/// The lifecycle stage of a pump.fun token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TokenLifecycle {
    /// Token created, trading on bonding curve
    BondingCurve,
    /// Bonding curve complete, migration in progress
    Migrating,
    /// Migrated to PumpSwap AMM
    PumpSwap,
    /// Migrated to external DEX (Raydium, etc.)
    ExternalDex,
}

/// Normalized event types emitted by the ingest layer.
#[derive(Debug, Clone)]
pub enum PumpEvent {
    /// A new token was created on the bonding curve.
    TokenCreated(TokenCreatedEvent),
    /// A trade occurred on the bonding curve.
    BondingCurveTrade(TradeEvent),
    /// The bonding curve is complete; migration started.
    MigrationStarted(MigrationEvent),
    /// A trade occurred on PumpSwap AMM.
    PumpSwapTrade(TradeEvent),
    /// A new PumpSwap pool was created.
    PoolCreated(PoolCreatedEvent),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenCreatedEvent {
    pub slot: u64,
    pub signature: Signature,
    pub timestamp: DateTime<Utc>,
    pub mint: Pubkey,
    pub creator: Pubkey,
    pub name: String,
    pub symbol: String,
    pub uri: String,
    pub bonding_curve: Pubkey,
    /// Initial virtual SOL reserve
    pub virtual_sol_reserves: u64,
    /// Initial virtual token reserve
    pub virtual_token_reserves: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TradeSide {
    Buy,
    Sell,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradeEvent {
    pub slot: u64,
    pub signature: Signature,
    pub timestamp: DateTime<Utc>,
    pub mint: Pubkey,
    pub trader: Pubkey,
    pub side: TradeSide,
    /// SOL amount in lamports
    pub sol_amount: u64,
    /// Token amount (with decimals)
    pub token_amount: u64,
    /// Post-trade virtual SOL reserves (bonding curve only)
    pub virtual_sol_reserves: Option<u64>,
    /// Post-trade virtual token reserves (bonding curve only)
    pub virtual_token_reserves: Option<u64>,
    /// Post-trade real SOL reserves
    pub real_sol_reserves: Option<u64>,
    /// Post-trade real token reserves
    pub real_token_reserves: Option<u64>,
    /// The venue where this trade occurred
    pub venue: TradeVenue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TradeVenue {
    BondingCurve,
    PumpSwap,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationEvent {
    pub slot: u64,
    pub signature: Signature,
    pub timestamp: DateTime<Utc>,
    pub mint: Pubkey,
    pub bonding_curve: Pubkey,
    pub pool: Pubkey,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PoolCreatedEvent {
    pub slot: u64,
    pub signature: Signature,
    pub timestamp: DateTime<Utc>,
    pub mint: Pubkey,
    pub pool: Pubkey,
    pub sol_reserve: u64,
    pub token_reserve: u64,
}
