//! Lender pool (P01): `lend` and `redeem` (one shared account context),
//! `accrue` and `accept_admin` (another). The rules are in `crate::lending`;
//! these handlers move the tokens and keep the accounts.
//!
//! Size: two account contexts for four instructions (`set_lending_params`
//! and `propose_admin` reuse `SetPoolSwitches`), and the lender position is
//! read and written by hand so that `lend` can create it on first use
//! without Anchor's `init_if_needed`.

use anchor_lang::prelude::*;
use anchor_lang::system_program::{self, Allocate, Assign, CreateAccount, Transfer};
use anchor_spl::token::{self, Token, TransferChecked};

use crate::constants::{ALLOWED_SEED, LENDER_SEED, POOL_SEED};
use crate::error::VigilError;
use crate::events::{AdminTransferred, Lent, PoolAccrued, Redeemed};
use crate::instructions::pool_admin::require_allowlisted;
use crate::lending;
use crate::state::{LenderPosition, Pool};

/// Accounts of `lend` and `redeem`.
#[derive(Accounts)]
pub struct LenderFlow<'info> {
    /// Pays the position's rent on the first `lend`.
    #[account(mut)]
    pub lender: Signer<'info>,

    #[account(mut, seeds = [POOL_SEED, pool.usdc_mint.as_ref()], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,

    /// CHECK: the lender's position PDA, created by the first `lend`, then
    /// read and written by the handler (owner, discriminator, pool, owner).
    #[account(mut, seeds = [LENDER_SEED, pool.key().as_ref(), lender.key().as_ref()], bump)]
    pub lender_position: UncheckedAccount<'info>,

    /// CHECK: the lender's allowlist PDA; read by `lend` only while
    /// `pool.guarded`, never by `redeem`. It may not exist.
    #[account(seeds = [ALLOWED_SEED, pool.key().as_ref(), lender.key().as_ref()], bump)]
    pub allowed: UncheckedAccount<'info>,

    /// CHECK: the pool's USDC mint (recorded); the token program checks it
    /// against both token accounts and its decimals.
    #[account(address = pool.usdc_mint @ VigilError::PoolAccountMismatch)]
    pub usdc_mint: UncheckedAccount<'info>,

    /// CHECK: the pool's USDC account (recorded at `init_pool`, a token
    /// account of the pool PDA); its balance is read by the handler.
    #[account(mut, address = pool.usdc_vault @ VigilError::PoolAccountMismatch)]
    pub usdc_vault: UncheckedAccount<'info>,

    /// CHECK: the lender's USDC token account (source of `lend`, destination
    /// of `redeem`); the token program checks its mint and, for `lend`, its owner.
    #[account(mut)]
    pub lender_usdc: UncheckedAccount<'info>,

    pub token_program: Program<'info, Token>,
    pub system_program: Program<'info, System>,
}

/// Accounts of `accrue` (any signer) and `accept_admin` (the proposed admin).
#[derive(Accounts)]
pub struct PoolCaller<'info> {
    pub caller: Signer<'info>,

    #[account(mut, seeds = [POOL_SEED, pool.usdc_mint.as_ref()], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,
}

const POSITION_LEN: usize = 8 + LenderPosition::INIT_SPACE;
/// Offset of `decimals` in an SPL mint.
const MINT_DECIMALS_OFFSET: usize = 44;

/// `transfer_checked` of `amount` USDC atoms from the lender's account into
/// the pool's (`into_pool`, signed by the lender) or back (signed by the pool
/// PDA). The decimals are read from the mint's bytes; the token program
/// checks them, and the mint of both accounts, again.
fn transfer_usdc(accounts: &LenderFlow, into_pool: bool, amount: u64) -> Result<()> {
    let decimals = accounts
        .usdc_mint
        .try_borrow_data()?
        .get(MINT_DECIMALS_OFFSET)
        .copied()
        .ok_or(VigilError::PoolAccountMismatch)?;
    let lender_side = accounts.lender_usdc.to_account_info();
    let pool_side = accounts.usdc_vault.to_account_info();
    let (from, to, authority) = if into_pool {
        (lender_side, pool_side, accounts.lender.to_account_info())
    } else {
        (pool_side, lender_side, accounts.pool.to_account_info())
    };
    let usdc_mint = accounts.pool.usdc_mint;
    let bump = [accounts.pool.bump];
    let pool_seeds: &[&[u8]] = &[POOL_SEED, usdc_mint.as_ref(), &bump];
    token::transfer_checked(
        CpiContext::new_with_signer(
            accounts.token_program.key(),
            TransferChecked {
                from,
                mint: accounts.usdc_mint.to_account_info(),
                to,
                authority,
            },
            &[pool_seeds],
        ),
        amount,
        decimals,
    )
}

/// The lender's position, created (at 0 shares) when the address is empty.
/// Lamports already sent to the address do not block the creation.
fn load_or_create_position<'info>(
    accounts: &LenderFlow<'info>,
    bump: u8,
    create: bool,
) -> Result<LenderPosition> {
    let info = accounts.lender_position.to_account_info();
    let pool = accounts.pool.key();
    let owner = accounts.lender.key();
    if info.owner == &system_program::ID && info.data_is_empty() {
        if !create {
            return Err(VigilError::LenderPositionInvalid.into());
        }
        let bump_bytes = [bump];
        let seeds: &[&[u8]] = &[LENDER_SEED, pool.as_ref(), owner.as_ref(), &bump_bytes];
        let signer: &[&[&[u8]]] = &[seeds];
        let rent = Rent::get()?.minimum_balance(POSITION_LEN);
        let payer = accounts.lender.to_account_info();
        let current = info.lamports();
        if current == 0 {
            system_program::create_account(
                CpiContext::new_with_signer(
                    system_program::ID,
                    CreateAccount {
                        from: payer,
                        to: info.clone(),
                    },
                    signer,
                ),
                rent,
                POSITION_LEN as u64,
                &crate::ID,
            )?;
        } else {
            if current < rent {
                system_program::transfer(
                    CpiContext::new(
                        system_program::ID,
                        Transfer {
                            from: payer,
                            to: info.clone(),
                        },
                    ),
                    rent.saturating_sub(current),
                )?;
            }
            system_program::allocate(
                CpiContext::new_with_signer(
                    system_program::ID,
                    Allocate {
                        account_to_allocate: info.clone(),
                    },
                    signer,
                ),
                POSITION_LEN as u64,
            )?;
            system_program::assign(
                CpiContext::new_with_signer(
                    system_program::ID,
                    Assign {
                        account_to_assign: info.clone(),
                    },
                    signer,
                ),
                &crate::ID,
            )?;
        }
        return Ok(LenderPosition {
            pool,
            owner,
            shares: 0,
            bump,
        });
    }
    // Errors without a source location: the code is enough here and it
    // keeps the binary smaller (docs/pool.md, "Size").
    if info.owner != &crate::ID {
        return Err(VigilError::LenderPositionInvalid.into());
    }
    let position = LenderPosition::try_deserialize(&mut &info.try_borrow_data()?[..])
        .map_err(|_| VigilError::LenderPositionInvalid)?;
    if position.pool != pool || position.owner != owner {
        return Err(VigilError::LenderPositionInvalid.into());
    }
    Ok(position)
}

fn store_position(info: &AccountInfo, position: &LenderPosition) -> Result<()> {
    let mut data = info.try_borrow_mut_data()?;
    let mut writer: &mut [u8] = &mut data;
    position.try_serialize(&mut writer)
}

pub fn handle_lend(ctx: Context<LenderFlow>, amount: u64) -> Result<()> {
    let accounts = &ctx.accounts;
    if accounts.pool.deposits_paused {
        return Err(VigilError::LendingPaused.into());
    }
    require_allowlisted(&accounts.pool, &accounts.allowed)?;
    let mut position = load_or_create_position(accounts, ctx.bumps.lender_position, true)?;

    let now = Clock::get()?.unix_timestamp;
    let pool: &mut Pool = &mut ctx.accounts.pool;
    let shares = lending::lend(&mut pool.ledger, &pool.lending, amount, now)?;
    position.shares = position
        .shares
        .checked_add(shares)
        .ok_or(VigilError::MathOverflow)?;

    let accounts = &ctx.accounts;
    transfer_usdc(accounts, true, amount)?;
    store_position(&accounts.lender_position.to_account_info(), &position)?;

    emit!(Lent {
        pool: accounts.pool.key(),
        lender: accounts.lender.key(),
        amount,
        shares,
        position_shares: position.shares,
    });
    Ok(())
}

pub fn handle_redeem(ctx: Context<LenderFlow>, shares: u128) -> Result<()> {
    let mut position = load_or_create_position(ctx.accounts, ctx.bumps.lender_position, false)?;
    let vault_balance = token::accessor::amount(&ctx.accounts.usdc_vault.to_account_info())?;
    let now = Clock::get()?.unix_timestamp;
    let pool: &mut Pool = &mut ctx.accounts.pool;
    let amount = match lending::redeem(
        &mut pool.ledger,
        &pool.lending,
        position.shares,
        shares,
        vault_balance,
        now,
    ) {
        Ok(amount) => amount,
        Err(VigilError::InsufficientPoolCash) => {
            msg!(
                "Vigil: {} USDC atoms available for redemption now",
                pool.ledger.cash.min(vault_balance)
            );
            return Err(VigilError::InsufficientPoolCash.into());
        }
        Err(code) => return Err(code.into()),
    };
    position.shares = position
        .shares
        .checked_sub(shares)
        .ok_or(VigilError::MathOverflow)?;

    let accounts = &ctx.accounts;
    transfer_usdc(accounts, false, amount)?;
    store_position(&accounts.lender_position.to_account_info(), &position)?;

    emit!(Redeemed {
        pool: accounts.pool.key(),
        lender: accounts.lender.key(),
        shares,
        amount,
        position_shares: position.shares,
    });
    Ok(())
}

pub fn handle_accrue(ctx: Context<PoolCaller>) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let pool_key = ctx.accounts.pool.key();
    let pool = &mut ctx.accounts.pool;
    pool.accrue(now)?;
    emit!(PoolAccrued {
        pool: pool_key,
        ledger: pool.ledger,
    });
    Ok(())
}

pub fn handle_accept_admin(ctx: Context<PoolCaller>) -> Result<()> {
    let caller = ctx.accounts.caller.key();
    let pool_key = ctx.accounts.pool.key();
    let pool = &mut ctx.accounts.pool;
    if pool.pending_admin == Pubkey::default() || pool.pending_admin != caller {
        return Err(VigilError::NotPendingAdmin.into());
    }
    let old_admin = pool.admin;
    pool.admin = caller;
    pool.pending_admin = Pubkey::default();
    emit!(AdminTransferred {
        pool: pool_key,
        old_admin,
        new_admin: caller,
    });
    Ok(())
}
