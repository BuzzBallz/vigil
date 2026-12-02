//! Program-owned accounts.

use anchor_lang::prelude::*;

use crate::constants::{
    MAX_CALENDAR_CLOSURES, MAX_CALENDAR_EARLY_CLOSES, MAX_COLLATERAL_POSITIONS, MAX_EVENT_WINDOWS,
};

/// The USDC lender pool and the Phoenix-side addresses it was bound to at creation.
///
/// Gate G0 holds no lending maths yet: no shares, no interest index, no caps.
/// The two counters only make the pool's flows to Phoenix reconcilable.
#[account]
#[derive(InitSpace)]
pub struct Pool {
    /// May fund, defund, hedge and revoke until the health engine replaces it.
    pub admin: Pubkey,
    pub usdc_mint: Pubkey,
    /// Phoenix's collateral mint (Ember's output mint).
    pub phusd_mint: Pubkey,
    /// The pool's USDC token account, `["pool_usdc", pool]`.
    pub usdc_vault: Pubkey,
    /// The pool's PhUSD transit token account, `["pool_phusd", pool]`. Empty between instructions.
    pub phusd_transit: Pubkey,
    /// Phoenix's global vault for `phusd_mint`, PDA `["vault", phusd_mint]` under Phoenix.
    pub phoenix_global_vault: Pubkey,
    /// Phoenix's perp asset map (a keypair account, so it is recorded, not derived).
    pub perp_asset_map: Pubkey,
    /// Phoenix's withdraw queue (a keypair account, so it is recorded, not derived).
    pub withdraw_queue: Pubkey,
    /// Cumulative USDC sent to Phoenix trading accounts.
    pub usdc_funded: u64,
    /// Cumulative USDC returned from Phoenix trading accounts.
    pub usdc_defunded: u64,
    pub bump: u8,
    pub usdc_vault_bump: u8,
    pub phusd_transit_bump: u8,
    // Collateral side, appended 2026-12-02 (nothing deployed held the old layout).
    /// Guarded launch: `open_margin_account` and `deposit_collateral` need an
    /// `Allowed` account. Set at `init_pool`.
    pub guarded: bool,
    /// No new collateral deposits. Withdrawals have no pause switch.
    pub deposits_paused: bool,
    /// No new borrowing. Stored now; enforced by the borrowing slice (P08).
    pub borrowing_paused: bool,
    /// Version of the published `risk-params.json` the weight tables come from (0 = none yet).
    pub risk_params_version: u32,
    /// Hash of that `risk-params.json`, set with the weight tables.
    pub risk_params_hash: [u8; 32],
}

/// One per (pool, owner): the user's two Phoenix accounts and what was advanced to them.
#[account]
#[derive(InitSpace)]
pub struct MarginAccount {
    pub pool: Pubkey,
    pub owner: Pubkey,
    /// PhUSD transit token account owned by the trade authority, `["trade_phusd", margin_account]`.
    pub trade_phusd: Pubkey,
    /// Phoenix trader account of the trade authority. Default until linked.
    pub trade_trader: Pubkey,
    /// Phoenix trader account of the hedge authority. Default until linked.
    pub hedge_trader: Pubkey,
    /// Cumulative USDC advanced to the trading account.
    pub usdc_funded: u64,
    /// Cumulative USDC returned from the trading account.
    pub usdc_defunded: u64,
    /// Set once by `link_phoenix`; never cleared, so a revoked delegate cannot re-link itself.
    pub linked: bool,
    pub bump: u8,
    pub trade_bump: u8,
    pub hedge_bump: u8,
    pub trade_phusd_bump: u8,
    // Layout version 2 (2026-12-02): everything below. A version 1 account
    // ends here (`MARGIN_ACCOUNT_V1_LEN`) and is brought to version 2 by
    // `migrate_margin_account`.
    /// `MARGIN_LAYOUT_VERSION` once written by this program.
    pub layout_version: u8,
    /// Escrowed collateral, one slot per mint; an empty slot has the default mint and 0.
    pub positions: [CollateralPosition; MAX_COLLATERAL_POSITIONS],
}

/// Raw amount of one collateral mint held in the margin account's escrow for it.
#[derive(
    AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, Default, PartialEq, Eq, InitSpace,
)]
pub struct CollateralPosition {
    pub mint: Pubkey,
    /// Raw token units (no decimals, no multiplier) recorded as deposited and not withdrawn.
    pub amount: u64,
}

/// What kind of collateral an asset is (spec 6.1).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq, InitSpace)]
pub enum AssetClass {
    Stock,
    Etf,
    LeveragedEtf,
    StakedSol,
    Gold,
    TBill,
}

/// Where the valuation price of an asset comes from (spec 4.1, 4.6).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq, InitSpace)]
pub enum ValuationKind {
    /// Phoenix's index of perp `perp_asset_index` in `PerpAssetMap` (tier 1).
    PhoenixIndex { perp_asset_index: u32 },
    /// A rate (e.g. a stake pool's SOL per token) times a Phoenix index (tier 2).
    /// Laid out now so that `Asset` keeps its size; `list_asset` refuses it
    /// until the valuation slice reads `rate_account`.
    RateTimesIndex {
        perp_asset_index: u32,
        rate_account: Pubkey,
    },
}

/// The Phoenix perp an asset is hedged on. Recorded, not yet verified against
/// Phoenix (the hedging slice binds orders to it).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq, InitSpace)]
pub struct PerpLink {
    /// Index of the perp's entry in Phoenix's `PerpAssetMap`.
    pub perp_asset_index: u32,
    pub orderbook: Pubkey,
    pub spline_collection: Pubkey,
}

/// Status switches of one asset.
#[derive(
    AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, Default, PartialEq, Eq, InitSpace,
)]
pub struct AssetStatus {
    /// No new deposits of this asset.
    pub deposits_paused: bool,
    /// No new borrowing against this asset (enforced by the borrowing slice).
    pub borrowing_frozen: bool,
    /// Withdraw only: no deposit, no borrowing.
    pub delisted: bool,
}

/// `[start, end)` in unix seconds.
#[derive(
    AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, Default, PartialEq, Eq, InitSpace,
)]
pub struct TimeWindow {
    pub start: i64,
    pub end: i64,
}

impl TimeWindow {
    pub fn contains(&self, ts: i64) -> bool {
        self.start <= ts && ts < self.end
    }
}

/// Initial and maintenance weight, in basis points of value.
#[derive(
    AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, Default, PartialEq, Eq, InitSpace,
)]
pub struct WeightPair {
    pub initial: u16,
    pub maintenance: u16,
}

/// One row of the weight table: the unhedged weight per size tier, and the
/// weight of the hedged slice.
#[derive(
    AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, Default, PartialEq, Eq, InitSpace,
)]
pub struct WeightRow {
    /// Tier 0: value below `size_thresholds_usd[0]`; tier 1: below
    /// `size_thresholds_usd[1]`; tier 2: the rest.
    pub tiers: [WeightPair; 3],
    /// `w_hedged` (rule B): applies to the slice offset by the hedge.
    pub hedged: WeightPair,
}

/// Per-asset weight table (rule A). Rows in the order of `registry::Row`:
/// `OPEN`, `EXTENDED`, `NIGHT`, `WEEKEND`, `EVENT`.
#[derive(
    AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, Default, PartialEq, Eq, InitSpace,
)]
pub struct WeightTable {
    /// The two USD thresholds between the three size tiers, in micro-USD
    /// (USDC atoms), strictly increasing and above zero.
    pub size_thresholds_usd: [u64; 2],
    pub rows: [WeightRow; 5],
}

/// One collateral mint accepted by a pool (spec 4.1). Created and updated by the pool admin.
#[account]
#[derive(InitSpace)]
pub struct Asset {
    pub pool: Pubkey,
    pub mint: Pubkey,
    /// Legacy SPL Token or Token-2022: the owner of `mint`, checked at listing.
    pub token_program: Pubkey,
    pub decimals: u8,
    pub class: AssetClass,
    /// Issuer, for per-issuer caps (an id the admin assigns; 0 = unassigned).
    pub issuer_id: u16,
    pub valuation: ValuationKind,
    pub perp: PerpLink,
    pub status: AssetStatus,
    /// Maximum raw amount escrowed across all margin accounts.
    pub cap_raw: u64,
    /// Raw amount escrowed across all margin accounts.
    pub total_escrowed_raw: u64,
    /// `risk_params_version` of the pool when `weights` were last written (0 = never).
    pub params_version: u32,
    pub weights: WeightTable,
    /// Scheduled events (earnings), sorted by start; the first
    /// `event_window_count` entries are set.
    pub event_windows: [TimeWindow; MAX_EVENT_WINDOWS],
    pub event_window_count: u8,
    /// No new borrowing inside it (spec 4.5 `CORPORATE_ACTION`). `{0, 0}` = none.
    /// Admin-set, for actions announced in advance; the detected window is below.
    pub corporate_action: TimeWindow,
    pub bump: u8,
    // Valuation slice, appended 2026-12-02 (nothing deployed held the old layout).
    /// Effective ScaledUiAmount multiplier the program last recorded,
    /// `floor(m * 10^12)`; set at listing, updated by `refresh_asset`.
    pub last_multiplier: u64,
    /// End (unix seconds, exclusive) of the detected `CORPORATE_ACTION`
    /// window: 24 hours after a multiplier change above
    /// `corporate_action_threshold_bps` takes effect. 0 = none.
    pub corporate_action_until: i64,
    /// While `now < corporate_action_until`, positions are valued at the lower
    /// of this and the effective multiplier (the lower of the two multipliers
    /// around the change), `floor(m * 10^12)`.
    pub corporate_action_multiplier: u64,
    /// Mark-to-index deviation above which borrowing freezes, bps of the index (default 100).
    pub deviation_limit_bps: u16,
    /// Band saturated when the mark is within this many bps of the last
    /// known index from either band edge (default 50).
    pub band_margin_bps: u16,
    /// A multiplier change strictly above this many bps of the previous value
    /// is a corporate action (default 100 = 1%); smaller changes only update
    /// `last_multiplier`.
    pub corporate_action_threshold_bps: u16,
}

/// NYSE full closures and 13:00 early closes for one pool's exit clock.
/// Dates are day numbers (days since 1970-01-01, ET calendar days).
#[account]
#[derive(InitSpace)]
pub struct Calendar {
    pub pool: Pubkey,
    /// Coverage: every weekday in `[first_day, last_day]` is a trading day
    /// unless listed. Outside it the exit clock refuses to answer.
    pub first_day: u32,
    pub last_day: u32,
    pub closure_count: u8,
    pub early_close_count: u8,
    pub closures: [u32; MAX_CALENDAR_CLOSURES],
    pub early_closes: [u32; MAX_CALENDAR_EARLY_CLOSES],
    /// Incremented on every write.
    pub revision: u32,
    pub bump: u8,
}

/// Guarded launch: this owner may open a margin account and deposit.
/// Revoked by closing it.
#[account]
#[derive(InitSpace)]
pub struct Allowed {
    pub pool: Pubkey,
    pub owner: Pubkey,
    pub bump: u8,
}
