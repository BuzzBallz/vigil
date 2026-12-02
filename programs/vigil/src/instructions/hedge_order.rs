//! `hedge_order`: an IOC order on the hedge account, signed by the hedge authority.

use anchor_lang::prelude::*;
use phoenix_cpi::ix::{IocOrder, SelfTradeBehavior, Side, TraderIndex};
use phoenix_cpi::{
    ACTIVE_TRADER_BUFFER_HEADER, GLOBAL_TRADER_INDEX_HEADER, PHOENIX_GLOBAL_CONFIG,
    PHOENIX_LOG_AUTHORITY, PHOENIX_PROGRAM_ID,
};

use crate::constants::{HEDGE_SEED, MARGIN_SEED, POOL_SEED};
use crate::error::VigilError;
use crate::events::HedgeOrderPlaced;
use crate::phoenix::invoke_with_seeds;
use crate::state::{MarginAccount, Pool};

/// Order side, as an instruction argument.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderSide {
    Bid,
    Ask,
}

#[derive(Accounts)]
pub struct HedgeOrder<'info> {
    pub admin: Signer<'info>,

    #[account(
        seeds = [POOL_SEED, pool.usdc_mint.as_ref()],
        bump = pool.bump,
        has_one = admin @ VigilError::NotPoolAdmin,
    )]
    pub pool: Box<Account<'info, Pool>>,

    #[account(
        seeds = [MARGIN_SEED, pool.key().as_ref(), margin_account.owner.as_ref()],
        bump = margin_account.bump,
        has_one = pool @ VigilError::MarginAccountMismatch,
    )]
    pub margin_account: Box<Account<'info, MarginAccount>>,

    /// CHECK: program-derived signer, checked by its seeds.
    #[account(
        seeds = [HEDGE_SEED, pool.key().as_ref(), margin_account.owner.as_ref()],
        bump = margin_account.hedge_bump,
    )]
    pub hedge_authority: UncheckedAccount<'info>,

    /// CHECK: the linked hedge account; its address was verified by `link_phoenix`.
    #[account(mut, address = margin_account.hedge_trader @ VigilError::MarginAccountMismatch)]
    pub hedge_trader: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(address = PHOENIX_PROGRAM_ID)]
    pub phoenix_program: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(address = PHOENIX_LOG_AUTHORITY)]
    pub phoenix_log_authority: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(mut, address = PHOENIX_GLOBAL_CONFIG)]
    pub phoenix_global_config: UncheckedAccount<'info>,

    /// CHECK: the address recorded at `init_pool`.
    #[account(mut, address = pool.perp_asset_map @ VigilError::PoolAccountMismatch)]
    pub perp_asset_map: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(mut, address = GLOBAL_TRADER_INDEX_HEADER)]
    pub global_trader_index: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(mut, address = ACTIVE_TRADER_BUFFER_HEADER)]
    pub active_trader_buffer: UncheckedAccount<'info>,

    /// CHECK: the market. Phoenix checks that it is one of its orderbooks;
    /// gate G0 has no asset registry to bind a collateral to its perp yet.
    #[account(mut, owner = PHOENIX_PROGRAM_ID @ VigilError::PoolAccountMismatch)]
    pub orderbook: UncheckedAccount<'info>,

    /// CHECK: the market's spline collection; Phoenix checks it against the orderbook.
    #[account(mut, owner = PHOENIX_PROGRAM_ID @ VigilError::PoolAccountMismatch)]
    pub spline_collection: UncheckedAccount<'info>,
}

pub fn handle_hedge_order(
    ctx: Context<HedgeOrder>,
    side: OrderSide,
    base_lots: u64,
    limit_price_ticks: u64,
    min_base_lots_to_fill: u64,
    reduce_only: bool,
) -> Result<()> {
    // A hedge order always carries a worst acceptable price: the hedge
    // authority never sweeps a book without a limit.
    require!(
        base_lots > 0 && limit_price_ticks > 0 && min_base_lots_to_fill <= base_lots,
        VigilError::InvalidOrder
    );
    require!(ctx.accounts.margin_account.linked, VigilError::NotLinked);

    let accounts = &ctx.accounts;
    let pool_key = accounts.pool.key();
    let owner = accounts.margin_account.owner;
    let hedge_authority = accounts.hedge_authority.key();

    let order = IocOrder {
        side: match side {
            OrderSide::Bid => Side::Bid,
            OrderSide::Ask => Side::Ask,
        },
        price_in_ticks: Some(limit_price_ticks),
        num_base_lots: base_lots,
        num_quote_lots: None,
        min_base_lots_to_fill,
        min_quote_lots_to_fill: 0,
        self_trade_behavior: SelfTradeBehavior::Abort,
        match_limit: None,
        client_order_id: 0,
        last_valid_slot: None,
        reduce_only,
        cancel_existing: false,
    };
    let instruction = phoenix_cpi::ix::place_market_order(
        &hedge_authority,
        accounts.hedge_trader.key,
        accounts.perp_asset_map.key,
        TraderIndex::HEADERS_ONLY,
        accounts.orderbook.key,
        accounts.spline_collection.key,
        &order,
    );
    invoke_with_seeds(
        &instruction,
        &[
            accounts.phoenix_program.to_account_info(),
            accounts.phoenix_log_authority.to_account_info(),
            accounts.phoenix_global_config.to_account_info(),
            accounts.hedge_authority.to_account_info(),
            accounts.hedge_trader.to_account_info(),
            accounts.perp_asset_map.to_account_info(),
            accounts.global_trader_index.to_account_info(),
            accounts.active_trader_buffer.to_account_info(),
            accounts.orderbook.to_account_info(),
            accounts.spline_collection.to_account_info(),
        ],
        &[&[
            HEDGE_SEED,
            pool_key.as_ref(),
            owner.as_ref(),
            &[accounts.margin_account.hedge_bump],
        ]],
    )?;

    emit!(HedgeOrderPlaced {
        margin_account: accounts.margin_account.key(),
        orderbook: accounts.orderbook.key(),
        is_ask: side == OrderSide::Ask,
        base_lots,
        limit_price_ticks,
        reduce_only,
    });
    Ok(())
}
