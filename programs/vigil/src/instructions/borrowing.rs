//! Borrowing: `borrow`, `repay`, `withdraw_from_trade`, one account
//! struct for the three (`OwnerCash`), signed by the margin account's owner.
//!
//! - `borrow(amount)`: allowlist while guarded; accrue and book the debt
//!   (`Pool::add_debt`: pause, caps, cash); the borrowing ceiling on the
//!   pool's utilisation after it; the USDC to the **trading** account through
//!   Ember and Phoenix; then the initial condition `C_init + E ≥ D`.
//! - `repay(amount, source)`: from the owner's USDC account or from the
//!   trading account. Capped at the debt (rounded up) *before* anything
//!   moves, so the excess of `amount` stays where it was (the wallet, or the
//!   trading account). The debt falls by what reached the pool. Never
//!   blocked by a pause, a freeze, a revocation (allowlist or delegate) or a
//!   delisting, and never health-checked.
//! - `withdraw_from_trade(amount)`: cash from the trading account to the
//!   owner's USDC account (Phoenix withdraw, Ember, pool's USDC account, then
//!   to the owner), allowed when the initial condition holds afterwards
//!   (the health condition never counted that cash).
//! - `borrow` and `withdraw_from_trade` are refused while a sweep is open or
//!   done (`AccountInRecovery`); `repay` never is.
//!
//! Remaining accounts: `borrow` and `withdraw_from_trade` take one `(asset,
//! mint)` pair per non-empty position in slot order, then Phoenix's GTI list
//! then ATB list (writable); `repay` takes only the two lists (none needed
//! from the wallet).

use anchor_lang::prelude::*;
use anchor_spl::token;

use crate::constants::{ALLOWED_SEED, MARGIN_SEED, POOL_SEED, TRADE_SEED};
use crate::error::VigilError;
use crate::events::{Borrowed, Repaid, WithdrawnFromTrade};
use crate::health::{evaluate, position_count, HealthAccountInfos};
// Globs: Anchor's derive for a struct that nests `CashPath` and
// `HealthAccounts` needs their generated client modules in scope.
use crate::instructions::cash::*;
use crate::instructions::pool_admin::require_allowlisted;
use crate::instructions::view_health::*;
use crate::phoenix::TraderIndexAccounts;
use crate::state::{MarginAccount, Pool, RecoveryState};
use crate::token_ext::parse_token_account;

/// Where a repayment comes from.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepaySource {
    /// The owner's USDC token account (`owner_usdc`), signed by the owner.
    Wallet,
    /// The trading account: Phoenix withdraw, Ember, the pool.
    TradeAccount,
}

/// Accounts of `borrow`, `repay` and `withdraw_from_trade`.
#[derive(Accounts)]
pub struct OwnerCash<'info> {
    pub owner: Signer<'info>,

    #[account(mut, seeds = [POOL_SEED, pool.usdc_mint.as_ref()], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,

    #[account(
        mut,
        seeds = [MARGIN_SEED, pool.key().as_ref(), owner.key().as_ref()],
        bump = margin_account.bump,
    )]
    pub margin_account: Box<Account<'info, MarginAccount>>,

    /// CHECK: the owner's allowlist PDA; read by `borrow` only, while
    /// `pool.guarded`. It may not exist.
    #[account(seeds = [ALLOWED_SEED, pool.key().as_ref(), owner.key().as_ref()], bump)]
    pub allowed: UncheckedAccount<'info>,

    /// CHECK: program-derived signer, checked by its seeds.
    #[account(
        seeds = [TRADE_SEED, pool.key().as_ref(), owner.key().as_ref()],
        bump = margin_account.trade_bump,
    )]
    pub trade_authority: UncheckedAccount<'info>,

    /// CHECK: the owner's USDC token account: source of `repay` from the
    /// wallet (the token program checks the owner's signature and the mint),
    /// destination of `withdraw_from_trade` (mint and owner checked there).
    /// Unused by `borrow`.
    #[account(mut)]
    pub owner_usdc: UncheckedAccount<'info>,

    pub cash: CashPath<'info>,

    pub health: HealthAccounts<'info>,
}

impl<'info> OwnerCash<'info> {
    fn health_infos<'a>(
        &'a self,
        remaining: &'a [AccountInfo<'info>],
    ) -> HealthAccountInfos<'a, 'info> {
        HealthAccountInfos {
            calendar: self.health.calendar.as_ref(),
            perp_asset_map: self.cash.perp_asset_map.as_ref(),
            global_config: self.cash.phoenix_global_config.as_ref(),
            phoenix_program: self.cash.phoenix_program.as_ref(),
            hedge_trader: self.health.hedge_trader.as_ref(),
            hawkeye_program: self.health.hawkeye_program.as_ref(),
            remaining,
        }
    }

    /// `C_init + E ≥ D` with the books as they are now, or `InitialHealthViolated`.
    fn require_initial(&self, remaining: &[AccountInfo<'info>]) -> Result<()> {
        let pool = &self.pool;
        let margin = &self.margin_account;
        let debt = pool.debt_of(margin, Clock::get()?.unix_timestamp)?;
        let debt = u64::try_from(debt).map_err(|_| error!(VigilError::MathOverflow))?;
        let (health, _) = evaluate(
            pool,
            &pool.key(),
            margin,
            &self.health_infos(remaining),
            debt,
            None,
            None,
            None,
        )?;
        require!(health.initial_ok(), VigilError::InitialHealthViolated);
        Ok(())
    }
}

/// Cash and control go back to the owner only while no sweep is open
/// (`borrow`, `withdraw_from_trade`; `withdraw_collateral` with debt).
pub fn require_active(margin: &MarginAccount) -> Result<()> {
    require!(
        margin.recovery == RecoveryState::Active,
        VigilError::AccountInRecovery
    );
    Ok(())
}

/// The GTI and ATB lists after the `(asset, mint)` pairs.
fn index_after_pairs<'a, 'info>(
    margin: &MarginAccount,
    remaining: &'a [AccountInfo<'info>],
) -> Result<TraderIndexAccounts<'a, 'info>> {
    let lists = remaining
        .get(2 * position_count(margin)..)
        .ok_or(VigilError::ValuationAccountsMismatch)?;
    TraderIndexAccounts::from_remaining(lists, true)
}

pub fn handle_borrow<'info>(ctx: Context<'info, OwnerCash<'info>>, amount: u64) -> Result<()> {
    require!(amount > 0, VigilError::ZeroAmount);
    let now = Clock::get()?.unix_timestamp;
    let accounts = &mut *ctx.accounts;
    require_allowlisted(&accounts.pool, &accounts.allowed)?;
    accounts
        .cash
        .check(&accounts.pool, &accounts.margin_account)?;
    require_active(&accounts.margin_account)?;
    let index = index_after_pairs(&accounts.margin_account, ctx.remaining_accounts)?;

    accounts
        .pool
        .add_debt(&mut accounts.margin_account, amount, now)?;
    require!(
        accounts
            .pool
            .ledger
            .within_utilisation(accounts.pool.lending.max_utilisation_bps)?,
        VigilError::UtilisationCeilingExceeded
    );

    let signers = Signers::new(
        accounts.pool.key(),
        &accounts.pool,
        &accounts.margin_account,
    );
    let side = accounts
        .cash
        .trade_side(accounts.trade_authority.as_ref(), &signers);
    fund_phoenix(
        &accounts.cash,
        &accounts.pool.to_account_info(),
        &signers,
        &side,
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

    accounts.require_initial(ctx.remaining_accounts)?;
    let debt = accounts
        .pool
        .ledger
        .debt_of(accounts.margin_account.debt_shares)?;
    emit!(Borrowed {
        margin_account: accounts.margin_account.key(),
        amount,
        debt: u64::try_from(debt).map_err(|_| error!(VigilError::MathOverflow))?,
    });
    Ok(())
}

pub fn handle_repay<'info>(
    ctx: Context<'info, OwnerCash<'info>>,
    amount: u64,
    source: RepaySource,
) -> Result<()> {
    require!(amount > 0, VigilError::ZeroAmount);
    let now = Clock::get()?.unix_timestamp;
    let accounts = &mut *ctx.accounts;
    // Accounts first: the trading account's path and lists, or the pool's
    // USDC account and mint for the wallet.
    let index = match source {
        RepaySource::TradeAccount => {
            accounts
                .cash
                .check(&accounts.pool, &accounts.margin_account)?;
            Some(TraderIndexAccounts::from_remaining(
                ctx.remaining_accounts,
                true,
            )?)
        }
        RepaySource::Wallet => {
            require_keys_eq!(
                *accounts.cash.usdc_vault.key,
                accounts.pool.usdc_vault,
                VigilError::PoolAccountMismatch
            );
            require_keys_eq!(
                *accounts.cash.usdc_mint.key,
                accounts.pool.usdc_mint,
                VigilError::PoolAccountMismatch
            );
            None
        }
    };
    accounts.pool.accrue(now)?;
    let owed = accounts
        .pool
        .ledger
        .debt_of(accounts.margin_account.debt_shares)?;
    require!(owed > 0, VigilError::NoDebt);
    // Capped before anything moves: the excess stays where it was.
    let capped = u64::try_from(owed.min(u128::from(amount)))
        .map_err(|_| error!(VigilError::MathOverflow))?;

    let received = match &index {
        None => {
            let vault = accounts.cash.usdc_vault.to_account_info();
            let before = token::accessor::amount(&vault)?;
            transfer(
                &accounts.cash.token_program,
                &accounts.cash.usdc_mint.to_account_info(),
                &accounts.owner_usdc.to_account_info(),
                &vault,
                &accounts.owner.to_account_info(),
                &[],
                capped,
            )?;
            token::accessor::amount(&vault)?
                .checked_sub(before)
                .ok_or(VigilError::MathOverflow)?
        }
        Some(index) => {
            let signers = Signers::new(
                accounts.pool.key(),
                &accounts.pool,
                &accounts.margin_account,
            );
            let side = accounts
                .cash
                .trade_side(accounts.trade_authority.as_ref(), &signers);
            let received = pull_from_phoenix(
                &accounts.cash,
                &accounts.pool.to_account_info(),
                &signers,
                &side,
                index,
                capped,
            )?;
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
            received
        }
    };
    let applied = accounts
        .pool
        .reduce_debt(&mut accounts.margin_account, received, now)?;
    let debt = accounts
        .pool
        .ledger
        .debt_of(accounts.margin_account.debt_shares)?;
    emit!(Repaid {
        margin_account: accounts.margin_account.key(),
        from_trade_account: source == RepaySource::TradeAccount,
        requested: amount,
        received,
        applied,
        debt: u64::try_from(debt).map_err(|_| error!(VigilError::MathOverflow))?,
    });
    Ok(())
}

pub fn handle_withdraw_from_trade<'info>(
    ctx: Context<'info, OwnerCash<'info>>,
    amount: u64,
) -> Result<()> {
    require!(amount > 0, VigilError::ZeroAmount);
    let accounts = &mut *ctx.accounts;
    accounts
        .cash
        .check(&accounts.pool, &accounts.margin_account)?;
    require_active(&accounts.margin_account)?;
    {
        let data = accounts.owner_usdc.try_borrow_data()?;
        let info =
            parse_token_account(&data).map_err(|_| error!(VigilError::TokenAccountMismatch))?;
        require!(
            *accounts.owner_usdc.owner == anchor_spl::token::ID
                && info.mint == accounts.pool.usdc_mint
                && info.owner == accounts.owner.key(),
            VigilError::TokenAccountMismatch
        );
    }
    let index = index_after_pairs(&accounts.margin_account, ctx.remaining_accounts)?;
    let signers = Signers::new(
        accounts.pool.key(),
        &accounts.pool,
        &accounts.margin_account,
    );
    let pool_info = accounts.pool.to_account_info();
    let side = accounts
        .cash
        .trade_side(accounts.trade_authority.as_ref(), &signers);
    let received = pull_from_phoenix(&accounts.cash, &pool_info, &signers, &side, &index, amount)?;
    // Straight on to the owner: the pool's books never held it.
    transfer(
        &accounts.cash.token_program,
        &accounts.cash.usdc_mint.to_account_info(),
        &accounts.cash.usdc_vault.to_account_info(),
        &accounts.owner_usdc.to_account_info(),
        &pool_info,
        &[&signers.pool()],
        received,
    )?;

    accounts.require_initial(ctx.remaining_accounts)?;
    emit!(WithdrawnFromTrade {
        margin_account: accounts.margin_account.key(),
        requested: amount,
        received,
    });
    Ok(())
}
