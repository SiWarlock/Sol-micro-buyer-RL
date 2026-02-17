use serde::{Deserialize, Serialize};

/// Result of a risk assessment.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskAssessment {
    pub passed: bool,
    pub reasons: Vec<String>,
    pub warnings: Vec<String>,
    pub score: f64, // 0.0 = very risky, 1.0 = safe
}

impl RiskAssessment {
    pub fn pass() -> Self {
        Self {
            passed: true,
            reasons: Vec::new(),
            warnings: Vec::new(),
            score: 1.0,
        }
    }

    pub fn reject(reason: impl Into<String>) -> Self {
        Self {
            passed: false,
            reasons: vec![reason.into()],
            warnings: Vec::new(),
            score: 0.0,
        }
    }
}

/// Token-2022 extension flags.
#[derive(Debug, Clone, Default)]
pub struct TokenExtensions {
    pub has_transfer_hook: bool,
    pub has_transfer_fee: bool,
    pub transfer_fee_bps: u64,
    pub is_non_transferable: bool,
    pub has_permanent_delegate: bool,
    pub has_freeze_authority: bool,
    pub freeze_authority_renounced: bool,
    pub has_mint_authority: bool,
    pub mint_authority_renounced: bool,
}

/// Holder concentration data.
#[derive(Debug, Clone, Default)]
pub struct ConcentrationData {
    pub top_holder_pct: f64,
    pub top10_holder_pct: f64,
    pub unique_holders: u32,
    pub largest_holder_is_known: bool, // e.g., bonding curve or pool account
}
