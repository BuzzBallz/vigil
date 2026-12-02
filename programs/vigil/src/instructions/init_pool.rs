//! `init_pool`: the pool state and its two token accounts.

use anchor_lang::prelude::*;
use anchor_spl::token::{Mint, Token, TokenAccount};
use phoenix_cpi::{find_global_vault, PHOENIX_PROGRAM_ID};

use crate::constants::{POOL_PHUSD_SEED, POOL_SEED, POOL_USDC_SEED};
use crate::error::VigilError;
use crate::events::PoolInitialized;
use crate::state::Pool;

#[derive(Accounts)]
pub struct InitPool<'info> {
    /// Pays the rent and becomes the pool admin.
    #[account(mut)]
    pub admin: Signer<'info>,

    pub usdc_mint: Box<Account<'info, Mint>>,

    /// Phoenix's collateral mint. Bound to Phoenix by `phoenix_global_vault` below.
    pub phusd_mint: Box<Account<'info, Mint>>,

    #[account(
        init,
        payer = admin,
        space = 8 + Pool::INIT_SPACE,
        seeds = [POOL_SEED, usdc_mint.key().as_ref()],
        bump,
    )]
    pub pool: Box<Account<'info, Pool>>,

    /// The lenders' USDC. Owned by the pool PDA.
    #[account(
        init,
        payer = admin,
        seeds = [POOL_USDC_SEED, pool.key().as_ref()],
        bump,
        token::mint = usdc_mint,
        token::authority = pool,
        token::token_program = token_program,
    )]
    pub usdc_vault: Box<Account<'info, TokenAccount>>,

    /// PhUSD passes through here between Ember and a trade authority. Ember
    /// requires both of its token accounts to be owned by its signer, and the
    /// pool PDA is that signer.
    #[account(
        init,
        payer = admin,
        seeds = [POOL_PHUSD_SEED, pool.key().as_ref()],
        bump,
        token::mint = phusd_mint,
        token::authority = pool,
        token::token_program = token_program,
    )]
    pub phusd_transit: Box<Account<'info, TokenAccount>>,

    /// Phoenix's vault for `phusd_mint`. The handler checks that it is the
    /// PDA `["vault", phusd_mint]` under Phoenix, which is what makes
    /// `phusd_mint` a Phoenix collateral mint rather than an arbitrary one.
    #[account(token::mint = phusd_mint)]
    pub phoenix_global_vault: Box<Account<'info, TokenAccount>>,

    /// CHECK: a Phoenix-owned account created from a keypair, so its address
    /// cannot be derived. It is recorded here and every later instruction
    /// requires this exact address; Phoenix validates its contents.
    #[account(owner = PHOENIX_PROGRAM_ID @ VigilError::PoolAccountMismatch)]
    pub perp_asset_map: UncheckedAccount<'info>,

    /// CHECK: same as `perp_asset_map`.
    #[account(owner = PHOENIX_PROGRAM_ID @ VigilError::PoolAccountMismatch)]
    pub withdraw_queue: UncheckedAccount<'info>,

    pub token_program: Program<'info, Token>,
    pub system_program: Program<'info, System>,
}

pub fn handle_init_pool(ctx: Context<InitPool>) -> Result<()> {
    let (expected_vault, _) = find_global_vault(&ctx.accounts.phusd_mint.key());
    require_keys_eq!(
        ctx.accounts.phoenix_global_vault.key(),
        expected_vault,
        VigilError::GlobalVaultMismatch
    );

    let pool_key = ctx.accounts.pool.key();
    let pool = &mut ctx.accounts.pool;
    pool.admin = ctx.accounts.admin.key();
    pool.usdc_mint = ctx.accounts.usdc_mint.key();
    pool.phusd_mint = ctx.accounts.phusd_mint.key();
    pool.usdc_vault = ctx.accounts.usdc_vault.key();
    pool.phusd_transit = ctx.accounts.phusd_transit.key();
    pool.phoenix_global_vault = expected_vault;
    pool.perp_asset_map = ctx.accounts.perp_asset_map.key();
    pool.withdraw_queue = ctx.accounts.withdraw_queue.key();
    pool.usdc_funded = 0;
    pool.usdc_defunded = 0;
    pool.bump = ctx.bumps.pool;
    pool.usdc_vault_bump = ctx.bumps.usdc_vault;
    pool.phusd_transit_bump = ctx.bumps.phusd_transit;

    emit!(PoolInitialized {
        pool: pool_key,
        admin: pool.admin,
        usdc_mint: pool.usdc_mint,
        phusd_mint: pool.phusd_mint,
    });
    Ok(())
}
