use thiserror::Error;

/// Top-level error type for the microbuyer bot.
#[derive(Error, Debug)]
pub enum MicroBuyerError {
    // ── Ingest Errors ─────────────────────────────────
    #[error("gRPC connection failed: {0}")]
    GrpcConnection(String),

    #[error("gRPC stream disconnected: {0}")]
    GrpcDisconnect(String),

    #[error("Failed to parse event: {0}")]
    EventParse(String),

    // ── Risk Gate Errors ──────────────────────────────
    #[error("Token rejected by risk gate: {reason}")]
    RiskRejection { reason: String },

    #[error("Token inspection failed: {0}")]
    TokenInspection(String),

    // ── Execution Errors ──────────────────────────────
    #[error("Transaction build failed: {0}")]
    TxBuild(String),

    #[error("Transaction simulation failed: {0}")]
    TxSimulation(String),

    #[error("Transaction send failed: {0}")]
    TxSend(String),

    #[error("Transaction not confirmed within timeout")]
    TxTimeout,

    #[error("Blockhash expired, retry needed")]
    BlockhashExpired,

    #[error("Slippage exceeded bounds")]
    SlippageExceeded,

    // ── Position Errors ───────────────────────────────
    #[error("Circuit breaker triggered: {reason}")]
    CircuitBreaker { reason: String },

    #[error("Max positions reached ({max})")]
    MaxPositions { max: usize },

    // ── General ───────────────────────────────────────
    #[error("Configuration error: {0}")]
    Config(String),

    #[error("RPC error: {0}")]
    Rpc(String),

    #[error(transparent)]
    Solana(#[from] solana_sdk::signer::SignerError),

    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

pub type Result<T> = std::result::Result<T, MicroBuyerError>;
