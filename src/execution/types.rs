use serde::{Deserialize, Serialize};
use solana_sdk::pubkey::Pubkey;
use solana_sdk::signature::Signature;

/// Venue to execute on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExecutionVenue {
    BondingCurve,
    PumpSwap,
}

/// Trade side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Buy,
    Sell,
}

/// An order to be executed.
#[derive(Debug, Clone)]
pub struct Order {
    pub mint: Pubkey,
    pub side: Side,
    pub venue: ExecutionVenue,
    pub sol_amount: u64,
    pub slippage_bps: u64,
    /// Bonding curve address (for curve trades)
    pub bonding_curve: Option<Pubkey>,
    /// Pool address (for PumpSwap trades)
    pub pool: Option<Pubkey>,
    /// Max SOL to spend (buy) or min SOL to receive (sell)
    pub price_limit_lamports: Option<u64>,
}

/// Result of an executed order.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionResult {
    pub signature: Signature,
    pub slot: u64,
    pub side: Side,
    pub sol_amount: u64,
    pub token_amount: u64,
    pub fees_lamports: u64,
    pub priority_fee_lamports: u64,
    pub compute_units_used: u64,
    pub landed: bool,
    pub elapsed_ms: u64,
}

/// Transaction send path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendPath {
    /// Standard RPC sendTransaction
    Rpc,
    /// Jito bundle submission
    JitoBundle,
    /// Jito low-latency send
    JitoSend,
}
