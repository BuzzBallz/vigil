//! Recovery (P09, P11): `sweep` and `liquidate`, permissionless, and
//! `restore_delegate`, the owner's. The rules are the plain functions of
//! `crate::recovery`; this module reads the accounts, calls them and moves
//! the money.
//!
//! **`sweep(market)`**, one instruction called until it is done; the step is
//! chosen from what it finds (`MarginAccount::recovery`):
//! - `Active`: **A.** the sweep condition (unhealthy at maintenance even
//!   fully hedged) or `SweepNotAllowed`; then Phoenix `DelegateTrader` with
//!   the trade authority itself (the owner can no longer trade the account),
//!   checked on the bytes Phoenix wrote; state `Sweeping`.
//! - `Sweeping` with `market = Some(i)`: **B.** the orderbook passed must be
//!   the market of Phoenix's perp asset map entry `i`; with no entry for
//!   that market in the trading account and no resting order anywhere
//!   (`NothingToSweepOnMarket`), nothing happens; else `CancelAll` on it, then
//!   its position closed by a reduce-only IOC limit-priced at the entry's
//!   price moved `sweep_slippage_bps` against the account, both signed by the
//!   trade authority. A partial fill is accepted; call again.
//! - `Sweeping` with `market = None`: **C.** the trading account must be
//!   flat (no perp entry, HOT clear, else `TradeAccountNotFlat`); what
//!   Phoenix would release (Hawkeye `withdrawable_collateral`), at most the
//!   debt, comes back through Ember into the pool and the debt falls by what
//!   arrived; the excess stays in the trading account (the owner's, back
//!   with `restore_delegate`). State `Swept`.
//! - `Swept` with `market = None`: C again when at least `MIN_MARGIN_RETURN`
//!   can still come back and debt is owed; otherwise the **write-off**: no
//!   collateral left, the hedge account holds no position and less than
//!   `MIN_MARGIN_RETURN` (1 USDC) withdrawable, debt owed (a hedge released
//!   by `rebalance_hedge` leaves nothing withdrawable that the debt could
//!   take; the threshold covers what becomes withdrawable later and what a
//!   withdrawal fee would eat): `Pool::write_off_debt`
//!   (reserve first, then lenders), **at the top level of the transaction
//!   only** (`WriteOffNotTopLevel`, 3 Dec: `begin_unwind` refuses a
//!   transaction with a top-level `sweep`, so no debt is written off where
//!   an unwind runs). Anything else is `NothingToSweep` or
//!   `WriteOffNotAllowed`.
//!
//! **`restore_delegate`** (owner, `OwnerCash` accounts): allowed in
//! `Sweeping` or `Swept` when `C_init + E ≥ D`; `DelegateTrader` back to the
//! owner, state `Active`.
//!
//! **`liquidate(repay_amount)`** on one position: see `handle_liquidate`.
//!
//! Remaining accounts of all three: one `(asset, mint)` pair per non-empty
//! position in slot order, then Phoenix's GTI list then ATB list (writable
//! for `sweep`, read-only enough for the other two).

use anchor_lang::prelude::*;
use anchor_lang::solana_program::instruction::{get_stack_height, TRANSACTION_LEVEL_STACK_HEIGHT};
use anchor_spl::token::Token;
use phoenix_cpi::ix::{IocOrder, SelfTradeBehavior, Side};
use phoenix_cpi::{
    decode_perp_entry, decode_trader_header, trader_perp_activity, trader_perp_entry,
    CAPABILITY_HOT, PHOENIX_PROGRAM_ID,
};

use crate::constants::{
    ASSET_SEED, ESCROW_SEED, MARGIN_SEED, MIN_MARGIN_RETURN, POOL_SEED, TRADE_SEED,
};
use crate::error::VigilError;
use crate::events::{sweep_step, DebtWrittenOff, DelegateRestored, Liquidated, SweepProgress};
use crate::health::{evaluate, position_count, view_margin_of, Focus, Health, HealthAccountInfos};
use crate::hedge::{cost_bps, limit_ticks};
use crate::instructions::asset_admin::TOKEN_2022_ID;
// Globs: Anchor's derive for a struct that nests `CashPath`, `PhoenixRead`
// and `HealthAccounts` needs their generated client modules in scope.
use crate::instructions::borrowing::*;
use crate::instructions::cash::*;
use crate::instructions::collateral::{escrow_balance, transfer_checked};
use crate::instructions::view_health::*;
use crate::lending::unscale;
use crate::phoenix::{invoke_with_seeds, read_trader, TraderIndexAccounts};
use crate::recovery::{margin, sweep_allowed, LiquidationInput};
use crate::sessions::Session;
use crate::state::{Asset, CollateralPosition, MarginAccount, Pool, RecoveryState};
use crate::token_ext::parse_mint;
use crate::valuation::{flag, price_state, PriceGuards};

// ---------------------------------------------------------------------------
// Shared
// ---------------------------------------------------------------------------

/// The trader-index lists after the `(asset, mint)` pairs.
fn index_lists<'a, 'info>(
    margin: &MarginAccount,
    remaining: &'a [AccountInfo<'info>],
    writable: bool,
) -> Result<TraderIndexAccounts<'a, 'info>> {
    TraderIndexAccounts::from_remaining(
        remaining
            .get(2 * position_count(margin)..)
            .ok_or(VigilError::ValuationAccountsMismatch)?,
        writable,
    )
}

/// Health now (debt accrued to `now` on a copy of the books).
fn health_now(
    pool: &Account<Pool>,
    margin: &MarginAccount,
    infos: &HealthAccountInfos,
    now: i64,
    focus: Option<&mut Focus>,
) -> Result<(Health, Option<crate::sessions::SessionState>)> {
    let debt =
        u64::try_from(pool.debt_of(margin, now)?).map_err(|_| error!(VigilError::MathOverflow))?;
    evaluate(pool, &pool.key(), margin, infos, debt, None, None, focus)
}

/// Phoenix `DelegateTrader` on the trading account, signed by the trade
/// authority, then the position authority Phoenix wrote checked.
fn delegate<'info>(
    cash: &CashPath<'info>,
    trade_authority: &AccountInfo<'info>,
    seeds: [&[u8]; 4],
    new_authority: &AccountInfo<'info>,
) -> Result<()> {
    let trader = cash.trade_trader.to_account_info();
    let instruction =
        phoenix_cpi::ix::delegate_trader(trade_authority.key, trader.key, new_authority.key);
    invoke_with_seeds(
        &instruction,
        &[
            cash.phoenix_program.to_account_info(),
            cash.phoenix_log_authority.to_account_info(),
            cash.phoenix_global_config.to_account_info(),
            trade_authority.clone(),
            trader.clone(),
            new_authority.clone(),
        ],
        &[&seeds],
    )?;
    require_keys_eq!(
        read_trader(&trader)?.position_authority,
        *new_authority.key,
        VigilError::DelegationNotApplied
    );
    Ok(())
}

fn to_u64(value: u128) -> Result<u64> {
    u64::try_from(value).map_err(|_| error!(VigilError::MathOverflow))
}

fn to_i64(value: i128) -> i64 {
    i64::try_from(value).unwrap_or(if value < 0 { i64::MIN } else { i64::MAX })
}

// ---------------------------------------------------------------------------
// sweep (P09)
// ---------------------------------------------------------------------------

#[derive(Accounts)]
pub struct Sweep<'info> {
    /// Anyone.
    pub caller: Signer<'info>,

    #[account(mut, seeds = [POOL_SEED, pool.usdc_mint.as_ref()], bump = pool.bump)]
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

    pub cash: CashPath<'info>,

    pub health: HealthAccounts<'info>,

    /// CHECK: step B only: the orderbook of perp asset map entry `market`
    /// (checked against Phoenix's map).
    #[account(mut)]
    pub orderbook: Option<UncheckedAccount<'info>>,

    /// CHECK: step B only: that market's spline collection (Phoenix checks
    /// it against the orderbook).
    #[account(mut)]
    pub spline_collection: Option<UncheckedAccount<'info>>,
}

impl<'info> Sweep<'info> {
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

    /// `CancelAll` or a reduce-only IOC on one market, signed by the trade authority.
    fn market_action(
        &self,
        index: &TraderIndexAccounts<'_, 'info>,
        orderbook: &AccountInfo<'info>,
        spline: &AccountInfo<'info>,
        order: Option<&IocOrder>,
    ) -> Result<()> {
        let signer = self.trade_authority.key;
        let (trader, map) = (self.cash.trade_trader.key, self.cash.perp_asset_map.key);
        let instruction = match order {
            None => phoenix_cpi::ix::cancel_all(
                signer,
                trader,
                map,
                index.index(),
                orderbook.key,
                spline.key,
            ),
            Some(order) => phoenix_cpi::ix::place_market_order(
                signer,
                trader,
                map,
                index.index(),
                orderbook.key,
                spline.key,
                order,
            ),
        };
        let mut infos = Vec::with_capacity(8usize.saturating_add(index.len()));
        infos.extend_from_slice(&[
            self.cash.phoenix_program.to_account_info(),
            self.cash.phoenix_log_authority.to_account_info(),
            self.cash.phoenix_global_config.to_account_info(),
            self.trade_authority.to_account_info(),
            self.cash.trade_trader.to_account_info(),
            self.cash.perp_asset_map.to_account_info(),
        ]);
        index.extend_infos(&mut infos);
        infos.push(orderbook.clone());
        infos.push(spline.clone());
        let signers = Signers::new(self.pool.key(), &self.pool, &self.margin_account);
        invoke_with_seeds(&instruction, &infos, &[&signers.trade()])
    }

    /// Signed base lots of the trading account on `asset_id` (0 when none).
    fn trade_base(&self, asset_id: u32) -> Result<i64> {
        let data = self.cash.trade_trader.try_borrow_data()?;
        Ok(trader_perp_entry(&data, asset_id)
            .map_err(|_| error!(VigilError::TraderDataInvalid))?
            .map_or(0, |(base, _)| base))
    }
}

/// `true` when the trader account has the HOT capability (a resting order somewhere).
fn is_hot(trader: &AccountInfo) -> Result<bool> {
    Ok(read_trader(trader)?.capability_flags & CAPABILITY_HOT != 0)
}

pub fn handle_sweep<'info>(ctx: Context<'info, Sweep<'info>>, market: Option<u32>) -> Result<()> {
    let remaining = ctx.remaining_accounts;
    let accounts = &mut *ctx.accounts;
    accounts
        .cash
        .check(&accounts.pool, &accounts.margin_account)?;
    let clock = Clock::get()?;
    let now = clock.unix_timestamp;
    accounts.pool.accrue(now)?;
    let index = index_lists(&accounts.margin_account, remaining, true)?;
    let debt_before = to_u64(
        accounts
            .pool
            .ledger
            .debt_of(accounts.margin_account.debt_shares)?,
    )?;
    let mut event = SweepProgress {
        margin_account: accounts.margin_account.key(),
        caller: accounts.caller.key(),
        step: 0,
        asset_id: 0,
        base_before: 0,
        base_after: 0,
        limit_ticks: 0,
        withdrawable: 0,
        requested: 0,
        received: 0,
        debt_before,
        debt_after: debt_before,
        maint_margin: 0,
        maint_margin_fully_hedged: 0,
    };

    match (accounts.margin_account.recovery, market) {
        // A. Revoke first, so the owner cannot race what follows.
        (RecoveryState::Active, _) => {
            let (health, _) = health_now(
                &accounts.pool,
                &accounts.margin_account,
                &accounts.health_infos(remaining),
                now,
                None,
            )?;
            event.maint_margin = to_i64(health.maint_margin());
            event.maint_margin_fully_hedged = to_i64(margin(
                health.credit_maint_hedged,
                health.equity,
                health.debt,
            ));
            require!(
                sweep_allowed(health.credit_maint_hedged, health.equity, health.debt),
                VigilError::SweepNotAllowed
            );
            let signers = Signers::new(
                accounts.pool.key(),
                &accounts.pool,
                &accounts.margin_account,
            );
            let authority = accounts.trade_authority.to_account_info();
            delegate(&accounts.cash, &authority, signers.trade(), &authority)?;
            accounts.margin_account.recovery = RecoveryState::Sweeping;
            event.step = sweep_step::REVOKED;
        }

        // B. One market: cancel every order, close the position reduce-only.
        (RecoveryState::Sweeping, Some(i)) => {
            let (orderbook, spline) = match (&accounts.orderbook, &accounts.spline_collection) {
                (Some(o), Some(s)) => (o.to_account_info(), s.to_account_info()),
                _ => return err!(VigilError::SweepMarketMismatch),
            };
            let entry = {
                let data = accounts.cash.perp_asset_map.try_borrow_data()?;
                decode_perp_entry(&data, i).map_err(|_| error!(VigilError::SweepMarketMismatch))?
            };
            require!(
                entry.market_account == *orderbook.key && *orderbook.owner == PHOENIX_PROGRAM_ID,
                VigilError::SweepMarketMismatch
            );
            let asset_id = entry.asset_id;
            let has_entry = {
                let data = accounts.cash.trade_trader.try_borrow_data()?;
                trader_perp_entry(&data, asset_id)
                    .map_err(|_| error!(VigilError::TraderDataInvalid))?
                    .is_some()
            };
            require!(
                has_entry || is_hot(&accounts.cash.trade_trader)?,
                VigilError::NothingToSweepOnMarket
            );
            let base0 = accounts.trade_base(asset_id)?;
            accounts.market_action(&index, &orderbook, &spline, None)?;
            if base0 != 0 {
                // The entry's own price rules, for the limit only (any market).
                let guards = PriceGuards {
                    deviation_limit_bps: crate::constants::BPS,
                    band_margin_bps: 0,
                };
                let prices = price_state(&entry, clock.slot, now, &guards);
                require!(
                    prices.flags & flag::STALE == 0 && prices.maint_ticks != 0,
                    VigilError::SweepPriceUnavailable
                );
                let sell = base0 > 0;
                let limit = limit_ticks(
                    prices.maint_ticks,
                    accounts.pool.lending.sweep_slippage_bps,
                    sell,
                );
                let order = IocOrder {
                    side: if sell { Side::Ask } else { Side::Bid },
                    price_in_ticks: Some(limit),
                    num_base_lots: base0.unsigned_abs(),
                    num_quote_lots: None,
                    min_base_lots_to_fill: 0,
                    min_quote_lots_to_fill: 0,
                    self_trade_behavior: SelfTradeBehavior::Abort,
                    match_limit: None,
                    client_order_id: 0,
                    last_valid_slot: None,
                    reduce_only: true,
                    cancel_existing: false,
                };
                accounts.market_action(&index, &orderbook, &spline, Some(&order))?;
                event.limit_ticks = limit;
            }
            event.step = sweep_step::MARKET;
            event.asset_id = asset_id;
            event.base_before = base0;
            event.base_after = accounts.trade_base(asset_id)?;
        }

        // C (and its repetition once swept), or the write-off.
        (state, None) => {
            {
                let data = accounts.cash.trade_trader.try_borrow_data()?;
                let (entries, _) = trader_perp_activity(&data)
                    .map_err(|_| error!(VigilError::TraderDataInvalid))?;
                let header = decode_trader_header(&data)
                    .map_err(|_| error!(VigilError::TraderDataInvalid))?;
                require!(
                    entries == 0 && header.capability_flags & CAPABILITY_HOT == 0,
                    VigilError::TradeAccountNotFlat
                );
            }
            let trade = accounts.cash.trade_trader.to_account_info();
            let view = view_margin_of(&accounts.health_infos(remaining), &trade, &index)?;
            let requested = view.withdrawable_collateral.min(debt_before);
            event.withdrawable = view.withdrawable_collateral;
            if state == RecoveryState::Sweeping || requested >= MIN_MARGIN_RETURN {
                if requested > 0 {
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
                        &index,
                        requested,
                    )?;
                    accounts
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
                    event.received = received;
                }
                event.requested = requested;
                accounts.margin_account.recovery = RecoveryState::Swept;
                event.step = sweep_step::SWEPT;
            } else {
                return write_off(accounts, remaining, &index, debt_before, now);
            }
        }

        (RecoveryState::Swept, Some(_)) => return err!(VigilError::NothingToSweep),
    }

    event.debt_after = to_u64(
        accounts
            .pool
            .ledger
            .debt_of(accounts.margin_account.debt_shares)?,
    )?;
    emit!(event);
    Ok(())
}

/// The write-off of a swept account with nothing left (module doc).
fn write_off<'info>(
    accounts: &mut Sweep<'info>,
    remaining: &[AccountInfo<'info>],
    index: &TraderIndexAccounts<'_, 'info>,
    debt: u64,
    now: i64,
) -> Result<()> {
    require!(debt > 0, VigilError::NothingToSweep);
    // Top level only: with `begin_unwind` refusing a top-level `sweep` in its
    // transaction, no debt is written off in a transaction that unwinds.
    require!(
        get_stack_height() == TRANSACTION_LEVEL_STACK_HEIGHT,
        VigilError::WriteOffNotTopLevel
    );
    require!(
        position_count(&accounts.margin_account) == 0,
        VigilError::WriteOffNotAllowed
    );
    let hedge = accounts.health.hedge_trader.to_account_info();
    require_keys_eq!(
        *hedge.key,
        accounts.margin_account.hedge_trader,
        VigilError::MarginAccountMismatch
    );
    let open = {
        read_trader(&hedge)?;
        let data = hedge.try_borrow_data()?;
        trader_perp_activity(&data)
            .map_err(|_| error!(VigilError::TraderDataInvalid))?
            .1
    };
    let view = view_margin_of(&accounts.health_infos(remaining), &hedge, index)?;
    require!(
        open == 0 && view.withdrawable_collateral < MIN_MARGIN_RETURN,
        VigilError::WriteOffNotAllowed
    );
    let loss = accounts
        .pool
        .write_off_debt(&mut accounts.margin_account, now)?;
    emit!(DebtWrittenOff {
        margin_account: accounts.margin_account.key(),
        caller: accounts.caller.key(),
        debt: to_u64(unscale(loss.debt_scaled, true))?,
        absorbed_by_reserve: to_u64(unscale(loss.absorbed_scaled, false))?,
        borne_by_lenders: to_u64(unscale(loss.socialised_scaled, true))?,
    });
    Ok(())
}

// ---------------------------------------------------------------------------
// restore_delegate (P09)
// ---------------------------------------------------------------------------

/// The owner gets the delegation back: the account is being swept or was
/// swept, and `C_init + E ≥ D` (frozen collateral excluded, the borrowing
/// measure: delegation is control, and control is risk). Remaining accounts:
/// `(asset, mint)` pairs, then the GTI and ATB lists (read-only enough).
pub fn handle_restore_delegate<'info>(ctx: Context<'info, OwnerCash<'info>>) -> Result<()> {
    let remaining = ctx.remaining_accounts;
    let accounts = &mut *ctx.accounts;
    accounts
        .cash
        .check(&accounts.pool, &accounts.margin_account)?;
    require!(
        accounts.margin_account.recovery != RecoveryState::Active,
        VigilError::RestoreNotAllowed
    );
    let now = Clock::get()?.unix_timestamp;
    let infos = HealthAccountInfos {
        calendar: accounts.health.calendar.as_ref(),
        perp_asset_map: accounts.cash.perp_asset_map.as_ref(),
        global_config: accounts.cash.phoenix_global_config.as_ref(),
        phoenix_program: accounts.cash.phoenix_program.as_ref(),
        hedge_trader: accounts.health.hedge_trader.as_ref(),
        hawkeye_program: accounts.health.hawkeye_program.as_ref(),
        remaining,
    };
    let (health, _) = health_now(&accounts.pool, &accounts.margin_account, &infos, now, None)?;
    require!(health.initial_ok(), VigilError::InitialHealthViolated);
    let signers = Signers::new(
        accounts.pool.key(),
        &accounts.pool,
        &accounts.margin_account,
    );
    delegate(
        &accounts.cash,
        accounts.trade_authority.as_ref(),
        signers.trade(),
        accounts.owner.as_ref(),
    )?;
    accounts.margin_account.recovery = RecoveryState::Active;
    emit!(DelegateRestored {
        margin_account: accounts.margin_account.key(),
        position_authority: accounts.owner.key(),
        initial_excess: to_i64(health.initial_excess()),
    });
    Ok(())
}

// ---------------------------------------------------------------------------
// liquidate (P11)
// ---------------------------------------------------------------------------

#[derive(Accounts)]
pub struct Liquidate<'info> {
    /// Anyone: repays USDC from `liquidator_usdc`, receives collateral in
    /// `liquidator_collateral`.
    pub liquidator: Signer<'info>,

    #[account(mut, seeds = [POOL_SEED, pool.usdc_mint.as_ref()], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,

    #[account(
        mut,
        seeds = [MARGIN_SEED, pool.key().as_ref(), margin_account.owner.as_ref()],
        bump = margin_account.bump,
        has_one = pool @ VigilError::MarginAccountMismatch,
    )]
    pub margin_account: Box<Account<'info, MarginAccount>>,

    #[account(
        mut,
        seeds = [ASSET_SEED, pool.key().as_ref(), asset.mint.as_ref()],
        bump = asset.bump,
        has_one = pool @ VigilError::PoolAccountMismatch,
        has_one = mint @ VigilError::AssetNotListed,
    )]
    pub asset: Box<Account<'info, Asset>>,

    /// CHECK: `asset.mint`; owner and data checked by valuation.
    pub mint: UncheckedAccount<'info>,

    /// CHECK: the escrow PDA; the handler checks its contents.
    #[account(
        mut,
        seeds = [ESCROW_SEED, margin_account.key().as_ref(), mint.key().as_ref()],
        bump,
    )]
    pub escrow: UncheckedAccount<'info>,

    /// CHECK: the mint's own token program (legacy SPL Token or Token-2022).
    #[account(address = asset.token_program @ VigilError::TokenProgramMismatch)]
    pub collateral_token_program: UncheckedAccount<'info>,

    /// CHECK: receives the collateral; the token program checks its mint.
    #[account(mut)]
    pub liquidator_collateral: UncheckedAccount<'info>,

    /// CHECK: pays the USDC; the token program checks the signature and mint.
    #[account(mut)]
    pub liquidator_usdc: UncheckedAccount<'info>,

    /// CHECK: `pool.usdc_mint`.
    #[account(address = pool.usdc_mint @ VigilError::PoolAccountMismatch)]
    pub usdc_mint: UncheckedAccount<'info>,

    /// CHECK: `pool.usdc_vault`.
    #[account(mut, address = pool.usdc_vault @ VigilError::PoolAccountMismatch)]
    pub usdc_vault: UncheckedAccount<'info>,

    pub token_program: Program<'info, Token>,

    pub phoenix: PhoenixRead<'info>,

    pub health: HealthAccounts<'info>,
}

/// A liquidator repays `repay_amount` USDC atoms of the account's debt and
/// receives collateral of `asset` worth `repay · (1 + liq_bonus_bps)` at the
/// maintenance valuation price and the effective multiplier, rounded down.
///
/// Allowed in any recovery state, linked or not (decision of 2 Dec: an
/// account a full hedge would cure on paper but whose hedge Phoenix refuses
/// can be neither swept nor hedged; in `OPEN` liquidation is available at
/// once, and hedging first is the keeper's policy), when: the
/// exit clock says `OPEN` (its last 15 minutes included: the clock's `PRE`
/// overlay only lowers the weights) and Phoenix prices the perp externally,
/// the two clocks agreeing; the asset's price is fresh and within the
/// deviation limit; no corporate-action window of the asset; the account
/// unhealthy at maintenance; `repay_amount` at most the cap
/// (`recovery::LiquidationInput::cap`). The mint must not be paused nor the
/// escrow frozen (`MintPaused`, `EscrowFrozen`). After: `C_maint + E − D`
/// not lower than before. No Phoenix trade: the oversized hedge is trimmed
/// by `rebalance_hedge`, in the same transaction or later.
pub fn handle_liquidate<'info>(
    ctx: Context<'info, Liquidate<'info>>,
    repay_amount: u64,
) -> Result<()> {
    let remaining = ctx.remaining_accounts;
    let accounts = &mut *ctx.accounts;
    let margin_account = &accounts.margin_account;
    let now = Clock::get()?.unix_timestamp;
    accounts.pool.accrue(now)?;
    let mint = accounts.asset.mint;
    let mut focus = Focus::new(mint, accounts.asset.perp.perp_asset_index);
    let infos = accounts.phoenix.health_infos(&accounts.health, remaining);
    let (health, state) = health_now(
        &accounts.pool,
        margin_account,
        &infos,
        now,
        Some(&mut focus),
    )?;
    let pos = focus.position.ok_or(VigilError::InsufficientCollateral)?;
    let flags = pos.hedged.value.flags;
    require!(
        state.is_some_and(|s| s.session == Session::Open)
            && !pos.entry.is_internal()
            && flags & flag::TWO_CLOCK_DISAGREEMENT == 0,
        VigilError::LiquidationOutsideOpen
    );
    require!(
        flags & (flag::STALE | flag::DEVIATION) == 0,
        VigilError::LiquidationPriceUnreliable
    );
    require!(
        flags & flag::CORPORATE_ACTION == 0,
        VigilError::LiquidationCorporateAction
    );
    require!(!health.healthy(), VigilError::LiquidationAccountHealthy);

    let slot = margin_account
        .positions
        .iter()
        .position(|p| p.mint == mint && p.amount > 0)
        .ok_or(VigilError::InsufficientCollateral)?;
    let amount = margin_account.positions[slot].amount;
    let a = &pos.assessed;
    let tick_size = pos.entry.tick_size;
    let equity = i128::from(health.equity);
    let table = accounts.asset.weights;
    let input = LiquidationInput {
        table: &table,
        rows: a.rows,
        decimals: accounts.asset.decimals,
        multiplier: a.multiplier,
        price_init: a.price_init,
        price_maint: a.price_maint,
        amount,
        short_lots: pos.short_lots,
        lot_init: a.init_ticks.saturating_mul(tick_size),
        lot_maint: a.maint_ticks.saturating_mul(tick_size),
        withheld: flags & flag::HEDGE_WITHHELD != 0,
        cost_bps: cost_bps(&accounts.asset.hedge),
        bonus_bps: accounts.asset.hedge.liq_bonus_bps,
        base_init: i128::from(health.credit_init_all) - i128::from(pos.hedged.value.credit_init)
            + equity,
        base_maint: i128::from(health.credit_maint) - i128::from(pos.hedged.value.credit_maint)
            + equity,
        debt_shares: margin_account.debt_shares,
        borrow_index: accounts.pool.ledger.borrow_index,
    };
    let cap = input.check_repay(repay_amount).map_err(|code| {
        if let Some(cap) = input.cap() {
            msg!("liquidation cap {}", cap.amount);
        }
        error!(code)
    })?;
    let seized = input.seized(repay_amount).ok_or(VigilError::MathOverflow)?;
    let init_after = input.init_excess_after(repay_amount).unwrap_or(i128::MIN);

    // The transfer out must be possible: clear errors before anything moves.
    let margin_key = margin_account.key();
    let escrow = accounts.escrow.to_account_info();
    let token_program_key = accounts.asset.token_program;
    let held = escrow_balance(&escrow, &token_program_key, &mint, &margin_key)?;
    require!(held >= seized, VigilError::InsufficientCollateral);
    {
        let data = accounts.mint.try_borrow_data()?;
        let parsed = parse_mint(&data, token_program_key == TOKEN_2022_ID)
            .map_err(|_| error!(VigilError::MintDataInvalid))?;
        require!(!parsed.paused, VigilError::MintPaused);
    }

    // USDC in: the debt falls by what the pool received.
    transfer(
        &accounts.token_program,
        &accounts.usdc_mint.to_account_info(),
        &accounts.liquidator_usdc.to_account_info(),
        &accounts.usdc_vault.to_account_info(),
        &accounts.liquidator.to_account_info(),
        &[],
        repay_amount,
    )?;
    let received = accounts
        .pool
        .reduce_debt(&mut accounts.margin_account, repay_amount, now)?;

    // Collateral out, signed by the margin account PDA.
    let pool_key = accounts.pool.key();
    let owner = accounts.margin_account.owner;
    let bump = [accounts.margin_account.bump];
    let seeds: &[&[u8]] = &[MARGIN_SEED, pool_key.as_ref(), owner.as_ref(), &bump];
    transfer_checked(
        &accounts.collateral_token_program.to_account_info(),
        &escrow,
        &accounts.mint.to_account_info(),
        &accounts.liquidator_collateral.to_account_info(),
        &accounts.margin_account.to_account_info(),
        seized,
        accounts.asset.decimals,
        &[seeds],
    )?;
    let left = amount
        .checked_sub(seized)
        .ok_or(VigilError::InsufficientCollateral)?;
    accounts.asset.total_escrowed_raw = accounts
        .asset
        .total_escrowed_raw
        .checked_sub(seized)
        .ok_or(VigilError::MathOverflow)?;
    let margin_account = &mut accounts.margin_account;
    margin_account.positions[slot] = if left == 0 {
        margin_account.hedge_floor_bps[slot] = 0;
        CollateralPosition::default()
    } else {
        CollateralPosition { mint, amount: left }
    };

    // Safety: maintenance health never lower after than before.
    let debt_after = accounts.pool.ledger.debt_of(margin_account.debt_shares)?;
    let maint_before = health.maint_margin();
    let maint_after = input
        .maint_margin_after(repay_amount, debt_after)
        .ok_or(VigilError::MathOverflow)?;
    require!(
        maint_after >= maint_before,
        VigilError::LiquidationLowersHealth
    );

    emit!(Liquidated {
        margin_account: margin_key,
        liquidator: accounts.liquidator.key(),
        mint,
        repay: repay_amount,
        received,
        cap: cap.amount,
        restores_initial: cap.restores,
        seized,
        position_after: left,
        price_maint: a.price_maint,
        multiplier: a.multiplier,
        debt_before: health.debt,
        debt_after: to_u64(debt_after)?,
        maint_margin_before: to_i64(maint_before),
        maint_margin_after: to_i64(maint_after),
        initial_excess_before: to_i64(health.hedge_excess()),
        initial_excess_after: to_i64(init_after),
    });
    Ok(())
}
