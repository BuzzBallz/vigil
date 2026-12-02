//! `move_to_hedge` and `move_from_hedge`: admin scaffolding until the
//! de-risking slices (`rebalance_hedge`, `top_up_hedge`), one account struct
//! for both (`AdminHedge`). Hedge margin is pool money (spec 5): it is debt
//! of the margin account.
//!
//! - `move_to_hedge(amount)`: book `amount` of new debt (`Pool::add_debt`:
//!   pause, caps, cash; **not** the borrowing ceiling, which binds `borrow`
//!   only), move it pool → Ember → the trading account (the cash path of
//!   `borrow`), then `TransferCollateral` trading → hedge signed by the trade
//!   authority. `D` and `E` both rise by `amount`; the trading account ends
//!   where it started. No health check (the action is health-neutral up to
//!   Phoenix's view of the new collateral).
//! - `move_from_hedge(amount)`: `TransferCollateral` hedge → trading signed by
//!   the hedge authority, then, up to the debt (rounded up), the cash path of
//!   `repay` from the trading account: Phoenix withdraw, Ember, the pool,
//!   and the debt falls by what reached the pool. What exceeds the debt
//!   stays in the trading account (owner's cash, never counted). With no
//!   debt it is a plain transfer between the two accounts.
//!
//! Remaining accounts: Phoenix's GTI list then ATB list, writable.

use anchor_lang::prelude::*;

use crate::constants::{HEDGE_SEED, MARGIN_SEED, POOL_SEED, TRADE_SEED};
use crate::error::VigilError;
use crate::events::{MovedFromHedge, MovedToHedge};
// Glob: Anchor's derive for a struct that nests `CashPath` needs its
// generated client modules in scope.
use crate::instructions::cash::*;
use crate::phoenix::TraderIndexAccounts;
use crate::state::{MarginAccount, Pool};

#[derive(Accounts)]
pub struct AdminHedge<'info> {
    pub admin: Signer<'info>,

    #[account(
        mut,
        seeds = [POOL_SEED, pool.usdc_mint.as_ref()],
        bump = pool.bump,
        has_one = admin @ VigilError::NotPoolAdmin,
    )]
    pub pool: Box<Account<'info, Pool>>,

    #[account(
        mut,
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

    /// CHECK: program-derived signer, checked by its seeds.
    #[account(
        seeds = [HEDGE_SEED, pool.key().as_ref(), margin_account.owner.as_ref()],
        bump = margin_account.hedge_bump,
    )]
    pub hedge_authority: UncheckedAccount<'info>,

    /// CHECK: the linked hedge account; its address was verified by `link_phoenix`.
    #[account(mut, address = margin_account.hedge_trader @ VigilError::MarginAccountMismatch)]
    pub hedge_trader: UncheckedAccount<'info>,

    pub cash: CashPath<'info>,
}

pub fn handle_move_to_hedge<'info>(
    ctx: Context<'info, AdminHedge<'info>>,
    amount: u64,
) -> Result<()> {
    require!(amount > 0, VigilError::ZeroAmount);
    let now = Clock::get()?.unix_timestamp;
    let accounts = &mut *ctx.accounts;
    accounts
        .cash
        .check(&accounts.pool, &accounts.margin_account)?;
    let index = TraderIndexAccounts::from_remaining(ctx.remaining_accounts, true)?;
    accounts
        .pool
        .add_debt(&mut accounts.margin_account, amount, now)?;

    let signers = Signers::new(
        accounts.pool.key(),
        &accounts.pool,
        &accounts.margin_account,
    );
    fund_trade_account(
        &accounts.cash,
        &accounts.pool.to_account_info(),
        accounts.trade_authority.as_ref(),
        &signers,
        &index,
        amount,
    )?;
    transfer_collateral(
        &accounts.cash,
        accounts.trade_authority.as_ref(),
        &signers.trade(),
        accounts.cash.trade_trader.as_ref(),
        accounts.hedge_trader.as_ref(),
        &index,
        amount,
    )?;
    accounts.pool.usdc_funded = accounts
        .pool
        .usdc_funded
        .checked_add(amount)
        .ok_or(VigilError::MathOverflow)?;
    accounts.margin_account.usdc_funded = accounts
        .margin_account
        .usdc_funded
        .checked_add(amount)
        .ok_or(VigilError::MathOverflow)?;
    emit!(MovedToHedge {
        margin_account: accounts.margin_account.key(),
        amount,
    });
    Ok(())
}

pub fn handle_move_from_hedge<'info>(
    ctx: Context<'info, AdminHedge<'info>>,
    amount: u64,
) -> Result<()> {
    require!(amount > 0, VigilError::ZeroAmount);
    let now = Clock::get()?.unix_timestamp;
    let accounts = &mut *ctx.accounts;
    accounts
        .cash
        .check(&accounts.pool, &accounts.margin_account)?;
    let index = TraderIndexAccounts::from_remaining(ctx.remaining_accounts, true)?;
    let pool_key = accounts.pool.key();
    let owner = accounts.margin_account.owner;
    let hedge_bump = [accounts.margin_account.hedge_bump];
    let hedge_seeds: [&[u8]; 4] = [HEDGE_SEED, pool_key.as_ref(), owner.as_ref(), &hedge_bump];
    transfer_collateral(
        &accounts.cash,
        accounts.hedge_authority.as_ref(),
        &hedge_seeds,
        accounts.hedge_trader.as_ref(),
        accounts.cash.trade_trader.as_ref(),
        &index,
        amount,
    )?;

    accounts.pool.accrue(now)?;
    let owed = accounts
        .pool
        .ledger
        .debt_of(accounts.margin_account.debt_shares)?;
    let to_repay = u64::try_from(owed.min(u128::from(amount)))
        .map_err(|_| error!(VigilError::MathOverflow))?;
    let mut repaid = 0;
    if to_repay > 0 {
        let signers = Signers::new(pool_key, &accounts.pool, &accounts.margin_account);
        let received = pull_from_trade(
            &accounts.cash,
            &accounts.pool.to_account_info(),
            accounts.trade_authority.as_ref(),
            &signers,
            &index,
            to_repay,
        )?;
        repaid = accounts
            .pool
            .reduce_debt(&mut accounts.margin_account, received, now)?;
        accounts.pool.usdc_defunded = accounts
            .pool
            .usdc_defunded
            .checked_add(received)
            .ok_or(VigilError::MathOverflow)?;
        accounts.margin_account.usdc_defunded = accounts
            .margin_account
            .usdc_defunded
            .checked_add(received)
            .ok_or(VigilError::MathOverflow)?;
    }
    emit!(MovedFromHedge {
        margin_account: accounts.margin_account.key(),
        amount,
        repaid,
    });
    Ok(())
}
