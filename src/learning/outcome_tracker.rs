use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tracing::{debug, error, info};

use crate::signal::types::TokenFeatures;
use super::adaptive_scorer::AdaptiveScorer;
use super::exit_optimizer::{ExitOptimizer, ExitOutcome};
use super::thompson::ThompsonDecider;

/// A completed trade outcome for learning.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradeOutcome {
    pub mint: String,
    pub symbol: String,
    pub features: TokenFeatures,
    pub score: f64,
    pub pnl_lamports: i64,
    pub pnl_bps: i64,
    pub hold_secs: u64,
    pub max_unrealized_pnl_bps: i64,
    pub max_drawdown_bps: i64,
    pub profitable: bool,
    pub timestamp: i64,
}

/// Bridges trade outcomes to all learning layers.
pub struct OutcomeTracker {
    scorer: Arc<AdaptiveScorer>,
    thompson: Arc<ThompsonDecider>,
    exit_optimizer: Arc<ExitOptimizer>,
    persist_path: PathBuf,
}

impl OutcomeTracker {
    pub fn new(
        scorer: Arc<AdaptiveScorer>,
        thompson: Arc<ThompsonDecider>,
        exit_optimizer: Arc<ExitOptimizer>,
        persist_path: PathBuf,
    ) -> Self {
        Self {
            scorer,
            thompson,
            exit_optimizer,
            persist_path,
        }
    }

    /// Record a trade outcome and update all learning layers.
    ///
    /// **BACKGROUND** — call via `tokio::spawn` after position close.
    pub fn record(&self, outcome: TradeOutcome) {
        let now = Utc::now().timestamp();
        let age_hours = (now - outcome.timestamp).max(0) as f64 / 3600.0;

        // 1. Update adaptive scorer
        self.scorer.update(&outcome.features, outcome.profitable, age_hours);

        // 2. Update Thompson Sampling
        self.thompson.update(outcome.score, outcome.profitable);

        // 3. Update exit optimizer
        self.exit_optimizer.record_and_optimize(ExitOutcome {
            pnl_bps: outcome.pnl_bps,
            max_unrealized_pnl_bps: outcome.max_unrealized_pnl_bps,
            max_drawdown_bps: outcome.max_drawdown_bps,
            hold_secs: outcome.hold_secs,
            profitable: outcome.profitable,
            timestamp: outcome.timestamp,
        });

        info!(
            mint = %outcome.mint,
            pnl_bps = outcome.pnl_bps,
            profitable = outcome.profitable,
            model_samples = self.scorer.sample_count(),
            "Learning updated from trade outcome"
        );

        // 4. Persist to disk
        if let Err(e) = self.append_outcome(&outcome) {
            error!(error = %e, "Failed to persist trade outcome");
        }
    }

    /// Persist outcome to JSONL file.
    fn append_outcome(&self, outcome: &TradeOutcome) -> Result<()> {
        let path = self.persist_path.join("trade_outcomes.jsonl");
        let line = serde_json::to_string(outcome)?;
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        writeln!(file, "{}", line)?;
        Ok(())
    }

    /// Load historical outcomes and replay them to warm up the model.
    pub fn load_and_replay(&self) -> Result<usize> {
        let path = self.persist_path.join("trade_outcomes.jsonl");
        if !path.exists() {
            debug!("No historical outcomes to replay");
            return Ok(0);
        }

        let content = std::fs::read_to_string(&path)?;
        let mut count = 0;

        for line in content.lines() {
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<TradeOutcome>(line) {
                Ok(outcome) => {
                    let now = Utc::now().timestamp();
                    let age_hours = (now - outcome.timestamp).max(0) as f64 / 3600.0;
                    self.scorer.update(&outcome.features, outcome.profitable, age_hours);
                    self.thompson.update(outcome.score, outcome.profitable);
                    count += 1;
                }
                Err(e) => {
                    debug!(error = %e, "Skipping malformed outcome line");
                }
            }
        }

        info!(
            count,
            model_samples = self.scorer.sample_count(),
            "Replayed historical outcomes"
        );
        Ok(count)
    }

    /// Save model state for persistence across restarts.
    pub fn save_model_state(&self) -> Result<()> {
        let path = self.persist_path.join("model_state.json");

        let state = ModelState {
            scorer_params: self.scorer.params_snapshot(),
            thompson_params: self.thompson.params_snapshot(),
            exit_params: self.exit_optimizer.params_snapshot(),
            exit_outcomes: self.exit_optimizer.outcomes_snapshot(),
        };

        let json = serde_json::to_string_pretty(&state)?;
        std::fs::write(&path, json)?;

        debug!("Model state saved");
        Ok(())
    }
}

/// Serializable model state for persistence.
#[derive(Serialize, Deserialize)]
struct ModelState {
    scorer_params: super::adaptive_scorer::ModelParams,
    thompson_params: [super::thompson::BetaParams; 5],
    exit_params: super::exit_optimizer::ExitParams,
    exit_outcomes: Vec<ExitOutcome>,
}
