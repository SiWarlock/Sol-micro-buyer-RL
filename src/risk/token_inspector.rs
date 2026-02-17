use anyhow::Result;
use solana_client::rpc_client::RpcClient;
use solana_sdk::pubkey::Pubkey;
use tracing::{debug, warn};

use super::types::TokenExtensions;

/// Inspects a token mint for dangerous Token-2022 extensions.
pub struct TokenInspector;

impl TokenInspector {
    /// Fetch and inspect a token mint's extensions.
    pub fn inspect(rpc: &RpcClient, mint: &Pubkey) -> Result<TokenExtensions> {
        let account = rpc
            .get_account(mint)
            .map_err(|e| anyhow::anyhow!("Failed to fetch mint account {}: {}", mint, e))?;

        let mut extensions = TokenExtensions::default();

        // Check if this is a Token-2022 token
        if account.owner == spl_token_2022::id() {
            debug!(mint = %mint, "Token-2022 mint detected, inspecting extensions");

            // Parse the mint data to check for extensions
            // Token-2022 mints have extension data after the base Mint struct (82 bytes)
            let data = &account.data;

            if data.len() > 82 {
                // Extension data starts after base Mint (82 bytes) + padding
                // Each extension has a type (u16) + length (u16) + data
                let mut offset = 82;

                // Account type byte (165th byte in Mint with extensions)
                if data.len() > 165 {
                    offset = 166; // Start of extension data after account type
                }

                while offset + 4 <= data.len() {
                    let ext_type = u16::from_le_bytes([
                        data.get(offset).copied().unwrap_or(0),
                        data.get(offset + 1).copied().unwrap_or(0),
                    ]);
                    let ext_len = u16::from_le_bytes([
                        data.get(offset + 2).copied().unwrap_or(0),
                        data.get(offset + 3).copied().unwrap_or(0),
                    ]) as usize;

                    match ext_type {
                        // TransferFeeConfig = 1
                        1 => {
                            extensions.has_transfer_fee = true;
                            if ext_len >= 8 && offset + 4 + 8 <= data.len() {
                                // Extract current fee basis points
                                let fee_bps = u16::from_le_bytes([
                                    data[offset + 4 + 4],
                                    data[offset + 4 + 5],
                                ]);
                                extensions.transfer_fee_bps = fee_bps as u64;
                            }
                            warn!(mint = %mint, fee_bps = extensions.transfer_fee_bps, "Transfer fee detected");
                        }
                        // TransferHook = 7 (or similar, check spec)
                        7 | 14 => {
                            extensions.has_transfer_hook = true;
                            warn!(mint = %mint, "Transfer hook detected — DANGEROUS");
                        }
                        // NonTransferable = 5
                        5 | 9 => {
                            extensions.is_non_transferable = true;
                            warn!(mint = %mint, "Non-transferable token detected");
                        }
                        // PermanentDelegate = 12
                        12 => {
                            extensions.has_permanent_delegate = true;
                            warn!(mint = %mint, "Permanent delegate detected — DANGEROUS");
                        }
                        _ => {}
                    }

                    offset += 4 + ext_len;
                    if ext_len == 0 {
                        break; // Prevent infinite loop on malformed data
                    }
                }
            }
        } else {
            // Standard SPL token — check freeze and mint authority from Mint struct
            if account.data.len() >= 82 {
                // Mint authority: bytes 0..36 (4 bytes option + 32 bytes pubkey)
                let has_mint_auth = account.data[0] == 1;
                extensions.has_mint_authority = has_mint_auth;
                extensions.mint_authority_renounced = !has_mint_auth;

                // Freeze authority: bytes 46..82
                let has_freeze_auth = account.data[46] == 1;
                extensions.has_freeze_authority = has_freeze_auth;
                extensions.freeze_authority_renounced = !has_freeze_auth;
            }
        }

        Ok(extensions)
    }
}
