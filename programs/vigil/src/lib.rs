//! Vigil: stock tokens as margin on Phoenix perps.
//!
//! Gate G0 proved that a program of ours, compiled to SBF, can own Phoenix
//! trader accounts through PDAs and operate them by CPI. Borrowing is the
//! owner's, gated by the health engine (P07, P08: `health`, `borrow`,
//! `repay`, `withdraw_from_trade`, `view_health`). The hedge is
//! `rebalance_hedge`, permissionless, with the owner's carry floor
//! (`set_hedge_floor`) (P10, P12: `hedge`). The two recovery paths after the
//! hedge are `sweep` (with the owner's `restore_delegate`) and `liquidate`
//! (P09, P11: `recovery`).
//!
//! PDAs:
//! - pool            `["pool", usdc_mint]`
//! - margin account  `["margin", pool, owner]`
//! - trade authority `["trade", pool, owner]`: authority of the user's trading
//!   Phoenix account; the owner's wallet is its position authority.
//! - hedge authority `["hedge", pool, owner]`: authority of the user's hedge
//!   Phoenix account; never delegated.
//!
//! Collateral side (registry, calendar, escrow, allowlist; plan items P02,
//! P04, P06 exit clock, P14 allowlist):
//! - asset           `["asset", pool, mint]`
//! - calendar        `["calendar", pool]`
//! - escrow          `["escrow", margin_account, mint]`: token account whose
//!   authority is the margin account PDA.
//! - allowed         `["allowed", pool, owner]`
//!
//! Valuation (P05; P06 two clocks and `CORPORATE_ACTION`): Phoenix's own
//! price read from its `PerpAssetMap`, the guards, the bracketed credit;
//! `refresh_asset` and the read-only `view_collateral`. No new seed.
//!
//! Lender pool (P01, gate G4): `lend`, `redeem`, `accrue`, the rate curve,
//! the insurance reserve, the caps, the two-step admin transfer, debt shares
//! in the margin account (`lending` holds the rules and the seams of the
//! borrowing slice):
//! - lender position `["lender", pool, owner]`
//!
//! Hedging (P10, P12):
//! - hedge PhUSD      `["hedge_phusd", margin_account]`: token account of the
//!   hedge authority, for the hedge account's direct deposit.

use anchor_lang::prelude::*;

pub mod constants;
pub mod error;
pub mod events;
pub mod health;
pub mod hedge;
pub mod instructions;
pub mod lending;
pub mod phoenix;
pub mod recovery;
pub mod registry;
pub mod sessions;
pub mod state;
pub mod token_ext;
pub mod valuation;

pub use instructions::*;
pub use state::{AssetStatus, HedgeParams, LendingParams, RecoveryState, TimeWindow, WeightTable};

// Public key of target/deploy/vigil-keypair.json, the keypair `cargo build-sbf`
// generated for this spike. Replace it together with the keypair before any
// real deployment.
declare_id!("BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY");

#[program]
pub mod vigil {
    use super::*;

    /// Create the pool for one USDC mint, with its USDC account and its PhUSD
    /// transit account, both owned by the pool PDA. Only the program's upgrade
    /// authority may call it; the signer becomes admin.
    pub fn init_pool(ctx: Context<InitPool>) -> Result<()> {
        instructions::init_pool::handle_init_pool(ctx)
    }

    /// Create the caller's margin account and the PhUSD account of its trade authority.
    pub fn open_margin_account(ctx: Context<OpenMarginAccount>) -> Result<()> {
        instructions::open_margin_account::handle_open_margin_account(ctx)
    }

    /// Verify the two Phoenix trader accounts registered for the caller's
    /// trade and hedge authorities, then make the caller the position
    /// authority of the trading account. One-shot.
    pub fn link_phoenix(ctx: Context<LinkPhoenix>) -> Result<()> {
        instructions::link_phoenix::handle_link_phoenix(ctx)
    }

    // -- Collateral side ---------------------------------------------------

    /// Admin: the guarded-launch flag and the pause switches. Withdrawals
    /// have no switch.
    pub fn set_pool_switches(
        ctx: Context<SetPoolSwitches>,
        guarded: bool,
        deposits_paused: bool,
        borrowing_paused: bool,
    ) -> Result<()> {
        instructions::pool_admin::handle_set_pool_switches(
            ctx,
            guarded,
            deposits_paused,
            borrowing_paused,
        )
    }

    /// Admin: allowlist `owner` (creates `["allowed", pool, owner]`).
    pub fn allow_owner(ctx: Context<AllowOwner>, owner: Pubkey) -> Result<()> {
        instructions::pool_admin::handle_allow_owner(ctx, owner)
    }

    /// Admin: remove an owner from the allowlist (closes its `Allowed` account).
    pub fn revoke_owner(ctx: Context<RevokeOwner>) -> Result<()> {
        instructions::pool_admin::handle_revoke_owner(ctx)
    }

    /// Admin: list a collateral mint (legacy SPL Token or Token-2022).
    pub fn list_asset(ctx: Context<ListAsset>, params: ListAssetParams) -> Result<()> {
        instructions::asset_admin::handle_list_asset(ctx, params)
    }

    /// Admin: an asset's status switches and cap.
    pub fn set_asset_config(
        ctx: Context<AdminAsset>,
        status: AssetStatus,
        cap_raw: u64,
    ) -> Result<()> {
        instructions::asset_admin::handle_set_asset_config(ctx, status, cap_raw)
    }

    /// Admin: an asset's weight table and hedge parameters, under a
    /// published risk-parameters version and hash.
    pub fn set_weight_table(
        ctx: Context<AdminAsset>,
        table: WeightTable,
        risk_params_version: u32,
        risk_params_hash: [u8; 32],
        hedge: HedgeParams,
    ) -> Result<()> {
        instructions::asset_admin::handle_set_weight_table(
            ctx,
            table,
            risk_params_version,
            risk_params_hash,
            hedge,
        )
    }

    /// Admin: replace an asset's event windows (at most 8, sorted).
    pub fn set_event_windows(ctx: Context<AdminAsset>, windows: Vec<TimeWindow>) -> Result<()> {
        instructions::asset_admin::handle_set_event_windows(ctx, windows)
    }

    /// Admin: an asset's corporate-action window (`{0, 0}` clears it).
    pub fn set_corporate_action_window(ctx: Context<AdminAsset>, window: TimeWindow) -> Result<()> {
        instructions::asset_admin::handle_set_corporate_action_window(ctx, window)
    }

    /// Anyone: drop an asset's event windows that have ended.
    pub fn prune_event_windows(ctx: Context<PruneEventWindows>) -> Result<()> {
        instructions::asset_admin::handle_prune_event_windows(ctx)
    }

    /// Admin: create the pool's calendar.
    pub fn init_calendar(
        ctx: Context<InitCalendar>,
        first_day: u32,
        last_day: u32,
        closures: Vec<u32>,
        early_closes: Vec<u32>,
    ) -> Result<()> {
        instructions::calendar::handle_init_calendar(
            ctx,
            first_day,
            last_day,
            closures,
            early_closes,
        )
    }

    /// Admin: replace the calendar's coverage and dates.
    pub fn replace_calendar(
        ctx: Context<UpdateCalendar>,
        first_day: u32,
        last_day: u32,
        closures: Vec<u32>,
        early_closes: Vec<u32>,
    ) -> Result<()> {
        instructions::calendar::handle_replace_calendar(
            ctx,
            first_day,
            last_day,
            closures,
            early_closes,
        )
    }

    /// Admin: extend the calendar's coverage with dates after the old coverage.
    pub fn append_calendar(
        ctx: Context<UpdateCalendar>,
        new_last_day: u32,
        closures: Vec<u32>,
        early_closes: Vec<u32>,
    ) -> Result<()> {
        instructions::calendar::handle_append_calendar(ctx, new_last_day, closures, early_closes)
    }

    /// Owner: move `amount` raw tokens of a listed mint into the margin
    /// account's escrow (created on first deposit).
    pub fn deposit_collateral(ctx: Context<DepositCollateral>, amount: u64) -> Result<()> {
        instructions::collateral::handle_deposit_collateral(ctx, amount)
    }

    /// Owner: move `amount` raw tokens back from the escrow. With debt owed:
    /// no corporate-action window on the asset, and `C_init + E >= D` after.
    /// Remaining accounts (read with debt only): `(asset, mint)` pairs of the
    /// positions after the withdrawal, then GTI list then ATB list.
    pub fn withdraw_collateral<'info>(
        ctx: Context<'info, WithdrawCollateral<'info>>,
        amount: u64,
    ) -> Result<()> {
        instructions::collateral::handle_withdraw_collateral(ctx, amount)
    }

    // -- Atomic unwind (P15) ------------------------------------------------------

    /// Owner: `withdraw_collateral` with its health check deferred to an
    /// `end_unwind` for the same margin account later in the same
    /// transaction (read from the instructions sysvar). Top-level only; no
    /// top-level `sweep` anywhere in the transaction. Accounts as
    /// `withdraw_collateral`; remaining account 0: the instructions sysvar.
    pub fn begin_unwind<'info>(
        ctx: Context<'info, WithdrawCollateral<'info>>,
        amount: u64,
    ) -> Result<()> {
        instructions::collateral::handle_begin_unwind(ctx, amount)
    }

    /// Anyone (no signer, read-only): with debt owed, `C_init + E >= D` now,
    /// or the transaction fails. Remaining accounts (read with debt only):
    /// `(asset, mint)` pairs of the non-empty positions, then GTI list then
    /// ATB list.
    pub fn end_unwind<'info>(ctx: Context<'info, ViewHealth<'info>>) -> Result<()> {
        instructions::collateral::handle_end_unwind(ctx)
    }

    // -- Valuation ----------------------------------------------------------

    /// Admin: an asset's valuation guards (mark-to-index deviation limit, band
    /// margin, corporate-action threshold), in bps.
    pub fn set_valuation_guards(
        ctx: Context<AdminAsset>,
        deviation_limit_bps: u16,
        band_margin_bps: u16,
        corporate_action_threshold_bps: u16,
    ) -> Result<()> {
        instructions::asset_admin::handle_set_valuation_guards(
            ctx,
            deviation_limit_bps,
            band_margin_bps,
            corporate_action_threshold_bps,
        )
    }

    /// Anyone: record the mint's effective multiplier and open the
    /// `CORPORATE_ACTION` window on a change above the asset's threshold.
    pub fn refresh_asset(ctx: Context<RefreshAsset>) -> Result<()> {
        instructions::valuation::handle_refresh_asset(ctx)
    }

    /// Read-only: value every collateral position of a margin account and
    /// return the result with `set_return_data`. Remaining accounts: one
    /// `(asset, mint)` pair per non-empty position, in slot order.
    pub fn view_collateral(ctx: Context<ViewCollateral>) -> Result<()> {
        instructions::valuation::handle_view_collateral(ctx)
    }

    /// Anyone: reallocate a version 1 or 2 margin account to the current layout.
    pub fn migrate_margin_account(ctx: Context<MigrateMarginAccount>) -> Result<()> {
        instructions::migrate_margin_account::handle_migrate_margin_account(ctx)
    }

    // -- Lender pool ----------------------------------------------------------

    /// Lender: move `amount` USDC atoms into the pool for shares (allowlist
    /// while guarded; refused while `deposits_paused` or above the cap).
    pub fn lend(ctx: Context<LenderFlow>, amount: u64) -> Result<()> {
        instructions::lender::handle_lend(ctx, amount)
    }

    /// Lender: burn `shares` for USDC, limited by the cash in the pool
    /// account. Never paused, never allowlisted, never capped.
    pub fn redeem(ctx: Context<LenderFlow>, shares: u128) -> Result<()> {
        instructions::lender::handle_redeem(ctx, shares)
    }

    /// Anyone: accrue interest up to the Clock's timestamp.
    pub fn accrue(ctx: Context<PoolCaller>) -> Result<()> {
        instructions::lender::handle_accrue(ctx)
    }

    /// Admin: propose a new admin (the default key cancels the proposal).
    pub fn propose_admin(ctx: Context<SetPoolSwitches>, new_admin: Pubkey) -> Result<()> {
        instructions::pool_admin::handle_propose_admin(ctx, new_admin)
    }

    /// The proposed admin: take over the pool.
    pub fn accept_admin(ctx: Context<PoolCaller>) -> Result<()> {
        instructions::lender::handle_accept_admin(ctx)
    }

    /// Admin: rate curve, reserve factor, caps and borrowing ceiling.
    pub fn set_lending_params(ctx: Context<SetPoolSwitches>, params: LendingParams) -> Result<()> {
        instructions::pool_admin::handle_set_lending_params(ctx, params)
    }

    // -- Health and borrowing (P07, P08) ---------------------------------------

    /// Owner: borrow `amount` USDC into the trading account; the initial
    /// condition must hold after. Remaining accounts: `(asset, mint)` pairs of
    /// the non-empty positions, then GTI list then ATB list.
    pub fn borrow<'info>(ctx: Context<'info, OwnerCash<'info>>, amount: u64) -> Result<()> {
        instructions::borrowing::handle_borrow(ctx, amount)
    }

    /// Owner: repay up to `amount` (capped at the debt) from the wallet or
    /// from the trading account. Never paused. Remaining accounts (trading
    /// account only): GTI list then ATB list.
    pub fn repay<'info>(
        ctx: Context<'info, OwnerCash<'info>>,
        amount: u64,
        source: RepaySource,
    ) -> Result<()> {
        instructions::borrowing::handle_repay(ctx, amount, source)
    }

    /// Owner: cash from the trading account to the owner's USDC account; the
    /// initial condition must hold after. Remaining accounts as `borrow`.
    pub fn withdraw_from_trade<'info>(
        ctx: Context<'info, OwnerCash<'info>>,
        amount: u64,
    ) -> Result<()> {
        instructions::borrowing::handle_withdraw_from_trade(ctx, amount)
    }

    /// Read-only: `C_init`, `C_maint`, `E`, `D`, flags and every position,
    /// now or under `session_override` (0 OPEN, 1 EXTENDED, 2 NIGHT, 3
    /// WEEKEND, 4 EVENT), with `set_return_data`. Remaining accounts:
    /// `(asset, mint)` pairs, then (once linked) GTI list then ATB list.
    pub fn view_health<'info>(
        ctx: Context<'info, ViewHealth<'info>>,
        session_override: Option<u8>,
    ) -> Result<()> {
        instructions::view_health::handle_view_health(ctx, session_override)
    }

    // -- Hedging (P10, P12) ------------------------------------------------------

    /// Anyone: bring the hedge of the position of `asset` to its target (the
    /// smallest short that restores the initial condition, or the owner's
    /// floor) and the hedge account's margin to what it needs. Remaining
    /// accounts: `(asset, mint)` pairs of the non-empty positions, then GTI
    /// list then ATB list.
    pub fn rebalance_hedge<'info>(ctx: Context<'info, RebalanceHedge<'info>>) -> Result<()> {
        instructions::rebalance_hedge::handle_rebalance_hedge(ctx)
    }

    /// Owner: the carry floor of the position of `asset`, bps of its value.
    pub fn set_hedge_floor(ctx: Context<SetHedgeFloor>, floor_bps: u16) -> Result<()> {
        instructions::rebalance_hedge::handle_set_hedge_floor(ctx, floor_bps)
    }

    /// Owner: the cash of a flat hedge account (no position, no order), as
    /// much as Phoenix releases, to the debt first and the rest to the
    /// owner's USDC account. Accounts as `rebalance_hedge` (the owner as
    /// `caller`, the owner's USDC account as `caller_usdc`, any listed asset);
    /// remaining accounts: GTI list then ATB list.
    pub fn withdraw_from_hedge<'info>(ctx: Context<'info, RebalanceHedge<'info>>) -> Result<()> {
        instructions::rebalance_hedge::handle_withdraw_from_hedge(ctx)
    }

    // -- Recovery (P09, P11) ------------------------------------------------------

    /// Anyone, called until done: A (healthy at maintenance even fully
    /// hedged refused) revokes the delegate; B with `market` cancels and
    /// closes that market of the trading account reduce-only; C with no
    /// market, once flat, pulls the cash into the pool against the debt; once
    /// swept with nothing left, writes the debt off. Remaining accounts:
    /// `(asset, mint)` pairs of the non-empty positions, then GTI list then
    /// ATB list.
    pub fn sweep<'info>(ctx: Context<'info, Sweep<'info>>, market: Option<u32>) -> Result<()> {
        instructions::recovery::handle_sweep(ctx, market)
    }

    /// Owner: the trading account delegated back once the initial condition
    /// holds (after a sweep opened). Remaining accounts as `borrow`.
    pub fn restore_delegate<'info>(ctx: Context<'info, OwnerCash<'info>>) -> Result<()> {
        instructions::recovery::handle_restore_delegate(ctx)
    }

    /// Anyone, in `OPEN` on any account unhealthy at maintenance (swept or
    /// not): repay up to the cap and receive collateral of `asset` with the bonus.
    /// Remaining accounts: `(asset, mint)` pairs, then GTI list then ATB list.
    pub fn liquidate<'info>(
        ctx: Context<'info, Liquidate<'info>>,
        repay_amount: u64,
    ) -> Result<()> {
        instructions::recovery::handle_liquidate(ctx, repay_amount)
    }
}
