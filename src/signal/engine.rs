use tracing::{debug, info};

use crate::learning::adaptive_scorer::AdaptiveScorer;
use crate::learning::thompson::ThompsonDecider;
use crate::state::types::TokenState;
use super::features::FeatureBuilder;
use super::scorer::Scorer;
use super::types::*;

/// Signal engine: evaluates tokens and generates buy signals.
/// Uses the adaptive scorer when warm, falls back to rule-based scorer.
pub struct SignalEngine;

impl SignalEngine {
    /// Evaluate a token and return a signal if it meets criteria.
    ///
    /// When the adaptive scorer has enough training data (>= 30 samples),
    /// it replaces the rule-based scorer. Thompson Sampling provides
    /// explore/exploit decisions on top.
    pub fn evaluate(
        state: &TokenState,
        scorer: Option<&AdaptiveScorer>,
        thompson: Option<&ThompsonDecider>,
    ) -> Option<Signal> {
        let features = FeatureBuilder::compute(state);

        // Score: adaptive model if warm, else rule-based
        let (score, confidence, reason) = match scorer {
            Some(adaptive) if adaptive.is_warm() => {
                let s = adaptive.score(&features);
                let reason = format!("ML score: {:.2} ({} samples)", s, adaptive.sample_count());
                (s, 0.8, reason) // ML model is more confident when warm
            }
            _ => Scorer::score(&features),
        };

        // Decision: Thompson Sampling if available, else threshold-based
        let should_buy = match thompson {
            Some(t) => t.should_buy(score, 0.3), // 0.3 = absolute minimum threshold
            None => Scorer::decide(score, confidence) == SignalDecision::Buy,
        };

        if should_buy {
            info!(
                mint = %state.mint,
                symbol = %state.symbol,
                score = format!("{:.2}", score),
                confidence = format!("{:.2}", confidence),
                reason = %reason,
                "BUY signal generated"
            );
            Some(Signal {
                mint: state.mint,
                symbol: state.symbol.clone(),
                score,
                confidence,
                features,
                reason,
            })
        } else {
            debug!(
                mint = %state.mint,
                score = format!("{:.2}", score),
                "Token skipped"
            );
            None
        }
    }
}
