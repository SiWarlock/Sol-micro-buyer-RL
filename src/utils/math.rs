use crate::constants::LAMPORTS_PER_SOL;

/// Convert lamports to SOL (floating point, for display only).
pub fn lamports_to_sol(lamports: u64) -> f64 {
    lamports as f64 / LAMPORTS_PER_SOL as f64
}

/// Convert SOL to lamports.
pub fn sol_to_lamports(sol: f64) -> u64 {
    (sol * LAMPORTS_PER_SOL as f64) as u64
}

/// Calculate basis points: (value * bps) / 10_000
/// Returns the fee/adjustment amount.
pub fn apply_bps(value: u64, bps: u64) -> u64 {
    ((value as u128 * bps as u128) / 10_000u128) as u64
}

/// Calculate the amount after subtracting a fee in basis points.
/// Returns: value - fee
pub fn after_fee_bps(value: u64, fee_bps: u64) -> u64 {
    value.saturating_sub(apply_bps(value, fee_bps))
}

/// Calculate percent change between two values in basis points.
/// Returns: ((new - old) / old) * 10_000
/// Positive = gain, negative = loss.
pub fn pct_change_bps(old: u64, new: u64) -> i64 {
    if old == 0 {
        return 0;
    }
    ((new as i128 - old as i128) * 10_000i128 / old as i128) as i64
}

/// Constant-product AMM: calculate output amount for a given input.
/// dy = (y * dx) / (x + dx)
/// Where x = input reserve, y = output reserve, dx = input amount.
pub fn constant_product_output(
    input_reserve: u64,
    output_reserve: u64,
    input_amount: u64,
) -> u64 {
    if input_reserve == 0 || output_reserve == 0 || input_amount == 0 {
        return 0;
    }
    let numerator = output_reserve as u128 * input_amount as u128;
    let denominator = input_reserve as u128 + input_amount as u128;
    (numerator / denominator) as u64
}

/// Calculate price impact in basis points for a constant-product swap.
pub fn price_impact_bps(
    input_reserve: u64,
    output_reserve: u64,
    input_amount: u64,
) -> u64 {
    if input_reserve == 0 || output_reserve == 0 || input_amount == 0 {
        return 0;
    }
    // Spot price = output_reserve / input_reserve
    // Execution price = output / input_amount
    let output = constant_product_output(input_reserve, output_reserve, input_amount);
    let spot_output = (output_reserve as u128 * input_amount as u128) / input_reserve as u128;
    if spot_output == 0 {
        return 0;
    }
    let impact = (spot_output - output as u128) * 10_000u128 / spot_output;
    impact as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lamports_conversion() {
        assert_eq!(lamports_to_sol(1_000_000_000), 1.0);
        assert_eq!(sol_to_lamports(1.0), 1_000_000_000);
        assert_eq!(sol_to_lamports(0.15), 150_000_000);
    }

    #[test]
    fn test_bps() {
        // 1% of 1 SOL = 0.01 SOL
        assert_eq!(apply_bps(1_000_000_000, 100), 10_000_000);
        // After 1% fee on 1 SOL
        assert_eq!(after_fee_bps(1_000_000_000, 100), 990_000_000);
    }

    #[test]
    fn test_pct_change() {
        // 10% gain
        assert_eq!(pct_change_bps(100, 110), 1000);
        // 100% gain
        assert_eq!(pct_change_bps(100, 200), 10000);
        // 50% loss
        assert_eq!(pct_change_bps(100, 50), -5000);
    }

    #[test]
    fn test_constant_product() {
        // Simple AMM: 100 SOL / 100 tokens
        // Buy 10 SOL worth: get 100*10/(100+10) = ~9.09 tokens
        let output = constant_product_output(100, 100, 10);
        assert_eq!(output, 9); // truncated

        // Price impact should be ~9%
        let impact = price_impact_bps(100, 100, 10);
        assert!(impact > 800 && impact < 1100);
    }
}
