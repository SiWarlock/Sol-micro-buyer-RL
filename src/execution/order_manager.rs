use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::Utc;
use solana_client::rpc_client::RpcClient;
use solana_sdk::signature::Keypair;
use tracing::{error, info, warn};

use crate::config::Config;
use crate::learning::outcome_tracker::{OutcomeTracker, TradeOutcome};
use crate::monitor::telemetry::Telemetry;
use crate::position::circuit_breaker::CircuitBreaker;
use crate::risk::risk_gate::RiskGate;
use crate::signal::types::{Signal, TokenFeatures};
use crate::state::position_store::PositionStore;
use crate::state::token_store::TokenStore;
use crate::state::types::{PositionState, PositionStatus, PositionVenue};
use super::confirmer::Confirmer;
use super::fee_manager::FeeManager;
use super::tx_builder::TxBuilder;
use super::tx_sender::TxSender;

const CONFIRM_TIMEOUT: Duration = Duration::from_secs(30);

/// Central coordinator: signal → risk → execute → position → learning
pub struct OrderManager {
    rpc: Arc<RpcClient>,
    payer: Arc<Keypair>,
    config: Config,
    token_store: Arc<TokenStore>,
    position_store: Arc<PositionStore>,
    telemetry: Arc<Telemetry>,
    circuit_breaker: Arc<CircuitBreaker>,
    outcome_tracker: Option<Arc<OutcomeTracker>>,
    fee_manager: FeeManager,
    tx_sender: TxSender,
}

impl OrderManager {
    pub fn new(
        config: &Config,
        token_store: Arc<TokenStore>,
        position_store: Arc<PositionStore>,
        telemetry: Arc<Telemetry>,
        circuit_breaker: Arc<CircuitBreaker>,
    ) -> Result<Self> {
        let rpc = Arc::new(RpcClient::new(config.rpc_endpoint.clone()));
        let payer = Arc::new(config.wallet_keypair()?);
        let fee_manager = FeeManager::new(50);
        let tx_sender = TxSender::new(config);

        Ok(Self {
            rpc,
            payer,
            config: config.clone(),
            token_store,
            position_store,
            telemetry,
            circuit_breaker,
            outcome_tracker: None,
            fee_manager,
            tx_sender,
        })
    }

    /// Set the outcome tracker for learning integration.
    pub fn set_outcome_tracker(&mut self, tracker: Arc<OutcomeTracker>) {
        self.outcome_tracker = Some(tracker);
    }

    /// Execute a buy based on a signal. Full pipeline:
    /// circuit breaker → risk gate → build tx → send → confirm → open position
    pub async fn execute_buy(&self, signal: Signal) -> Result<()> {
        let start = Instant::now();

        // ── 1. Circuit Breaker ─────────────────────────────────
        if !self.circuit_breaker.check(&self.position_store) {
            warn!(mint = %signal.mint, "Circuit breaker tripped — skipping buy");
            return Ok(());
        }

        // Already holding this token?
        let active_mints = self.position_store.active_mints();
        if active_mints.contains(&signal.mint) {
            info!(mint = %signal.mint, "Already holding position — skip");
            return Ok(());
        }

        // ── 2. Risk Gate ───────────────────────────────────────
        let token_state = match self.token_store.get(&signal.mint) {
            Some(s) => s,
            None => {
                warn!(mint = %signal.mint, "Token not in store — skip");
                return Ok(());
            }
        };

        let risk = RiskGate::evaluate(&self.rpc, &signal.mint, &token_state);
        if !risk.passed {
            info!(
                mint = %signal.mint,
                reasons = ?risk.reasons,
                "Risk gate REJECTED"
            );
            self.token_store.update_risk(&signal.mint, false, risk.reasons.clone());
            return Ok(());
        }
        self.token_store.update_risk(&signal.mint, true, vec![]);

        // ── 3. Paper Trade Mode ────────────────────────────────
        let entry_price = token_state.current_price_lamports();
        let sol_lamports = self.config.position_size_lamports();

        if self.config.paper_trade {
            let tokens = if entry_price > 0 {
                (sol_lamports as u128 * 1_000_000u128 / entry_price as u128) as u64
            } else { 0 };

            let position = PositionState {
                id: format!("paper-{}", signal.mint),
                mint: signal.mint,
                symbol: signal.symbol.clone(),
                venue: PositionVenue::BondingCurve,
                entry_slot: 0,
                entry_time: Utc::now(),
                entry_price_lamports: entry_price,
                entry_sol_spent: sol_lamports,
                tokens_held: tokens,
                current_price_lamports: entry_price,
                status: PositionStatus::Active,
                partial_sells: 0,
                sol_recovered: 0,
            };

            let elapsed = start.elapsed().as_millis() as u64;
            info!(
                mint = %signal.mint,
                symbol = %signal.symbol,
                score = format!("{:.2}", signal.score),
                price = entry_price,
                sol = self.config.position_size_sol,
                elapsed_ms = elapsed,
                "📄 PAPER BUY executed"
            );

            self.position_store.open(position);
            self.telemetry.inc_trades();
            self.telemetry.record_latency(elapsed);
            return Ok(());
        }

        // ── 4. Build & Send Real Transaction ───────────────────
        let bonding_curve = match token_state.bonding_curve {
            Some(bc) => bc,
            None => {
                error!(mint = %signal.mint, "No bonding curve address");
                return Ok(());
            }
        };

        let priority_fee = self.fee_manager.recommend_fee();

        let tx = TxBuilder::build_curve_buy(
            &self.rpc,
            &self.payer,
            &signal.mint,
            &bonding_curve,
            sol_lamports,
            self.config.slippage_bps,
            priority_fee,
        )?;

        info!(
            mint = %signal.mint,
            symbol = %signal.symbol,
            sol = self.config.position_size_sol,
            priority_fee,
            "🔥 Sending LIVE BUY"
        );

        match self.tx_sender.send(&tx, &self.payer).await {
            Ok((sig, path)) => {
                let elapsed = start.elapsed().as_millis() as u64;
                info!(
                    mint = %signal.mint,
                    signature = %sig,
                    path = ?path,
                    elapsed_ms = elapsed,
                    "✅ Buy transaction sent"
                );

                let tokens = if entry_price > 0 {
                    (sol_lamports as u128 * 1_000_000u128 / entry_price as u128) as u64
                } else { 0 };

                let position = PositionState {
                    id: sig.to_string(),
                    mint: signal.mint,
                    symbol: signal.symbol.clone(),
                    venue: PositionVenue::BondingCurve,
                    entry_slot: 0,
                    entry_time: Utc::now(),
                    entry_price_lamports: entry_price,
                    entry_sol_spent: sol_lamports,
                    tokens_held: tokens,
                    current_price_lamports: entry_price,
                    status: PositionStatus::Active,
                    partial_sells: 0,
                    sol_recovered: 0,
                };

                self.position_store.open(position);
                self.telemetry.inc_trades();
                self.telemetry.record_latency(elapsed);

                // ── 5. Background Confirmation ─────────────────
                let rpc_clone = Arc::clone(&self.rpc);
                let _fee_mgr_ref = &self.fee_manager;
                tokio::spawn(async move {
                    match Confirmer::wait_for_confirmation(
                        &rpc_clone, &sig, CONFIRM_TIMEOUT
                    ).await {
                        Ok(result) if result.confirmed => {
                            info!(sig = %sig, slot = result.slot, "✅ Tx confirmed on-chain");
                        }
                        Ok(result) => {
                            warn!(sig = %sig, err = ?result.err, "⚠️ Tx not confirmed");
                        }
                        Err(e) => {
                            error!(sig = %sig, error = %e, "Confirmation check failed");
                        }
                    }
                });
            }
            Err(e) => {
                error!(mint = %signal.mint, error = %e, "❌ Buy transaction failed");
            }
        }

        Ok(())
    }

    /// Execute a sell for a given position.
    /// Returns (sold, pnl_lamports) — sold=true if tx was sent.
    pub async fn execute_sell(
        &self,
        position: &PositionState,
        features: Option<&TokenFeatures>,
    ) -> Result<bool> {
        let start = Instant::now();
        let pnl = position.unrealized_pnl_lamports();

        if self.config.paper_trade {
            let elapsed = start.elapsed().as_millis() as u64;

            info!(
                id = %position.id,
                mint = %position.mint,
                symbol = %position.symbol,
                pnl_lamports = pnl,
                "📄 PAPER SELL executed"
            );

            self.position_store.close(&position.id, pnl);
            self.telemetry.inc_trades();
            self.telemetry.record_latency(elapsed);

            // Feed the learning engine
            self.record_outcome(position, features);

            return Ok(true);
        }

        // Real sell
        let bonding_curve = match self.token_store.get(&position.mint)
            .and_then(|s| s.bonding_curve) {
            Some(bc) => bc,
            None => {
                error!(mint = %position.mint, "No bonding curve for sell");
                return Ok(false);
            }
        };

        let priority_fee = self.fee_manager.recommend_fee();

        let tx = TxBuilder::build_curve_sell(
            &self.rpc,
            &self.payer,
            &position.mint,
            &bonding_curve,
            position.tokens_held,
            self.config.slippage_bps,
            priority_fee,
        )?;

        match self.tx_sender.send(&tx, &self.payer).await {
            Ok((sig, _path)) => {
                let elapsed = start.elapsed().as_millis() as u64;
                info!(
                    id = %position.id,
                    signature = %sig,
                    elapsed_ms = elapsed,
                    "✅ Sell transaction sent"
                );

                self.position_store.close(&position.id, pnl);
                self.telemetry.inc_trades();
                self.telemetry.inc_landed();
                self.telemetry.record_latency(elapsed);

                // Feed the learning engine
                self.record_outcome(position, features);

                // Background confirmation
                let rpc_clone = Arc::clone(&self.rpc);
                tokio::spawn(async move {
                    match Confirmer::wait_for_confirmation(
                        &rpc_clone, &sig, CONFIRM_TIMEOUT
                    ).await {
                        Ok(result) if result.confirmed => {
                            info!(sig = %sig, "✅ Sell confirmed");
                        }
                        Ok(_) | Err(_) => {
                            warn!(sig = %sig, "⚠️ Sell confirmation uncertain");
                        }
                    }
                });

                Ok(true)
            }
            Err(e) => {
                error!(id = %position.id, error = %e, "❌ Sell transaction failed");
                Ok(false)
            }
        }
    }

    /// Feed a trade outcome to the learning engine.
    fn record_outcome(&self, position: &PositionState, features: Option<&TokenFeatures>) {
        let Some(tracker) = &self.outcome_tracker else { return };

        let features = features.cloned().unwrap_or_default();
        let pnl = position.unrealized_pnl_lamports();
        let hold_secs = position.hold_time_secs().max(0) as u64;
        let pnl_bps = position.unrealized_pnl_bps();

        let outcome = TradeOutcome {
            mint: position.mint.to_string(),
            symbol: position.symbol.clone(),
            features,
            score: 0.0, // Will be set by caller if available
            pnl_lamports: pnl,
            pnl_bps,
            hold_secs,
            max_unrealized_pnl_bps: pnl_bps, // Simplified — ideally tracked throughout
            max_drawdown_bps: pnl_bps.min(0),
            profitable: pnl > 0,
            timestamp: Utc::now().timestamp(),
        };

        tracker.record(outcome);
    }
}
