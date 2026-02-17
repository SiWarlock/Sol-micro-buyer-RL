use anyhow::{Context, Result};
use solana_client::rpc_client::RpcClient;
use solana_sdk::{
    commitment_config::CommitmentConfig,
    pubkey::Pubkey,
    signature::Keypair,
};

/// Load a Keypair from base58-encoded bytes.
pub fn keypair_from_base58(s: &str) -> Result<Keypair> {
    let bytes = bs58::decode(s)
        .into_vec()
        .context("Invalid base58 for keypair")?;
    Keypair::from_bytes(&bytes).map_err(|e| anyhow::anyhow!("Invalid keypair bytes: {}", e))
}

/// Create an RPC client with confirmed commitment.
pub fn create_rpc_client(endpoint: &str) -> RpcClient {
    RpcClient::new_with_commitment(endpoint.to_string(), CommitmentConfig::confirmed())
}

/// Derive the Associated Token Account address for a wallet + mint.
pub fn get_ata(wallet: &Pubkey, mint: &Pubkey) -> Pubkey {
    spl_associated_token_account::get_associated_token_address(wallet, mint)
}

/// Derive the Token-2022 Associated Token Account address.
pub fn get_ata_2022(wallet: &Pubkey, mint: &Pubkey) -> Pubkey {
    spl_associated_token_account::get_associated_token_address_with_program_id(
        wallet,
        mint,
        &spl_token_2022::id(),
    )
}

/// Check if an account exists on-chain.
pub fn account_exists(rpc: &RpcClient, pubkey: &Pubkey) -> Result<bool> {
    match rpc.get_account(pubkey) {
        Ok(_) => Ok(true),
        Err(e) => {
            let err_str = e.to_string();
            if err_str.contains("AccountNotFound") || err_str.contains("could not find account") {
                Ok(false)
            } else {
                Err(anyhow::anyhow!("RPC error checking account: {}", e))
            }
        }
    }
}
