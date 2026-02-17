// Dashboard API routes are defined in server.rs
// This module is reserved for additional API helpers and WebSocket upgrades.

/// Format lamports as SOL string for display.
pub fn format_sol(lamports: u64) -> String {
    format!("{:.4} SOL", lamports as f64 / 1_000_000_000.0)
}

/// Format lamports as SOL string with sign for P&L.
pub fn format_pnl(lamports: i64) -> String {
    let sol = lamports as f64 / 1_000_000_000.0;
    if sol >= 0.0 {
        format!("+{:.4} SOL", sol)
    } else {
        format!("{:.4} SOL", sol)
    }
}
