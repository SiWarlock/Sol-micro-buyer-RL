# Microbuyer

A low-latency, self-learning trading bot for Solana [pump.fun](https://pump.fun) microcap tokens. Built in Rust for zero-compromise performance.

Microbuyer streams every token creation and trade event in real-time via Yellowstone gRPC, evaluates them through an adaptive scoring engine, executes trades via Jito MEV-protected bundles, and continuously improves its own strategy from trade outcomes — all without adding a single microsecond to the critical trading path.

---

## Table of Contents

- [Architecture Overview](#architecture-overview)
- [System Design](#system-design)
  - [Streaming Ingest Layer](#1-streaming-ingest-layer)
  - [Hot State Store](#2-hot-state-store)
  - [Risk Gate](#3-risk-gate)
  - [Signal Engine](#4-signal-engine)
  - [Execution Engine](#5-execution-engine)
  - [Position & Exit Management](#6-position--exit-management)
  - [Self-Learning Engine](#7-self-learning-engine)
  - [Monitoring & Dashboard](#8-monitoring--dashboard)
- [Design Decisions & Rationale](#design-decisions--rationale)
- [Project Structure](#project-structure)
- [Setup & Installation](#setup--installation)
- [Configuration Reference](#configuration-reference)
- [Usage](#usage)
- [How Learning Works](#how-learning-works)
- [Risk Warnings](#risk-warnings)

---

## Architecture Overview

```
                              ┌──────────────────────────────────────────────┐
                              │                  Solana Network              │
                              └─────────────────────┬────────────────────────┘
                                                    │ Yellowstone gRPC
                                                    ▼
┌─────────────────────────────────────────────────────────────────────────────────────────────┐
│  INGEST LAYER                                                                               │
│  ┌──────────────┐    ┌──────────────┐    ┌──────────────────┐                               │
│  │  GrpcClient   │───▶│ EventParser  │───▶│ EventNormalizer  │    Exactly-once, dedup,      │
│  │  (auto-recon) │    │ (Anchor CPI) │    │  (bloom filter)  │    discriminator decode       │
│  └──────────────┘    └──────────────┘    └────────┬─────────┘                               │
└───────────────────────────────────────────────────┼─────────────────────────────────────────┘
                                                    │ PumpEvent
                                                    ▼
┌─────────────────────────────────────────────────────────────────────────────────────────────┐
│  HOT STATE                                                                                  │
│  ┌──────────────────────────────────┐    ┌───────────────────────────────────┐              │
│  │   TokenStore (DashMap)            │    │  PositionStore (DashMap)           │              │
│  │   per-token: reserves, trades,    │    │  per-position: entry, PnL,        │              │
│  │   price, volume, lifecycle stage  │    │  hold time, status, partial sells  │              │
│  └────────────────┬─────────────────┘    └───────────────────────────────────┘              │
└───────────────────┼─────────────────────────────────────────────────────────────────────────┘
                    │
    ┌───────────────┼──────────────────┐
    ▼               ▼                  ▼
┌────────┐   ┌─────────────┐   ┌──────────────────┐
│RiskGate│   │SignalEngine  │   │  ExitExecutor    │
│Token2022│   │AdaptiveScore │   │  (every 2s)      │
│Holders │   │Thompson     │   │  TP/SL/moonbag   │
│Age     │   │Sampling     │   │  dynamic params  │
└───┬────┘   └──────┬──────┘   └────────┬─────────┘
    │               │                   │
    └───────┬───────┘                   │
            ▼                           ▼
    ┌──────────────────────────────────────┐
    │          OrderManager                 │
    │  circuit breaker → risk → build →    │
    │  Jito bundle → confirm → position    │
    └──────────────────┬───────────────────┘
                       │ on close
                       ▼
    ┌──────────────────────────────────────┐
    │     LEARNING ENGINE (async, off-path)│
    │  ┌────────────┐ ┌─────────────────┐ │
    │  │AdaptiveScor│ │ThompsonDecider  │ │
    │  │(online LR) │ │(Beta sampling)  │ │
    │  └────────────┘ └─────────────────┘ │
    │  ┌────────────┐ ┌─────────────────┐ │
    │  │ExitOptimzr │ │OutcomeTracker   │ │
    │  │(TP/SL/hold)│ │(JSONL persist)  │ │
    │  └────────────┘ └─────────────────┘ │
    └──────────────────────────────────────┘
```

---

## System Design

### 1. Streaming Ingest Layer

**Files:** `src/ingest/grpc_client.rs`, `event_parser.rs`, `event_normalizer.rs`, `types.rs`

The bot connects to a [Yellowstone gRPC](https://github.com/rpcpool/yellowstone-grpc) endpoint (Geyser plugin) to receive **every transaction** touching the pump.fun and PumpSwap programs in real-time. This is fundamentally different from polling — events arrive within ~200ms of the transaction landing on-chain.

**Why gRPC over JSON-RPC polling?**
Polling `getSignaturesForAddress` + `getTransaction` is rate-limited, introduces 2-5 second latency per cycle, and misses events under load. gRPC streaming via Geyser plugins delivers events at wire speed with zero polling overhead. For a trading bot where being first matters, this is non-negotiable.

**Event Parsing:**
Solana programs emit events via Anchor's CPI discriminator pattern. The `EventParser` decodes raw transaction data using 8-byte discriminators to identify event types:
- `TokenCreated` — a new pump.fun token is minted
- `BondingCurveTrade` — a buy/sell on the bonding curve
- `PumpSwapTrade` — a trade on the post-migration AMM
- `MigrationStarted` / `PoolCreated` — lifecycle transitions

**Deduplication:**
The `EventNormalizer` uses a Bloom filter (capacity 100K, tunable) to achieve exactly-once event delivery. Solana transactions can appear in multiple update messages during leader transitions or reorg corrections. Without dedup, the bot would double-count trades and generate phantom signals.

---

### 2. Hot State Store

**Files:** `src/state/token_store.rs`, `position_store.rs`, `types.rs`

All state is held in-memory using `DashMap` — a lock-free concurrent hashmap. There is no database.

**Why in-memory, not SQLite/Postgres?**
Every microsecond matters in the signal-to-execution path. A database lookup adds 50-500µs of latency. DashMap lookups are ~30ns. The bot tracks at most a few thousand tokens at any time (stale tokens are evicted every 60 seconds), so memory usage is minimal (~1-5MB). Persistence is handled separately for learning data via append-only JSONL files.

**TokenState** tracks per-token:
- Bonding curve reserves (virtual + real SOL and token reserves)
- PumpSwap pool reserves (post-migration)
- Trade statistics (buy/sell counts, volume, unique traders)
- Recent-window aggregates (for feature computation)
- Cached risk assessment results
- Lifecycle stage (`BondingCurve` → `Migrating` → `PumpSwap` → `ExternalDex`)

**PositionState** tracks per-position:
- Entry price, SOL spent, tokens held
- Current price (updated every 2 seconds from token store)
- Unrealized PnL in both lamports and basis points
- Partial sell count and SOL recovered (for moonbag tracking)
- Status enum: `Active`, `Selling`, `Closed`, `Moonbag`

---

### 3. Risk Gate

**Files:** `src/risk/risk_gate.rs`, `token_inspector.rs`, `concentration.rs`, `types.rs`

Every token must pass a multi-layer risk gate before the bot will consider buying. The gate produces a score from 0.0 to 1.0, and rejects tokens scoring below 0.3 or triggering any hard-fail condition.

| Check | What It Detects | Action |
|-------|----------------|--------|
| **Transfer Hook** | Hidden code that executes on every transfer (honeypot) | Hard reject (`score = 0`) |
| **Non-Transferable** | Token cannot be sold | Hard reject |
| **Permanent Delegate** | Creator can seize tokens from any wallet | Hard reject |
| **Transfer Fee** | Token-2022 fee exceeding 50bps | Score × 0.2 |
| **Freeze Authority** | Creator can freeze holder accounts | Score × 0.7 |
| **Mint Authority** | Creator can mint unlimited supply | Score × 0.8 |
| **Holder Concentration** | Single holder >20% or top-10 >60% | Score × 0.3–0.6 |
| **Token Age** | Less than 5 seconds old | Score × 0.5 |
| **No Trades** | Zero buy transactions | Score × 0.4 |

**Why is the risk gate synchronous and blocking?**
Risk checks hit the RPC (fetching token accounts, checking extensions). This adds latency, but the alternative — buying a honeypot — is catastrophically worse. The gate runs once per token and caches results, so subsequent signal evaluations for the same token are instant.

---

### 4. Signal Engine

**Files:** `src/signal/engine.rs`, `scorer.rs`, `features.rs`, `types.rs`

The signal engine computes 8 features from the token's state and produces a buy/skip decision.

**Features computed per evaluation:**

| Feature | Source | What It Measures |
|---------|--------|-----------------|
| `buy_sell_ratio` | Recent trade window | Buy pressure vs sell pressure |
| `recent_buys` | Trade count | Activity level |
| `recent_volume_sol` | Summed SOL | Capital flowing in |
| `price_change_bps` | Reserves delta | Momentum |
| `market_cap_lamports` | Price × supply | Size/stage classification |
| `age_secs` | Creation timestamp | Maturity |
| `unique_buyers` | Unique trader count | Organic interest vs wash trading |
| `risk_score` | Risk gate output | Safety |

**Dual-mode scoring:**
The engine supports two scorers and transitions between them automatically:

1. **Rule-Based Scorer** (cold start): Hand-tuned weighted sum with interpretable thresholds. Used when fewer than 30 trades have been recorded.

2. **Adaptive Scorer** (warm): Online logistic regression that replaces the rule-based weights with learned parameters. Transitions automatically once 30+ outcomes are available.

**Why two scorers instead of just ML?**
The adaptive scorer requires training data (trade outcomes) to learn meaningful weights. On a fresh install, there are zero outcomes. The rule-based scorer provides a reasonable baseline that generates initial trades, which produce the outcomes needed to train the adaptive scorer. This cold-start strategy avoids the chicken-and-egg problem.

**Buy Decision — Thompson Sampling:**
Instead of comparing the score against a fixed threshold (e.g., "buy if score > 0.7"), the engine uses Thompson Sampling. Each score range (bucket) maintains a Beta distribution parameterized by successes (profitable trades) and failures (unprofitable trades). At decision time, the engine samples from the Beta distribution for the token's score bucket and buys if the sample exceeds 0.5.

This achieves principled explore/exploit: score ranges with high historical win rates are exploited (high buy probability), while uncertain ranges are explored (occasional buys to gather data). Over time, the distributions converge and the bot concentrates its capital on proven score ranges.

---

### 5. Execution Engine

**Files:** `src/execution/order_manager.rs`, `tx_builder.rs`, `tx_sender.rs`, `jito_sender.rs`, `confirmer.rs`, `fee_manager.rs`, `pump_accounts.rs`

The execution layer handles the full lifecycle from signal to on-chain transaction.

**Transaction Building (`tx_builder.rs`):**
Constructs real pump.fun and PumpSwap transactions using Anchor CPI instruction format. Handles:
- Bonding curve buy/sell instructions with proper PDA derivation
- PumpSwap constant-product AMM swap instructions
- Associated Token Account creation (if needed)
- Compute budget instructions (unit limit + priority fee)

**PDA Derivation (`pump_accounts.rs`):**
All Program Derived Addresses for pump.fun are computed deterministically:
- Bonding curve PDA: `[b"bonding-curve", mint_pubkey]`
- Associated Token Accounts for curve, user, and fee recipients
- Event authority PDA: `[b"__event_authority"]`

**Priority Fee Manager (`fee_manager.rs`):**
Maintains a rolling window of recent priority fees and recommends the p75 (75th percentile) of the window. This adapts to network congestion dynamically — during high-demand periods, the bot automatically bids higher to ensure landing.

**Jito Bundle Sender (`jito_sender.rs`):**
Submits transactions as Jito bundles for MEV protection:

1. Serializes the trade transaction and a tip transaction as base64
2. Picks a random tip account from the 8 official Jito tip addresses
3. Submits via JSON-RPC to the Jito Block Engine (`/api/v1/bundles`)
4. Falls back to standard RPC if the bundle is rejected or the engine is unavailable

**Why Jito bundles?**
Pump.fun tokens are prime targets for sandwich attacks. Without MEV protection, a bot submitting a buy through the public mempool will be front-run by MEV searchers who jack up the price before the bot's transaction lands, then sell immediately after. Jito bundles bypass the public mempool entirely — the transaction goes directly to the block producer, eliminating sandwich risk. The 10,000 lamport tip (~$0.002) is negligible compared to the cost of being sandwiched.

**Transaction Sending (`tx_sender.rs`):**
Implements a Jito-first strategy: attempts the Jito bundle path, and if it fails (engine down, bundle rejected, timeout), falls back to standard RPC with retry logic. Blockhash expiry is detected and surfaced as a specific error for the caller to handle.

**Transaction Confirmer (`confirmer.rs`):**
After sending, the confirmer runs in a background `tokio::spawn` task, polling `getSignatureStatus` every 400ms until confirmation or 30-second timeout. It fetches full transaction details (compute units, fee, slot) post-confirmation. This runs fully asynchronously — the order manager does not block waiting for confirmation.

---

### 6. Position & Exit Management

**Files:** `src/position/manager.rs`, `exit_executor.rs`, `circuit_breaker.rs`, `types.rs`

**Position Manager:**
Evaluates every open position every 2 seconds and decides one of four actions:

| Priority | Condition | Action | Rationale |
|----------|-----------|--------|-----------|
| 1 | Hold time > max | `FullExit` | Capital recycling — stale positions are opportunity cost |
| 2 | PnL ≤ stop loss | `FullExit` | Capital preservation — cut losers fast |
| 3 | PnL ≥ moonbag trigger (100%) | `SellPct(50%)` | Take profit + hold free upside exposure |
| 4 | PnL ≥ scalp target (10%) | `FullExit` or hold | Quick profit capture |

**Why this exit order?**
Time exits are evaluated first because no amount of profit makes up for capital locked in a dead token. Stop loss is second because risk management trumps profit-taking. Moonbag is third because at 2x, the bot can sell half (recovering its entire cost basis) and ride the remainder for free — this is asymmetric upside with zero downside. Scalp is last because it's the least urgent.

**Dynamic Exit Parameters:**
When the `ExitOptimizer` has enough data (50+ trades), the `PositionManager` reads optimized TP/SL/hold thresholds instead of using static config defaults. This closes the learning loop — the bot adapts its exit strategy based on what has historically worked.

**Circuit Breaker:**
Prevents catastrophic loss by halting trading when:
- **Max positions reached** — don't over-diversify; concentration is needed for meaningful P&L
- **Daily loss limit exceeded** — stop-loss at the portfolio level, not just per-position

Uses `AtomicBool` for lock-free reads from the hot path.

---

### 7. Self-Learning Engine

**Files:** `src/learning/adaptive_scorer.rs`, `thompson.rs`, `exit_optimizer.rs`, `outcome_tracker.rs`

The learning engine is the system's competitive advantage. Every trade produces an outcome, and every outcome improves the next decision. This creates a compounding feedback loop.

**Design Constraint:** Zero latency impact on the trading path. All learning updates happen asynchronously after trades close.

#### Layer 1: Adaptive Scorer (Online Logistic Regression)

Learns which token features predict profitability. Uses stochastic gradient descent (SGD) to update 8 weights online, one outcome at a time.

**How it works at inference (hot path, ~20ns):**
```
score = sigmoid(w₁·f₁ + w₂·f₂ + ... + w₈·f₈ + bias)
```
This is a single dot product followed by a sigmoid — the fastest possible ML inference.

**How it works at training (background, async):**
After each trade closes, the outcome (profitable/unprofitable) and the entry features are used to compute a gradient and update the weights via SGD with a learning rate of 0.01.

**Feature normalization:**
Raw features span vastly different scales (age_secs: 5-3600, market_cap: 10⁹-10¹², buy_sell_ratio: 0-100). Without normalization, the gradient would be dominated by large-scale features. The scorer applies per-feature transformations:
- Log-scale for volume, market cap, buys (compresses exponential distributions)
- Linear scale for ratios and scores
- Clamping to [0, 1] range

**Exponential decay:**
Weights decay toward zero by a factor of 0.999 per update. This means the effective memory window is ~700 trades (half-life ~700). This is critical because pump.fun market dynamics shift constantly — a feature that predicted profitability last week may not predict it this week.

#### Layer 2: Thompson Sampling (Explore/Exploit)

Maintains 10 Beta(α, β) distributions, one per score decile (0.0-0.1, 0.1-0.2, ..., 0.9-1.0).

After each trade, the corresponding bucket's Beta distribution is updated:
- Profitable trade: α += 1 (evidence for success)
- Unprofitable trade: β += 1 (evidence for failure)

At decision time, `sample ~ Beta(α, β)` is drawn and compared to 0.5. Buckets with high win rates produce samples > 0.5 most of the time (exploit), while uncertain buckets produce variable samples (explore).

**Why Thompson Sampling over epsilon-greedy or UCB?**
Epsilon-greedy wastes ε fraction of trades on pure random exploration regardless of certainty. UCB is deterministic and can get stuck in adversarial scenarios. Thompson Sampling naturally concentrates exploration where uncertainty is highest and exploitation where confidence is highest, with elegant theoretical guarantees (asymptotic optimality).

**Self-Contained PRNG:**
Uses a xorshift64 RNG seeded from system time, and implements the Marsaglia-Tsang method for Gamma distribution sampling (Beta(α,β) = Gamma(α)/(Gamma(α)+Gamma(β))). This avoids pulling in the `rand` crate and its transitive dependencies.

#### Layer 3: Exit Optimizer

Computes optimal exit parameters from the distribution of historical trade outcomes:
- **Scalp target:** 75th percentile of max unrealized PnL from winning trades
- **Stop loss:** 25th percentile of max drawdown from losing trades
- **Max hold time:** 90th percentile of hold time from winning trades

**Why percentiles instead of means?**
Means are distorted by outliers (one 100x moonshot trade would pull the scalp target absurdly high). Percentiles are robust estimators that capture "what does a typical good/bad trade look like" while being resistant to extreme values.

**Moonbag trigger:** Set at 2× the scalp target. This ensures the moonbag only triggers for genuinely exceptional moves.

#### Layer 4: Outcome Tracker

Bridges trade closes to all three learning layers. When a position closes:
1. Records the outcome (features, PnL, hold time) to `data/trade_outcomes.jsonl`
2. Triggers SGD weight update in the adaptive scorer
3. Updates the Thompson Sampling Beta distribution
4. Feeds the exit optimizer (which recomputes after every 50 trades)

**Persistence:**
- `data/trade_outcomes.jsonl` — append-only log of every trade outcome, replayed on startup
- `data/model_state.json` — serialized weights, Beta params, exit params (saved every 5 minutes + on shutdown)

---

### 8. Monitoring & Dashboard

**Files:** `src/monitor/telemetry.rs`, `trade_logger.rs`, `types.rs`, `src/dashboard/server.rs`

**Telemetry:** Lock-free atomic counters for events processed, signals generated, trades executed, trades landed, and latency percentiles.

**Trade Logger:** Append-only JSONL log of every trade for post-hoc analysis.

**Web Dashboard:** Axum-based HTTP server (default port 3000) with dark-mode UI showing:
- Live position states
- Token store contents
- Telemetry counters
- CORS-enabled API for custom frontends

---

## Design Decisions & Rationale

| Decision | Why |
|----------|-----|
| **Rust** | Zero-cost abstractions, no GC pauses, ~30ns hash lookups, predictable latency |
| **DashMap over DB** | 30ns lookups vs 50-500µs; bot needs <10MB memory for state |
| **gRPC streaming over RPC polling** | ~200ms event delivery vs 2-5s polling cycles |
| **Jito bundles** | MEV protection eliminates sandwich attacks (~$0.002 tip) |
| **Online learning over batch** | No training pipeline, no model deployment — weights update after every trade |
| **Thompson Sampling over fixed threshold** | Principled explore/exploit with convergence guarantees |
| **Exponential decay everywhere** | Market regime adaptation; 700-trade effective memory window |
| **Async learning, sync trading** | Learning adds 0ns to the signal→execute path |
| **Rule-based cold start** | Bootstraps the ML scorer's training data with reasonable baseline |
| **JSONL persistence** | Append-only, crash-safe, human-readable, no schema migrations |
| **Moonbag strategy** | Recovers cost basis at 2x, then rides remainder for free upside |
| **Dynamic exit params** | Static TP/SL cannot adapt to changing volatility regimes |

---

## Project Structure

```
src/
├── main.rs                      # Entry point, wiring, event loop, graceful shutdown
├── config.rs                    # Environment-based configuration
├── constants.rs                 # Program IDs, fee params, thresholds
├── error.rs                     # Error types
│
├── ingest/                      # Streaming data pipeline
│   ├── grpc_client.rs           # Yellowstone gRPC connection + auto-reconnect
│   ├── event_parser.rs          # Anchor CPI discriminator decoder
│   ├── event_normalizer.rs      # Bloom filter deduplication
│   └── types.rs                 # PumpEvent, TokenLifecycle enums
│
├── state/                       # In-memory state stores
│   ├── token_store.rs           # DashMap<Pubkey, TokenState>
│   ├── position_store.rs        # DashMap<String, PositionState>
│   └── types.rs                 # TokenState, PositionState, DailyStats
│
├── risk/                        # Token safety analysis
│   ├── risk_gate.rs             # Composite risk scorer
│   ├── token_inspector.rs       # Token-2022 extension checker
│   ├── concentration.rs         # Holder distribution analysis
│   └── types.rs                 # RiskAssessment, ExtensionInfo
│
├── signal/                      # Signal generation
│   ├── engine.rs                # Dual-mode evaluator (rule-based + ML)
│   ├── scorer.rs                # Rule-based weighted scorer
│   ├── features.rs              # Feature computation from TokenState
│   └── types.rs                 # TokenFeatures, Signal, SignalDecision
│
├── execution/                   # Trade execution
│   ├── order_manager.rs         # Signal → risk → build → send → confirm
│   ├── tx_builder.rs            # Pump.fun Anchor CPI instruction builder
│   ├── tx_sender.rs             # Jito-first → RPC fallback sender
│   ├── jito_sender.rs           # Jito Block Engine bundle submission
│   ├── confirmer.rs             # Async transaction confirmation
│   ├── fee_manager.rs           # Rolling priority fee percentiles
│   └── pump_accounts.rs         # PDA derivation helpers
│
├── position/                    # Position & exit management
│   ├── manager.rs               # TP/SL/moonbag/time evaluator (dynamic params)
│   ├── exit_executor.rs         # Periodic sell loop (every 2s)
│   ├── circuit_breaker.rs       # Daily loss limit + max positions
│   └── types.rs                 # PositionAction, ExitReason
│
├── learning/                    # Self-learning engine
│   ├── adaptive_scorer.rs       # Online logistic regression (SGD)
│   ├── thompson.rs              # Thompson Sampling (Beta distributions)
│   ├── exit_optimizer.rs        # Dynamic TP/SL/hold time optimizer
│   └── outcome_tracker.rs       # Outcome recording + model persistence
│
├── monitor/                     # Telemetry & logging
│   ├── telemetry.rs             # Lock-free atomic counters
│   ├── trade_logger.rs          # JSONL trade log
│   └── types.rs                 # TradeRecord, TelemetrySnapshot
│
├── dashboard/                   # Web dashboard
│   └── server.rs                # Axum HTTP server (dark-mode UI)
│
└── utils/                       # Shared utilities
    └── math.rs                  # BPS, percentage, constant-product math
```

---

## Setup & Installation

### Prerequisites

- **Rust** 1.75+ (install via [rustup](https://rustup.rs/))
- **Solana CLI** (optional, for wallet management)
- A **Yellowstone gRPC endpoint** ([Helius](https://helius.dev), [Triton](https://triton.one), or self-hosted)
- A **funded Solana wallet** (private key in base58 format)

### Step 1: Clone & Build

```bash
git clone https://github.com/youruser/microbuyer.git
cd microbuyer
cargo build --release
```

The release build enables LTO and full optimization (`opt-level = 3`), producing a single static binary at `target/release/microbuyer`.

### Step 2: Create Environment File

```bash
cp .env.example .env
```

Create a `.env` file in the project root with the following variables:

```env
# ── Required ───────────────────────────────────────────
RPC_ENDPOINT=https://your-solana-rpc.com
GRPC_ENDPOINT=https://your-yellowstone-grpc.com
GRPC_TOKEN=your-grpc-auth-token
WALLET_PRIVATE_KEY=your-base58-encoded-private-key

# ── Optional (with defaults) ──────────────────────────

# Trading Parameters
POSITION_SIZE_SOL=0.15          # SOL per trade (default: 0.15)
MAX_DAILY_LOSS_SOL=1.0          # Daily loss limit before circuit breaker trips (default: 1.0)
MAX_POSITIONS=10                # Max concurrent open positions (default: 10)
MAX_HOLD_TIME_SECS=1800         # Max hold time before time exit (default: 1800 = 30 min)
SCALP_TARGET_BPS=1000           # Take profit target in BPS (default: 1000 = 10%)
MOONBAG_TRIGGER_BPS=10000       # Moonbag trigger in BPS (default: 10000 = 100% / 2x)
MOONBAG_SELL_PCT=50             # Percentage to sell at moonbag trigger (default: 50%)
SLIPPAGE_BPS=500                # Max slippage tolerance in BPS (default: 500 = 5%)

# Jito MEV Protection
JITO_BLOCK_ENGINE_URL=https://mainnet.block-engine.jito.wtf
JITO_TIP_LAMPORTS=10000         # Tip per bundle in lamports (default: 10000)

# Mode
PAPER_TRADE=true                # Paper trade mode — no real transactions (default: true)
DASHBOARD_PORT=3000             # Web dashboard port (default: 3000)

# Logging
RUST_LOG=microbuyer=info        # Log level (debug for verbose output)
```

### Step 3: Create Data Directory

```bash
mkdir -p data
```

This directory stores learning state:
- `data/trade_outcomes.jsonl` — historical trade outcomes
- `data/model_state.json` — serialized model weights

### Step 4: Run in Paper Trade Mode

```bash
PAPER_TRADE=true cargo run --release
```

Or using the pre-built binary:

```bash
./target/release/microbuyer
```

You should see:

```
╔══════════════════════════════════════════╗
║        MICROBUYER v0.1.0                ║
╠══════════════════════════════════════════╣
║    MODE: PAPER TRADE (no real orders)    ║
║    Position: 0.15 SOL                    ║
║    Max Loss:  1 SOL/day                  ║
║    Max Pos:   10                         ║
║    Jito Tip:  10000 lamports             ║
╚══════════════════════════════════════════╝
No historical trades — starting cold
Event loop starting — streaming from gRPC...
```

### Step 5: Monitor via Dashboard

Open `http://localhost:3000` in your browser for the live dashboard.

### Step 6: Go Live (When Ready)

```bash
PAPER_TRADE=false cargo run --release
```

> **⚠️ WARNING:** Live mode executes real transactions with real SOL. Start with a small `POSITION_SIZE_SOL` and verify the paper trade results before going live.

### Graceful Shutdown

Press `Ctrl+C` to stop the bot. The shutdown handler will:
1. Save model state to `data/model_state.json`
2. Exit cleanly with a farewell message

---

## Configuration Reference

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `RPC_ENDPOINT` | string | **required** | Solana RPC endpoint URL |
| `GRPC_ENDPOINT` | string | **required** | Yellowstone gRPC endpoint URL |
| `GRPC_TOKEN` | string | **required** | Authentication token for gRPC |
| `WALLET_PRIVATE_KEY` | string | **required** | Base58-encoded wallet private key |
| `JITO_BLOCK_ENGINE_URL` | string | `https://mainnet.block-engine.jito.wtf` | Jito Block Engine URL |
| `JITO_TIP_LAMPORTS` | u64 | `10000` | Jito tip per bundle (lamports) |
| `POSITION_SIZE_SOL` | f64 | `0.15` | SOL to spend per trade |
| `MAX_DAILY_LOSS_SOL` | f64 | `1.0` | Daily loss limit before halting |
| `MAX_POSITIONS` | usize | `10` | Max concurrent positions |
| `MAX_HOLD_TIME_SECS` | u64 | `1800` | Max position hold time |
| `SCALP_TARGET_BPS` | u64 | `1000` | Take profit target (basis points) |
| `MOONBAG_TRIGGER_BPS` | u64 | `10000` | Moonbag sell trigger (basis points) |
| `MOONBAG_SELL_PCT` | u64 | `50` | Percentage to sell at moonbag |
| `SLIPPAGE_BPS` | u64 | `500` | Max acceptable slippage |
| `PAPER_TRADE` | bool | `true` | Paper trade mode (no real txs) |
| `DASHBOARD_PORT` | u16 | `3000` | Web dashboard port |

---

## Usage

### Paper Trading (Recommended First)

```bash
PAPER_TRADE=true RUST_LOG=microbuyer=info cargo run --release
```

Watch the logs for signals, paper trades, and exit decisions. Let it run for several hours to accumulate learning data. Check `data/trade_outcomes.jsonl` to review simulated trade outcomes.

### Live Trading

```bash
PAPER_TRADE=false POSITION_SIZE_SOL=0.1 MAX_DAILY_LOSS_SOL=0.5 cargo run --release
```

Start with conservative parameters and scale up as confidence grows.

### Viewing Logs

```bash
# Verbose mode (see feature scores, risk checks, learning updates)
RUST_LOG=microbuyer=debug cargo run --release

# JSON structured logs
RUST_LOG=microbuyer=info cargo run --release 2>&1 | jq .
```

### Analyzing Trade History

```bash
# Count total trades
wc -l data/trade_outcomes.jsonl

# Show profitable trades
cat data/trade_outcomes.jsonl | jq 'select(.profitable == true)'

# Win rate
cat data/trade_outcomes.jsonl | jq -s '[.[] | .profitable] | (map(select(. == true)) | length) as $w | length as $t | "\($w)/\($t) = \($w * 100 / $t)%"'
```

---

## How Learning Works

### Cold Start (Trades 0-29)

The bot uses the **rule-based scorer** with hand-tuned weights and a fixed buy threshold. This generates initial trades whose outcomes bootstrap the learning engine.

### Warm-Up (Trades 30-49)

The **adaptive scorer** activates. Its weights are initialized from the rule-based scorer's weights, giving it a head start. Thompson Sampling begins with uniform priors (Beta(1,1) for each bucket), so exploration is high.

### Steady State (Trades 50+)

All three learning layers are active:
- **Adaptive scorer** weights have converged to reflect the current market regime
- **Thompson Sampling** distributions have tightened — exploitation dominates, with targeted exploration of uncertain score ranges
-Exit optimizer** has computed optimized TP/SL/hold parameters and feeds them live to the position manager

### Persistence Across Restarts

On startup, the bot replays `data/trade_outcomes.jsonl` to reconstruct all model state. This means learning progress is never lost across restarts.

Model state is also saved every 5 minutes and on graceful shutdown (`Ctrl+C`).

---

## Risk Warnings

> **⚠️ This is experimental software. Trading cryptocurrency involves substantial risk of loss.**

- **No guarantee of profit.** Past performance of the learning engine does not predict future results.
- **Smart contract risk.** Pump.fun's programs can change without notice.
- **Network risk.** Solana network congestion can cause transactions to fail or land late.
- **MEV risk.** While Jito bundles mitigate sandwiching, they do not eliminate all MEV.
- **Liquidity risk.** Microcap tokens can become illiquid instantly.
- **Start with paper trade mode.** Always validate the bot's behavior before committing real capital.
- **Use a dedicated wallet.** Never use your main wallet. Fund a separate wallet with only the capital you can afford to lose.

---

## License

MIT
