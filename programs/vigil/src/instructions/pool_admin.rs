//! Guarded launch (P14): pool switches and the owner allowlist. Admin only.
//! Since the lender pool (P01), `SetPoolSwitches` is also the account context
//! of `propose_admin` and `set_lending_params`.
//!
//! While `pool.guarded` is set, `open_margin_account` and `deposit_collateral`
//! require the owner's `Allowed` account. Revoking closes it: new deposits
//! (and, once it exists, new borrowing) stop; withdrawals and repayments never
//! look at it. There is no switch that pauses withdrawals.

use anchor_lang::prelude::*;

use crate::constants::{ALLOWED_SEED, POOL_SEED};
use crate::error::VigilError;
use crate::events::{AdminProposed, LendingParamsSet, OwnerAllowed, OwnerRevoked, PoolSwitchesSet};
use crate::state::{Allowed, LendingParams, Pool};

#[derive(Accounts)]
pub struct SetPoolSwitches<'info> {
    pub admin: Signer<'info>,

    #[account(
        mut,
        seeds = [POOL_SEED, pool.usdc_mint.as_ref()],
        bump = pool.bump,
        has_one = admin @ VigilError::NotPoolAdmin,
    )]
    pub pool: Box<Account<'info, Pool>>,
}

pub fn handle_set_pool_switches(
    ctx: Context<SetPoolSwitches>,
    guarded: bool,
    deposits_paused: bool,
    borrowing_paused: bool,
) -> Result<()> {
    let pool_key = ctx.accounts.pool.key();
    let pool = &mut ctx.accounts.pool;
    pool.guarded = guarded;
    pool.deposits_paused = deposits_paused;
    pool.borrowing_paused = borrowing_paused;
    emit!(PoolSwitchesSet {
        pool: pool_key,
        guarded,
        deposits_paused,
        borrowing_paused,
    });
    Ok(())
}

/// `propose_admin` (shares `SetPoolSwitches`): the current admin names its
/// successor, replaces the proposal, or cancels it with the default key.
pub fn handle_propose_admin(ctx: Context<SetPoolSwitches>, new_admin: Pubkey) -> Result<()> {
    let pool_key = ctx.accounts.pool.key();
    let pool = &mut ctx.accounts.pool;
    pool.pending_admin = new_admin;
    emit!(AdminProposed {
        pool: pool_key,
        admin: pool.admin,
        pending_admin: new_admin,
    });
    Ok(())
}

/// `set_lending_params` (shares `SetPoolSwitches`): rate curve, reserve
/// factor and caps, bounds checked on write. Accrues first, so the time
/// before the change is charged at the old rate.
pub fn handle_set_lending_params(
    ctx: Context<SetPoolSwitches>,
    params: LendingParams,
) -> Result<()> {
    params.validate()?;
    let now = Clock::get()?.unix_timestamp;
    let pool_key = ctx.accounts.pool.key();
    let pool = &mut ctx.accounts.pool;
    pool.accrue(now)?;
    let old = pool.lending;
    pool.lending = params;
    emit!(LendingParamsSet {
        pool: pool_key,
        old,
        new: params,
    });
    Ok(())
}

#[derive(Accounts)]
#[instruction(owner: Pubkey)]
pub struct AllowOwner<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,

    #[account(
        seeds = [POOL_SEED, pool.usdc_mint.as_ref()],
        bump = pool.bump,
        has_one = admin @ VigilError::NotPoolAdmin,
    )]
    pub pool: Box<Account<'info, Pool>>,

    #[account(
        init,
        payer = admin,
        space = 8 + Allowed::INIT_SPACE,
        seeds = [ALLOWED_SEED, pool.key().as_ref(), owner.as_ref()],
        bump,
    )]
    pub allowed: Box<Account<'info, Allowed>>,

    pub system_program: Program<'info, System>,
}

pub fn handle_allow_owner(ctx: Context<AllowOwner>, owner: Pubkey) -> Result<()> {
    let pool_key = ctx.accounts.pool.key();
    let allowed = &mut ctx.accounts.allowed;
    allowed.pool = pool_key;
    allowed.owner = owner;
    allowed.bump = ctx.bumps.allowed;
    emit!(OwnerAllowed {
        pool: pool_key,
        owner,
    });
    Ok(())
}

#[derive(Accounts)]
pub struct RevokeOwner<'info> {
    /// Receives the account's rent.
    #[account(mut)]
    pub admin: Signer<'info>,

    #[account(
        seeds = [POOL_SEED, pool.usdc_mint.as_ref()],
        bump = pool.bump,
        has_one = admin @ VigilError::NotPoolAdmin,
    )]
    pub pool: Box<Account<'info, Pool>>,

    #[account(
        mut,
        close = admin,
        seeds = [ALLOWED_SEED, pool.key().as_ref(), allowed.owner.as_ref()],
        bump = allowed.bump,
        has_one = pool @ VigilError::PoolAccountMismatch,
    )]
    pub allowed: Box<Account<'info, Allowed>>,
}

pub fn handle_revoke_owner(ctx: Context<RevokeOwner>) -> Result<()> {
    emit!(OwnerRevoked {
        pool: ctx.accounts.pool.key(),
        owner: ctx.accounts.allowed.owner,
    });
    Ok(())
}

/// True when `allowed` is a live `Allowed` account of this program. Its
/// address is checked by the caller's seeds constraint (`["allowed", pool,
/// owner]`), so the data needs no further reading.
pub fn is_allowlisted(allowed: &AccountInfo) -> bool {
    use anchor_lang::Discriminator;
    allowed.owner == &crate::ID
        && allowed
            .try_borrow_data()
            .map(|data| data.get(..8) == Some(Allowed::DISCRIMINATOR))
            .unwrap_or(false)
}

/// The guarded-launch check of `open_margin_account` and `deposit_collateral`.
pub fn require_allowlisted(pool: &Pool, allowed: &AccountInfo) -> Result<()> {
    if pool.guarded {
        require!(is_allowlisted(allowed), VigilError::NotAllowlisted);
    }
    Ok(())
}
