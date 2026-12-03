//! Host-side builders for Vigil instructions and its program-derived addresses.
//!
//! The builders themselves live in `tools/vigil-ix` (shared with the
//! operator CLI); this module keeps the tests' API, taking the LiteSVM world
//! for the cluster-dependent addresses ([`World::network`]). Every function
//! returns exactly what the shared builder returns.

use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

use crate::harness::{TraderIndexKeys, World};

pub use vigil_ix::{
    allowed_address, asset_address, calendar_address, error_code, escrow_address,
    hedge_phusd_address, lender_position_address, MarginKeys, PoolKeys,
};

pub fn init_pool(world: &World, admin: &Pubkey) -> Instruction {
    vigil_ix::init_pool(&world.network(), admin)
}

pub fn open_margin_account(world: &World, owner: &Pubkey) -> Instruction {
    vigil_ix::open_margin_account(&world.network(), owner)
}

/// `link_phoenix` with explicit trader accounts, so that negative tests can pass wrong ones.
pub fn link_phoenix_with(
    world: &World,
    owner: &Pubkey,
    trade_trader: &Pubkey,
    hedge_trader: &Pubkey,
) -> Instruction {
    vigil_ix::link_phoenix_with(&world.network(), owner, trade_trader, hedge_trader)
}

pub fn link_phoenix(world: &World, owner: &Pubkey) -> Instruction {
    vigil_ix::link_phoenix(&world.network(), owner)
}

/// The cash path between the pool and `owner`'s trading account.
pub fn cash_path(world: &World, owner: &Pubkey) -> vigil::accounts::CashPath {
    vigil_ix::cash_path(&world.network(), owner)
}

/// Calendar, hedge account and Hawkeye, for `owner`'s margin account.
pub fn health_accounts(world: &World, owner: &Pubkey) -> vigil::accounts::HealthAccounts {
    vigil_ix::health_accounts(&world.network(), owner)
}

/// Phoenix's map, global configuration and program, read-only.
pub fn phoenix_read(world: &World) -> vigil::accounts::PhoenixRead {
    vigil_ix::phoenix_read(&world.network())
}

/// One read-only `(asset, mint)` pair per mint, in the given order.
pub fn position_pairs(world: &World, mints: &[Pubkey]) -> Vec<AccountMeta> {
    vigil_ix::position_pairs(&world.network(), mints)
}

/// The GTI and ATB lists, read-only (what Hawkeye's view needs).
pub fn index_readonly(index: &TraderIndexKeys) -> Vec<AccountMeta> {
    vigil_ix::index_readonly(index)
}

/// `borrow(amount)`: `mints` are the margin account's non-empty positions in
/// slot order; the GTI and ATB lists follow their pairs.
pub fn borrow(world: &World, owner: &Pubkey, mints: &[Pubkey], amount: u64) -> Instruction {
    vigil_ix::borrow(&world.network(), owner, mints, amount)
}

/// `repay(amount, source)`; from the wallet, `owner_usdc` is the source.
pub fn repay(
    world: &World,
    owner: &Pubkey,
    owner_usdc: &Pubkey,
    amount: u64,
    source: vigil::RepaySource,
) -> Instruction {
    vigil_ix::repay(&world.network(), owner, owner_usdc, amount, source)
}

/// `withdraw_from_trade(amount)` into `owner_usdc`.
pub fn withdraw_from_trade(
    world: &World,
    owner: &Pubkey,
    owner_usdc: &Pubkey,
    mints: &[Pubkey],
    amount: u64,
) -> Instruction {
    vigil_ix::withdraw_from_trade(&world.network(), owner, owner_usdc, mints, amount)
}

/// `view_health` of `owner`'s margin account, every account read-only.
pub fn view_health(
    world: &World,
    owner: &Pubkey,
    mints: &[Pubkey],
    session_override: Option<u8>,
) -> Instruction {
    vigil_ix::view_health(&world.network(), owner, mints, session_override)
}

/// `rebalance_hedge` of `owner`'s position of `mint`, sent by `caller`
/// (fee to `caller_usdc`); `held` are the margin account's non-empty
/// positions in slot order. The asset's perp market comes from the asset
/// account the world holds.
pub fn rebalance_hedge(
    world: &World,
    caller: &Pubkey,
    caller_usdc: &Pubkey,
    owner: &Pubkey,
    mint: &Pubkey,
    held: &[Pubkey],
) -> Instruction {
    let asset = asset_address(&pool_of(world), mint);
    let perp = read_account::<vigil::state::Asset>(world, &asset).perp;
    rebalance_hedge_with(world, caller, caller_usdc, owner, mint, &perp, held)
}

/// [`rebalance_hedge`] with the perp link given (the asset need not exist).
pub fn rebalance_hedge_with(
    world: &World,
    caller: &Pubkey,
    caller_usdc: &Pubkey,
    owner: &Pubkey,
    mint: &Pubkey,
    perp: &vigil::state::PerpLink,
    held: &[Pubkey],
) -> Instruction {
    vigil_ix::rebalance_hedge_with(
        &world.network(),
        caller,
        caller_usdc,
        owner,
        mint,
        perp,
        held,
    )
}

/// `set_hedge_floor(floor_bps)` on `owner`'s position of `mint`.
pub fn set_hedge_floor(
    world: &World,
    owner: &Pubkey,
    mint: &Pubkey,
    floor_bps: u16,
) -> Instruction {
    vigil_ix::set_hedge_floor(&world.network(), owner, mint, floor_bps)
}

/// `sweep(market)` of `owner`'s margin account, sent by `caller`; `held`
/// are the margin account's non-empty positions in slot order. With
/// `market`, the perp asset map entry index and its orderbook and spline
/// collection (step B); without, Anchor's placeholder (the program id) for
/// both optional accounts.
pub fn sweep(
    world: &World,
    caller: &Pubkey,
    owner: &Pubkey,
    held: &[Pubkey],
    market: Option<(u32, crate::harness::MarketKeys)>,
) -> Instruction {
    vigil_ix::sweep(&world.network(), caller, owner, held, market)
}

/// `restore_delegate`, signed by `owner` (the `OwnerCash` accounts;
/// `owner_usdc` unused).
pub fn restore_delegate(world: &World, owner: &Pubkey, held: &[Pubkey]) -> Instruction {
    vigil_ix::restore_delegate(&world.network(), owner, held)
}

/// `liquidate(repay_amount)` of `owner`'s position of `mint` (token program
/// `token_program`), by `liquidator` paying from `liquidator_usdc` and
/// receiving into `liquidator_collateral`; `held` as [`sweep`].
#[allow(clippy::too_many_arguments)]
pub fn liquidate(
    world: &World,
    liquidator: &Pubkey,
    liquidator_usdc: &Pubkey,
    liquidator_collateral: &Pubkey,
    owner: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
    held: &[Pubkey],
    repay_amount: u64,
) -> Instruction {
    vigil_ix::liquidate(
        &world.network(),
        liquidator,
        liquidator_usdc,
        liquidator_collateral,
        owner,
        mint,
        token_program,
        held,
        repay_amount,
    )
}

/// Deserialize an Anchor account of the Vigil program from the world.
pub fn read_account<T: anchor_lang::AccountDeserialize>(world: &World, address: &Pubkey) -> T {
    let account = world
        .account(address)
        .unwrap_or_else(|| panic!("Vigil account {address} does not exist"));
    assert_eq!(
        account.owner,
        vigil::ID,
        "{address} should be owned by Vigil"
    );
    T::try_deserialize(&mut account.data.as_slice())
        .unwrap_or_else(|error| panic!("deserialize {address}: {error:?}"))
}

// ---------------------------------------------------------------------------
// Collateral side: PDAs and instruction builders.
// ---------------------------------------------------------------------------

fn pool_of(world: &World) -> Pubkey {
    PoolKeys::derive(&world.usdc_mint).pool
}

pub fn set_pool_switches(
    world: &World,
    admin: &Pubkey,
    guarded: bool,
    deposits_paused: bool,
    borrowing_paused: bool,
) -> Instruction {
    vigil_ix::set_pool_switches(
        &world.network(),
        admin,
        guarded,
        deposits_paused,
        borrowing_paused,
    )
}

pub fn allow_owner(world: &World, admin: &Pubkey, owner: &Pubkey) -> Instruction {
    vigil_ix::allow_owner(&world.network(), admin, owner)
}

pub fn revoke_owner(world: &World, admin: &Pubkey, owner: &Pubkey) -> Instruction {
    vigil_ix::revoke_owner(&world.network(), admin, owner)
}

pub fn list_asset(
    world: &World,
    admin: &Pubkey,
    mint: &Pubkey,
    params: vigil::ListAssetParams,
) -> Instruction {
    vigil_ix::list_asset(&world.network(), admin, mint, params)
}

pub fn set_asset_config(
    world: &World,
    admin: &Pubkey,
    mint: &Pubkey,
    status: vigil::AssetStatus,
    cap_raw: u64,
) -> Instruction {
    vigil_ix::set_asset_config(&world.network(), admin, mint, status, cap_raw)
}

pub fn set_weight_table(
    world: &World,
    admin: &Pubkey,
    mint: &Pubkey,
    table: vigil::WeightTable,
    risk_params_version: u32,
    risk_params_hash: [u8; 32],
    hedge: vigil::HedgeParams,
) -> Instruction {
    vigil_ix::set_weight_table(
        &world.network(),
        admin,
        mint,
        table,
        risk_params_version,
        risk_params_hash,
        hedge,
    )
}

pub fn set_event_windows(
    world: &World,
    admin: &Pubkey,
    mint: &Pubkey,
    windows: Vec<vigil::TimeWindow>,
) -> Instruction {
    vigil_ix::set_event_windows(&world.network(), admin, mint, windows)
}

pub fn set_corporate_action_window(
    world: &World,
    admin: &Pubkey,
    mint: &Pubkey,
    window: vigil::TimeWindow,
) -> Instruction {
    vigil_ix::set_corporate_action_window(&world.network(), admin, mint, window)
}

pub fn prune_event_windows(world: &World, mint: &Pubkey) -> Instruction {
    vigil_ix::prune_event_windows(&world.network(), mint)
}

/// Calendar dates as day numbers (days since 1970-01-01).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarArgs {
    pub first_day: u32,
    pub last_day: u32,
    pub closures: Vec<u32>,
    pub early_closes: Vec<u32>,
}

pub fn init_calendar(world: &World, admin: &Pubkey, args: &CalendarArgs) -> Instruction {
    vigil_ix::init_calendar(
        &world.network(),
        admin,
        args.first_day,
        args.last_day,
        args.closures.clone(),
        args.early_closes.clone(),
    )
}

pub fn replace_calendar(world: &World, admin: &Pubkey, args: &CalendarArgs) -> Instruction {
    vigil_ix::replace_calendar(
        &world.network(),
        admin,
        args.first_day,
        args.last_day,
        args.closures.clone(),
        args.early_closes.clone(),
    )
}

pub fn append_calendar(
    world: &World,
    admin: &Pubkey,
    new_last_day: u32,
    closures: Vec<u32>,
    early_closes: Vec<u32>,
) -> Instruction {
    vigil_ix::append_calendar(
        &world.network(),
        admin,
        new_last_day,
        closures,
        early_closes,
    )
}

pub fn deposit_collateral(
    world: &World,
    owner: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
    source: &Pubkey,
    amount: u64,
) -> Instruction {
    vigil_ix::deposit_collateral(&world.network(), owner, mint, token_program, source, amount)
}

/// `withdraw_collateral` with no remaining accounts: enough while the
/// margin account owes nothing (the health accounts are not read then).
pub fn withdraw_collateral(
    world: &World,
    owner: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
    destination: &Pubkey,
    amount: u64,
) -> Instruction {
    vigil_ix::withdraw_collateral(
        &world.network(),
        owner,
        mint,
        token_program,
        destination,
        amount,
    )
}

/// `withdraw_collateral` with debt: `after` are the non-empty positions
/// after the withdrawal, in slot order; the GTI and ATB lists follow.
#[allow(clippy::too_many_arguments)]
pub fn withdraw_collateral_with_health(
    world: &World,
    owner: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
    destination: &Pubkey,
    amount: u64,
    after: &[Pubkey],
) -> Instruction {
    vigil_ix::withdraw_collateral_with_health(
        &world.network(),
        owner,
        mint,
        token_program,
        destination,
        amount,
        after,
    )
}

pub fn migrate_margin_account(world: &World, payer: &Pubkey, owner: &Pubkey) -> Instruction {
    vigil_ix::migrate_margin_account(&world.network(), payer, owner)
}

// ---------------------------------------------------------------------------
// Valuation.
// ---------------------------------------------------------------------------

pub fn set_valuation_guards(
    world: &World,
    admin: &Pubkey,
    mint: &Pubkey,
    deviation_limit_bps: u16,
    band_margin_bps: u16,
    corporate_action_threshold_bps: u16,
) -> Instruction {
    vigil_ix::set_valuation_guards(
        &world.network(),
        admin,
        mint,
        deviation_limit_bps,
        band_margin_bps,
        corporate_action_threshold_bps,
    )
}

/// `refresh_asset` for the asset of `mint` (the mint account is `mint` itself).
pub fn refresh_asset(world: &World, mint: &Pubkey) -> Instruction {
    vigil_ix::refresh_asset(&world.network(), mint)
}

/// `view_collateral` for `owner`'s margin account, with one `(asset, mint)`
/// pair per mint in `mints` (the margin account's non-empty positions, in
/// slot order) as remaining accounts, all read-only.
pub fn view_collateral(world: &World, owner: &Pubkey, mints: &[Pubkey]) -> Instruction {
    vigil_ix::view_collateral(&world.network(), owner, mints)
}

// ---------------------------------------------------------------------------
// Lender pool.
// ---------------------------------------------------------------------------

/// `lend(amount)` from `lender_usdc`, a USDC token account the lender owns.
pub fn lend(world: &World, lender: &Pubkey, lender_usdc: &Pubkey, amount: u64) -> Instruction {
    vigil_ix::lend(&world.network(), lender, lender_usdc, amount)
}

/// `redeem(shares)` into `lender_usdc`.
pub fn redeem(world: &World, lender: &Pubkey, lender_usdc: &Pubkey, shares: u128) -> Instruction {
    vigil_ix::redeem(&world.network(), lender, lender_usdc, shares)
}

pub fn accrue(world: &World, caller: &Pubkey) -> Instruction {
    vigil_ix::accrue(&world.network(), caller)
}

pub fn accept_admin(world: &World, caller: &Pubkey) -> Instruction {
    vigil_ix::accept_admin(&world.network(), caller)
}

pub fn propose_admin(world: &World, admin: &Pubkey, new_admin: &Pubkey) -> Instruction {
    vigil_ix::propose_admin(&world.network(), admin, new_admin)
}

pub fn set_lending_params(
    world: &World,
    admin: &Pubkey,
    params: vigil::LendingParams,
) -> Instruction {
    vigil_ix::set_lending_params(&world.network(), admin, params)
}

// ---------------------------------------------------------------------------
// Atomic unwind (P15).
// ---------------------------------------------------------------------------

pub use vigil_ix::{UnwindPlan, INSTRUCTIONS_SYSVAR_ID};

/// `begin_unwind(amount)`: `withdraw_collateral`'s accounts, then the
/// instructions sysvar.
pub fn begin_unwind(
    world: &World,
    owner: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
    destination: &Pubkey,
    amount: u64,
) -> Instruction {
    vigil_ix::begin_unwind(
        &world.network(),
        owner,
        mint,
        token_program,
        destination,
        amount,
    )
}

/// `end_unwind()`: `held_after` are the non-empty positions at that point.
pub fn end_unwind(world: &World, owner: &Pubkey, held_after: &[Pubkey]) -> Instruction {
    vigil_ix::end_unwind(&world.network(), owner, held_after)
}

/// The composed unwind ([`vigil_ix::unwind`]).
pub fn unwind(world: &World, plan: &UnwindPlan, swap: Vec<Instruction>) -> Vec<Instruction> {
    vigil_ix::unwind(&world.network(), plan, swap)
}

/// `withdraw_from_hedge()` of `owner`, naming the asset of `mint` (any
/// listed asset; its perp link is read from the world).
pub fn withdraw_from_hedge(
    world: &World,
    owner: &Pubkey,
    owner_usdc: &Pubkey,
    mint: &Pubkey,
) -> Instruction {
    let asset = asset_address(&pool_of(world), mint);
    let perp = read_account::<vigil::state::Asset>(world, &asset).perp;
    vigil_ix::withdraw_from_hedge(&world.network(), owner, owner_usdc, mint, &perp)
}
