use std::time::{Duration, Instant};

use anyhow::Result;
use solana_client::rpc_client::RpcClient;
use solana_sdk::{
    commitment_config::CommitmentConfig,
    signature::Signature,
};
use tracing::{debug, info, warn};

/// Transaction confirmation and reconciliation.
pub struct Confirmer;

impl Confirmer {
    /// Wait for a transaction to be confirmed, with timeout.
    pub async fn wait_for_confirmation(
        rpc: &RpcClient,
        signature: &Signature,
        timeout: Duration,
    ) -> Result<ConfirmationResult> {
        let start = Instant::now();

        loop {
            if start.elapsed() > timeout {
                warn!(sig = %signature, "Confirmation timeout");
                return Ok(ConfirmationResult {
                    confirmed: false,
                    slot: 0,
                    err: Some("Timeout".to_string()),
                    compute_units: 0,
                    fee: 0,
                    elapsed_ms: start.elapsed().as_millis() as u64,
                });
            }

            match rpc.get_signature_status_with_commitment(
                signature,
                CommitmentConfig::confirmed(),
            ) {
                Ok(Some(status)) => {
                    let elapsed = start.elapsed().as_millis() as u64;

                    if let Err(ref e) = status {
                        warn!(
                            sig = %signature,
                            error = ?e,
                            elapsed_ms = elapsed,
                            "Transaction failed on-chain"
                        );
                        return Ok(ConfirmationResult {
                            confirmed: false,
                            slot: 0,
                            err: Some(format!("{:?}", e)),
                            compute_units: 0,
                            fee: 0,
                            elapsed_ms: elapsed,
                        });
                    }

                    info!(
                        sig = %signature,
                        elapsed_ms = elapsed,
                        "Transaction confirmed"
                    );

                    // Fetch full transaction details for compute units and fee
                    let (compute_units, fee, slot) =
                        Self::fetch_tx_details(rpc, signature);

                    return Ok(ConfirmationResult {
                        confirmed: true,
                        slot,
                        err: None,
                        compute_units,
                        fee,
                        elapsed_ms: elapsed,
                    });
                }
                Ok(None) => {
                    debug!(sig = %signature, "Waiting for confirmation...");
                }
                Err(e) => {
                    debug!(sig = %signature, error = %e, "Status check error, retrying...");
                }
            }

            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    }

    fn fetch_tx_details(rpc: &RpcClient, signature: &Signature) -> (u64, u64, u64) {
        match rpc.get_transaction(
            signature,
            solana_transaction_status::UiTransactionEncoding::Json,
        ) {
            Ok(tx) => {
                let slot = tx.slot;
                let fee = tx.transaction.meta.as_ref().map(|m| m.fee).unwrap_or(0);
                // compute_units_consumed is OptionSerializer — use as_ref() and convert
                let compute = tx
                    .transaction
                    .meta
                    .as_ref()
                    .and_then(|m| {
                        // OptionSerializer implements Into<Option<T>>
                        let opt: Option<u64> = m.compute_units_consumed.clone().into();
                        opt
                    })
                    .unwrap_or(0u64);
                (compute, fee, slot)
            }
            Err(_) => (0, 0, 0),
        }
    }
}

/// Result of transaction confirmation.
#[derive(Debug, Clone)]
pub struct ConfirmationResult {
    pub confirmed: bool,
    pub slot: u64,
    pub err: Option<String>,
    pub compute_units: u64,
    pub fee: u64,
    pub elapsed_ms: u64,
}
