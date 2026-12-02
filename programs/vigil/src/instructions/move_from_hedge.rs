//! `move_from_hedge`: `TransferCollateral` from the hedge account back to the
//! trading account, signed by the hedge authority. The mirror of
//! `move_to_hedge`; releasing a hedge, and the exit of any round trip, need it,
//! since only the trading account can be withdrawn to the pool.
//!
//! Remaining accounts: Phoenix's global trader index list then its active
//! trader buffer list, headers first (see `phoenix::locate_trader_index`).

use anchor_lang::prelude::*;
use phoenix_cpi::{PHOENIX_GLOBAL_CONFIG, PHOENIX_LOG_AUTHORITY, PHOENIX_PROGRAM_ID};

use crate::constants::{HEDGE_SEED, MARGIN_SEED, POOL_SEED};
use crate::error::VigilError;
use crate::events::MovedFromHedge;
use crate::phoenix::{invoke_with_seeds, TraderIndexAccounts};
use crate::state::{MarginAccount, Pool};

#[derive(Accounts)]
pub struct MoveFromHedge<'info> {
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

    /// CHECK: the linked hedge account (source); its address was verified by `link_phoenix`.
    #[account(mut, address = margin_account.hedge_trader @ VigilError::MarginAccountMismatch)]
    pub hedge_trader: UncheckedAccount<'info>,

    /// CHECK: the linked trading account (destination); its address was verified by `link_phoenix`.
    #[account(mut, address = margin_account.trade_trader @ VigilError::MarginAccountMismatch)]
    pub trade_trader: UncheckedAccount<'info>,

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
}

pub fn handle_move_from_hedge<'info>(
    ctx: Context<'info, MoveFromHedge<'info>>,
    amount: u64,
) -> Result<()> {
    require!(amount > 0, VigilError::ZeroAmount);
    require!(ctx.accounts.margin_account.linked, VigilError::NotLinked);
    let trader_index = TraderIndexAccounts::from_remaining(ctx.remaining_accounts)?;

    let accounts = &ctx.accounts;
    let pool_key = accounts.pool.key();
    let owner = accounts.margin_account.owner;
    let hedge_authority = accounts.hedge_authority.key();

    let instruction = phoenix_cpi::ix::transfer_collateral(
        &hedge_authority,
        accounts.hedge_trader.key,
        accounts.trade_trader.key,
        accounts.perp_asset_map.key,
        trader_index.index(),
        None,
        amount,
    );
    let mut infos = Vec::with_capacity(7usize.saturating_add(trader_index.len()));
    infos.extend_from_slice(&[
        accounts.phoenix_program.to_account_info(),
        accounts.phoenix_log_authority.to_account_info(),
        accounts.phoenix_global_config.to_account_info(),
        accounts.hedge_authority.to_account_info(),
        accounts.hedge_trader.to_account_info(),
        accounts.trade_trader.to_account_info(),
        accounts.perp_asset_map.to_account_info(),
    ]);
    trader_index.extend_infos(&mut infos);
    invoke_with_seeds(
        &instruction,
        &infos,
        &[&[
            HEDGE_SEED,
            pool_key.as_ref(),
            owner.as_ref(),
            &[accounts.margin_account.hedge_bump],
        ]],
    )?;

    emit!(MovedFromHedge {
        margin_account: accounts.margin_account.key(),
        amount,
    });
    Ok(())
}
