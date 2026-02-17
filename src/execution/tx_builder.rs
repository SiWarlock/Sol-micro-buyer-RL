use anyhow::Result;
use solana_client::rpc_client::RpcClient;
use solana_sdk::{
    compute_budget::ComputeBudgetInstruction,
    instruction::{AccountMeta, Instruction},
    message::Message,
    pubkey::Pubkey,
    signature::Keypair,
    signer::Signer,
    system_program,
    transaction::Transaction,
};
use spl_associated_token_account::instruction as ata_instruction;
use tracing::info;

use crate::constants::*;
use super::pump_accounts::*;
use super::types::*;

/// Builds venue-specific transactions with compute budget and priority fees.
pub struct TxBuilder;

impl TxBuilder {
    /// Build a buy transaction on the pump.fun bonding curve.
    ///
    /// Anchor discriminator: `[0x66, 0x06, 0x3d, 0x12, 0x01, 0xda, 0xeb, 0xea]`
    /// Data: `(token_amount: u64, max_sol_cost: u64)`
    /// Accounts: global, fee_account, mint, bonding_curve, bonding_curve_ata,
    ///           buyer_ata, buyer, system_program, token_program, rent,
    ///           event_authority, pump_program
    pub fn build_curve_buy(
        rpc: &RpcClient,
        payer: &Keypair,
        mint: &Pubkey,
        bonding_curve: &Pubkey,
        sol_amount: u64,
        slippage_bps: u64,
        priority_fee: u64,
    ) -> Result<Transaction> {
        let max_sol_cost = sol_amount + crate::utils::math::apply_bps(sol_amount, slippage_bps);
        let buyer = payer.pubkey();
        let buyer_ata = derive_ata(&buyer, mint);
        let bonding_curve_ata = derive_bonding_curve_ata(bonding_curve, mint);
        let (fee_account, _) = derive_fee_account(mint, bonding_curve);

        let mut instructions = Vec::new();

        // 1. Compute budget
        instructions.push(ComputeBudgetInstruction::set_compute_unit_limit(
            DEFAULT_COMPUTE_UNITS,
        ));
        instructions.push(ComputeBudgetInstruction::set_compute_unit_price(
            priority_fee,
        ));

        // 2. Create buyer ATA if needed
        if rpc.get_account(&buyer_ata).is_err() {
            instructions.push(
                ata_instruction::create_associated_token_account(
                    &buyer,
                    &buyer,
                    mint,
                    &spl_token::id(),
                ),
            );
        }

        // 3. Pump buy instruction
        // Instruction data: discriminator (8) + token_amount (8) + max_sol_cost (8) = 24 bytes
        // We buy with max_sol_cost; token_amount is computed on-chain from reserves
        // For a simple buy, we set token_amount to 0 (meaning "buy whatever I get for max_sol_cost")
        let token_amount: u64 = 0; // Let the curve determine output
        let mut data = Vec::with_capacity(24);
        data.extend_from_slice(&[0x66, 0x06, 0x3d, 0x12, 0x01, 0xda, 0xeb, 0xea]); // buy discriminator
        data.extend_from_slice(&token_amount.to_le_bytes());
        data.extend_from_slice(&max_sol_cost.to_le_bytes());

        let accounts = vec![
            AccountMeta::new_readonly(PUMP_GLOBAL, false),       // global
            AccountMeta::new(fee_account, false),                 // fee_account
            AccountMeta::new_readonly(*mint, false),              // mint
            AccountMeta::new(*bonding_curve, false),              // bonding_curve
            AccountMeta::new(bonding_curve_ata, false),           // bonding_curve_ata
            AccountMeta::new(buyer_ata, false),                   // buyer_ata
            AccountMeta::new(buyer, true),                        // buyer (signer)
            AccountMeta::new_readonly(system_program::id(), false), // system_program
            AccountMeta::new_readonly(spl_token::id(), false),    // token_program
            AccountMeta::new_readonly(solana_sdk::sysvar::rent::id(), false), // rent
            AccountMeta::new_readonly(PUMP_EVENT_AUTHORITY, false), // event_authority
            AccountMeta::new_readonly(PUMP_PROGRAM_ID, false),    // pump_program (for CPI)
        ];

        instructions.push(Instruction {
            program_id: PUMP_PROGRAM_ID,
            accounts,
            data,
        });

        info!(
            mint = %mint,
            bonding_curve = %bonding_curve,
            sol_amount,
            max_sol_cost,
            priority_fee,
            "Built bonding curve BUY tx"
        );

        let blockhash = rpc
            .get_latest_blockhash()
            .map_err(|e| anyhow::anyhow!("Failed to get blockhash: {}", e))?;

        let message = Message::new(&instructions, Some(&buyer));
        let tx = Transaction::new(&[payer], message, blockhash);

        Ok(tx)
    }

    /// Build a sell transaction on the pump.fun bonding curve.
    ///
    /// Anchor discriminator: `[0x33, 0xe6, 0x85, 0xa4, 0x01, 0x7f, 0x83, 0xad]`
    /// Data: `(token_amount: u64, min_sol_out: u64)`
    pub fn build_curve_sell(
        rpc: &RpcClient,
        payer: &Keypair,
        mint: &Pubkey,
        bonding_curve: &Pubkey,
        token_amount: u64,
        slippage_bps: u64,
        priority_fee: u64,
    ) -> Result<Transaction> {
        // min_sol_out = expected_amount - slippage
        // For sells, we accept slippage on the output
        let expected_sol = token_amount; // placeholder — caller should compute from reserves
        let min_sol_out = expected_sol.saturating_sub(
            crate::utils::math::apply_bps(expected_sol, slippage_bps),
        );

        let buyer = payer.pubkey();
        let buyer_ata = derive_ata(&buyer, mint);
        let bonding_curve_ata = derive_bonding_curve_ata(bonding_curve, mint);
        let (fee_account, _) = derive_fee_account(mint, bonding_curve);

        let mut instructions = Vec::new();

        // 1. Compute budget
        instructions.push(ComputeBudgetInstruction::set_compute_unit_limit(
            DEFAULT_COMPUTE_UNITS,
        ));
        instructions.push(ComputeBudgetInstruction::set_compute_unit_price(
            priority_fee,
        ));

        // 2. Pump sell instruction
        let mut data = Vec::with_capacity(24);
        data.extend_from_slice(&[0x33, 0xe6, 0x85, 0xa4, 0x01, 0x7f, 0x83, 0xad]); // sell discriminator
        data.extend_from_slice(&token_amount.to_le_bytes());
        data.extend_from_slice(&min_sol_out.to_le_bytes());

        let accounts = vec![
            AccountMeta::new_readonly(PUMP_GLOBAL, false),       // global
            AccountMeta::new(fee_account, false),                 // fee_account
            AccountMeta::new_readonly(*mint, false),              // mint
            AccountMeta::new(*bonding_curve, false),              // bonding_curve
            AccountMeta::new(bonding_curve_ata, false),           // bonding_curve_ata
            AccountMeta::new(buyer_ata, false),                   // seller_ata
            AccountMeta::new(buyer, true),                        // seller (signer)
            AccountMeta::new_readonly(system_program::id(), false), // system_program
            AccountMeta::new_readonly(spl_token::id(), false),    // token_program
            AccountMeta::new_readonly(PUMP_EVENT_AUTHORITY, false), // event_authority
            AccountMeta::new_readonly(PUMP_PROGRAM_ID, false),    // pump_program
        ];

        instructions.push(Instruction {
            program_id: PUMP_PROGRAM_ID,
            accounts,
            data,
        });

        info!(
            mint = %mint,
            token_amount,
            min_sol_out,
            priority_fee,
            "Built bonding curve SELL tx"
        );

        let blockhash = rpc
            .get_latest_blockhash()
            .map_err(|e| anyhow::anyhow!("Failed to get blockhash: {}", e))?;

        let message = Message::new(&instructions, Some(&buyer));
        let tx = Transaction::new(&[payer], message, blockhash);

        Ok(tx)
    }

    /// Build a swap transaction on PumpSwap AMM.
    pub fn build_pumpswap_swap(
        rpc: &RpcClient,
        payer: &Keypair,
        mint: &Pubkey,
        pool: &Pubkey,
        side: Side,
        amount: u64,
        slippage_bps: u64,
        priority_fee: u64,
    ) -> Result<Transaction> {
        let buyer = payer.pubkey();
        let buyer_ata = derive_ata(&buyer, mint);
        let (pool_authority, _) = derive_pool_authority(pool);

        let mut instructions = Vec::new();

        instructions.push(ComputeBudgetInstruction::set_compute_unit_limit(
            DEFAULT_COMPUTE_UNITS,
        ));
        instructions.push(ComputeBudgetInstruction::set_compute_unit_price(
            priority_fee,
        ));

        // Create ATA if needed (for buys)
        if side == Side::Buy && rpc.get_account(&buyer_ata).is_err() {
            instructions.push(
                ata_instruction::create_associated_token_account(
                    &buyer,
                    &buyer,
                    mint,
                    &spl_token::id(),
                ),
            );
        }

        // PumpSwap swap instruction
        let discriminator = match side {
            Side::Buy => [0xf8, 0xc6, 0x9e, 0x91, 0xe1, 0x75, 0x87, 0xc8],
            Side::Sell => [0x62, 0xb8, 0x0e, 0xbe, 0x5f, 0x29, 0x22, 0x50],
        };

        let min_out = amount.saturating_sub(
            crate::utils::math::apply_bps(amount, slippage_bps),
        );

        let mut data = Vec::with_capacity(24);
        data.extend_from_slice(&discriminator);
        data.extend_from_slice(&amount.to_le_bytes());
        data.extend_from_slice(&min_out.to_le_bytes());

        // PumpSwap account layout (simplified — may need pool token accounts)
        let accounts = vec![
            AccountMeta::new(buyer, true),                          // user (signer)
            AccountMeta::new(*pool, false),                         // pool
            AccountMeta::new_readonly(pool_authority, false),       // pool_authority
            AccountMeta::new_readonly(*mint, false),                // mint
            AccountMeta::new(buyer_ata, false),                     // user_token_account
            AccountMeta::new_readonly(system_program::id(), false), // system_program
            AccountMeta::new_readonly(spl_token::id(), false),      // token_program
        ];

        instructions.push(Instruction {
            program_id: crate::constants::PUMP_SWAP_PROGRAM_ID,
            accounts,
            data,
        });

        info!(
            mint = %mint,
            pool = %pool,
            side = ?side,
            amount,
            min_out,
            "Built PumpSwap swap tx"
        );

        let blockhash = rpc
            .get_latest_blockhash()
            .map_err(|e| anyhow::anyhow!("Failed to get blockhash: {}", e))?;

        let message = Message::new(&instructions, Some(&buyer));
        let tx = Transaction::new(&[payer], message, blockhash);

        Ok(tx)
    }
}
