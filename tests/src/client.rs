//! Host-side builders for Vigil instructions and its program-derived addresses.

use anchor_lang::{InstructionData, ToAccountMetas};
use phoenix_cpi::{
    EMBER_PROGRAM_ID, EMBER_STATE, EMBER_VAULT, HAWKEYE_PROGRAM_ID, PHOENIX_GLOBAL_CONFIG,
    PHOENIX_LOG_AUTHORITY, PHOENIX_PROGRAM_ID, SPL_TOKEN_PROGRAM_ID, SYSTEM_PROGRAM_ID,
};
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use vigil::constants::{
    ALLOWED_SEED, ASSET_SEED, CALENDAR_SEED, ESCROW_SEED, HEDGE_PHUSD_SEED, HEDGE_SEED,
    LENDER_SEED, MARGIN_SEED, POOL_PHUSD_SEED, POOL_SEED, POOL_USDC_SEED, TRADE_PHUSD_SEED,
    TRADE_SEED,
};

use crate::harness::{program_data_address, TraderIndexKeys, World};

/// Anchor's offset for `#[error_code]` enums.
pub fn error_code(error: vigil::error::VigilError) -> u32 {
    u32::from(error)
}

/// Addresses that depend only on the pool's USDC mint.
#[derive(Clone, Copy, Debug)]
pub struct PoolKeys {
    pub pool: Pubkey,
    pub usdc_vault: Pubkey,
    pub phusd_transit: Pubkey,
}

impl PoolKeys {
    pub fn derive(usdc_mint: &Pubkey) -> Self {
        let pool = Pubkey::find_program_address(&[POOL_SEED, usdc_mint.as_ref()], &vigil::ID).0;
        Self {
            pool,
            usdc_vault: Pubkey::find_program_address(&[POOL_USDC_SEED, pool.as_ref()], &vigil::ID)
                .0,
            phusd_transit: Pubkey::find_program_address(
                &[POOL_PHUSD_SEED, pool.as_ref()],
                &vigil::ID,
            )
            .0,
        }
    }
}

/// Addresses of one owner's margin account and of its two Phoenix accounts.
#[derive(Clone, Copy, Debug)]
pub struct MarginKeys {
    pub owner: Pubkey,
    pub margin_account: Pubkey,
    pub trade_authority: Pubkey,
    pub hedge_authority: Pubkey,
    pub trade_phusd: Pubkey,
    /// Phoenix PDA `["trader", trade_authority, [0, 0]]`.
    pub trade_trader: Pubkey,
    /// Phoenix PDA `["trader", hedge_authority, [0, 0]]`.
    pub hedge_trader: Pubkey,
}

impl MarginKeys {
    pub fn derive(pool: &Pubkey, owner: &Pubkey) -> Self {
        let pda = |seed: &[u8]| {
            Pubkey::find_program_address(&[seed, pool.as_ref(), owner.as_ref()], &vigil::ID).0
        };
        let margin_account = pda(MARGIN_SEED);
        let trade_authority = pda(TRADE_SEED);
        let hedge_authority = pda(HEDGE_SEED);
        Self {
            owner: *owner,
            margin_account,
            trade_authority,
            hedge_authority,
            trade_phusd: Pubkey::find_program_address(
                &[TRADE_PHUSD_SEED, margin_account.as_ref()],
                &vigil::ID,
            )
            .0,
            trade_trader: phoenix_cpi::find_trader_account(&trade_authority, 0, 0).0,
            hedge_trader: phoenix_cpi::find_trader_account(&hedge_authority, 0, 0).0,
        }
    }
}

fn instruction(accounts: impl ToAccountMetas, data: impl InstructionData) -> Instruction {
    Instruction {
        program_id: vigil::ID,
        accounts: accounts.to_account_metas(None),
        data: data.data(),
    }
}

pub fn init_pool(world: &World, admin: &Pubkey) -> Instruction {
    let keys = PoolKeys::derive(&world.usdc_mint);
    instruction(
        vigil::accounts::InitPool {
            admin: *admin,
            program: vigil::ID,
            program_data: program_data_address(&vigil::ID),
            usdc_mint: world.usdc_mint,
            phusd_mint: world.phusd_mint,
            pool: keys.pool,
            usdc_vault: keys.usdc_vault,
            phusd_transit: keys.phusd_transit,
            phoenix_global_vault: world.phusd_global_vault,
            perp_asset_map: world.perp_asset_map,
            withdraw_queue: world.withdraw_queue,
            token_program: SPL_TOKEN_PROGRAM_ID,
            system_program: SYSTEM_PROGRAM_ID,
        },
        vigil::instruction::InitPool {},
    )
}

pub fn open_margin_account(world: &World, owner: &Pubkey) -> Instruction {
    let pool = PoolKeys::derive(&world.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    instruction(
        vigil::accounts::OpenMarginAccount {
            owner: *owner,
            pool: pool.pool,
            margin_account: keys.margin_account,
            trade_authority: keys.trade_authority,
            hedge_authority: keys.hedge_authority,
            phusd_mint: world.phusd_mint,
            trade_phusd: keys.trade_phusd,
            token_program: SPL_TOKEN_PROGRAM_ID,
            system_program: SYSTEM_PROGRAM_ID,
            allowed: allowed_address(&pool.pool, owner),
        },
        vigil::instruction::OpenMarginAccount {},
    )
}

/// `link_phoenix` with explicit trader accounts, so that negative tests can pass wrong ones.
pub fn link_phoenix_with(
    world: &World,
    owner: &Pubkey,
    trade_trader: &Pubkey,
    hedge_trader: &Pubkey,
) -> Instruction {
    let pool = PoolKeys::derive(&world.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    instruction(
        vigil::accounts::LinkPhoenix {
            owner: *owner,
            pool: pool.pool,
            margin_account: keys.margin_account,
            trade_authority: keys.trade_authority,
            hedge_authority: keys.hedge_authority,
            trade_trader: *trade_trader,
            hedge_trader: *hedge_trader,
            phoenix_program: PHOENIX_PROGRAM_ID,
            phoenix_log_authority: PHOENIX_LOG_AUTHORITY,
            phoenix_global_config: PHOENIX_GLOBAL_CONFIG,
        },
        vigil::instruction::LinkPhoenix {},
    )
}

pub fn link_phoenix(world: &World, owner: &Pubkey) -> Instruction {
    let pool = PoolKeys::derive(&world.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    link_phoenix_with(world, owner, &keys.trade_trader, &keys.hedge_trader)
}

/// The cash path between the pool and `owner`'s trading account.
pub fn cash_path(world: &World, owner: &Pubkey) -> vigil::accounts::CashPath {
    let pool = PoolKeys::derive(&world.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    vigil::accounts::CashPath {
        usdc_mint: world.usdc_mint,
        phusd_mint: world.phusd_mint,
        usdc_vault: pool.usdc_vault,
        phusd_transit: pool.phusd_transit,
        trade_phusd: keys.trade_phusd,
        trade_trader: keys.trade_trader,
        ember_program: EMBER_PROGRAM_ID,
        ember_state: EMBER_STATE,
        ember_vault: EMBER_VAULT,
        phoenix_program: PHOENIX_PROGRAM_ID,
        phoenix_log_authority: PHOENIX_LOG_AUTHORITY,
        phoenix_global_config: PHOENIX_GLOBAL_CONFIG,
        phoenix_global_vault: world.phusd_global_vault,
        perp_asset_map: world.perp_asset_map,
        withdraw_queue: world.withdraw_queue,
        token_program: SPL_TOKEN_PROGRAM_ID,
    }
}

/// Calendar, hedge account and Hawkeye, for `owner`'s margin account.
pub fn health_accounts(world: &World, owner: &Pubkey) -> vigil::accounts::HealthAccounts {
    let pool = PoolKeys::derive(&world.usdc_mint);
    vigil::accounts::HealthAccounts {
        calendar: calendar_address(&pool.pool),
        hedge_trader: MarginKeys::derive(&pool.pool, owner).hedge_trader,
        hawkeye_program: HAWKEYE_PROGRAM_ID,
    }
}

/// Phoenix's map, global configuration and program, read-only.
pub fn phoenix_read(world: &World) -> vigil::accounts::PhoenixRead {
    vigil::accounts::PhoenixRead {
        perp_asset_map: world.perp_asset_map,
        phoenix_global_config: PHOENIX_GLOBAL_CONFIG,
        phoenix_program: PHOENIX_PROGRAM_ID,
    }
}

/// One read-only `(asset, mint)` pair per mint, in the given order.
pub fn position_pairs(world: &World, mints: &[Pubkey]) -> Vec<AccountMeta> {
    let pool = pool_of(world);
    mints
        .iter()
        .flat_map(|mint| {
            [
                AccountMeta::new_readonly(asset_address(&pool, mint), false),
                AccountMeta::new_readonly(*mint, false),
            ]
        })
        .collect()
}

/// The GTI and ATB lists, read-only (what Hawkeye's view needs).
pub fn index_readonly(index: &TraderIndexKeys) -> Vec<AccountMeta> {
    index
        .remaining_metas()
        .into_iter()
        .map(|meta| AccountMeta::new_readonly(meta.pubkey, false))
        .collect()
}

fn owner_cash(world: &World, owner: &Pubkey, owner_usdc: &Pubkey) -> vigil::accounts::OwnerCash {
    let pool = PoolKeys::derive(&world.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    vigil::accounts::OwnerCash {
        owner: *owner,
        pool: pool.pool,
        margin_account: keys.margin_account,
        allowed: allowed_address(&pool.pool, owner),
        trade_authority: keys.trade_authority,
        owner_usdc: *owner_usdc,
        cash: cash_path(world, owner),
        health: health_accounts(world, owner),
    }
}

/// `borrow(amount)`: `mints` are the margin account's non-empty positions in
/// slot order; the GTI and ATB lists follow their pairs.
pub fn borrow(world: &World, owner: &Pubkey, mints: &[Pubkey], amount: u64) -> Instruction {
    // `owner_usdc` is unused by `borrow`; any account will do.
    let mut ix = instruction(
        owner_cash(world, owner, owner),
        vigil::instruction::Borrow { amount },
    );
    ix.accounts.extend(position_pairs(world, mints));
    ix.accounts.extend(world.trader_index.remaining_metas());
    ix
}

/// `repay(amount, source)`; from the wallet, `owner_usdc` is the source.
pub fn repay(
    world: &World,
    owner: &Pubkey,
    owner_usdc: &Pubkey,
    amount: u64,
    source: vigil::RepaySource,
) -> Instruction {
    let ix = instruction(
        owner_cash(world, owner, owner_usdc),
        vigil::instruction::Repay { amount, source },
    );
    match source {
        vigil::RepaySource::Wallet => ix,
        vigil::RepaySource::TradeAccount => {
            let mut ix = ix;
            ix.accounts.extend(world.trader_index.remaining_metas());
            ix
        }
    }
}

/// `withdraw_from_trade(amount)` into `owner_usdc`.
pub fn withdraw_from_trade(
    world: &World,
    owner: &Pubkey,
    owner_usdc: &Pubkey,
    mints: &[Pubkey],
    amount: u64,
) -> Instruction {
    let mut ix = instruction(
        owner_cash(world, owner, owner_usdc),
        vigil::instruction::WithdrawFromTrade { amount },
    );
    ix.accounts.extend(position_pairs(world, mints));
    ix.accounts.extend(world.trader_index.remaining_metas());
    ix
}

/// `view_health` of `owner`'s margin account, every account read-only.
pub fn view_health(
    world: &World,
    owner: &Pubkey,
    mints: &[Pubkey],
    session_override: Option<u8>,
) -> Instruction {
    let pool = pool_of(world);
    let mut ix = instruction(
        vigil::accounts::ViewHealth {
            pool,
            margin_account: MarginKeys::derive(&pool, owner).margin_account,
            phoenix: phoenix_read(world),
            health: health_accounts(world, owner),
        },
        vigil::instruction::ViewHealth { session_override },
    );
    ix.accounts.extend(position_pairs(world, mints));
    ix.accounts.extend(index_readonly(&world.trader_index));
    ix
}

/// `["hedge_phusd", margin_account]`.
pub fn hedge_phusd_address(margin_account: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[HEDGE_PHUSD_SEED, margin_account.as_ref()], &vigil::ID).0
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
    let pool = PoolKeys::derive(&world.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    let asset = asset_address(&pool.pool, mint);
    let mut ix = instruction(
        vigil::accounts::RebalanceHedge {
            caller: *caller,
            pool: pool.pool,
            margin_account: keys.margin_account,
            asset,
            mint: *mint,
            hedge_authority: keys.hedge_authority,
            hedge_trader: keys.hedge_trader,
            hedge_phusd: hedge_phusd_address(&keys.margin_account),
            orderbook: perp.orderbook,
            spline_collection: perp.spline_collection,
            caller_usdc: *caller_usdc,
            cash: cash_path(world, owner),
            calendar: calendar_address(&pool.pool),
            hawkeye_program: HAWKEYE_PROGRAM_ID,
            system_program: SYSTEM_PROGRAM_ID,
        },
        vigil::instruction::RebalanceHedge {},
    );
    for meta in position_pairs(world, held) {
        ix.accounts.push(meta);
    }
    ix.accounts.extend(world.trader_index.remaining_metas());
    ix
}

/// `set_hedge_floor(floor_bps)` on `owner`'s position of `mint`.
pub fn set_hedge_floor(
    world: &World,
    owner: &Pubkey,
    mint: &Pubkey,
    floor_bps: u16,
) -> Instruction {
    let pool = pool_of(world);
    instruction(
        vigil::accounts::SetHedgeFloor {
            owner: *owner,
            pool,
            margin_account: MarginKeys::derive(&pool, owner).margin_account,
            asset: asset_address(&pool, mint),
            mint: *mint,
            calendar: calendar_address(&pool),
            perp_asset_map: world.perp_asset_map,
        },
        vigil::instruction::SetHedgeFloor { floor_bps },
    )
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
    let pool = PoolKeys::derive(&world.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    let mut ix = instruction(
        vigil::accounts::Sweep {
            caller: *caller,
            pool: pool.pool,
            margin_account: keys.margin_account,
            trade_authority: keys.trade_authority,
            cash: cash_path(world, owner),
            health: health_accounts(world, owner),
            orderbook: market.map(|(_, m)| m.orderbook),
            spline_collection: market.map(|(_, m)| m.spline_collection),
        },
        vigil::instruction::Sweep {
            market: market.map(|(i, _)| i),
        },
    );
    ix.accounts.extend(position_pairs(world, held));
    ix.accounts.extend(world.trader_index.remaining_metas());
    ix
}

/// `restore_delegate`, signed by `owner` (the `OwnerCash` accounts;
/// `owner_usdc` unused).
pub fn restore_delegate(world: &World, owner: &Pubkey, held: &[Pubkey]) -> Instruction {
    let mut ix = instruction(
        owner_cash(world, owner, owner),
        vigil::instruction::RestoreDelegate {},
    );
    ix.accounts.extend(position_pairs(world, held));
    ix.accounts.extend(index_readonly(&world.trader_index));
    ix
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
    let pool = PoolKeys::derive(&world.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    let mut ix = instruction(
        vigil::accounts::Liquidate {
            liquidator: *liquidator,
            pool: pool.pool,
            margin_account: keys.margin_account,
            asset: asset_address(&pool.pool, mint),
            mint: *mint,
            escrow: escrow_address(&keys.margin_account, mint),
            collateral_token_program: *token_program,
            liquidator_collateral: *liquidator_collateral,
            liquidator_usdc: *liquidator_usdc,
            usdc_mint: world.usdc_mint,
            usdc_vault: pool.usdc_vault,
            token_program: SPL_TOKEN_PROGRAM_ID,
            phoenix: phoenix_read(world),
            health: health_accounts(world, owner),
        },
        vigil::instruction::Liquidate { repay_amount },
    );
    ix.accounts.extend(position_pairs(world, held));
    ix.accounts.extend(index_readonly(&world.trader_index));
    ix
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

/// `["allowed", pool, owner]`.
pub fn allowed_address(pool: &Pubkey, owner: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[ALLOWED_SEED, pool.as_ref(), owner.as_ref()], &vigil::ID).0
}

/// `["asset", pool, mint]`.
pub fn asset_address(pool: &Pubkey, mint: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[ASSET_SEED, pool.as_ref(), mint.as_ref()], &vigil::ID).0
}

/// `["calendar", pool]`.
pub fn calendar_address(pool: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[CALENDAR_SEED, pool.as_ref()], &vigil::ID).0
}

/// `["escrow", margin_account, mint]`.
pub fn escrow_address(margin_account: &Pubkey, mint: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(
        &[ESCROW_SEED, margin_account.as_ref(), mint.as_ref()],
        &vigil::ID,
    )
    .0
}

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
    instruction(
        vigil::accounts::SetPoolSwitches {
            admin: *admin,
            pool: pool_of(world),
        },
        vigil::instruction::SetPoolSwitches {
            guarded,
            deposits_paused,
            borrowing_paused,
        },
    )
}

pub fn allow_owner(world: &World, admin: &Pubkey, owner: &Pubkey) -> Instruction {
    let pool = pool_of(world);
    instruction(
        vigil::accounts::AllowOwner {
            admin: *admin,
            pool,
            allowed: allowed_address(&pool, owner),
            system_program: SYSTEM_PROGRAM_ID,
        },
        vigil::instruction::AllowOwner { owner: *owner },
    )
}

pub fn revoke_owner(world: &World, admin: &Pubkey, owner: &Pubkey) -> Instruction {
    let pool = pool_of(world);
    instruction(
        vigil::accounts::RevokeOwner {
            admin: *admin,
            pool,
            allowed: allowed_address(&pool, owner),
        },
        vigil::instruction::RevokeOwner {},
    )
}

pub fn list_asset(
    world: &World,
    admin: &Pubkey,
    mint: &Pubkey,
    params: vigil::ListAssetParams,
) -> Instruction {
    let pool = pool_of(world);
    instruction(
        vigil::accounts::ListAsset {
            admin: *admin,
            pool,
            mint: *mint,
            asset: asset_address(&pool, mint),
            system_program: SYSTEM_PROGRAM_ID,
        },
        vigil::instruction::ListAsset { params },
    )
}

fn admin_asset(world: &World, admin: &Pubkey, mint: &Pubkey) -> vigil::accounts::AdminAsset {
    let pool = pool_of(world);
    vigil::accounts::AdminAsset {
        admin: *admin,
        pool,
        asset: asset_address(&pool, mint),
    }
}

pub fn set_asset_config(
    world: &World,
    admin: &Pubkey,
    mint: &Pubkey,
    status: vigil::AssetStatus,
    cap_raw: u64,
) -> Instruction {
    instruction(
        admin_asset(world, admin, mint),
        vigil::instruction::SetAssetConfig { status, cap_raw },
    )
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
    instruction(
        admin_asset(world, admin, mint),
        vigil::instruction::SetWeightTable {
            table,
            risk_params_version,
            risk_params_hash,
            hedge,
        },
    )
}

pub fn set_event_windows(
    world: &World,
    admin: &Pubkey,
    mint: &Pubkey,
    windows: Vec<vigil::TimeWindow>,
) -> Instruction {
    instruction(
        admin_asset(world, admin, mint),
        vigil::instruction::SetEventWindows { windows },
    )
}

pub fn set_corporate_action_window(
    world: &World,
    admin: &Pubkey,
    mint: &Pubkey,
    window: vigil::TimeWindow,
) -> Instruction {
    instruction(
        admin_asset(world, admin, mint),
        vigil::instruction::SetCorporateActionWindow { window },
    )
}

pub fn prune_event_windows(world: &World, mint: &Pubkey) -> Instruction {
    instruction(
        vigil::accounts::PruneEventWindows {
            asset: asset_address(&pool_of(world), mint),
        },
        vigil::instruction::PruneEventWindows {},
    )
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
    let pool = pool_of(world);
    instruction(
        vigil::accounts::InitCalendar {
            admin: *admin,
            pool,
            calendar: calendar_address(&pool),
            system_program: SYSTEM_PROGRAM_ID,
        },
        vigil::instruction::InitCalendar {
            first_day: args.first_day,
            last_day: args.last_day,
            closures: args.closures.clone(),
            early_closes: args.early_closes.clone(),
        },
    )
}

fn update_calendar(world: &World, admin: &Pubkey) -> vigil::accounts::UpdateCalendar {
    let pool = pool_of(world);
    vigil::accounts::UpdateCalendar {
        admin: *admin,
        pool,
        calendar: calendar_address(&pool),
    }
}

pub fn replace_calendar(world: &World, admin: &Pubkey, args: &CalendarArgs) -> Instruction {
    instruction(
        update_calendar(world, admin),
        vigil::instruction::ReplaceCalendar {
            first_day: args.first_day,
            last_day: args.last_day,
            closures: args.closures.clone(),
            early_closes: args.early_closes.clone(),
        },
    )
}

pub fn append_calendar(
    world: &World,
    admin: &Pubkey,
    new_last_day: u32,
    closures: Vec<u32>,
    early_closes: Vec<u32>,
) -> Instruction {
    instruction(
        update_calendar(world, admin),
        vigil::instruction::AppendCalendar {
            new_last_day,
            closures,
            early_closes,
        },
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
    let pool = pool_of(world);
    let keys = MarginKeys::derive(&pool, owner);
    instruction(
        vigil::accounts::DepositCollateral {
            owner: *owner,
            pool,
            margin_account: keys.margin_account,
            allowed: allowed_address(&pool, owner),
            asset: asset_address(&pool, mint),
            mint: *mint,
            source: *source,
            escrow: escrow_address(&keys.margin_account, mint),
            token_program: *token_program,
            system_program: SYSTEM_PROGRAM_ID,
        },
        vigil::instruction::DepositCollateral { amount },
    )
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
    let pool = pool_of(world);
    let keys = MarginKeys::derive(&pool, owner);
    instruction(
        vigil::accounts::WithdrawCollateral {
            owner: *owner,
            pool,
            margin_account: keys.margin_account,
            asset: asset_address(&pool, mint),
            mint: *mint,
            destination: *destination,
            escrow: escrow_address(&keys.margin_account, mint),
            token_program: *token_program,
            phoenix: phoenix_read(world),
            health: health_accounts(world, owner),
        },
        vigil::instruction::WithdrawCollateral { amount },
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
    let mut ix = withdraw_collateral(world, owner, mint, token_program, destination, amount);
    ix.accounts.extend(position_pairs(world, after));
    ix.accounts.extend(index_readonly(&world.trader_index));
    ix
}

pub fn migrate_margin_account(world: &World, payer: &Pubkey, owner: &Pubkey) -> Instruction {
    let pool = pool_of(world);
    instruction(
        vigil::accounts::MigrateMarginAccount {
            payer: *payer,
            pool,
            owner: *owner,
            margin_account: MarginKeys::derive(&pool, owner).margin_account,
            system_program: SYSTEM_PROGRAM_ID,
        },
        vigil::instruction::MigrateMarginAccount {},
    )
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
    instruction(
        admin_asset(world, admin, mint),
        vigil::instruction::SetValuationGuards {
            deviation_limit_bps,
            band_margin_bps,
            corporate_action_threshold_bps,
        },
    )
}

/// `refresh_asset` for the asset of `mint` (the mint account is `mint` itself).
pub fn refresh_asset(world: &World, mint: &Pubkey) -> Instruction {
    instruction(
        vigil::accounts::RefreshAsset {
            asset: asset_address(&pool_of(world), mint),
            mint: *mint,
        },
        vigil::instruction::RefreshAsset {},
    )
}

/// `view_collateral` for `owner`'s margin account, with one `(asset, mint)`
/// pair per mint in `mints` (the margin account's non-empty positions, in
/// slot order) as remaining accounts, all read-only.
pub fn view_collateral(world: &World, owner: &Pubkey, mints: &[Pubkey]) -> Instruction {
    let pool = pool_of(world);
    let mut ix = instruction(
        vigil::accounts::ViewCollateral {
            pool,
            margin_account: MarginKeys::derive(&pool, owner).margin_account,
            calendar: calendar_address(&pool),
            perp_asset_map: world.perp_asset_map,
        },
        vigil::instruction::ViewCollateral {},
    );
    for mint in mints {
        ix.accounts
            .push(solana_instruction::AccountMeta::new_readonly(
                asset_address(&pool, mint),
                false,
            ));
        ix.accounts
            .push(solana_instruction::AccountMeta::new_readonly(*mint, false));
    }
    ix
}

// ---------------------------------------------------------------------------
// Lender pool.
// ---------------------------------------------------------------------------

/// `["lender", pool, owner]`.
pub fn lender_position_address(pool: &Pubkey, owner: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[LENDER_SEED, pool.as_ref(), owner.as_ref()], &vigil::ID).0
}

fn lender_flow(
    world: &World,
    lender: &Pubkey,
    lender_usdc: &Pubkey,
) -> vigil::accounts::LenderFlow {
    let pool = PoolKeys::derive(&world.usdc_mint);
    vigil::accounts::LenderFlow {
        lender: *lender,
        pool: pool.pool,
        lender_position: lender_position_address(&pool.pool, lender),
        allowed: allowed_address(&pool.pool, lender),
        usdc_mint: world.usdc_mint,
        usdc_vault: pool.usdc_vault,
        lender_usdc: *lender_usdc,
        token_program: SPL_TOKEN_PROGRAM_ID,
        system_program: SYSTEM_PROGRAM_ID,
    }
}

/// `lend(amount)` from `lender_usdc`, a USDC token account the lender owns.
pub fn lend(world: &World, lender: &Pubkey, lender_usdc: &Pubkey, amount: u64) -> Instruction {
    instruction(
        lender_flow(world, lender, lender_usdc),
        vigil::instruction::Lend { amount },
    )
}

/// `redeem(shares)` into `lender_usdc`.
pub fn redeem(world: &World, lender: &Pubkey, lender_usdc: &Pubkey, shares: u128) -> Instruction {
    instruction(
        lender_flow(world, lender, lender_usdc),
        vigil::instruction::Redeem { shares },
    )
}

pub fn accrue(world: &World, caller: &Pubkey) -> Instruction {
    instruction(
        vigil::accounts::PoolCaller {
            caller: *caller,
            pool: pool_of(world),
        },
        vigil::instruction::Accrue {},
    )
}

pub fn accept_admin(world: &World, caller: &Pubkey) -> Instruction {
    instruction(
        vigil::accounts::PoolCaller {
            caller: *caller,
            pool: pool_of(world),
        },
        vigil::instruction::AcceptAdmin {},
    )
}

pub fn propose_admin(world: &World, admin: &Pubkey, new_admin: &Pubkey) -> Instruction {
    instruction(
        vigil::accounts::SetPoolSwitches {
            admin: *admin,
            pool: pool_of(world),
        },
        vigil::instruction::ProposeAdmin {
            new_admin: *new_admin,
        },
    )
}

pub fn set_lending_params(
    world: &World,
    admin: &Pubkey,
    params: vigil::LendingParams,
) -> Instruction {
    instruction(
        vigil::accounts::SetPoolSwitches {
            admin: *admin,
            pool: pool_of(world),
        },
        vigil::instruction::SetLendingParams { params },
    )
}
