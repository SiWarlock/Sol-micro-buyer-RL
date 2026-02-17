use std::sync::RwLock;

use serde::{Deserialize, Serialize};
use tracing::debug;

/// Number of score buckets for Thompson Sampling.
const NUM_BUCKETS: usize = 5;
/// Decay factor applied to alpha/beta after each update (forgetting old data).
const DECAY_FACTOR: f64 = 0.995;

/// Thompson Sampling for explore/exploit decisions.
///
/// Maintains Beta(α, β) distributions per score bucket.
/// Hot path: sample from Beta distribution (~50ns).
/// Background: update α or β after trade outcome.
pub struct ThompsonDecider {
    buckets: RwLock<[BetaParams; NUM_BUCKETS]>,
}

/// Parameters for a Beta distribution.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct BetaParams {
    pub alpha: f64, // successes + 1
    pub beta: f64,  // failures + 1
}

impl Default for BetaParams {
    fn default() -> Self {
        // Uninformative prior: Beta(1, 1) = uniform
        Self { alpha: 1.0, beta: 1.0 }
    }
}

impl BetaParams {
    /// Mean of the Beta distribution.
    pub fn mean(&self) -> f64 {
        self.alpha / (self.alpha + self.beta)
    }

    /// Sample from this Beta distribution.
    /// Uses the Jöhnk algorithm for simplicity (no external deps).
    pub fn sample(&self) -> f64 {
        beta_sample(self.alpha, self.beta)
    }
}

impl ThompsonDecider {
    pub fn new() -> Self {
        Self {
            buckets: RwLock::new([BetaParams::default(); NUM_BUCKETS]),
        }
    }

    /// Load from persisted state.
    pub fn from_params(buckets: [BetaParams; NUM_BUCKETS]) -> Self {
        Self {
            buckets: RwLock::new(buckets),
        }
    }

    /// Decide whether to buy based on Thompson Sampling.
    ///
    /// **HOT PATH** — samples from Beta distribution.
    ///
    /// - `score`: the model's predicted probability (0.0-1.0)
    /// - `min_threshold`: minimum score to consider (e.g., 0.3)
    /// Returns true if the sampled value suggests buying.
    pub fn should_buy(&self, score: f64, min_threshold: f64) -> bool {
        if score < min_threshold {
            return false; // Below absolute minimum, never buy
        }

        let bucket = self.score_to_bucket(score);
        let buckets = self.buckets.read().unwrap();
        let sampled = buckets[bucket].sample();

        debug!(
            score = format!("{:.3}", score),
            bucket,
            sampled = format!("{:.3}", sampled),
            mean = format!("{:.3}", buckets[bucket].mean()),
            "Thompson sample"
        );

        // Buy if the sampled success rate exceeds 0.5
        // This naturally handles exploration:
        // - High-uncertainty buckets (low α+β) produce wide samples → occasional buys
        // - Well-explored losing buckets (high β) produce low samples → skip
        sampled > 0.5
    }

    /// Update the bucket with a trade outcome.
    ///
    /// **BACKGROUND** — called async after trade close.
    pub fn update(&self, score: f64, profitable: bool) {
        let bucket = self.score_to_bucket(score);
        let mut buckets = self.buckets.write().unwrap();

        // Apply decay to all buckets (exponential forgetting)
        for b in buckets.iter_mut() {
            b.alpha *= DECAY_FACTOR;
            b.beta *= DECAY_FACTOR;
            // Floor at 1.0 to maintain prior
            b.alpha = b.alpha.max(1.0);
            b.beta = b.beta.max(1.0);
        }

        // Update the relevant bucket
        if profitable {
            buckets[bucket].alpha += 1.0;
        } else {
            buckets[bucket].beta += 1.0;
        }

        debug!(
            bucket,
            alpha = format!("{:.2}", buckets[bucket].alpha),
            beta = format!("{:.2}", buckets[bucket].beta),
            mean = format!("{:.3}", buckets[bucket].mean()),
            "Thompson updated"
        );
    }

    /// Get a snapshot for persistence.
    pub fn params_snapshot(&self) -> [BetaParams; NUM_BUCKETS] {
        *self.buckets.read().unwrap()
    }

    /// Map score (0.0-1.0) to bucket index (0..NUM_BUCKETS-1).
    fn score_to_bucket(&self, score: f64) -> usize {
        let idx = (score * NUM_BUCKETS as f64) as usize;
        idx.min(NUM_BUCKETS - 1)
    }
}

impl Default for ThompsonDecider {
    fn default() -> Self {
        Self::new()
    }
}

/// Simple Beta distribution sampler using the ratio of Gamma variates.
/// gamma_sample(a) / (gamma_sample(a) + gamma_sample(b))
fn beta_sample(alpha: f64, beta: f64) -> f64 {
    let x = gamma_sample(alpha);
    let y = gamma_sample(beta);
    if x + y == 0.0 {
        return 0.5;
    }
    x / (x + y)
}

/// Gamma distribution sampler using Marsaglia and Tsang's method.
fn gamma_sample(shape: f64) -> f64 {
    if shape < 1.0 {
        // For shape < 1, use shape+1 and then adjust
        let u: f64 = rand_f64();
        return gamma_sample(shape + 1.0) * u.powf(1.0 / shape);
    }

    let d = shape - 1.0 / 3.0;
    let c = 1.0 / (9.0 * d).sqrt();

    loop {
        let x = rand_normal();
        let v = 1.0 + c * x;
        if v <= 0.0 {
            continue;
        }
        let v = v * v * v;
        let u = rand_f64();

        // Squeeze test
        if u < 1.0 - 0.0331 * x * x * x * x {
            return d * v;
        }
        if u.ln() < 0.5 * x * x + d * (1.0 - v + v.ln()) {
            return d * v;
        }
    }
}

/// Simple uniform random f64 in (0, 1) using thread_rng-like approach.
/// Uses a simple xorshift for speed (no external deps).
fn rand_f64() -> f64 {
    use std::cell::Cell;
    thread_local! {
        static STATE: Cell<u64> = Cell::new(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as u64
        );
    }
    STATE.with(|s| {
        let mut x = s.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        s.set(x);
        // Convert to f64 in (0, 1)
        (x >> 11) as f64 / (1u64 << 53) as f64
    })
}

/// Box-Muller transform for normal distribution sampling.
fn rand_normal() -> f64 {
    let u1 = rand_f64().max(1e-10);
    let u2 = rand_f64();
    (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_beta_sample_range() {
        let params = BetaParams { alpha: 2.0, beta: 5.0 };
        for _ in 0..100 {
            let s = params.sample();
            assert!(s >= 0.0 && s <= 1.0, "Sample out of range: {}", s);
        }
    }

    #[test]
    fn test_winning_bucket_converges() {
        let decider = ThompsonDecider::new();

        // Bucket 4 (score 0.8-1.0) always wins
        for _ in 0..50 {
            decider.update(0.9, true);
        }
        // Bucket 0 (score 0.0-0.2) always loses
        for _ in 0..50 {
            decider.update(0.1, false);
        }

        let buckets = decider.params_snapshot();
        assert!(
            buckets[4].mean() > buckets[0].mean(),
            "Winning bucket should have higher mean: win={:.3}, lose={:.3}",
            buckets[4].mean(), buckets[0].mean()
        );
    }

    #[test]
    fn test_below_threshold_never_buys() {
        let decider = ThompsonDecider::new();
        for _ in 0..100 {
            assert!(!decider.should_buy(0.1, 0.3));
        }
    }
}
