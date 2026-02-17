use super::types::{SignalDecision, TokenFeatures};
use crate::constants::LAMPORTS_PER_SOL;

/// Rule-based scorer for v1 signal generation.
/// Designed to be replaced/augmented by ML scoring in v2.
pub struct Scorer;

impl Scorer {
    /// Score a token's features. Returns (score, confidence, reason).
    /// Score 0.0 - 1.0, higher = better opportunity.
    pub fn score(features: &TokenFeatures) -> (f64, f64, String) {
        let mut score = 0.0f64;
        let mut reasons: Vec<&str> = Vec::new();

        // Risk gate must pass
        if features.risk_score < 0.3 {
            return (0.0, 1.0, "Failed risk gate".into());
        }

        // ── Positive signals ──────────────────────────

        // Good buy pressure (ratio > 1.5)
        if features.buy_sell_ratio > 2.0 {
            score += 0.25;
            reasons.push("strong buy pressure");
        } else if features.buy_sell_ratio > 1.5 {
            score += 0.15;
            reasons.push("moderate buy pressure");
        }

        // Multiple buyers (social proof)
        if features.unique_buyers >= 10 {
            score += 0.2;
            reasons.push("10+ unique buyers");
        } else if features.unique_buyers >= 5 {
            score += 0.1;
            reasons.push("5+ unique buyers");
        }

        // Volume threshold (at least 1 SOL traded)
        if features.recent_volume_sol >= LAMPORTS_PER_SOL {
            score += 0.15;
            reasons.push("1+ SOL volume");
        }

        // Market cap sweet spot (5-50 SOL = early stage with some traction)
        let mcap_sol = features.market_cap_lamports as f64 / LAMPORTS_PER_SOL as f64;
        if mcap_sol >= 5.0 && mcap_sol <= 50.0 {
            score += 0.2;
            reasons.push("market cap in sweet spot");
        } else if mcap_sol > 50.0 && mcap_sol <= 200.0 {
            score += 0.1;
            reasons.push("growing market cap");
        }

        // Fresh but not too fresh (10s - 300s)
        if features.age_secs >= 10 && features.age_secs <= 300 {
            score += 0.15;
            reasons.push("good age range");
        }

        // ── Negative signals ──────────────────────────

        // More sells than buys
        if features.buy_sell_ratio < 0.5 {
            score -= 0.3;
            reasons.push("heavy selling");
        }

        // Too old (likely missed the move)
        if features.age_secs > 600 {
            score -= 0.2;
            reasons.push("token too old");
        }

        // Clamp
        score = score.clamp(0.0, 1.0);

        let confidence = if features.recent_buys >= 5 { 0.7 } else { 0.3 };
        let reason = reasons.join(", ");

        (score, confidence, reason)
    }

    /// Convert a score to a buy/skip decision.
    pub fn decide(score: f64, confidence: f64) -> SignalDecision {
        // Buy if score >= 0.5 and confidence >= 0.3
        if score >= 0.5 && confidence >= 0.3 {
            SignalDecision::Buy
        } else {
            SignalDecision::Skip
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strong_signal() {
        let features = TokenFeatures {
            buy_sell_ratio: 3.0,
            recent_buys: 15,
            recent_volume_sol: 2 * LAMPORTS_PER_SOL,
            market_cap_lamports: 10 * LAMPORTS_PER_SOL,
            age_secs: 60,
            unique_buyers: 12,
            risk_score: 0.9,
            ..Default::default()
        };
        let (score, conf, reason) = Scorer::score(&features);
        assert!(score >= 0.5, "Strong token should score high: {}", score);
        assert_eq!(Scorer::decide(score, conf), SignalDecision::Buy);
        assert!(reason.contains("strong buy pressure"));
    }

    #[test]
    fn test_weak_signal() {
        let features = TokenFeatures {
            buy_sell_ratio: 0.3,
            recent_buys: 1,
            recent_volume_sol: 10_000,
            market_cap_lamports: LAMPORTS_PER_SOL / 2,
            age_secs: 700,
            unique_buyers: 1,
            risk_score: 0.5,
            ..Default::default()
        };
        let (score, conf, _) = Scorer::score(&features);
        assert!(score < 0.5, "Weak token should score low: {}", score);
        assert_eq!(Scorer::decide(score, conf), SignalDecision::Skip);
    }

    #[test]
    fn test_risk_rejection() {
        let features = TokenFeatures {
            risk_score: 0.1,
            ..Default::default()
        };
        let (score, _, reason) = Scorer::score(&features);
        assert_eq!(score, 0.0);
        assert!(reason.contains("Failed risk gate"));
    }
}
