use std::sync::Arc;

use axum::{
    extract::State,
    response::{Html, IntoResponse},
    routing::get,
    Json, Router,
};
use dashmap::DashMap;
use solana_sdk::pubkey::Pubkey;
use tower_http::cors::CorsLayer;
use tracing::info;

use crate::monitor::telemetry::Telemetry;
use crate::monitor::types::TelemetrySnapshot;
use crate::state::types::{PositionState, TokenState};

/// Shared state for the dashboard.
#[derive(Clone)]
pub struct DashboardState {
    pub tokens: Arc<DashMap<Pubkey, TokenState>>,
    pub positions: Arc<DashMap<String, PositionState>>,
    pub telemetry: Arc<Telemetry>,
    pub paper_trade: bool,
}

/// Start the dashboard HTTP server.
pub async fn start(state: DashboardState, port: u16) -> anyhow::Result<()> {
    let app = Router::new()
        .route("/", get(index_handler))
        .route("/api/status", get(status_handler))
        .route("/api/positions", get(positions_handler))
        .route("/api/tokens", get(tokens_handler))
        .layer(CorsLayer::permissive())
        .with_state(state);

    let addr = format!("0.0.0.0:{}", port);
    info!(addr = %addr, "Dashboard server starting");

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}

async fn index_handler() -> impl IntoResponse {
    Html(include_str!("static/index.html"))
}

async fn status_handler(State(state): State<DashboardState>) -> Json<TelemetrySnapshot> {
    let active_positions = state
        .positions
        .iter()
        .filter(|p| {
            p.status != crate::state::types::PositionStatus::Closed
        })
        .count();

    let daily_pnl: i64 = state
        .positions
        .iter()
        .map(|p| p.unrealized_pnl_lamports())
        .sum();

    let snapshot = state.telemetry.snapshot(
        state.tokens.len(),
        active_positions,
        daily_pnl,
        daily_pnl, // total = daily for now
        false,
        state.paper_trade,
    );

    Json(snapshot)
}

async fn positions_handler(
    State(state): State<DashboardState>,
) -> Json<Vec<PositionState>> {
    let positions: Vec<PositionState> = state
        .positions
        .iter()
        .filter(|p| p.status != crate::state::types::PositionStatus::Closed)
        .map(|p| p.clone())
        .collect();

    Json(positions)
}

async fn tokens_handler(
    State(state): State<DashboardState>,
) -> Json<Vec<serde_json::Value>> {
    let tokens: Vec<serde_json::Value> = state
        .tokens
        .iter()
        .take(50) // Limit to prevent megabyte responses
        .map(|entry| {
            let t = entry.value();
            serde_json::json!({
                "mint": t.mint.to_string(),
                "symbol": t.symbol,
                "name": t.name,
                "lifecycle": t.lifecycle,
                "market_cap_lamports": t.market_cap_lamports(),
                "total_buys": t.total_buys,
                "total_sells": t.total_sells,
                "buy_sell_ratio": format!("{:.2}", t.buy_sell_ratio()),
                "age_secs": (chrono::Utc::now() - t.created_at).num_seconds(),
                "risk_passed": t.risk_passed,
            })
        })
        .collect();

    Json(tokens)
}
