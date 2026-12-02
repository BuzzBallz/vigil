//! `link_phoenix`: verify the two pre-registered Phoenix accounts, then make
//! the owner the position authority of the trading account only.

use anchor_lang::prelude::*;
use phoenix_cpi::{PHOENIX_GLOBAL_CONFIG, PHOENIX_LOG_AUTHORITY, PHOENIX_PROGRAM_ID};

use crate::constants::{HEDGE_SEED, MARGIN_SEED, POOL_SEED, TRADE_SEED};
use crate::error::VigilError;
use crate::events::PhoenixLinked;
use crate::phoenix::{invoke_with_seeds, load_verified_trader, read_trader};
use crate::state::{MarginAccount, Pool};

#[derive(Accounts)]
pub struct LinkPhoenix<'info> {
    /// The user. Becomes the position authority of the trading account.
    pub owner: Signer<'info>,

    #[account(seeds = [POOL_SEED, pool.usdc_mint.as_ref()], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,

    #[account(
        mut,
        seeds = [MARGIN_SEED, pool.key().as_ref(), owner.key().as_ref()],
        bump = margin_account.bump,
        has_one = pool @ VigilError::MarginAccountMismatch,
        has_one = owner @ VigilError::MarginAccountMismatch,
    )]
    pub margin_account: Box<Account<'info, MarginAccount>>,

    /// CHECK: program-derived signer, checked by its seeds.
    #[account(
        seeds = [TRADE_SEED, pool.key().as_ref(), owner.key().as_ref()],
        bump = margin_account.trade_bump,
    )]
    pub trade_authority: UncheckedAccount<'info>,

    /// CHECK: program-derived address, checked by its seeds. It signs nothing here.
    #[account(
        seeds = [HEDGE_SEED, pool.key().as_ref(), owner.key().as_ref()],
        bump = margin_account.hedge_bump,
    )]
    pub hedge_authority: UncheckedAccount<'info>,

    /// CHECK: verified in the handler by `load_verified_trader`: owner,
    /// address, authority and every acceptance rule.
    #[account(mut)]
    pub trade_trader: UncheckedAccount<'info>,

    /// CHECK: verified in the handler by `load_verified_trader`. Read only:
    /// the hedge account gets no delegate.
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
}

pub fn handle_link_phoenix(ctx: Context<LinkPhoenix>) -> Result<()> {
    require!(
        !ctx.accounts.margin_account.linked,
        VigilError::AlreadyLinked
    );

    let owner = ctx.accounts.owner.key();
    let pool_key = ctx.accounts.pool.key();
    let trade_authority = ctx.accounts.trade_authority.key();
    let hedge_authority = ctx.accounts.hedge_authority.key();
    let trade_trader = ctx.accounts.trade_trader.to_account_info();
    let hedge_trader = ctx.accounts.hedge_trader.to_account_info();

    let trade = load_verified_trader(&trade_trader, &trade_authority)?;
    let hedge = load_verified_trader(&hedge_trader, &hedge_authority)?;

    // Only the authority can set a delegate and the hedge authority signs
    // nothing but orders, so this cannot be otherwise; it is asserted because
    // hedge equity is what the health engine will count.
    require!(!hedge.is_delegated(), VigilError::HedgeAccountDelegated);
    // Same reasoning for the trading account before its first link.
    require!(
        !trade.is_delegated() || trade.position_authority == owner,
        VigilError::TradeAccountDelegatedToStranger
    );

    let instruction = phoenix_cpi::ix::delegate_trader(&trade_authority, trade_trader.key, &owner);
    invoke_with_seeds(
        &instruction,
        &[
            ctx.accounts.phoenix_program.to_account_info(),
            ctx.accounts.phoenix_log_authority.to_account_info(),
            ctx.accounts.phoenix_global_config.to_account_info(),
            ctx.accounts.trade_authority.to_account_info(),
            trade_trader.clone(),
            ctx.accounts.owner.to_account_info(),
        ],
        &[&[
            TRADE_SEED,
            pool_key.as_ref(),
            owner.as_ref(),
            &[ctx.accounts.margin_account.trade_bump],
        ]],
    )?;

    // Trust the bytes Phoenix wrote, not the fact that the CPI returned.
    let after = read_trader(&trade_trader)?;
    require_keys_eq!(
        after.position_authority,
        owner,
        VigilError::DelegationNotApplied
    );
    require!(
        after.position_authority_swap_disabled(),
        VigilError::PositionAuthoritySwapEnabled
    );

    let margin_key = ctx.accounts.margin_account.key();
    let margin = &mut ctx.accounts.margin_account;
    margin.trade_trader = trade_trader.key();
    margin.hedge_trader = hedge_trader.key();
    margin.linked = true;

    emit!(PhoenixLinked {
        margin_account: margin_key,
        trade_trader: margin.trade_trader,
        hedge_trader: margin.hedge_trader,
        position_authority: owner,
    });
    Ok(())
}
