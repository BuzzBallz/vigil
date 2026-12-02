//! `move_to_hedge`: `TransferCollateral` from the trading account to the hedge
//! account, signed by the trade authority. No Ember round trip.

use anchor_lang::prelude::*;
use phoenix_cpi::ix::TraderIndex;
use phoenix_cpi::{
    ACTIVE_TRADER_BUFFER_HEADER, GLOBAL_TRADER_INDEX_HEADER, PHOENIX_GLOBAL_CONFIG,
    PHOENIX_LOG_AUTHORITY, PHOENIX_PROGRAM_ID,
};

use crate::constants::{MARGIN_SEED, POOL_SEED, TRADE_SEED};
use crate::error::VigilError;
use crate::events::MovedToHedge;
use crate::phoenix::invoke_with_seeds;
use crate::state::{MarginAccount, Pool};

#[derive(Accounts)]
pub struct MoveToHedge<'info> {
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
        seeds = [TRADE_SEED, pool.key().as_ref(), margin_account.owner.as_ref()],
        bump = margin_account.trade_bump,
    )]
    pub trade_authority: UncheckedAccount<'info>,

    /// CHECK: the linked trading account; its address was verified by `link_phoenix`.
    #[account(mut, address = margin_account.trade_trader @ VigilError::MarginAccountMismatch)]
    pub trade_trader: UncheckedAccount<'info>,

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
    #[account(address = PHOENIX_GLOBAL_CONFIG)]
    pub phoenix_global_config: UncheckedAccount<'info>,

    /// CHECK: the address recorded at `init_pool`.
    #[account(address = pool.perp_asset_map @ VigilError::PoolAccountMismatch)]
    pub perp_asset_map: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(mut, address = GLOBAL_TRADER_INDEX_HEADER)]
    pub global_trader_index: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(mut, address = ACTIVE_TRADER_BUFFER_HEADER)]
    pub active_trader_buffer: UncheckedAccount<'info>,
}

pub fn handle_move_to_hedge(ctx: Context<MoveToHedge>, amount: u64) -> Result<()> {
    require!(amount > 0, VigilError::ZeroAmount);
    require!(ctx.accounts.margin_account.linked, VigilError::NotLinked);

    let accounts = &ctx.accounts;
    let pool_key = accounts.pool.key();
    let owner = accounts.margin_account.owner;
    let trade_authority = accounts.trade_authority.key();

    let instruction = phoenix_cpi::ix::transfer_collateral(
        &trade_authority,
        accounts.trade_trader.key,
        accounts.hedge_trader.key,
        accounts.perp_asset_map.key,
        TraderIndex::HEADERS_ONLY,
        None,
        amount,
    );
    invoke_with_seeds(
        &instruction,
        &[
            accounts.phoenix_program.to_account_info(),
            accounts.phoenix_log_authority.to_account_info(),
            accounts.phoenix_global_config.to_account_info(),
            accounts.trade_authority.to_account_info(),
            accounts.trade_trader.to_account_info(),
            accounts.hedge_trader.to_account_info(),
            accounts.perp_asset_map.to_account_info(),
            accounts.global_trader_index.to_account_info(),
            accounts.active_trader_buffer.to_account_info(),
        ],
        &[&[
            TRADE_SEED,
            pool_key.as_ref(),
            owner.as_ref(),
            &[accounts.margin_account.trade_bump],
        ]],
    )?;

    emit!(MovedToHedge {
        margin_account: accounts.margin_account.key(),
        amount,
    });
    Ok(())
}
