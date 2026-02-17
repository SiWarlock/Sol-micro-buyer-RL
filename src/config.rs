use anyhow::{Context, Result};
use solana_sdk::signature::Keypair;

/// Typed configuration loaded from environment variables.
#[derive(Debug, Clone)]
pub struct Config {
    // RPC
    pub rpc_endpoint: String,
    pub grpc_endpoint: String,
    pub grpc_token: String,

    // Jito
    pub jito_block_engine_url: String,
    pub jito_tip_lamports: u64,

    // Wallet (stored as bytes, Keypair reconstructed on demand)
    pub wallet_keypair_bytes: Vec<u8>,

    // Trading
    pub position_size_sol: f64,
    pub max_daily_loss_sol: f64,
    pub max_positions: usize,
    pub max_hold_time_secs: u64,
    pub scalp_target_bps: u64,
    pub moonbag_trigger_bps: u64,
    pub moonbag_sell_pct: u64,
    pub slippage_bps: u64,

    // Mode
    pub paper_trade: bool,
    pub dashboard_port: u16,
}

impl Config {
    /// Load configuration from environment variables.
    /// Call `dotenvy::dotenv().ok()` before this.
    pub fn from_env() -> Result<Self> {
        Ok(Self {
            rpc_endpoint: env_var("RPC_ENDPOINT")?,
            grpc_endpoint: env_var("GRPC_ENDPOINT")?,
            grpc_token: env_var("GRPC_TOKEN")?,
            jito_block_engine_url: env_var_or(
                "JITO_BLOCK_ENGINE_URL",
                "https://mainnet.block-engine.jito.wtf",
            ),
            jito_tip_lamports: env_var_parse("JITO_TIP_LAMPORTS", 10_000)?,
            wallet_keypair_bytes: {
                let key_str = env_var("WALLET_PRIVATE_KEY")?;
                bs58::decode(&key_str)
                    .into_vec()
                    .context("Invalid base58 in WALLET_PRIVATE_KEY")?
            },
            position_size_sol: env_var_parse("POSITION_SIZE_SOL", 0.15)?,
            max_daily_loss_sol: env_var_parse("MAX_DAILY_LOSS_SOL", 1.0)?,
            max_positions: env_var_parse("MAX_POSITIONS", 10)?,
            max_hold_time_secs: env_var_parse("MAX_HOLD_TIME_SECS", 1800)?,
            scalp_target_bps: env_var_parse("SCALP_TARGET_BPS", 1000)?,
            moonbag_trigger_bps: env_var_parse("MOONBAG_TRIGGER_BPS", 10000)?,
            moonbag_sell_pct: env_var_parse("MOONBAG_SELL_PCT", 50)?,
            slippage_bps: env_var_parse("SLIPPAGE_BPS", 500)?,
            paper_trade: env_var_parse("PAPER_TRADE", true)?,
            dashboard_port: env_var_parse("DASHBOARD_PORT", 3000)?,
        })
    }

    /// Reconstruct the wallet Keypair from stored bytes.
    pub fn wallet_keypair(&self) -> Result<Keypair> {
        Keypair::from_bytes(&self.wallet_keypair_bytes)
            .map_err(|e| anyhow::anyhow!("Invalid wallet keypair: {}", e))
    }

    /// Position size in lamports.
    pub fn position_size_lamports(&self) -> u64 {
        (self.position_size_sol * 1_000_000_000.0) as u64
    }

    /// Max daily loss in lamports.
    pub fn max_daily_loss_lamports(&self) -> u64 {
        (self.max_daily_loss_sol * 1_000_000_000.0) as u64
    }
}

fn env_var(key: &str) -> Result<String> {
    std::env::var(key).with_context(|| format!("Missing environment variable: {key}"))
}

fn env_var_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

fn env_var_parse<T: std::str::FromStr>(key: &str, default: T) -> Result<T>
where
    T::Err: std::fmt::Display,
{
    match std::env::var(key) {
        Ok(val) => val
            .parse::<T>()
            .map_err(|e| anyhow::anyhow!("Invalid value for {key}: {e}")),
        Err(_) => Ok(default),
    }
}
