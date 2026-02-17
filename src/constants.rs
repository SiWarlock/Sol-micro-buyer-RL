use solana_sdk::pubkey;
use solana_sdk::pubkey::Pubkey;

// ── Pump.fun Program IDs ──────────────────────────────────────────────

/// Pump Program (bonding curve): create, buy, sell, migrate
pub const PUMP_PROGRAM_ID: Pubkey = pubkey!("6EF8rrecthR5Dkzon8Nwu78hRvfCKubJ14M5uBEwF6P");

/// PumpSwap AMM Program: post-migration constant-product pool
pub const PUMP_SWAP_PROGRAM_ID: Pubkey = pubkey!("pAMMBay6oceH9fJKBRHGP5D4bD4sWpmSwMn52FMfXEA");

/// Pump Fee Program (dynamic fees based on market cap / trade size)
pub const PUMP_FEE_PROGRAM_ID: Pubkey = pubkey!("FeeXuJPFJLwiQ5HxDLR2m1wYSEUMGihzBb4iRgcasVU1");

// ── Fee Parameters ────────────────────────────────────────────────────

/// Pump bonding curve buy/sell fee in basis points (1% = 100 bps)
pub const PUMP_FEE_BPS: u64 = 100;

/// PumpSwap LP fee in basis points (0.20%)
pub const PUMP_SWAP_LP_FEE_BPS: u64 = 20;

/// PumpSwap protocol fee in basis points (0.05%)
pub const PUMP_SWAP_PROTOCOL_FEE_BPS: u64 = 5;

/// Total PumpSwap fee (LP + protocol = 0.25%)
pub const PUMP_SWAP_TOTAL_FEE_BPS: u64 = PUMP_SWAP_LP_FEE_BPS + PUMP_SWAP_PROTOCOL_FEE_BPS;

// ── Solana Constants ──────────────────────────────────────────────────

/// Base transaction fee per signature in lamports
pub const BASE_TX_FEE_LAMPORTS: u64 = 5_000;

/// One SOL in lamports
pub const LAMPORTS_PER_SOL: u64 = 1_000_000_000;

// ── Compute Budget Defaults ──────────────────────────────────────────

/// Default compute unit limit for pump buy/sell transactions
pub const DEFAULT_COMPUTE_UNITS: u32 = 200_000;

/// Default priority fee in micro-lamports per compute unit
/// This is a starting point; the fee manager will adjust dynamically
pub const DEFAULT_PRIORITY_FEE_MICRO_LAMPORTS: u64 = 100_000;

// ── Timing ────────────────────────────────────────────────────────────

/// Approximate Solana slot duration in milliseconds
pub const SLOT_DURATION_MS: u64 = 400;

/// Blockhash validity window in slots (~60 seconds at 400ms/slot)
pub const BLOCKHASH_VALIDITY_SLOTS: u64 = 150;

/// How often to refresh blockhash (in seconds)
pub const BLOCKHASH_REFRESH_INTERVAL_SECS: u64 = 15;

/// Max retries for transaction send
pub const MAX_TX_SEND_RETRIES: u32 = 3;

// ── Bonding Curve Thresholds ──────────────────────────────────────────

/// When the bonding curve reaches ~85 SOL, migration is triggered
pub const MIGRATION_SOL_THRESHOLD: u64 = 85 * LAMPORTS_PER_SOL;

/// Total token supply on a pump.fun bonding curve (typically 1 billion)
pub const PUMP_TOTAL_TOKEN_SUPPLY: u64 = 1_000_000_000_000_000; // with 6 decimals

// ── Risk Thresholds (defaults) ────────────────────────────────────────

/// Maximum acceptable transfer fee in basis points for Token-2022 tokens
pub const MAX_ACCEPTABLE_TRANSFER_FEE_BPS: u64 = 50;

/// Maximum acceptable single-holder concentration (%)
pub const MAX_SINGLE_HOLDER_PCT: f64 = 20.0;

/// Maximum acceptable top-10 holder concentration (%)
pub const MAX_TOP10_HOLDER_PCT: f64 = 60.0;

/// Minimum token age before entry (seconds) — avoid sniping bots
pub const MIN_TOKEN_AGE_SECS: u64 = 5;
