//! Host-side builders for Vigil instructions and its program-derived addresses.

use anchor_lang::{InstructionData, ToAccountMetas};
use phoenix_cpi::{
    EMBER_PROGRAM_ID, EMBER_STATE, EMBER_VAULT, PHOENIX_GLOBAL_CONFIG, PHOENIX_LOG_AUTHORITY,
    PHOENIX_PROGRAM_ID, SPL_TOKEN_PROGRAM_ID, SYSTEM_PROGRAM_ID,
};
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use vigil::constants::{
    HEDGE_SEED, MARGIN_SEED, POOL_PHUSD_SEED, POOL_SEED, POOL_USDC_SEED, TRADE_PHUSD_SEED,
    TRADE_SEED,
};
use vigil::OrderSide;

use crate::harness::{program_data_address, MarketKeys, TraderIndexKeys, World};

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

/// An instruction that hands Phoenix's GTI and ATB lists over as remaining accounts.
fn instruction_with_index(
    accounts: impl ToAccountMetas,
    data: impl InstructionData,
    index: &TraderIndexKeys,
) -> Instruction {
    let mut instruction = instruction(accounts, data);
    instruction.accounts.extend(index.remaining_metas());
    instruction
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

pub fn fund_trade(world: &World, admin: &Pubkey, owner: &Pubkey, amount: u64) -> Instruction {
    let pool = PoolKeys::derive(&world.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    instruction_with_index(
        vigil::accounts::FundTrade {
            admin: *admin,
            pool: pool.pool,
            margin_account: keys.margin_account,
            trade_authority: keys.trade_authority,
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
            token_program: SPL_TOKEN_PROGRAM_ID,
        },
        vigil::instruction::FundTrade { amount },
        &world.trader_index,
    )
}

pub fn defund(world: &World, admin: &Pubkey, owner: &Pubkey, amount: u64) -> Instruction {
    let pool = PoolKeys::derive(&world.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    instruction_with_index(
        vigil::accounts::Defund {
            admin: *admin,
            pool: pool.pool,
            margin_account: keys.margin_account,
            trade_authority: keys.trade_authority,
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
            perp_asset_map: world.perp_asset_map,
            phoenix_global_vault: world.phusd_global_vault,
            withdraw_queue: world.withdraw_queue,
            token_program: SPL_TOKEN_PROGRAM_ID,
        },
        vigil::instruction::Defund { amount },
        &world.trader_index,
    )
}

pub fn move_to_hedge(world: &World, admin: &Pubkey, owner: &Pubkey, amount: u64) -> Instruction {
    let pool = PoolKeys::derive(&world.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    instruction_with_index(
        vigil::accounts::MoveToHedge {
            admin: *admin,
            pool: pool.pool,
            margin_account: keys.margin_account,
            trade_authority: keys.trade_authority,
            trade_trader: keys.trade_trader,
            hedge_trader: keys.hedge_trader,
            phoenix_program: PHOENIX_PROGRAM_ID,
            phoenix_log_authority: PHOENIX_LOG_AUTHORITY,
            phoenix_global_config: PHOENIX_GLOBAL_CONFIG,
            perp_asset_map: world.perp_asset_map,
        },
        vigil::instruction::MoveToHedge { amount },
        &world.trader_index,
    )
}

pub fn move_from_hedge(world: &World, admin: &Pubkey, owner: &Pubkey, amount: u64) -> Instruction {
    let pool = PoolKeys::derive(&world.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    instruction_with_index(
        vigil::accounts::MoveFromHedge {
            admin: *admin,
            pool: pool.pool,
            margin_account: keys.margin_account,
            hedge_authority: keys.hedge_authority,
            hedge_trader: keys.hedge_trader,
            trade_trader: keys.trade_trader,
            phoenix_program: PHOENIX_PROGRAM_ID,
            phoenix_log_authority: PHOENIX_LOG_AUTHORITY,
            phoenix_global_config: PHOENIX_GLOBAL_CONFIG,
            perp_asset_map: world.perp_asset_map,
        },
        vigil::instruction::MoveFromHedge { amount },
        &world.trader_index,
    )
}

/// Arguments of `hedge_order`.
#[derive(Clone, Copy, Debug)]
pub struct HedgeOrderArgs {
    pub side: OrderSide,
    pub base_lots: u64,
    pub limit_price_ticks: u64,
    pub min_base_lots_to_fill: u64,
    pub reduce_only: bool,
}

pub fn hedge_order(
    world: &World,
    admin: &Pubkey,
    owner: &Pubkey,
    market: MarketKeys,
    args: HedgeOrderArgs,
) -> Instruction {
    let pool = PoolKeys::derive(&world.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    instruction_with_index(
        vigil::accounts::HedgeOrder {
            admin: *admin,
            pool: pool.pool,
            margin_account: keys.margin_account,
            hedge_authority: keys.hedge_authority,
            hedge_trader: keys.hedge_trader,
            phoenix_program: PHOENIX_PROGRAM_ID,
            phoenix_log_authority: PHOENIX_LOG_AUTHORITY,
            phoenix_global_config: PHOENIX_GLOBAL_CONFIG,
            perp_asset_map: world.perp_asset_map,
            orderbook: market.orderbook,
            spline_collection: market.spline_collection,
        },
        vigil::instruction::HedgeOrder {
            side: args.side,
            base_lots: args.base_lots,
            limit_price_ticks: args.limit_price_ticks,
            min_base_lots_to_fill: args.min_base_lots_to_fill,
            reduce_only: args.reduce_only,
        },
        &world.trader_index,
    )
}

pub fn revoke_delegate(world: &World, admin: &Pubkey, owner: &Pubkey) -> Instruction {
    let pool = PoolKeys::derive(&world.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    instruction(
        vigil::accounts::RevokeDelegate {
            admin: *admin,
            pool: pool.pool,
            margin_account: keys.margin_account,
            trade_authority: keys.trade_authority,
            trade_trader: keys.trade_trader,
            phoenix_program: PHOENIX_PROGRAM_ID,
            phoenix_log_authority: PHOENIX_LOG_AUTHORITY,
            phoenix_global_config: PHOENIX_GLOBAL_CONFIG,
        },
        vigil::instruction::RevokeDelegate {},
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
