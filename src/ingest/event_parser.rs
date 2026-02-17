use chrono::Utc;
use solana_sdk::pubkey::Pubkey;
use solana_sdk::signature::Signature;
use tracing::debug;
use yellowstone_grpc_proto::prelude::{
    SubscribeUpdate, subscribe_update::UpdateOneof,
    SubscribeUpdateTransaction,
};

use crate::constants::{PUMP_PROGRAM_ID, PUMP_SWAP_PROGRAM_ID};
use super::types::*;

/// Parse Yellowstone gRPC SubscribeUpdate into typed PumpEvents.
pub struct EventParser;

impl EventParser {
    /// Parse a gRPC SubscribeUpdate into zero or more typed PumpEvents.
    pub fn parse(update: &SubscribeUpdate) -> Vec<PumpEvent> {
        let mut events = Vec::new();

        let Some(ref update_oneof) = update.update_oneof else {
            return events;
        };

        match update_oneof {
            UpdateOneof::Transaction(tx_update) => {
                Self::parse_transaction(tx_update, &mut events);
            }
            _ => {} // We only care about transactions
        }

        events
    }

    fn parse_transaction(
        tx_update: &SubscribeUpdateTransaction,
        events: &mut Vec<PumpEvent>,
    ) {
        let Some(ref tx_info) = tx_update.transaction else {
            return;
        };

        let slot = tx_update.slot;
        let timestamp = Utc::now();

        // Extract signature
        let signature = if tx_info.signature.len() == 64 {
            Signature::try_from(tx_info.signature.as_slice())
                .unwrap_or_default()
        } else {
            Signature::default()
        };

        let Some(ref tx) = tx_info.transaction else {
            return;
        };

        let Some(ref message) = tx.message else {
            return;
        };

        // Build account keys list
        let account_keys: Vec<Pubkey> = message
            .account_keys
            .iter()
            .filter_map(|k| {
                if k.len() == 32 {
                    Some(Pubkey::try_from(k.as_slice()).unwrap_or_default())
                } else {
                    None
                }
            })
            .collect();

        let pump_id = PUMP_PROGRAM_ID;
        let pumpswap_id = PUMP_SWAP_PROGRAM_ID;

        // Parse each instruction
        for ix in &message.instructions {
            let program_idx = ix.program_id_index as usize;
            let program_id = account_keys.get(program_idx).copied().unwrap_or_default();

            if program_id == pump_id {
                Self::parse_pump_instruction(
                    &ix.data,
                    &ix.accounts,
                    &account_keys,
                    slot,
                    signature,
                    timestamp,
                    events,
                );
            } else if program_id == pumpswap_id {
                Self::parse_pumpswap_instruction(
                    &ix.data,
                    &ix.accounts,
                    &account_keys,
                    slot,
                    signature,
                    timestamp,
                    events,
                );
            }
        }
    }

    fn parse_pump_instruction(
        data: &[u8],
        accounts: &[u8],
        account_keys: &[Pubkey],
        slot: u64,
        signature: Signature,
        timestamp: chrono::DateTime<Utc>,
        events: &mut Vec<PumpEvent>,
    ) {
        if data.len() < 8 {
            return;
        }

        // Pump program uses 8-byte Anchor discriminators
        let discriminator = &data[..8];

        match discriminator {
            // Create instruction discriminator
            [0x18, 0x1e, 0xc8, 0x28, 0x05, 0x1c, 0x07, 0x77] => {
                debug!(slot, sig = %signature, "Pump: Token creation");

                let mint = Self::get_account(accounts, 0, account_keys);
                let creator = Self::get_account(accounts, 7, account_keys);
                let bonding_curve = Self::get_account(accounts, 2, account_keys);

                events.push(PumpEvent::TokenCreated(TokenCreatedEvent {
                    slot,
                    signature,
                    timestamp,
                    mint,
                    creator,
                    name: String::new(),
                    symbol: String::new(),
                    uri: String::new(),
                    bonding_curve,
                    virtual_sol_reserves: 0,
                    virtual_token_reserves: 0,
                }));
            }

            // Buy instruction discriminator
            [0x66, 0x06, 0x3d, 0x12, 0x01, 0xda, 0xeb, 0xea] => {
                debug!(slot, sig = %signature, "Pump: Buy");

                let mint = Self::get_account(accounts, 2, account_keys);
                let trader = Self::get_account(accounts, 6, account_keys);

                // Parse amounts from instruction data (after 8-byte discriminator)
                let (token_amount, max_sol) = if data.len() >= 24 {
                    let tok = u64::from_le_bytes(data[8..16].try_into().unwrap_or_default());
                    let sol = u64::from_le_bytes(data[16..24].try_into().unwrap_or_default());
                    (tok, sol)
                } else {
                    (0, 0)
                };

                events.push(PumpEvent::BondingCurveTrade(TradeEvent {
                    slot,
                    signature,
                    timestamp,
                    mint,
                    trader,
                    side: TradeSide::Buy,
                    sol_amount: max_sol,
                    token_amount,
                    virtual_sol_reserves: None,
                    virtual_token_reserves: None,
                    real_sol_reserves: None,
                    real_token_reserves: None,
                    venue: TradeVenue::BondingCurve,
                }));
            }

            // Sell instruction discriminator
            [0x33, 0xe6, 0x85, 0xa4, 0x01, 0x7f, 0x83, 0xad] => {
                debug!(slot, sig = %signature, "Pump: Sell");

                let mint = Self::get_account(accounts, 2, account_keys);
                let trader = Self::get_account(accounts, 6, account_keys);

                let (token_amount, min_sol) = if data.len() >= 24 {
                    let tok = u64::from_le_bytes(data[8..16].try_into().unwrap_or_default());
                    let sol = u64::from_le_bytes(data[16..24].try_into().unwrap_or_default());
                    (tok, sol)
                } else {
                    (0, 0)
                };

                events.push(PumpEvent::BondingCurveTrade(TradeEvent {
                    slot,
                    signature,
                    timestamp,
                    mint,
                    trader,
                    side: TradeSide::Sell,
                    sol_amount: min_sol,
                    token_amount,
                    virtual_sol_reserves: None,
                    virtual_token_reserves: None,
                    real_sol_reserves: None,
                    real_token_reserves: None,
                    venue: TradeVenue::BondingCurve,
                }));
            }

            // Withdraw (migration) discriminator
            [0xb7, 0x12, 0x46, 0x9c, 0x94, 0x6d, 0xa1, 0x22] => {
                debug!(slot, sig = %signature, "Pump: Migration");

                let mint = Self::get_account(accounts, 0, account_keys);
                let bonding_curve = Self::get_account(accounts, 1, account_keys);

                events.push(PumpEvent::MigrationStarted(MigrationEvent {
                    slot,
                    signature,
                    timestamp,
                    mint,
                    bonding_curve,
                    pool: Pubkey::default(),
                }));
            }

            _ => {}
        }
    }

    fn parse_pumpswap_instruction(
        data: &[u8],
        accounts: &[u8],
        account_keys: &[Pubkey],
        slot: u64,
        signature: Signature,
        timestamp: chrono::DateTime<Utc>,
        events: &mut Vec<PumpEvent>,
    ) {
        if data.len() < 8 {
            return;
        }

        let discriminator = &data[..8];

        // PumpSwap buy/sell (swap instruction)
        match discriminator {
            // Buy on PumpSwap AMM
            [0xf8, 0xc6, 0x9e, 0x91, 0xe1, 0x75, 0x87, 0xc8] |
            // Sell on PumpSwap AMM
            [0x62, 0xb8, 0x0e, 0xbe, 0x5f, 0x29, 0x22, 0x50] => {
                debug!(slot, sig = %signature, "PumpSwap: Swap");

                let side = if discriminator[0] == 0xf8 {
                    TradeSide::Buy
                } else {
                    TradeSide::Sell
                };

                let mint = Self::get_account(accounts, 3, account_keys);

                events.push(PumpEvent::PumpSwapTrade(TradeEvent {
                    slot,
                    signature,
                    timestamp,
                    mint,
                    trader: Self::get_account(accounts, 0, account_keys),
                    side,
                    sol_amount: 0,
                    token_amount: 0,
                    virtual_sol_reserves: None,
                    virtual_token_reserves: None,
                    real_sol_reserves: None,
                    real_token_reserves: None,
                    venue: TradeVenue::PumpSwap,
                }));
            }

            // Create pool
            [0xe9, 0x92, 0xd1, 0x5c, 0xc3, 0x49, 0x20, 0xd9] => {
                debug!(slot, sig = %signature, "PumpSwap: Pool created");

                events.push(PumpEvent::PoolCreated(PoolCreatedEvent {
                    slot,
                    signature,
                    timestamp,
                    mint: Self::get_account(accounts, 3, account_keys),
                    pool: Self::get_account(accounts, 1, account_keys),
                    sol_reserve: 0,
                    token_reserve: 0,
                }));
            }

            _ => {}
        }
    }

    /// Safely get an account pubkey from the accounts index array.
    fn get_account(accounts: &[u8], idx: usize, keys: &[Pubkey]) -> Pubkey {
        accounts
            .get(idx)
            .and_then(|&i| keys.get(i as usize))
            .copied()
            .unwrap_or_default()
    }
}
