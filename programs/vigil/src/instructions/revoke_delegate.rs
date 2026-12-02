//! `revoke_delegate`: `DelegateTrader` with the authority itself, which resets
//! the position authority of the trading account.

use anchor_lang::prelude::*;
use phoenix_cpi::{PHOENIX_GLOBAL_CONFIG, PHOENIX_LOG_AUTHORITY, PHOENIX_PROGRAM_ID};

use crate::constants::{MARGIN_SEED, POOL_SEED, TRADE_SEED};
use crate::error::VigilError;
use crate::events::DelegateRevoked;
use crate::phoenix::{invoke_with_seeds, read_trader};
use crate::state::{MarginAccount, Pool};

#[derive(Accounts)]
pub struct RevokeDelegate<'info> {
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

    /// CHECK: fixed address.
    #[account(address = PHOENIX_PROGRAM_ID)]
    pub phoenix_program: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(address = PHOENIX_LOG_AUTHORITY)]
    pub phoenix_log_authority: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(address = PHOENIX_GLOBAL_CONFIG)]
    pub phoenix_global_config: UncheckedAccount<'info>,
}

pub fn handle_revoke_delegate(ctx: Context<RevokeDelegate>) -> Result<()> {
    require!(ctx.accounts.margin_account.linked, VigilError::NotLinked);

    let accounts = &ctx.accounts;
    let pool_key = accounts.pool.key();
    let owner = accounts.margin_account.owner;
    let trade_authority = accounts.trade_authority.key();
    let trade_trader = accounts.trade_trader.to_account_info();

    let instruction =
        phoenix_cpi::ix::delegate_trader(&trade_authority, trade_trader.key, &trade_authority);
    invoke_with_seeds(
        &instruction,
        &[
            accounts.phoenix_program.to_account_info(),
            accounts.phoenix_log_authority.to_account_info(),
            accounts.phoenix_global_config.to_account_info(),
            accounts.trade_authority.to_account_info(),
            trade_trader.clone(),
        ],
        &[&[
            TRADE_SEED,
            pool_key.as_ref(),
            owner.as_ref(),
            &[accounts.margin_account.trade_bump],
        ]],
    )?;

    let after = read_trader(&trade_trader)?;
    require_keys_eq!(
        after.position_authority,
        trade_authority,
        VigilError::DelegationNotApplied
    );

    emit!(DelegateRevoked {
        margin_account: accounts.margin_account.key(),
        trade_trader: trade_trader.key(),
    });
    Ok(())
}
