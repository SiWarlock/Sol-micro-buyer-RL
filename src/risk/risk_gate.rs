use solana_client::rpc_client::RpcClient;
use solana_sdk::pubkey::Pubkey;
use tracing::{info, warn};

use crate::constants::*;
use crate::state::types::TokenState;
use super::concentration::ConcentrationChecker;
use super::token_inspector::TokenInspector;
use super::types::RiskAssessment;

/// Composite risk gate that runs all checks and returns PASS/REJECT.
pub struct RiskGate;

impl RiskGate {
    /// Run all risk checks on a token. Returns a pass/reject assessment.
    pub fn evaluate(
        rpc: &RpcClient,
        mint: &Pubkey,
        token_state: &TokenState,
    ) -> RiskAssessment {
        let mut reasons: Vec<String> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        let mut score = 1.0f64;

        // ── Check 1: Token-2022 extensions ────────────────────────
        match TokenInspector::inspect(rpc, mint) {
            Ok(ext) => {
                if ext.has_transfer_hook {
                    reasons.push("Transfer hook detected (potential honeypot)".into());
                    score = 0.0;
                }
                if ext.is_non_transferable {
                    reasons.push("Non-transferable token".into());
                    score = 0.0;
                }
                if ext.has_permanent_delegate {
                    reasons.push("Permanent delegate (tokens can be seized)".into());
                    score = 0.0;
                }
                if ext.has_transfer_fee && ext.transfer_fee_bps > MAX_ACCEPTABLE_TRANSFER_FEE_BPS {
                    reasons.push(format!(
                        "Transfer fee too high: {}bps (max {}bps)",
                        ext.transfer_fee_bps, MAX_ACCEPTABLE_TRANSFER_FEE_BPS
                    ));
                    score *= 0.2;
                }
                if ext.has_freeze_authority && !ext.freeze_authority_renounced {
                    warnings.push("Freeze authority not renounced".into());
                    score *= 0.7;
                }
                if ext.has_mint_authority && !ext.mint_authority_renounced {
                    warnings.push("Mint authority not renounced".into());
                    score *= 0.8;
                }
            }
            Err(e) => {
                warnings.push(format!("Token inspection failed: {}", e));
                score *= 0.5;
            }
        }

        // ── Check 2: Holder concentration ─────────────────────────
        match ConcentrationChecker::check(
            rpc,
            mint,
            token_state.bonding_curve.as_ref(),
            token_state.pool.as_ref(),
        ) {
            Ok(conc) => {
                if conc.top_holder_pct > MAX_SINGLE_HOLDER_PCT {
                    reasons.push(format!(
                        "Single holder owns {:.1}% (max {:.0}%)",
                        conc.top_holder_pct, MAX_SINGLE_HOLDER_PCT
                    ));
                    score *= 0.3;
                }
                if conc.top10_holder_pct > MAX_TOP10_HOLDER_PCT {
                    warnings.push(format!(
                        "Top 10 holders own {:.1}% (max {:.0}%)",
                        conc.top10_holder_pct, MAX_TOP10_HOLDER_PCT
                    ));
                    score *= 0.6;
                }
            }
            Err(e) => {
                warnings.push(format!("Concentration check failed: {}", e));
                score *= 0.7;
            }
        }

        // ── Check 3: Token age ────────────────────────────────────
        let age_secs = (chrono::Utc::now() - token_state.created_at).num_seconds();
        if age_secs < MIN_TOKEN_AGE_SECS as i64 {
            warnings.push(format!("Token too new: {}s (min {}s)", age_secs, MIN_TOKEN_AGE_SECS));
            score *= 0.5;
        }

        // ── Check 4: Trade activity sanity ────────────────────────
        if token_state.total_buys == 0 {
            warnings.push("No trades yet".into());
            score *= 0.4;
        }

        // ── Decision ──────────────────────────────────────────────
        let passed = reasons.is_empty() && score >= 0.3;

        if passed {
            info!(
                mint = %mint,
                score = format!("{:.2}", score),
                warnings = ?warnings,
                "Token PASSED risk gate"
            );
        } else {
            warn!(
                mint = %mint,
                score = format!("{:.2}", score),
                reasons = ?reasons,
                warnings = ?warnings,
                "Token REJECTED by risk gate"
            );
        }

        RiskAssessment {
            passed,
            reasons,
            warnings,
            score,
        }
    }
}
