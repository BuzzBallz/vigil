//! Events, one per state change, for the keeper and the front end.

use anchor_lang::prelude::*;

#[event]
pub struct PoolInitialized {
    pub pool: Pubkey,
    pub admin: Pubkey,
    pub usdc_mint: Pubkey,
    pub phusd_mint: Pubkey,
}

#[event]
pub struct MarginAccountOpened {
    pub margin_account: Pubkey,
    pub pool: Pubkey,
    pub owner: Pubkey,
    pub trade_authority: Pubkey,
    pub hedge_authority: Pubkey,
}

#[event]
pub struct PhoenixLinked {
    pub margin_account: Pubkey,
    pub trade_trader: Pubkey,
    pub hedge_trader: Pubkey,
    pub position_authority: Pubkey,
}

// ---------------------------------------------------------------------------
// Collateral side, 2026-12-02.
// ---------------------------------------------------------------------------

#[event]
pub struct PoolSwitchesSet {
    pub pool: Pubkey,
    pub guarded: bool,
    pub deposits_paused: bool,
    pub borrowing_paused: bool,
}

#[event]
pub struct OwnerAllowed {
    pub pool: Pubkey,
    pub owner: Pubkey,
}

#[event]
pub struct OwnerRevoked {
    pub pool: Pubkey,
    pub owner: Pubkey,
}

#[event]
pub struct AssetListed {
    pub pool: Pubkey,
    pub asset: Pubkey,
    pub mint: Pubkey,
    pub token_program: Pubkey,
    pub decimals: u8,
}

#[event]
pub struct AssetConfigSet {
    pub asset: Pubkey,
    pub deposits_paused: bool,
    pub borrowing_frozen: bool,
    pub delisted: bool,
    pub cap_raw: u64,
}

#[event]
pub struct WeightTableSet {
    pub asset: Pubkey,
    pub risk_params_version: u32,
    pub risk_params_hash: [u8; 32],
}

/// The pool's published risk parameters changed (a higher version).
#[event]
pub struct RiskParamsUpdated {
    pub pool: Pubkey,
    pub risk_params_version: u32,
    pub risk_params_hash: [u8; 32],
}

#[event]
pub struct EventWindowsSet {
    pub asset: Pubkey,
    pub count: u8,
}

#[event]
pub struct EventWindowsPruned {
    pub asset: Pubkey,
    pub removed: u8,
    pub remaining: u8,
}

#[event]
pub struct CorporateActionWindowSet {
    pub asset: Pubkey,
    pub start: i64,
    pub end: i64,
}

#[event]
pub struct CalendarUpdated {
    pub calendar: Pubkey,
    pub first_day: u32,
    pub last_day: u32,
    pub closures: u8,
    pub early_closes: u8,
    pub revision: u32,
}

#[event]
pub struct MarginAccountMigrated {
    pub margin_account: Pubkey,
    pub layout_version: u8,
}

#[event]
pub struct CollateralDeposited {
    pub margin_account: Pubkey,
    pub mint: Pubkey,
    /// Raw amount the owner sent.
    pub amount: u64,
    /// Raw amount that reached the escrow and was recorded.
    pub received: u64,
    /// The position after the deposit.
    pub position: u64,
}

#[event]
pub struct CollateralWithdrawn {
    pub margin_account: Pubkey,
    pub mint: Pubkey,
    pub amount: u64,
    /// The position after the withdrawal.
    pub position: u64,
}

#[event]
pub struct ValuationGuardsSet {
    pub asset: Pubkey,
    pub deviation_limit_bps: u16,
    pub band_margin_bps: u16,
    pub corporate_action_threshold_bps: u16,
}

#[event]
pub struct MultiplierRefreshed {
    pub asset: Pubkey,
    /// Effective multiplier now, `floor(m * 10^12)` (the new `last_multiplier`).
    pub multiplier: u64,
    /// `corporate_action_until` after the refresh (0 = none).
    pub corporate_action_until: i64,
    /// `corporate_action_multiplier` after the refresh.
    pub corporate_action_multiplier: u64,
}

// ---------------------------------------------------------------------------
// Lender pool (P01), 2026-12-02. Amounts in USDC atoms unless stated.
// ---------------------------------------------------------------------------

#[event]
pub struct Lent {
    pub pool: Pubkey,
    pub lender: Pubkey,
    pub amount: u64,
    /// Shares minted.
    pub shares: u128,
    /// The lender's shares after the deposit.
    pub position_shares: u128,
}

#[event]
pub struct Redeemed {
    pub pool: Pubkey,
    pub lender: Pubkey,
    /// Shares burned.
    pub shares: u128,
    /// USDC paid out.
    pub amount: u64,
    /// The lender's shares after the redemption.
    pub position_shares: u128,
}

/// The books after `accrue` (the instruction; accruals made inside other
/// instructions emit nothing). Units as in `Ledger`.
#[event]
pub struct PoolAccrued {
    pub pool: Pubkey,
    pub ledger: crate::state::Ledger,
}

#[event]
pub struct AdminProposed {
    pub pool: Pubkey,
    pub admin: Pubkey,
    /// Default key = proposal cancelled.
    pub pending_admin: Pubkey,
}

#[event]
pub struct AdminTransferred {
    pub pool: Pubkey,
    pub old_admin: Pubkey,
    pub new_admin: Pubkey,
}

#[event]
pub struct LendingParamsSet {
    pub pool: Pubkey,
    pub old: crate::state::LendingParams,
    pub new: crate::state::LendingParams,
}

// ---------------------------------------------------------------------------
// Borrowing (P08), 2026-12-02. USDC atoms.
// ---------------------------------------------------------------------------

#[event]
pub struct Borrowed {
    pub margin_account: Pubkey,
    pub amount: u64,
    /// The account's debt after the borrow, rounded up.
    pub debt: u64,
}

#[event]
pub struct Repaid {
    pub margin_account: Pubkey,
    /// From the trading account (else from the owner's wallet).
    pub from_trade_account: bool,
    /// The amount asked (capped at the debt before anything moved).
    pub requested: u64,
    /// USDC that reached the pool (less than the capped amount by Phoenix's
    /// withdrawal fee, if any).
    pub received: u64,
    /// Debt removed: equal to `received`.
    pub applied: u64,
    /// The account's debt after the repayment, rounded up.
    pub debt: u64,
}

#[event]
pub struct WithdrawnFromTrade {
    pub margin_account: Pubkey,
    /// Collateral removed from the trading account, as asked.
    pub requested: u64,
    /// USDC that reached the owner's account.
    pub received: u64,
}

// Hedging (P10, P12), 2026-12-02.

/// `rebalance_hedge`: one position's hedge and the hedge account's margin,
/// before and after. Figures after the trade are what Phoenix reports (the
/// hedge account re-read, health recomputed), never what was asked.
#[event]
pub struct HedgeRebalanced {
    pub margin_account: Pubkey,
    pub asset: Pubkey,
    /// Whoever sent the instruction (it is permissionless).
    pub caller: Pubkey,
    /// Short on the asset's perp, base lots: before, target, after.
    pub lots_before: u64,
    pub lots_target: u64,
    pub lots_after: u64,
    /// The order: base lots filled, quote lots exchanged all-in (Phoenix's
    /// fee included), the average all-in price in micro-USD per share, the limit in ticks.
    pub filled_lots: u64,
    pub fill_quote_lots: u64,
    pub avg_fill_price: u64,
    pub limit_ticks: u64,
    /// Hedged notional at the index, micro-USD, before and after.
    pub hedged_before: u64,
    pub hedged_after: u64,
    /// Hedge account equity (`E`, the margin), micro-USD, before and after.
    pub equity_before: i64,
    pub equity_after: i64,
    /// Debt, USDC atoms rounded up, before and after.
    pub debt_before: u64,
    pub debt_after: u64,
    pub credit_init_before: u64,
    pub credit_init_after: u64,
    pub credit_maint_before: u64,
    pub credit_maint_after: u64,
    /// Margin drawn from the pool (debt), and USDC that came back to it (debt repaid).
    pub margin_added: u64,
    pub margin_returned: u64,
    /// Paid to the caller and booked as debt.
    pub fee: u64,
    /// The position's valuation flags (`view_health` bits).
    pub position_flags: u16,
    /// `hedge_flag` bits.
    pub flags: u8,
}

/// `set_hedge_floor`.
#[event]
pub struct HedgeFloorSet {
    pub margin_account: Pubkey,
    pub mint: Pubkey,
    pub floor_bps: u16,
}

// Recovery (P09, P11), 2026-12-02.

/// Bits of `SweepProgress::step`.
pub mod sweep_step {
    /// Step A: the delegate revoked, the sweep opened.
    pub const REVOKED: u8 = 1;
    /// Step B: one market's orders cancelled and its position closed reduce-only.
    pub const MARKET: u8 = 2;
    /// Step C: the trading account found flat, its cash applied to the debt.
    pub const SWEPT: u8 = 3;
}

/// One call of `sweep` (steps A to C). Figures are what Phoenix reports
/// after the CPIs, never what was asked.
#[event]
pub struct SweepProgress {
    pub margin_account: Pubkey,
    /// Whoever sent the instruction (it is permissionless).
    pub caller: Pubkey,
    /// `sweep_step` value.
    pub step: u8,
    /// Step B: Phoenix's asset id of the market; 0 otherwise.
    pub asset_id: u32,
    /// Step B: the trading account's signed base lots on that market before
    /// and after; the closing order's limit (ticks, 0 when nothing to close).
    pub base_before: i64,
    pub base_after: i64,
    pub limit_ticks: u64,
    /// Step C: what Phoenix would release, what was asked (at most the
    /// debt), and the USDC that reached the pool (debt repaid).
    pub withdrawable: u64,
    pub requested: u64,
    pub received: u64,
    /// The account's debt before and after the call, rounded up.
    pub debt_before: u64,
    pub debt_after: u64,
    /// Steps A and C: `C_maint + E − D` and the same with every position
    /// fully hedged, micro-USD (the sweep condition is the second < 0).
    pub maint_margin: i64,
    pub maint_margin_fully_hedged: i64,
}

/// `sweep` on a swept account with nothing left: the remaining debt
/// realised, the insurance reserve first, then the lenders.
#[event]
pub struct DebtWrittenOff {
    pub margin_account: Pubkey,
    pub caller: Pubkey,
    /// The debt removed, USDC atoms rounded up, and its two parts (atoms,
    /// rounded up for the lenders' part so the two add up to at least the debt).
    pub debt: u64,
    pub absorbed_by_reserve: u64,
    pub borne_by_lenders: u64,
}

/// `restore_delegate`: the owner is the trading account's position authority again.
#[event]
pub struct DelegateRestored {
    pub margin_account: Pubkey,
    pub position_authority: Pubkey,
    /// `C_init + E − D` when it was allowed, micro-USD.
    pub initial_excess: i64,
}

/// `liquidate`: a liquidator repaid debt and received collateral.
#[event]
pub struct Liquidated {
    pub margin_account: Pubkey,
    pub liquidator: Pubkey,
    pub mint: Pubkey,
    /// USDC asked, and what reached the pool (the debt fell by it).
    pub repay: u64,
    pub received: u64,
    /// The cap at the time, and whether it restores the initial condition
    /// (false: the position alone cannot; it is the debt or the whole position).
    pub cap: u64,
    pub restores_initial: bool,
    /// Raw collateral transferred to the liquidator, and the position left.
    pub seized: u64,
    pub position_after: u64,
    /// Valuation price (maintenance) and multiplier the seizure used.
    pub price_maint: u64,
    pub multiplier: u64,
    pub debt_before: u64,
    pub debt_after: u64,
    /// `C_maint + E − D` before and after (never lower after).
    pub maint_margin_before: i64,
    pub maint_margin_after: i64,
    /// `C_init + E − D`, frozen collateral counted, before and after (the
    /// hedge as it stands; `rebalance_hedge` then trims it).
    pub initial_excess_before: i64,
    pub initial_excess_after: i64,
}

/// `withdraw_from_hedge`: the cash of a flat hedge account came out;
/// `repaid` went to the debt, `to_owner` to the owner's USDC account.
#[event]
pub struct HedgeCashWithdrawn {
    pub margin_account: Pubkey,
    /// USDC that arrived in the pool's vault from the hedge account.
    pub withdrawn: u64,
    pub repaid: u64,
    pub to_owner: u64,
    pub debt_after: u64,
}
