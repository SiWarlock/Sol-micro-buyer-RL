use std::collections::HashMap;
use std::time::Duration;

use anyhow::Result;
use futures::StreamExt;
use tokio::sync::mpsc;
use tracing::{error, info, warn};
use yellowstone_grpc_client::GeyserGrpcClient;
use yellowstone_grpc_proto::prelude::{
    CommitmentLevel, SubscribeRequest, SubscribeRequestFilterTransactions,
    SubscribeUpdate,
};

use crate::config::Config;
use crate::constants::{PUMP_PROGRAM_ID, PUMP_SWAP_PROGRAM_ID};

/// High-performance gRPC ingest client using Yellowstone/Geyser streaming.
/// Receives shred-level transaction data with minimal latency.
pub struct GrpcIngestClient {
    endpoint: String,
    x_token: Option<String>,
    tx: mpsc::Sender<SubscribeUpdate>,
}

impl GrpcIngestClient {
    pub fn new(config: &Config, tx: mpsc::Sender<SubscribeUpdate>) -> Self {
        Self {
            endpoint: config.grpc_endpoint.clone(),
            x_token: if config.grpc_token.is_empty() {
                None
            } else {
                Some(config.grpc_token.clone())
            },
            tx,
        }
    }

    /// Run the gRPC streaming loop with auto-reconnect.
    pub async fn run(&self) -> Result<()> {
        info!(
            endpoint = %self.endpoint,
            "Starting Yellowstone gRPC ingest"
        );

        loop {
            match self.connect_and_stream().await {
                Ok(()) => {
                    warn!("gRPC stream ended, reconnecting in 1s...");
                }
                Err(e) => {
                    error!(error = %e, "gRPC error, reconnecting in 2s...");
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    continue;
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    async fn connect_and_stream(&self) -> Result<()> {
        // Connect to gRPC endpoint
        let mut client = GeyserGrpcClient::build_from_shared(self.endpoint.clone())?
            .x_token(self.x_token.clone())?
            .connect()
            .await
            .map_err(|e| anyhow::anyhow!("gRPC connect failed: {}", e))?;

        info!("Connected to Yellowstone gRPC");

        // Build subscription: filter for Pump Program + PumpSwap transactions
        let mut tx_filters = HashMap::new();
        tx_filters.insert(
            "pump".to_string(),
            SubscribeRequestFilterTransactions {
                vote: Some(false),
                failed: Some(false),
                account_include: vec![
                    PUMP_PROGRAM_ID.to_string(),
                    PUMP_SWAP_PROGRAM_ID.to_string(),
                ],
                account_exclude: vec![],
                account_required: vec![],
                signature: None,
            },
        );

        let request = SubscribeRequest {
            transactions: tx_filters,
            commitment: Some(CommitmentLevel::Processed as i32),
            ..Default::default()
        };

        let (_subscribe_tx, mut stream) = client
            .subscribe_with_request(Some(request))
            .await
            .map_err(|e| anyhow::anyhow!("Subscribe failed: {}", e))?;

        info!(
            programs = %format!("{}, {}", PUMP_PROGRAM_ID, PUMP_SWAP_PROGRAM_ID),
            "Subscribed to transaction stream"
        );

        // Stream events to the processing pipeline
        while let Some(msg) = stream.next().await {
            match msg {
                Ok(update) => {
                    if self.tx.send(update).await.is_err() {
                        error!("Event channel closed, stopping stream");
                        return Ok(());
                    }
                }
                Err(e) => {
                    error!(error = %e, "Stream error");
                    return Err(anyhow::anyhow!("Stream error: {}", e));
                }
            }
        }

        Ok(())
    }
}
