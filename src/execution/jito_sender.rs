use std::time::Instant;

use anyhow::{Context, Result};
use solana_sdk::{
    hash::Hash,
    pubkey,
    pubkey::Pubkey,
    signature::{Keypair, Signature},
    signer::Signer,
    system_instruction,
    transaction::Transaction,
};
use tracing::{debug, info, warn};

use super::types::SendPath;

/// Jito tip accounts (8 official accounts, randomly pick one).
const JITO_TIP_ACCOUNTS: [Pubkey; 8] = [
    pubkey!("96gYZGLnJYVFmbjzopPSU6QiEV5fGqZNyN9nmNhvrZU5"),
    pubkey!("HFqU5x63VTqvQss8hp11i4bVqkfRtQ7NmXwkiKBpbYht"),
    pubkey!("Cw8CFyM9FkoMi7K7Crf6HNQqf4uEMzpKw6QNghXLvLkY"),
    pubkey!("ADaUMid9yfUytqMBgopwjb2DTLSLjT3HU6iFbXTDGYLk"),
    pubkey!("DfXygSm4jCyNCybVYYK6DwvWqjKee8pbDmJGcLWNDXjh"),
    pubkey!("ADuUkR4vqLUMWXxW9gh6D6L8pMSawimctcNZ5pGwDcEt"),
    pubkey!("DttWaMuVvTiduZRnguLF7jNxTgiMBZ1hyAumKUiL2KRL"),
    pubkey!("3AVi9Tg9Uo68tJfuvoKvqKNWKkC5wPdSSdeBnizKZ6jT"),
];

/// Default Jito tip: 10_000 lamports (0.00001 SOL).
const DEFAULT_TIP_LAMPORTS: u64 = 10_000;
/// Jito bundle API endpoint suffix.
const BUNDLE_API_PATH: &str = "/api/v1/bundles";

/// Jito bundle sender for MEV-protected execution.
///
/// Submits transactions as bundles to Jito Block Engine via JSON-RPC.
/// Each bundle includes the user transaction + a tip transfer.
pub struct JitoSender {
    block_engine_url: String,
    tip_lamports: u64,
    enabled: bool,
    http_client: reqwest::Client,
}

impl JitoSender {
    pub fn new(block_engine_url: &str, tip_lamports: Option<u64>) -> Self {
        let enabled = !block_engine_url.is_empty();
        let tip = tip_lamports.unwrap_or(DEFAULT_TIP_LAMPORTS);

        if enabled {
            info!(
                url = block_engine_url,
                tip_lamports = tip,
                "Jito sender initialized"
            );
        } else {
            warn!("Jito sender disabled (no block engine URL)");
        }

        Self {
            block_engine_url: block_engine_url.to_string(),
            tip_lamports: tip,
            enabled,
            http_client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(5))
                .build()
                .unwrap_or_default(),
        }
    }

    /// Send a transaction as a Jito bundle.
    ///
    /// The bundle contains:
    /// 1. The user's trade transaction (already signed)
    /// 2. A tip transaction to a random Jito tip account
    ///
    /// Returns Some((signature, SendPath::JitoBundle)) on success,
    /// or None if Jito is disabled / fails (caller should fall back to RPC).
    pub async fn send_bundle(
        &self,
        tx: &Transaction,
        payer: &Keypair,
        recent_blockhash: Hash,
    ) -> Result<Option<(Signature, SendPath)>> {
        if !self.enabled {
            return Ok(None);
        }

        let start = Instant::now();

        // Pick a random tip account
        let tip_account = self.random_tip_account();

        // Build the tip transaction
        let tip_tx = Transaction::new_signed_with_payer(
            &[system_instruction::transfer(
                &payer.pubkey(),
                &tip_account,
                self.tip_lamports,
            )],
            Some(&payer.pubkey()),
            &[payer],
            recent_blockhash,
        );

        // Serialize both transactions as base64
        let tx_bytes = bincode::serialize(tx)
            .context("Failed to serialize trade transaction")?;
        let tip_bytes = bincode::serialize(&tip_tx)
            .context("Failed to serialize tip transaction")?;

        let tx_b64 = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            &tx_bytes,
        );
        let tip_b64 = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            &tip_bytes,
        );

        // Build JSON-RPC request
        let request = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "sendBundle",
            "params": [[tx_b64, tip_b64]]
        });

        let url = format!("{}{}", self.block_engine_url, BUNDLE_API_PATH);

        debug!(
            tip_account = %tip_account,
            tip_lamports = self.tip_lamports,
            "Submitting Jito bundle"
        );

        // Submit to Jito Block Engine
        match self.http_client
            .post(&url)
            .json(&request)
            .send()
            .await
        {
            Ok(response) => {
                let status = response.status();
                let body = response.text().await.unwrap_or_default();

                if !status.is_success() {
                    warn!(
                        status = %status,
                        body = %body,
                        "Jito bundle rejected"
                    );
                    return Ok(None);
                }

                // Parse response for bundle_id
                let resp: serde_json::Value = serde_json::from_str(&body)
                    .unwrap_or_default();

                if let Some(error) = resp.get("error") {
                    warn!(error = %error, "Jito bundle error");
                    return Ok(None);
                }

                let bundle_id = resp.get("result")
                    .and_then(|r| r.as_str())
                    .unwrap_or("unknown");

                let elapsed_ms = start.elapsed().as_millis() as u64;

                // The signature of the user's tx is what we track
                let sig = tx.signatures.first().copied().unwrap_or_default();

                info!(
                    bundle_id = %bundle_id,
                    signature = %sig,
                    tip_lamports = self.tip_lamports,
                    elapsed_ms,
                    "✅ Jito bundle submitted"
                );

                Ok(Some((sig, SendPath::JitoBundle)))
            }
            Err(e) => {
                let elapsed_ms = start.elapsed().as_millis() as u64;
                warn!(
                    error = %e,
                    elapsed_ms,
                    "Jito bundle submission failed, falling back to RPC"
                );
                Ok(None)
            }
        }
    }

    /// Pick a random Jito tip account.
    fn random_tip_account(&self) -> Pubkey {
        use std::time::SystemTime;
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos() as usize;
        JITO_TIP_ACCOUNTS[nanos % JITO_TIP_ACCOUNTS.len()]
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn tip_lamports(&self) -> u64 {
        self.tip_lamports
    }
}
