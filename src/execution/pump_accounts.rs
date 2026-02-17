use solana_sdk::pubkey::Pubkey;
use crate::constants::{PUMP_PROGRAM_ID, PUMP_FEE_PROGRAM_ID};

// ── Known Pump.fun Global Accounts ─────────────────────────────────────

/// Pump Global state account (stores fee config, authority, etc.)
pub const PUMP_GLOBAL: Pubkey = solana_sdk::pubkey!("4wTV1YmiEkRvAtNtsSGPtUrqRYQMe5SKy2uB4Jjaxnjf");

/// Pump fee recipient account
pub const PUMP_FEE_RECIPIENT: Pubkey = solana_sdk::pubkey!("CebN5WGQ4jvEPvsVU4EoHEpgzq1VV7AbicfhtW4xC9iM");

/// Pump event authority (for Anchor event CPI)
pub const PUMP_EVENT_AUTHORITY: Pubkey = solana_sdk::pubkey!("Ce6TQqeHC9p8KetsN6JsjHK7UTZk7nasjjnr7XxXp9F1");

/// Pump mint authority PDA
pub const PUMP_MINT_AUTHORITY: Pubkey = solana_sdk::pubkey!("TSLvdd1pWpHVjahSpsvCXUbgwsL3JAcvokwaKt1eokM");

// ── PDA Derivation ─────────────────────────────────────────────────────

/// Derive the bonding curve PDA for a given mint.
/// Seeds: ["bonding-curve", mint]
pub fn derive_bonding_curve(mint: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(
        &[b"bonding-curve", mint.as_ref()],
        &PUMP_PROGRAM_ID,
    )
}

/// Derive the associated token account for a given wallet + mint.
pub fn derive_ata(wallet: &Pubkey, mint: &Pubkey) -> Pubkey {
    spl_associated_token_account::get_associated_token_address(wallet, mint)
}

/// Derive the bonding curve's associated token account.
pub fn derive_bonding_curve_ata(bonding_curve: &Pubkey, mint: &Pubkey) -> Pubkey {
    derive_ata(bonding_curve, mint)
}

/// Derive the PumpSwap pool authority PDA.
/// Seeds: ["pool-authority"]
pub fn derive_pool_authority(pool: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(
        &[b"pool-authority", pool.as_ref()],
        &crate::constants::PUMP_SWAP_PROGRAM_ID,
    )
}

/// Get the fee account PDA from the fee program.
/// Seeds: ["fee", mint, bonding_curve]  
pub fn derive_fee_account(mint: &Pubkey, bonding_curve: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(
        &[b"fee", mint.as_ref(), bonding_curve.as_ref()],
        &PUMP_FEE_PROGRAM_ID,
    )
}
