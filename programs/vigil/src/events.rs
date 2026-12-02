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

/// `move_to_hedge`: `amount` of new debt, now hedge-account collateral.
#[event]
pub struct MovedToHedge {
    pub margin_account: Pubkey,
    pub amount: u64,
}

/// `move_from_hedge`: `amount` moved hedge → trading; `repaid` of debt
/// applied from what reached the pool (0 with no debt).
#[event]
pub struct MovedFromHedge {
    pub margin_account: Pubkey,
    pub amount: u64,
    pub repaid: u64,
}

#[event]
pub struct HedgeOrderPlaced {
    pub margin_account: Pubkey,
    pub orderbook: Pubkey,
    pub is_ask: bool,
    pub base_lots: u64,
    pub limit_price_ticks: u64,
    pub reduce_only: bool,
}

#[event]
pub struct DelegateRevoked {
    pub margin_account: Pubkey,
    pub trade_trader: Pubkey,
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
