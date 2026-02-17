mod config;
mod constants;
mod error;
mod utils;
mod ingest;
mod state;
mod risk;
mod execution;
mod position;
mod signal;
mod monitor;
mod dashboard;
mod learning;

use std::sync::Arc;
use tokio::sync::mpsc;
use tracing::{error, info, warn};
use yellowstone_grpc_proto::prelude::SubscribeUpdate;

use config::Config;
use dashboard::server::DashboardState;
use execution::order_manager::OrderManager;
use ingest::event_normalizer::EventNormalizer;
use ingest::event_parser::EventParser;
use ingest::grpc_client::GrpcIngestClient;
use ingest::types::PumpEvent;
use learning::adaptive_scorer::AdaptiveScorer;
use learning::exit_optimizer::ExitOptimizer;
use learning::outcome_tracker::OutcomeTracker;
use learning::thompson::ThompsonDecider;
use monitor::telemetry::Telemetry;
use position::circuit_breaker::CircuitBreaker;
use position::exit_executor::ExitExecutor;
use position::manager::PositionManager;
use state::token_store::TokenStore;
use state::position_store::PositionStore;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // ── Initialize ────────────────────────────────────
    dotenvy::dotenv().ok();

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "microbuyer=info".into()),
        )
        .with_target(false)
        .with_thread_ids(true)
        .init();

    let config = Config::from_env()?;

    info!("╔══════════════════════════════════════════╗");
    info!("║        MICROBUYER v{}          ║", env!("CARGO_PKG_VERSION"));
    info!("╠══════════════════════════════════════════╣");
    if config.paper_trade {
        warn!("║    MODE: PAPER TRADE (no real orders)    ║");
    } else {
        info!("║    MODE: LIVE TRADING                    ║");
    }
    info!("║    Position: {} SOL                    ║", config.position_size_sol);
    info!("║    Max Loss:  {} SOL/day               ║", config.max_daily_loss_sol);
    info!("║    Max Pos:   {}                        ║", config.max_positions);
    info!("║    Jito Tip:  {} lamports              ║", config.jito_tip_lamports);
    info!("╚══════════════════════════════════════════╝");

    // ── Shared State ──────────────────────────────────
    let token_store = Arc::new(TokenStore::new());
    let position_store = Arc::new(PositionStore::new());
    let telemetry = Telemetry::new();
    let normalizer = Arc::new(EventNormalizer::new(100_000));
    let circuit_breaker = Arc::new(CircuitBreaker::new(&config));

    // ── Learning Engine ───────────────────────────────
    let data_dir = std::path::PathBuf::from("data");
    std::fs::create_dir_all(&data_dir).ok();

    let adaptive_scorer = Arc::new(AdaptiveScorer::new());
    let thompson = Arc::new(ThompsonDecider::new());
    let exit_optimizer = Arc::new(ExitOptimizer::new());

    let outcome_tracker = Arc::new(OutcomeTracker::new(
        Arc::clone(&adaptive_scorer),
        Arc::clone(&thompson),
        Arc::clone(&exit_optimizer),
        data_dir,
    ));

    // Replay historical outcomes to warm the model
    match outcome_tracker.load_and_replay() {
        Ok(count) if count > 0 => {
            info!(
                count,
                warm = adaptive_scorer.is_warm(),
                "Loaded historical trades for learning"
            );
        }
        Ok(_) => info!("No historical trades — starting cold"),
        Err(e) => warn!(error = %e, "Failed to load historical trades"),
    }

    // ── Position Manager (with dynamic exit params) ───
    let mut position_manager = PositionManager::new(&config);
    position_manager.set_exit_optimizer(Arc::clone(&exit_optimizer));

    // ── Order Manager (with outcome tracking) ─────────
    let mut order_mgr = OrderManager::new(
        &config,
        Arc::clone(&token_store),
        Arc::clone(&position_store),
        Arc::clone(&telemetry),
        Arc::clone(&circuit_breaker),
    )?;
    order_mgr.set_outcome_tracker(Arc::clone(&outcome_tracker));
    let order_manager = Arc::new(order_mgr);

    // ── Dashboard ─────────────────────────────────────
    let dashboard_state = DashboardState {
        tokens: token_store.inner(),
        positions: position_store.positions_inner(),
        telemetry: Arc::clone(&telemetry),
        paper_trade: config.paper_trade,
    };
    let dashboard_port = config.dashboard_port;
    tokio::spawn(async move {
        if let Err(e) = dashboard::server::start(dashboard_state, dashboard_port).await {
            error!(error = %e, "Dashboard server failed");
        }
    });

    // ── gRPC Ingest ───────────────────────────────────
    let (event_tx, mut event_rx) = mpsc::channel::<SubscribeUpdate>(10_000);
    let grpc_client = GrpcIngestClient::new(&config, event_tx);

    tokio::spawn(async move {
        if let Err(e) = grpc_client.run().await {
            error!(error = %e, "gRPC ingest failed");
        }
    });

    // ── Position Exit Loop (every 2s) ─────────────────
    let exit_order_mgr = Arc::clone(&order_manager);
    let exit_pos_store = Arc::clone(&position_store);
    let exit_tok_store = Arc::clone(&token_store);
    let exit_pos_mgr = position_manager.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(2));
        loop {
            interval.tick().await;
            ExitExecutor::tick(
                &exit_order_mgr,
                &exit_pos_mgr,
                &exit_pos_store,
                &exit_tok_store,
            ).await;
        }
    });

    // ── Stale Token Eviction (every 60s) ──────────────
    let evict_tok_store = Arc::clone(&token_store);
    let evict_pos_store = Arc::clone(&position_store);
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            interval.tick().await;
            let held = evict_pos_store.active_mints();
            evict_tok_store.evict_stale(3600, &held);
        }
    });

    // ── Model State Persistence (every 5 min) ─────────
    let persist_tracker = Arc::clone(&outcome_tracker);
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(300));
        loop {
            interval.tick().await;
            if let Err(e) = persist_tracker.save_model_state() {
                error!(error = %e, "Failed to save model state");
            }
        }
    });

    // ── Graceful Shutdown Handler ──────────────────────
    let shutdown_tracker = Arc::clone(&outcome_tracker);
    tokio::spawn(async move {
        tokio::signal::ctrl_c().await.ok();
        info!("🛑 Shutdown signal received — saving model state...");
        if let Err(e) = shutdown_tracker.save_model_state() {
            error!(error = %e, "Failed to save model state on shutdown");
        }
        info!("Model state saved. Goodbye!");
        std::process::exit(0);
    });

    // ── Main Event Loop ───────────────────────────────
    info!("Event loop starting — streaming from gRPC...");

    while let Some(update) = event_rx.recv().await {
        let events = EventParser::parse(&update);

        for event in events {
            let Some(event) = normalizer.normalize(event).await else {
                continue;
            };

            telemetry.inc_events();

            // Route event to state store
            match &event {
                PumpEvent::TokenCreated(e) => {
                    token_store.handle_token_created(e);
                }
                PumpEvent::BondingCurveTrade(e) | PumpEvent::PumpSwapTrade(e) => {
                    token_store.handle_trade(e);
                }
                PumpEvent::MigrationStarted(e) => {
                    token_store.handle_migration(e);
                }
                PumpEvent::PoolCreated(e) => {
                    token_store.handle_pool_created(e);
                }
            }

            // ── Signal Evaluation → Buy Execution ─────────
            match &event {
                PumpEvent::TokenCreated(e) => {
                    if let Some(state) = token_store.get(&e.mint) {
                        if let Some(sig) = signal::engine::SignalEngine::evaluate(
                            &state,
                            Some(&adaptive_scorer),
                            Some(&thompson),
                        ) {
                            telemetry.inc_signals();
                            let om = Arc::clone(&order_manager);
                            let sig_clone = sig.clone();
                            tokio::spawn(async move {
                                if let Err(e) = om.execute_buy(sig_clone).await {
                                    error!(error = %e, "Order execution failed");
                                }
                            });
                        }
                    }
                }
                PumpEvent::BondingCurveTrade(e) => {
                    if let Some(state) = token_store.get(&e.mint) {
                        if !state.risk_checked {
                            if let Some(sig) = signal::engine::SignalEngine::evaluate(
                                &state,
                                Some(&adaptive_scorer),
                                Some(&thompson),
                            ) {
                                telemetry.inc_signals();
                                let om = Arc::clone(&order_manager);
                                let sig_clone = sig.clone();
                                tokio::spawn(async move {
                                    if let Err(e) = om.execute_buy(sig_clone).await {
                                        error!(error = %e, "Order execution failed");
                                    }
                                });
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    warn!("Event channel closed, shutting down");
    Ok(())
}
