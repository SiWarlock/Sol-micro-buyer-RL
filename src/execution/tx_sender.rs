use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use solana_client::rpc_client::RpcClient;
use solana_sdk::{
    commitment_config::CommitmentConfig,
    hash::Hash,
    signature::{Keypair, Signature},
    transaction::Transaction,
};
use tracing::{debug, error, info, warn};

use crate::config::Config;
use crate::constants::MAX_TX_SEND_RETRIES;
use super::jito_sender::JitoSender;
use super::types::SendPath;

/// Multi-path transaction sender: Jito bundles → RPC fallback.
pub struct TxSender {
    primary_rpc: Arc<RpcClient>,
    jito: JitoSender,
    paper_trade: bool,
}

impl TxSender {
    pub fn new(config: &Config) -> Self {
        let primary_rpc = Arc::new(RpcClient::new_with_commitment(
            config.rpc_endpoint.clone(),
            CommitmentConfig::confirmed(),
        ));

        let jito = JitoSender::new(
            &config.jito_block_engine_url,
            Some(config.jito_tip_lamports),
        );

        Self {
            primary_rpc,
            jito,
            paper_trade: config.paper_trade,
        }
    }

    /// Send a signed transaction. Tries Jito bundle first, falls back to RPC.
    /// Returns the signature and send path used.
    pub async fn send(
        &self,
        tx: &Transaction,
        payer: &Keypair,
    ) -> Result<(Signature, SendPath)> {
        if self.paper_trade {
            let sig = tx.signatures.first().copied().unwrap_or_default();
            info!(
                sig = %sig,
                "[PAPER] Transaction simulated (not broadcast)"
            );
            return Ok((sig, SendPath::Rpc));
        }

        let start = Instant::now();

        // ── Try Jito Bundle First ─────────────────────────────
        if self.jito.is_enabled() {
            let blockhash = self.primary_rpc.get_latest_blockhash()?;
            match self.jito.send_bundle(tx, payer, blockhash).await {
                Ok(Some(result)) => return Ok(result),
                Ok(None) => {
                    debug!("Jito returned None, falling back to RPC");
                }
                Err(e) => {
                    warn!(error = %e, "Jito bundle failed, falling back to RPC");
                }
            }
        }

        // ── Fallback: Standard RPC ────────────────────────────
        let mut last_error = String::new();

        for attempt in 1..=MAX_TX_SEND_RETRIES {
            match self.primary_rpc.send_transaction(tx) {
                Ok(sig) => {
                    let elapsed = start.elapsed().as_millis() as u64;
                    info!(
                        sig = %sig,
                        attempt,
                        elapsed_ms = elapsed,
                        "Transaction sent via RPC"
                    );
                    return Ok((sig, SendPath::Rpc));
                }
                Err(e) => {
                    last_error = e.to_string();
                    if last_error.contains("Blockhash not found")
                        || last_error.contains("blockhash")
                    {
                        warn!(
                            attempt,
                            "Blockhash expired, need fresh blockhash"
                        );
                        return Err(anyhow::anyhow!("Blockhash expired"));
                    }
                    error!(
                        attempt,
                        error = %e,
                        "Send failed, retrying..."
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            }
        }

        Err(anyhow::anyhow!(
            "All {} send attempts failed. Last error: {}",
            MAX_TX_SEND_RETRIES,
            last_error
        ))
    }

    /// Get a fresh blockhash from the RPC.
    pub fn get_latest_blockhash(&self) -> Result<Hash> {
        Ok(self.primary_rpc.get_latest_blockhash()?)
    }

    /// Simulate a transaction without sending.
    pub fn simulate(&self, tx: &Transaction) -> Result<()> {
        match self.primary_rpc.simulate_transaction(tx) {
            Ok(result) => {
                if let Some(err) = result.value.err {
                    Err(anyhow::anyhow!("Simulation failed: {:?}", err))
                } else {
                    debug!(
                        units = result.value.units_consumed,
                        "Simulation succeeded"
                    );
                    Ok(())
                }
            }
            Err(e) => Err(anyhow::anyhow!("Simulation RPC error: {}", e)),
        }
    }

    pub fn rpc(&self) -> &RpcClient {
        &self.primary_rpc
    }
}
