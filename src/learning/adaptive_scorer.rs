use std::sync::RwLock;

use serde::{Deserialize, Serialize};
use tracing::debug;

use crate::signal::types::TokenFeatures;
use crate::constants::LAMPORTS_PER_SOL;

/// Number of features in the model.
const NUM_FEATURES: usize = 7;
/// Total parameters: features + bias.
const NUM_PARAMS: usize = NUM_FEATURES + 1;
/// Default learning rate for SGD.
const DEFAULT_LR: f64 = 0.05;
/// Minimum samples before the model is used (cold start threshold).
const MIN_SAMPLES: usize = 30;
/// Exponential decay rate per hour.
const DECAY_RATE_PER_HOUR: f64 = 0.01;

/// Adaptive scorer using online logistic regression.
///
/// Hot path: `score()` = one dot product through `RwLock::read()` (~20ns).
/// Learning: `update()` = one SGD step through `RwLock::write()` (async, off hot path).
pub struct AdaptiveScorer {
    params: RwLock<ModelParams>,
}

/// Persisted model state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelParams {
    /// Weight vector [w0..w6, bias].
    pub weights: [f64; NUM_PARAMS],
    /// Number of training samples seen.
    pub samples: usize,
    /// Learning rate (decays over time).
    pub learning_rate: f64,
}

impl Default for ModelParams {
    fn default() -> Self {
        // Warm-start from the rule-based scorer's implicit weights.
        // Feature order: buy_sell_ratio, recent_buys, volume_sol, price_change_bps,
        //                market_cap, age_secs, unique_buyers, bias
        Self {
            weights: [
                0.30,   // buy_sell_ratio (strong positive signal)
                0.05,   // recent_buys (moderate)
                0.15,   // volume_sol (moderate)
                0.05,   // price_change_bps (weak, often noisy)
                0.10,   // market_cap (sweet spot matters)
                -0.05,  // age_secs (negative — older = worse)
                0.20,   // unique_buyers (strong social proof)
                -0.50,  // bias (start conservative)
            ],
            samples: 0,
            learning_rate: DEFAULT_LR,
        }
    }
}

impl AdaptiveScorer {
    /// Create a new scorer with default (warm-started) weights.
    pub fn new() -> Self {
        Self {
            params: RwLock::new(ModelParams::default()),
        }
    }

    /// Load from persisted weights if available.
    pub fn from_params(params: ModelParams) -> Self {
        Self {
            params: RwLock::new(params),
        }
    }

    /// Score a token. Returns probability of profitable trade (0.0 - 1.0).
    ///
    /// **HOT PATH** — single dot product through RwLock::read().
    pub fn score(&self, features: &TokenFeatures) -> f64 {
        let x = Self::normalize(features);
        let params = self.params.read().unwrap();
        sigmoid(dot(&params.weights, &x))
    }

    /// Check if the model has enough training data to be trusted.
    pub fn is_warm(&self) -> bool {
        self.params.read().unwrap().samples >= MIN_SAMPLES
    }

    /// Number of training samples seen.
    pub fn sample_count(&self) -> usize {
        self.params.read().unwrap().samples
    }

    /// Get a snapshot of current weights for persistence.
    pub fn params_snapshot(&self) -> ModelParams {
        self.params.read().unwrap().clone()
    }

    /// Update the model with a trade outcome.
    ///
    /// **BACKGROUND** — called async after trade close.
    ///
    /// - `features`: the token features at time of signal
    /// - `profitable`: whether the trade was profitable
    /// - `age_hours`: how old this outcome is (for decay)
    pub fn update(&self, features: &TokenFeatures, profitable: bool, age_hours: f64) {
        let x = Self::normalize(features);
        let target = if profitable { 1.0 } else { 0.0 };

        let mut params = self.params.write().unwrap();

        // Predict with current weights
        let predicted = sigmoid(dot(&params.weights, &x));
        let error = target - predicted;

        // Exponential decay — recent outcomes matter more
        let decay = (-age_hours * DECAY_RATE_PER_HOUR).exp();

        // SGD update: w += lr * error * x * decay
        let effective_lr = params.learning_rate * decay;
        for i in 0..NUM_PARAMS {
            params.weights[i] += effective_lr * error * x[i];
        }

        params.samples += 1;

        // Decay learning rate slowly (but never below 0.001)
        params.learning_rate = (DEFAULT_LR / (1.0 + params.samples as f64 * 0.001)).max(0.001);

        debug!(
            samples = params.samples,
            error = format!("{:.4}", error),
            lr = format!("{:.4}", params.learning_rate),
            "Model updated"
        );
    }

    /// Normalize features into the model input vector.
    /// Returns [f0..f6, 1.0] where 1.0 is the bias term.
    fn normalize(f: &TokenFeatures) -> [f64; NUM_PARAMS] {
        [
            // buy_sell_ratio: clamp to [0, 5] and normalize
            (f.buy_sell_ratio.min(5.0)) / 5.0,
            // recent_buys: log scale, capped
            (f.recent_buys as f64 + 1.0).ln() / 5.0,
            // volume in SOL (log scale)
            (f.recent_volume_sol as f64 / LAMPORTS_PER_SOL as f64 + 1.0).ln() / 5.0,
            // price change: normalize BPS to [-1, 1]
            (f.price_change_bps as f64 / 10000.0).clamp(-1.0, 1.0),
            // market cap: log SOL
            (f.market_cap_lamports as f64 / LAMPORTS_PER_SOL as f64 + 1.0).ln() / 10.0,
            // age: inverse (fresher = higher), capped at 600s
            1.0 - (f.age_secs as f64 / 600.0).min(1.0),
            // unique buyers: log scale
            (f.unique_buyers as f64 + 1.0).ln() / 4.0,
            // bias term
            1.0,
        ]
    }
}

impl Default for AdaptiveScorer {
    fn default() -> Self {
        Self::new()
    }
}

/// Sigmoid activation.
fn sigmoid(x: f64) -> f64 {
    1.0 / (1.0 + (-x).exp())
}

/// Dot product of two fixed-size arrays.
fn dot(a: &[f64; NUM_PARAMS], b: &[f64; NUM_PARAMS]) -> f64 {
    a.iter().zip(b.iter()).map(|(ai, bi)| ai * bi).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_score_range() {
        let scorer = AdaptiveScorer::new();
        let features = TokenFeatures::default();
        let score = scorer.score(&features);
        assert!(score >= 0.0 && score <= 1.0, "Score out of range: {}", score);
    }

    #[test]
    fn test_strong_features_score_higher() {
        let scorer = AdaptiveScorer::new();

        let weak = TokenFeatures {
            buy_sell_ratio: 0.3,
            recent_buys: 1,
            recent_volume_sol: 1000,
            age_secs: 500,
            unique_buyers: 1,
            risk_score: 0.5,
            ..Default::default()
        };

        let strong = TokenFeatures {
            buy_sell_ratio: 3.0,
            recent_buys: 20,
            recent_volume_sol: 5_000_000_000,
            age_secs: 30,
            unique_buyers: 15,
            risk_score: 0.9,
            ..Default::default()
        };

        assert!(scorer.score(&strong) > scorer.score(&weak));
    }

    #[test]
    fn test_sgd_convergence() {
        let scorer = AdaptiveScorer::new();

        let good = TokenFeatures {
            buy_sell_ratio: 3.0,
            recent_buys: 15,
            recent_volume_sol: 2_000_000_000,
            age_secs: 30,
            unique_buyers: 12,
            risk_score: 0.9,
            ..Default::default()
        };

        let bad = TokenFeatures {
            buy_sell_ratio: 0.2,
            recent_buys: 1,
            recent_volume_sol: 1000,
            age_secs: 500,
            unique_buyers: 1,
            risk_score: 0.3,
            ..Default::default()
        };

        // Train on 100 outcomes
        for _ in 0..50 {
            scorer.update(&good, true, 0.0);
            scorer.update(&bad, false, 0.0);
        }

        let good_score = scorer.score(&good);
        let bad_score = scorer.score(&bad);

        assert!(
            good_score > bad_score,
            "After training, good should score higher: good={:.3}, bad={:.3}",
            good_score, bad_score
        );
        assert!(good_score > 0.6, "Good should score > 0.6: {:.3}", good_score);
        assert!(bad_score < 0.45, "Bad should score < 0.45: {:.3}", bad_score);
    }

    #[test]
    fn test_cold_start() {
        let scorer = AdaptiveScorer::new();
        assert!(!scorer.is_warm());
        assert_eq!(scorer.sample_count(), 0);
    }
}
