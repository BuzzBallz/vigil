//! `open_margin_account`: per-owner state and the trade authority's PhUSD account.

use anchor_lang::prelude::*;
use anchor_spl::token::{Mint, Token, TokenAccount};

use crate::constants::{
    ALLOWED_SEED, HEDGE_SEED, MARGIN_LAYOUT_VERSION, MARGIN_SEED, POOL_SEED, TRADE_PHUSD_SEED,
    TRADE_SEED,
};
use crate::error::VigilError;
use crate::events::MarginAccountOpened;
use crate::instructions::pool_admin::require_allowlisted;
use crate::state::{CollateralPosition, MarginAccount, Pool};

#[derive(Accounts)]
pub struct OpenMarginAccount<'info> {
    #[account(mut)]
    pub owner: Signer<'info>,

    #[account(seeds = [POOL_SEED, pool.usdc_mint.as_ref()], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,

    #[account(
        init,
        payer = owner,
        space = 8 + MarginAccount::INIT_SPACE,
        seeds = [MARGIN_SEED, pool.key().as_ref(), owner.key().as_ref()],
        bump,
    )]
    pub margin_account: Box<Account<'info, MarginAccount>>,

    /// CHECK: a program-derived signer with no data. It is the authority of
    /// the user's trading Phoenix account.
    #[account(seeds = [TRADE_SEED, pool.key().as_ref(), owner.key().as_ref()], bump)]
    pub trade_authority: UncheckedAccount<'info>,

    /// CHECK: a program-derived signer with no data. It is the authority of
    /// the user's hedge Phoenix account.
    #[account(seeds = [HEDGE_SEED, pool.key().as_ref(), owner.key().as_ref()], bump)]
    pub hedge_authority: UncheckedAccount<'info>,

    #[account(address = pool.phusd_mint @ VigilError::PoolAccountMismatch)]
    pub phusd_mint: Box<Account<'info, Mint>>,

    /// Phoenix only moves PhUSD to or from a token account owned by the
    /// trader authority (error 269 otherwise), so the trade authority needs
    /// one of its own. It is empty between instructions.
    #[account(
        init,
        payer = owner,
        seeds = [TRADE_PHUSD_SEED, margin_account.key().as_ref()],
        bump,
        token::mint = phusd_mint,
        token::authority = trade_authority,
        token::token_program = token_program,
    )]
    pub trade_phusd: Box<Account<'info, TokenAccount>>,

    pub token_program: Program<'info, Token>,
    pub system_program: Program<'info, System>,

    /// CHECK: the owner's allowlist PDA, required while `pool.guarded`; it
    /// may not exist otherwise. Appended last so that the accounts above keep
    /// their positions.
    #[account(seeds = [ALLOWED_SEED, pool.key().as_ref(), owner.key().as_ref()], bump)]
    pub allowed: UncheckedAccount<'info>,
}

pub fn handle_open_margin_account(ctx: Context<OpenMarginAccount>) -> Result<()> {
    require_allowlisted(&ctx.accounts.pool, &ctx.accounts.allowed)?;
    let margin_key = ctx.accounts.margin_account.key();
    let margin = &mut ctx.accounts.margin_account;
    margin.pool = ctx.accounts.pool.key();
    margin.owner = ctx.accounts.owner.key();
    margin.trade_phusd = ctx.accounts.trade_phusd.key();
    margin.trade_trader = Pubkey::default();
    margin.hedge_trader = Pubkey::default();
    margin.usdc_funded = 0;
    margin.usdc_defunded = 0;
    margin.linked = false;
    margin.bump = ctx.bumps.margin_account;
    margin.trade_bump = ctx.bumps.trade_authority;
    margin.hedge_bump = ctx.bumps.hedge_authority;
    margin.trade_phusd_bump = ctx.bumps.trade_phusd;
    margin.layout_version = MARGIN_LAYOUT_VERSION;
    margin.positions = [CollateralPosition::default(); crate::constants::MAX_COLLATERAL_POSITIONS];
    margin.debt_shares = 0;
    margin.hedge_floor_bps = [0; crate::constants::MAX_COLLATERAL_POSITIONS];

    emit!(MarginAccountOpened {
        margin_account: margin_key,
        pool: margin.pool,
        owner: margin.owner,
        trade_authority: ctx.accounts.trade_authority.key(),
        hedge_authority: ctx.accounts.hedge_authority.key(),
    });
    Ok(())
}
