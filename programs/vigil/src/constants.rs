//! Seeds and the acceptance rules for Phoenix trader accounts.

use phoenix_cpi::{
    CAPABILITY_CAN_DEPOSIT, CAPABILITY_CAN_PLACE_MARKET, CAPABILITY_CAN_RISK_INCREASE,
    CAPABILITY_CAN_WITHDRAW,
};

/// `Pool` PDA: `["pool", usdc_mint]`.
pub const POOL_SEED: &[u8] = b"pool";
/// The pool's USDC token account: `["pool_usdc", pool]`, owned by the pool PDA.
pub const POOL_USDC_SEED: &[u8] = b"pool_usdc";
/// The pool's PhUSD transit token account: `["pool_phusd", pool]`, owned by the pool PDA.
pub const POOL_PHUSD_SEED: &[u8] = b"pool_phusd";
/// `MarginAccount` PDA: `["margin", pool, owner]`.
pub const MARGIN_SEED: &[u8] = b"margin";
/// Authority of the user's trading Phoenix account: `["trade", pool, owner]`.
pub const TRADE_SEED: &[u8] = b"trade";
/// Authority of the user's hedge Phoenix account: `["hedge", pool, owner]`.
pub const HEDGE_SEED: &[u8] = b"hedge";
/// PhUSD transit token account of the trade authority: `["trade_phusd", margin_account]`.
pub const TRADE_PHUSD_SEED: &[u8] = b"trade_phusd";

/// Vigil only uses the cross account of each authority: `pda_index = 0`,
/// `subaccount_index = 0`. Phoenix activates no other `pda_index` while the
/// exchange is gated.
pub const TRADER_PDA_INDEX: u8 = 0;
pub const TRADER_SUBACCOUNT_INDEX: u8 = 0;

/// Capabilities both Phoenix accounts must hold before they are linked.
///
/// An account registered on mainnet but not activated by Phoenix's onboarder
/// has flags `0x6` (limit and market only): it can neither receive a deposit
/// nor return one, so linking it would strand the pool's USDC.
pub const REQUIRED_TRADER_CAPABILITIES: u32 = CAPABILITY_CAN_PLACE_MARKET
    | CAPABILITY_CAN_RISK_INCREASE
    | CAPABILITY_CAN_DEPOSIT
    | CAPABILITY_CAN_WITHDRAW;

/// Accepted `max_positions` of a linked cross account.
///
/// Registration is permissionless, so a stranger can pre-create our PDA's
/// account with a capacity of its choosing. The bounds are the ones Phoenix's
/// own onboarding API enforces (`docs.phoenix.trade`, sdk/register: "between
/// 32 and 128"); our design said "in range" without giving the range.
pub const MIN_TRADER_MAX_POSITIONS: u32 = 32;
pub const MAX_TRADER_MAX_POSITIONS: u32 = 128;

// ---------------------------------------------------------------------------
// Collateral side (registry, calendar, escrow, allowlist), added 2026-12-02.
// These seeds are frozen like the ones above (docs/contracts/program-interface.md).
// ---------------------------------------------------------------------------

/// `Asset` PDA, one per collateral mint: `["asset", pool, mint]`.
pub const ASSET_SEED: &[u8] = b"asset";
/// `Calendar` PDA, one per pool: `["calendar", pool]`.
pub const CALENDAR_SEED: &[u8] = b"calendar";
/// Escrow token account of one collateral mint for one margin account:
/// `["escrow", margin_account, mint]`, token authority = the margin account PDA.
pub const ESCROW_SEED: &[u8] = b"escrow";
/// `Allowed` PDA of the guarded launch: `["allowed", pool, owner]`.
pub const ALLOWED_SEED: &[u8] = b"allowed";

/// Collateral positions a margin account can hold (distinct mints).
pub const MAX_COLLATERAL_POSITIONS: usize = 8;
/// Event windows stored per asset.
pub const MAX_EVENT_WINDOWS: usize = 8;
/// Full-closure days a calendar can hold.
pub const MAX_CALENDAR_CLOSURES: usize = 48;
/// Early-close days (13:00 ET) a calendar can hold.
pub const MAX_CALENDAR_EARLY_CLOSES: usize = 16;

/// Layout of `MarginAccount` written by this program. Version 1 is the first
/// layout (`docs/g0-local.md`), without collateral positions, version 2 adds the positions,
/// version 3 (lender pool) adds `debt_shares`, version 4 (hedging slice)
/// adds `hedge_floor_bps`, version 5 (recovery slice) adds `recovery`;
/// `migrate_margin_account` reallocates a version 1, 2, 3 or 4 account to
/// this one.
pub const MARGIN_LAYOUT_VERSION: u8 = 5;
/// Size of a version 1 `MarginAccount`, discriminator included: five keys,
/// two u64 counters, `linked`, four bumps.
pub const MARGIN_ACCOUNT_V1_LEN: usize = 8 + 5 * 32 + 2 * 8 + 1 + 4;
/// Size of a version 2 `MarginAccount`: version 1, `layout_version`, eight
/// `(mint, amount)` positions.
pub const MARGIN_ACCOUNT_V2_LEN: usize = MARGIN_ACCOUNT_V1_LEN + 1 + MAX_COLLATERAL_POSITIONS * 40;
/// Size of a version 3 `MarginAccount`: version 2 and `debt_shares: u128`.
pub const MARGIN_ACCOUNT_V3_LEN: usize = MARGIN_ACCOUNT_V2_LEN + 16;
/// Size of a version 4 `MarginAccount`: version 3 and `hedge_floor_bps: [u16; 8]`.
pub const MARGIN_ACCOUNT_V4_LEN: usize = MARGIN_ACCOUNT_V3_LEN + 2 * MAX_COLLATERAL_POSITIONS;

/// Basis points in one.
pub const BPS: u16 = 10_000;
/// Fixed-point scale of an effective ScaledUiAmount multiplier: the stored
/// integer is `floor(multiplier * 10^12)`.
pub const MULTIPLIER_SCALE: u64 = 1_000_000_000_000;
/// The `PRE` overlay: this many seconds before a session boundary, the lower
/// of the current and the next session's weights applies (the exit clock's sessions).
pub const PRE_WINDOW_SECONDS: i64 = 15 * 60;

// ---------------------------------------------------------------------------
// Valuation (with the two clocks and CORPORATE_ACTION), added 2026-12-02.
// ---------------------------------------------------------------------------

/// An oracle spot write older than this many slots is not counted (Phoenix's
/// own `stale_threshold` on every equity perp, measured read-only on mainnet, 1 to 2 Dec 2026).
pub const ORACLE_STALE_SLOTS: u64 = 50;
/// Fresh oracle writes the index needs; fewer and the price is stale.
pub const MIN_FRESH_ORACLES: usize = 3;
/// Length of the detected `CORPORATE_ACTION` window after a change takes effect.
pub const CORPORATE_ACTION_SECONDS: i64 = 24 * 60 * 60;
/// Default `Asset::deviation_limit_bps`.
pub const DEFAULT_DEVIATION_LIMIT_BPS: u16 = 100;
/// Default `Asset::band_margin_bps`.
pub const DEFAULT_BAND_MARGIN_BPS: u16 = 50;
/// Default `Asset::corporate_action_threshold_bps` (1%: a split, not a dividend).
pub const DEFAULT_CORPORATE_ACTION_THRESHOLD_BPS: u16 = 100;

// ---------------------------------------------------------------------------
// Lender pool, added 2026-12-02. The seed is frozen like the
// ones above. Rules and bounds: `crate::lending`, docs/pool.md.
// ---------------------------------------------------------------------------

/// `LenderPosition` PDA, one per lender: `["lender", pool, owner]`.
pub const LENDER_SEED: &[u8] = b"lender";

/// Seconds in the year of the rate curve (365 days).
pub const SECONDS_PER_YEAR: u64 = 365 * 24 * 60 * 60;
/// Highest borrow rate a curve may reach (at 100% utilisation), bps per year.
pub const MAX_BORROW_RATE_BPS: u32 = 10_000;
/// Highest value of any cap, USDC atoms (10 million USDC). With
/// `MAX_BORROW_RATE_BPS`, keeps every quantity of the books inside u128 for
/// ten years of per-second compounding (docs/pool.md, "Precision and overflow").
pub const CAP_LIMIT: u64 = 10_000_000_000_000;
/// Virtual shares and virtual assets of the share price: a share is worth
/// `(assets + 1) / (shares + 1_000)` atoms, so the first lender gets 1,000
/// shares per atom and rounding can take at most one share's worth from anyone.
pub const VIRTUAL_SHARES: u128 = 1_000;
pub const VIRTUAL_ASSETS: u128 = 1;

/// Parameters `init_pool` writes (the guarded launch).
pub const LAUNCH_MAX_TOTAL_LENT: u64 = 200_000_000;
/// No borrowing until the admin sets the two debt caps.
pub const LAUNCH_MAX_TOTAL_DEBT: u64 = 0;
pub const LAUNCH_MAX_DEBT_PER_ACCOUNT: u64 = 0;
pub const LAUNCH_BASE_RATE_BPS: u16 = 200;
pub const LAUNCH_SLOPE_BELOW_BPS: u16 = 1_000;
pub const LAUNCH_KINK_BPS: u16 = 8_000;
pub const LAUNCH_SLOPE_ABOVE_BPS: u16 = 6_000;
pub const LAUNCH_RESERVE_FACTOR_BPS: u16 = 1_000;
/// Borrowing ceiling: `borrow` is refused when it would take the
/// pool's utilisation above this, so that hedges keep pool liquidity for
/// their margin; the hedge instructions are not bound by it.
pub const LAUNCH_MAX_UTILISATION_BPS: u16 = 5_000;
/// `sweep`'s slippage cap at launch, bps of the reference price (the hedge
/// tests' 1%); the admin sets it with `set_lending_params`.
pub const LAUNCH_SWEEP_SLIPPAGE_BPS: u16 = 100;

// ---------------------------------------------------------------------------
// Hedging, added 2026-12-02. The seed is frozen like the ones
// above. Rules: `crate::hedge`, docs/hedge.md.
// ---------------------------------------------------------------------------

/// The hedge authority's PhUSD token account, one per margin account:
/// `["hedge_phusd", margin_account]`, token authority = the hedge authority.
/// Created by the first `rebalance_hedge` that moves margin.
pub const HEDGE_PHUSD_SEED: &[u8] = b"hedge_phusd";
/// Highest `hedge_margin` a row may ask, bps of the hedged notional (the
/// calibration publishes up to 14,400 for an earnings night).
pub const MAX_HEDGE_MARGIN_BPS: u16 = 50_000;
/// Highest slippage cap of a hedge order, bps of the valuation price.
pub const MAX_HEDGE_SLIPPAGE_BPS: u16 = 2_000;
/// Highest fee `rebalance_hedge` pays its caller, bps of the notional traded.
pub const MAX_REBALANCE_FEE_BPS: u16 = 100;
/// Highest liquidation bonus, bps.
pub const MAX_LIQ_BONUS_BPS: u16 = 2_000;
/// Allowance for Phoenix's taker fee in the cost of a hedge trade, bps of
/// the notional (mainnet charges 3.5 bps on equity perps, measured read-only, 1 to 2 Dec 2026).
pub const TAKER_FEE_ALLOWANCE_BPS: u32 = 10;
/// Smallest margin return, USDC atoms: two of Phoenix's $0.50 withdrawal
/// fees, so that returning margin never costs the borrower more than it frees.
/// It applies while a hedge lives (partial shrinks, top-ups); a hedge
/// released to zero in an otherwise flat hedge account returns everything
/// (`hedge::release_all`). `sweep`'s write-off also reads it: a hedge account
/// with less than this (1 USDC) withdrawable no longer blocks a write-off.
pub const MIN_MARGIN_RETURN: u64 = 1_000_000;

// ---------------------------------------------------------------------------
// Atomic unwind, added 2026-12-03. Rules: `instructions::collateral`,
// docs/unwind.md.
// ---------------------------------------------------------------------------

/// The instructions sysvar, which `begin_unwind` reads to find its `end_unwind`.
pub const INSTRUCTIONS_SYSVAR_ID: anchor_lang::prelude::Pubkey =
    anchor_lang::pubkey!("Sysvar1nstructions1111111111111111111111111");
