use serde::{Deserialize, Serialize};

/// Action decided by the position manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PositionAction {
    /// Hold — no action needed
    Hold,
    /// Sell a specific percentage at target
    SellPct(u64),
    /// Full exit (stop loss or time exit)
    FullExit,
}

/// Reason for an exit.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ExitReason {
    ScalpTarget,
    MoonbagTrigger,
    StopLoss,
    TimeExit,
    CircuitBreaker,
    Manual,
}
