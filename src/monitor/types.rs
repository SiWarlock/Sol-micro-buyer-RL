use serde::{Deserialize, Serialize};

/// Telemetry snapshot for the dashboard.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TelemetrySnapshot {
    pub uptime_secs: u64,
    pub tokens_tracked: usize,
    pub events_processed: u64,
    pub signals_generated: u64,
    pub trades_executed: u64,
    pub trades_landed: u64,
    pub active_positions: usize,
    pub daily_pnl_lamports: i64,
    pub total_pnl_lamports: i64,
    pub avg_latency_ms: f64,
    pub p95_latency_ms: f64,
    pub landing_rate_pct: f64,
    pub circuit_breaker_tripped: bool,
    pub paper_trade: bool,
}

/// A completed trade record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradeRecord {
    pub id: String,
    pub timestamp: String,
    pub mint: String,
    pub symbol: String,
    pub side: String,
    pub sol_amount: u64,
    pub token_amount: u64,
    pub price_lamports: u64,
    pub fees_lamports: u64,
    pub pnl_lamports: Option<i64>,
    pub slot: u64,
    pub signature: String,
    pub latency_ms: u64,
    pub paper: bool,
}
