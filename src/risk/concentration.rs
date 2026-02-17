use anyhow::Result;
use solana_client::rpc_client::RpcClient;
use solana_sdk::pubkey::Pubkey;
use tracing::warn;

use super::types::ConcentrationData;

/// Checks holder concentration for a token.
pub struct ConcentrationChecker;

impl ConcentrationChecker {
    /// Fetch largest token holders and compute concentration metrics.
    pub fn check(
        rpc: &RpcClient,
        mint: &Pubkey,
        bonding_curve: Option<&Pubkey>,
        pool: Option<&Pubkey>,
    ) -> Result<ConcentrationData> {
        // Get largest token accounts — returns Vec<RpcTokenAccountBalance>
        let accounts = rpc
            .get_token_largest_accounts(mint)
            .map_err(|e| anyhow::anyhow!("Failed to get largest accounts for {}: {}", mint, e))?;

        if accounts.is_empty() {
            return Ok(ConcentrationData::default());
        }

        // Get total supply for percentage calculation
        let supply = rpc
            .get_token_supply(mint)
            .map_err(|e| anyhow::anyhow!("Failed to get token supply for {}: {}", mint, e))?;

        let total_supply: f64 = supply
            .amount
            .parse::<f64>()
            .unwrap_or(1.0);

        if total_supply == 0.0 {
            return Ok(ConcentrationData::default());
        }

        // Filter out known program accounts (bonding curve, pool)
        let known_addrs: Vec<Pubkey> = [bonding_curve, pool]
            .iter()
            .filter_map(|&opt| opt.copied())
            .collect();

        let mut holder_pcts: Vec<f64> = Vec::new();
        for account in &accounts {
            let addr = account
                .address
                .parse::<Pubkey>()
                .unwrap_or_default();

            // Skip known program accounts
            if known_addrs.contains(&addr) {
                continue;
            }

            let amount: f64 = account
                .amount
                .amount
                .parse::<f64>()
                .unwrap_or(0.0);

            let pct = (amount / total_supply) * 100.0;
            holder_pcts.push(pct);
        }

        holder_pcts.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));

        let top_holder_pct = holder_pcts.first().copied().unwrap_or(0.0);
        let top10_holder_pct: f64 = holder_pcts.iter().take(10).sum();

        if top_holder_pct > 20.0 {
            warn!(
                mint = %mint,
                top_holder_pct = format!("{:.1}%", top_holder_pct),
                "High holder concentration detected"
            );
        }

        Ok(ConcentrationData {
            top_holder_pct,
            top10_holder_pct,
            unique_holders: accounts.len() as u32,
            largest_holder_is_known: false,
        })
    }
}
