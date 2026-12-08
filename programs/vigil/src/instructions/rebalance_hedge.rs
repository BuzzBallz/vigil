//! `rebalance_hedge` (permissionless) and `set_hedge_floor` (the carry floor,
//! the owner). The rules are the plain functions of `crate::hedge`; this module
//! reads the accounts, calls them and moves the money.
//!
//! `rebalance_hedge`, for the position of `asset` in one margin account:
//! 1. **Before.** Health with the position captured (`health::evaluate`
//!    with a focus): `E` and Phoenix's withdrawable collateral from Hawkeye,
//!    `D`, every credit, the position's prices, rows and flags, the short.
//!    An earlier position on the same perp holds its short: refused.
//! 2. **Target** (`hedge::hedge_target`) and **permission**
//!    (`hedge::size_action`).
//! 3. **Grow**: the margin the target needs at the initial `hedge_margin` of
//!    the applicable rows, from the pool by direct deposit (pool USDC →
//!    Ember → `hedge_phusd` → Phoenix deposit signed by the hedge authority),
//!    booked as debt (`Pool::add_debt`: pause, caps, cash; not the borrowing
//!    ceiling). Short of headroom, the size the fundable margin supports.
//!    Then a limit-priced IOC sell signed by the hedge authority.
//!    **Shrink**: a limit-priced IOC buy, reduce-only, then the margin is
//!    re-read from Phoenix and adjusted. **Keep**: the margin alone is
//!    adjusted (the top-up after a rally); nothing to adjust is an error.
//!    The margin rules see the hedge account's equity less the initial
//!    margin of the other positions' shorts (`Focus::other_margin`). When
//!    this hedge ends at zero (target 0, no short left) and the account holds
//!    no other position, everything Phoenix lets go comes back, with no
//!    minimum (`hedge::release_all`); otherwise `hedge::margin_move` and its
//!    1 USDC minimum. Every return is capped at the debt; the rest is the
//!    owner's and stays in the hedge account.
//! 4. **After.** The hedge account re-read, health recomputed; a shrink on an
//!    unreliable price must leave the initial condition (frozen collateral
//!    counted) standing.
//! 5. **Fee**: `rebalance_fee_bps` of the notional traded, from the pool to
//!    the caller's USDC account, booked as debt (skipped, flagged, when the
//!    pool cannot lend it).
//!
//! Remaining accounts: one `(asset, mint)` pair per non-empty position in
//! slot order, then Phoenix's GTI list then ATB list, writable.
//!
//! `withdraw_from_hedge` (the owner, 3 Dec; `rebalance_hedge`'s accounts,
//! the owner as caller): the cash of a **flat** hedge
//! account (no perp entry, no resting order) comes out, as much as Phoenix
//! lets go (Hawkeye's `withdrawable_collateral`), through the hedge
//! authority's PhUSD account, Ember and the pool's vault: first to the debt,
//! the rest to the owner's USDC account. No health check: with no short and
//! no order, the hedge account's equity is its cash, it backs nothing but
//! the debt, and the debt is paid first. Remaining accounts: Phoenix's GTI
//! list then ATB list, writable.

use anchor_lang::prelude::*;
use anchor_lang::AccountDeserialize;
use anchor_spl::token;
use phoenix_cpi::ix::{IocOrder, SelfTradeBehavior, Side};
use phoenix_cpi::{
    decode_perp_entry, decode_trader_header, trader_perp_activity, trader_position,
    HAWKEYE_PROGRAM_ID,
};

use crate::constants::{
    ASSET_SEED, BPS, HEDGE_PHUSD_SEED, HEDGE_SEED, MARGIN_LAYOUT_VERSION, MARGIN_SEED, POOL_SEED,
};
use crate::error::VigilError;
use crate::events::{HedgeCashWithdrawn, HedgeFloorSet, HedgeRebalanced};
use crate::health::HealthAccountInfos;
use crate::health::{
    clock_inputs, evaluate, hedge_view, position_count, view_margin_of, Focus, Health,
};
use crate::hedge::{
    cost_bps, floor_lots, hedge_configured, hedge_target, limit_ticks, lots_supported,
    margin_for_rows, margin_move, own_equity, rebalance_fee, release_all, required_margin,
    size_action, MarginMove, SizeAction, TargetInput,
};
use crate::instructions::asset_admin::TOKEN_2022_ID;
// Glob: Anchor's derive for a struct that nests `CashPath` needs its
// generated client modules in scope.
use crate::instructions::cash::*;
use crate::instructions::collateral::create_escrow;
use crate::phoenix::{invoke_with_seeds, TraderIndexAccounts};
use crate::registry::RowSet;
use crate::state::{Asset, Calendar, MarginAccount, Pool};
use crate::token_ext::parse_token_account;
use crate::valuation::{assess_position, flag, price_state, PriceGuards};

/// Bits of `HedgeRebalanced::flags`.
pub mod hedge_flag {
    /// Even a full hedge of the position does not restore the initial condition.
    pub const FULL_NOT_ENOUGH: u8 = 1 << 0;
    /// The pool could not lend the whole margin: a smaller hedge, or a partial top-up.
    pub const MARGIN_LIMITED: u8 = 1 << 1;
    /// The order filled less than asked.
    pub const PARTIAL_FILL: u8 = 1 << 2;
    /// The owner's carry floor set the target.
    pub const FLOOR_BINDING: u8 = 1 << 3;
    /// The pool could not lend the fee: none paid.
    pub const FEE_UNPAID: u8 = 1 << 4;
    /// The account holds no position of the asset (an orphaned short is closed).
    pub const NO_POSITION: u8 = 1 << 5;
}

#[derive(Accounts)]
pub struct RebalanceHedge<'info> {
    /// Anyone. Pays the rent of `hedge_phusd` when it is created, and is paid
    /// the fee.
    #[account(mut)]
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

    #[account(
        seeds = [ASSET_SEED, pool.key().as_ref(), asset.mint.as_ref()],
        bump = asset.bump,
        has_one = pool @ VigilError::PoolAccountMismatch,
        has_one = mint @ VigilError::AssetNotListed,
    )]
    pub asset: Box<Account<'info, Asset>>,

    /// CHECK: `asset.mint`; owner and data checked by valuation.
    pub mint: UncheckedAccount<'info>,

    /// CHECK: program-derived signer, checked by its seeds.
    #[account(
        seeds = [HEDGE_SEED, pool.key().as_ref(), margin_account.owner.as_ref()],
        bump = margin_account.hedge_bump,
    )]
    pub hedge_authority: UncheckedAccount<'info>,

    /// CHECK: the linked hedge account (`link_phoenix` verified it).
    #[account(mut, address = margin_account.hedge_trader @ VigilError::MarginAccountMismatch)]
    pub hedge_trader: UncheckedAccount<'info>,

    /// CHECK: PDA `["hedge_phusd", margin_account]`, the hedge authority's
    /// PhUSD account; created by the first call that moves margin.
    #[account(mut, seeds = [HEDGE_PHUSD_SEED, margin_account.key().as_ref()], bump)]
    pub hedge_phusd: UncheckedAccount<'info>,

    /// CHECK: the asset's perp orderbook (checked against Phoenix's map by valuation).
    #[account(mut, address = asset.perp.orderbook @ VigilError::PerpLinkMismatch)]
    pub orderbook: UncheckedAccount<'info>,

    /// CHECK: the asset's spline collection; Phoenix checks it against the orderbook.
    #[account(mut, address = asset.perp.spline_collection @ VigilError::PerpLinkMismatch)]
    pub spline_collection: UncheckedAccount<'info>,

    /// CHECK: a USDC token account of the caller; read only when a fee is paid.
    #[account(mut)]
    pub caller_usdc: UncheckedAccount<'info>,

    pub cash: CashPath<'info>,

    /// CHECK: the pool's `Calendar` (checked by `health::evaluate`).
    pub calendar: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(address = HAWKEYE_PROGRAM_ID)]
    pub hawkeye_program: UncheckedAccount<'info>,

    pub system_program: Program<'info, System>,
}

impl<'info> RebalanceHedge<'info> {
    fn health_infos<'a>(
        &'a self,
        remaining: &'a [AccountInfo<'info>],
    ) -> HealthAccountInfos<'a, 'info> {
        HealthAccountInfos {
            calendar: self.calendar.as_ref(),
            perp_asset_map: self.cash.perp_asset_map.as_ref(),
            global_config: self.cash.phoenix_global_config.as_ref(),
            phoenix_program: self.cash.phoenix_program.as_ref(),
            hedge_trader: self.hedge_trader.as_ref(),
            hawkeye_program: self.hawkeye_program.as_ref(),
            remaining,
        }
    }

    /// Health now, with the debt accrued to now.
    fn health(
        &self,
        remaining: &[AccountInfo<'info>],
        now: i64,
        focus: Option<&mut Focus>,
    ) -> Result<Health> {
        let debt = self.pool.debt_of(&self.margin_account, now)?;
        let debt = u64::try_from(debt).map_err(|_| error!(VigilError::MathOverflow))?;
        let (health, _) = evaluate(
            &self.pool,
            &self.pool.key(),
            &self.margin_account,
            &self.health_infos(remaining),
            debt,
            None,
            None,
            focus,
        )?;
        Ok(health)
    }

    /// `(base lots, virtual quote lots, cash collateral)` of the hedge account on `asset_id`.
    fn hedge_state(&self, asset_id: u32) -> Result<(i64, i64, i64)> {
        let data = self.hedge_trader.try_borrow_data()?;
        let (base, quote) =
            trader_position(&data, asset_id).map_err(|_| error!(VigilError::TraderDataInvalid))?;
        let header =
            decode_trader_header(&data).map_err(|_| error!(VigilError::TraderDataInvalid))?;
        Ok((base, quote, header.quote_lot_collateral))
    }

    /// Positions of the hedge account on perps other than `asset_id`.
    fn others_open(&self, asset_id: u32) -> Result<u32> {
        let data = self.hedge_trader.try_borrow_data()?;
        let (_, open) =
            trader_perp_activity(&data).map_err(|_| error!(VigilError::TraderDataInvalid))?;
        let (base, _) =
            trader_position(&data, asset_id).map_err(|_| error!(VigilError::TraderDataInvalid))?;
        open.checked_sub(u32::from(base != 0))
            .ok_or_else(|| error!(VigilError::MathOverflow))
    }

    /// The hedge authority's side of the cash path, `hedge_phusd` created if missing.
    fn hedge_side<'a>(&'a self, signers: &'a Signers, bump: u8) -> Result<PhoenixSide<'a, 'info>> {
        let phusd = self.hedge_phusd.to_account_info();
        if phusd.owner != &token::ID {
            let margin_key = self.margin_account.key();
            let bump = [bump];
            let seeds: &[&[u8]] = &[HEDGE_PHUSD_SEED, margin_key.as_ref(), &bump];
            create_escrow(
                &self.caller.to_account_info(),
                &phusd,
                &self.cash.phusd_mint.to_account_info(),
                &self.cash.token_program.to_account_info(),
                self.hedge_authority.key,
                seeds,
            )?;
        }
        Ok(PhoenixSide {
            authority: self.hedge_authority.as_ref(),
            seeds: signers.hedge(),
            phusd,
            trader: self.hedge_trader.to_account_info(),
        })
    }
}

/// Margin from the pool to the hedge account: booked as debt first.
fn add_margin<'info>(
    accounts: &mut RebalanceHedge<'info>,
    index: &TraderIndexAccounts<'_, 'info>,
    bump: u8,
    amount: u64,
    now: i64,
) -> Result<()> {
    accounts
        .pool
        .add_debt(&mut accounts.margin_account, amount, now)?;
    let signers = Signers::new(
        accounts.pool.key(),
        &accounts.pool,
        &accounts.margin_account,
    );
    let side = accounts.hedge_side(&signers, bump)?;
    fund_phoenix(
        &accounts.cash,
        &accounts.pool.to_account_info(),
        &signers,
        &side,
        index,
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
    Ok(())
}

/// Margin back to the pool, at most the debt: the debt falls by what arrives.
fn return_margin<'info>(
    accounts: &mut RebalanceHedge<'info>,
    index: &TraderIndexAccounts<'_, 'info>,
    bump: u8,
    amount: u64,
    now: i64,
) -> Result<u64> {
    let owed = accounts.pool.debt_of(&accounts.margin_account, now)?;
    let amount = u64::try_from(owed.min(u128::from(amount)))
        .map_err(|_| error!(VigilError::MathOverflow))?;
    if amount == 0 {
        return Ok(0);
    }
    let signers = Signers::new(
        accounts.pool.key(),
        &accounts.pool,
        &accounts.margin_account,
    );
    let side = accounts.hedge_side(&signers, bump)?;
    let received = pull_from_phoenix(
        &accounts.cash,
        &accounts.pool.to_account_info(),
        &signers,
        &side,
        index,
        amount,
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
    Ok(received)
}

/// A limit-priced IOC on the asset's perp, signed by the hedge authority.
fn place_order<'info>(
    accounts: &RebalanceHedge<'info>,
    index: &TraderIndexAccounts<'_, 'info>,
    sell: bool,
    lots: u64,
    limit: u64,
) -> Result<()> {
    let signers = Signers::new(
        accounts.pool.key(),
        &accounts.pool,
        &accounts.margin_account,
    );
    let order = IocOrder {
        side: if sell { Side::Ask } else { Side::Bid },
        price_in_ticks: Some(limit),
        num_base_lots: lots,
        num_quote_lots: None,
        min_base_lots_to_fill: 0,
        min_quote_lots_to_fill: 0,
        self_trade_behavior: SelfTradeBehavior::Abort,
        match_limit: None,
        client_order_id: 0,
        last_valid_slot: None,
        reduce_only: !sell,
        cancel_existing: false,
    };
    let instruction = phoenix_cpi::ix::place_market_order(
        accounts.hedge_authority.key,
        accounts.hedge_trader.key,
        accounts.cash.perp_asset_map.key,
        index.index(),
        accounts.orderbook.key,
        accounts.spline_collection.key,
        &order,
    );
    let mut infos = Vec::with_capacity(8usize.saturating_add(index.len()));
    infos.extend_from_slice(&[
        accounts.cash.phoenix_program.to_account_info(),
        accounts.cash.phoenix_log_authority.to_account_info(),
        accounts.cash.phoenix_global_config.to_account_info(),
        accounts.hedge_authority.to_account_info(),
        accounts.hedge_trader.to_account_info(),
        accounts.cash.perp_asset_map.to_account_info(),
    ]);
    index.extend_infos(&mut infos);
    infos.push(accounts.orderbook.to_account_info());
    infos.push(accounts.spline_collection.to_account_info());
    invoke_with_seeds(&instruction, &infos, &[&signers.hedge()])
}

/// The position's figures `rebalance_hedge` works with.
struct Position {
    entry: phoenix_cpi::PerpPriceEntry,
    init_ticks: u64,
    maint_ticks: u64,
    rows: RowSet,
    flags: u16,
    value_init: u64,
    credit_init: u64,
    short_lots: u64,
    floor_bps: u16,
}

pub fn handle_rebalance_hedge<'info>(ctx: Context<'info, RebalanceHedge<'info>>) -> Result<()> {
    let remaining = ctx.remaining_accounts;
    let bump = ctx.bumps.hedge_phusd;
    let accounts = &mut *ctx.accounts;
    accounts
        .cash
        .check(&accounts.pool, &accounts.margin_account)?;
    let hedge = accounts.asset.hedge;
    require!(hedge_configured(&hedge), VigilError::HedgeNotConfigured);
    let clock = Clock::get()?;
    let now = clock.unix_timestamp;
    accounts.pool.accrue(now)?;
    let index = TraderIndexAccounts::from_remaining(
        remaining
            .get(2 * position_count(&accounts.margin_account)..)
            .ok_or(VigilError::ValuationAccountsMismatch)?,
        true,
    )?;

    // 1. Before.
    let mint = accounts.asset.mint;
    let mut focus = Focus::new(mint, accounts.asset.perp.perp_asset_index);
    let before = accounts.health(remaining, now, Some(&mut focus))?;
    if let Some(owner) = focus.perp_owner {
        require_keys_eq!(owner, mint, VigilError::HedgePerpShared);
    }
    let mut hflags = 0u8;
    let pos = match focus.position {
        Some(p) => Position {
            entry: p.entry,
            init_ticks: p.assessed.init_ticks,
            maint_ticks: p.assessed.maint_ticks,
            rows: p.assessed.rows,
            flags: p.hedged.value.flags,
            value_init: p.assessed.value_init,
            credit_init: p.hedged.value.credit_init,
            short_lots: p.short_lots,
            floor_bps: accounts
                .margin_account
                .positions
                .iter()
                .position(|q| q.mint == mint)
                .map_or(0, |slot| accounts.margin_account.hedge_floor_bps[slot]),
        },
        None => {
            // No position: only an orphaned short to close (target 0).
            hflags |= hedge_flag::NO_POSITION;
            let entry = {
                let map = accounts.cash.perp_asset_map.try_borrow_data()?;
                decode_perp_entry(&map, accounts.asset.perp.perp_asset_index)
                    .map_err(|_| error!(VigilError::PerpEntryInvalid))?
            };
            crate::valuation::check_perp_link(&accounts.asset, &entry)
                .map_err(|code| error!(code))?;
            let guards = PriceGuards {
                deviation_limit_bps: accounts.asset.deviation_limit_bps,
                band_margin_bps: accounts.asset.band_margin_bps,
            };
            let prices = price_state(&entry, clock.slot, now, &guards);
            let base = accounts.hedge_state(entry.asset_id)?.0;
            Position {
                entry,
                init_ticks: prices.init_ticks,
                maint_ticks: prices.maint_ticks,
                rows: RowSet::default(),
                flags: prices.flags,
                value_init: 0,
                credit_init: 0,
                short_lots: if base < 0 { base.unsigned_abs() } else { 0 },
                floor_bps: 0,
            }
        }
    };
    let lots0 = pos.short_lots;
    let tick_size = pos.entry.tick_size;
    let lot_value = pos.init_ticks.saturating_mul(tick_size);
    let lot_notional = pos.maint_ticks.saturating_mul(tick_size);
    let margin_bps = margin_for_rows(&hedge, pos.rows);
    let asset_id = pos.entry.asset_id;
    // The hedge account is shared: the other positions' shorts keep their
    // initial margin, and this position's rules see only the rest.
    let reserved = focus.other_margin;
    let own_before = own_equity(before.equity, reserved);

    // 2. Target and permission.
    let base = i128::from(before.credit_init_all) - i128::from(pos.credit_init)
        + i128::from(before.equity)
        - i128::from(before.debt);
    let target = hedge_target(&TargetInput {
        table: &accounts.asset.weights,
        rows: pos.rows,
        value: pos.value_init,
        lot_value,
        withheld: pos.flags & flag::BAND_SATURATED != 0,
        base,
        current_lots: lots0,
        floor_bps: pos.floor_bps,
        cost_bps: cost_bps(&hedge),
    });
    if target.full_not_enough {
        hflags |= hedge_flag::FULL_NOT_ENOUGH;
    }
    if target.floor_lots > target.need_lots {
        hflags |= hedge_flag::FLOOR_BINDING;
    }
    let unreliable = pos.flags & (flag::STALE | flag::BAND_SATURATED) != 0;
    let action =
        size_action(&target, lots0, before.healthy(), unreliable).map_err(|code| error!(code))?;

    // 3. Margin and order.
    let mut margin_added = 0u64;
    let mut margin_returned = 0u64;
    let (sell, order_lots) = match action {
        SizeAction::Grow(t) => {
            let mut t = t;
            let need = i128::from(required_margin(t, lot_notional, margin_bps.initial))
                - i128::from(own_before);
            if need > 0 {
                let need = u64::try_from(need).map_err(|_| error!(VigilError::MathOverflow))?;
                let room = accounts.pool.debt_headroom(&accounts.margin_account, now)?;
                let deposit = if room < need {
                    hflags |= hedge_flag::MARGIN_LIMITED;
                    t = t.min(lots_supported(
                        i128::from(own_before) + i128::from(room),
                        lot_notional,
                        margin_bps.initial,
                    ));
                    require!(t > lots0, VigilError::InsufficientPoolCash);
                    let short = i128::from(required_margin(t, lot_notional, margin_bps.initial))
                        - i128::from(own_before);
                    u64::try_from(short.max(0)).map_err(|_| error!(VigilError::MathOverflow))?
                } else {
                    need
                };
                if deposit > 0 {
                    add_margin(accounts, &index, bump, deposit, now)?;
                    margin_added = deposit;
                }
            }
            (true, t.checked_sub(lots0).ok_or(VigilError::MathOverflow)?)
        }
        SizeAction::Shrink(t) => (false, lots0.checked_sub(t).ok_or(VigilError::MathOverflow)?),
        SizeAction::Keep => {
            // A target of 0 kept means no short on this perp (`size_action`).
            let released = target.lots == 0 && accounts.others_open(asset_id)? == 0;
            let wanted = if released {
                release_all(own_before, before.withdrawable)
            } else {
                margin_move(
                    lots0,
                    lot_notional,
                    margin_bps,
                    own_before,
                    before.withdrawable,
                )
            };
            match wanted {
                MarginMove::Add(wanted) => {
                    let room = accounts.pool.debt_headroom(&accounts.margin_account, now)?;
                    let amount = wanted.min(room);
                    require!(amount > 0, VigilError::InsufficientPoolCash);
                    if amount < wanted {
                        hflags |= hedge_flag::MARGIN_LIMITED;
                    }
                    add_margin(accounts, &index, bump, amount, now)?;
                    margin_added = amount;
                }
                MarginMove::Return(amount) => {
                    margin_returned = return_margin(accounts, &index, bump, amount, now)?;
                    require!(margin_returned > 0, VigilError::NothingToRebalance);
                }
                MarginMove::Keep => return err!(VigilError::NothingToRebalance),
            }
            (false, 0)
        }
    };

    let mut filled = 0u64;
    let mut fill_quote = 0u64;
    let mut limit = 0u64;
    if order_lots > 0 {
        limit = limit_ticks(pos.maint_ticks, hedge.max_slippage_bps, sell);
        let (base0, quote0, cash0) = accounts.hedge_state(asset_id)?;
        place_order(accounts, &index, sell, order_lots, limit)?;
        let (base1, quote1, cash1) = accounts.hedge_state(asset_id)?;
        filled = base1.abs_diff(base0);
        require!(filled > 0, VigilError::HedgeNotFilled);
        if filled < order_lots {
            hflags |= hedge_flag::PARTIAL_FILL;
        }
        // All-in quote exchanged: the change of cash plus virtual quote lots.
        let moved =
            (i128::from(cash1) - i128::from(cash0)) + (i128::from(quote1) - i128::from(quote0));
        fill_quote = u64::try_from(moved.unsigned_abs()).unwrap_or(u64::MAX);
        if !sell {
            // 4a. After a shrink, the margin follows what Phoenix now reports.
            // A hedge that ended at zero in an account holding no other
            // position returns everything Phoenix lets go, with no minimum.
            let lots1 = if base1 < 0 { base1.unsigned_abs() } else { 0 };
            let view = hedge_view(&accounts.health_infos(remaining), &index)?;
            let own_after = own_equity(view.effective_collateral, reserved);
            let released = target.lots == 0 && lots1 == 0 && accounts.others_open(asset_id)? == 0;
            let wanted = if released {
                release_all(own_after, view.withdrawable_collateral)
            } else {
                margin_move(
                    lots1,
                    lot_notional,
                    margin_bps,
                    own_after,
                    view.withdrawable_collateral,
                )
            };
            match wanted {
                MarginMove::Add(wanted) => {
                    let room = accounts.pool.debt_headroom(&accounts.margin_account, now)?;
                    let amount = wanted.min(room);
                    if amount < wanted {
                        hflags |= hedge_flag::MARGIN_LIMITED;
                    }
                    if amount > 0 {
                        add_margin(accounts, &index, bump, amount, now)?;
                        margin_added = amount;
                    }
                }
                MarginMove::Return(amount) => {
                    margin_returned = return_margin(accounts, &index, bump, amount, now)?;
                }
                MarginMove::Keep => {}
            }
        }
    }

    // 5. Fee on the notional traded, booked as debt.
    let mut fee = 0u64;
    if filled > 0 && hedge.rebalance_fee_bps > 0 {
        let amount = rebalance_fee(filled, lot_notional, hedge.rebalance_fee_bps);
        let room = accounts.pool.debt_headroom(&accounts.margin_account, now)?;
        if amount > 0 && amount <= room {
            {
                let data = accounts.caller_usdc.try_borrow_data()?;
                let info = parse_token_account(&data)
                    .map_err(|_| error!(VigilError::TokenAccountMismatch))?;
                require!(
                    *accounts.caller_usdc.owner == token::ID
                        && info.mint == accounts.pool.usdc_mint
                        && info.owner == accounts.caller.key(),
                    VigilError::TokenAccountMismatch
                );
            }
            accounts
                .pool
                .add_debt(&mut accounts.margin_account, amount, now)?;
            let signers = Signers::new(
                accounts.pool.key(),
                &accounts.pool,
                &accounts.margin_account,
            );
            transfer(
                &accounts.cash.token_program,
                &accounts.cash.usdc_mint.to_account_info(),
                &accounts.cash.usdc_vault.to_account_info(),
                &accounts.caller_usdc.to_account_info(),
                &accounts.pool.to_account_info(),
                &[&signers.pool()],
                amount,
            )?;
            fee = amount;
        } else if amount > 0 {
            hflags |= hedge_flag::FEE_UNPAID;
        }
    }

    // 4b. After: what Phoenix reports, health recomputed.
    let lots_after = {
        let base = accounts.hedge_state(asset_id)?.0;
        if base < 0 {
            base.unsigned_abs()
        } else {
            0
        }
    };
    let after = accounts.health(remaining, now, None)?;
    if !sell && filled > 0 && unreliable {
        require!(after.hedge_excess() >= 0, VigilError::HedgeShrinkUnsafe);
    }
    let notional =
        |lots: u64| u64::try_from(u128::from(lots) * u128::from(lot_notional)).unwrap_or(u64::MAX);
    let avg_fill_price = if filled > 0 && tick_size > 0 {
        let ticks = fill_quote / filled.saturating_mul(tick_size).max(1);
        pos.entry.micro_usd_per_unit(ticks).unwrap_or(0)
    } else {
        0
    };
    emit!(HedgeRebalanced {
        margin_account: accounts.margin_account.key(),
        asset: accounts.asset.key(),
        caller: accounts.caller.key(),
        lots_before: lots0,
        lots_target: target.lots,
        lots_after,
        filled_lots: filled,
        fill_quote_lots: fill_quote,
        avg_fill_price,
        limit_ticks: limit,
        hedged_before: notional(lots0),
        hedged_after: notional(lots_after),
        equity_before: before.equity,
        equity_after: after.equity,
        debt_before: before.debt,
        debt_after: after.debt,
        credit_init_before: before.credit_init,
        credit_init_after: after.credit_init,
        credit_maint_before: before.credit_maint,
        credit_maint_after: after.credit_maint,
        margin_added,
        margin_returned,
        fee,
        position_flags: pos.flags,
        flags: hflags,
    });
    Ok(())
}

// ---------------------------------------------------------------------------
// set_hedge_floor
// ---------------------------------------------------------------------------

#[derive(Accounts)]
pub struct SetHedgeFloor<'info> {
    pub owner: Signer<'info>,

    #[account(seeds = [POOL_SEED, pool.usdc_mint.as_ref()], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,

    #[account(
        mut,
        seeds = [MARGIN_SEED, pool.key().as_ref(), owner.key().as_ref()],
        bump = margin_account.bump,
    )]
    pub margin_account: Box<Account<'info, MarginAccount>>,

    #[account(
        seeds = [ASSET_SEED, pool.key().as_ref(), asset.mint.as_ref()],
        bump = asset.bump,
        has_one = pool @ VigilError::PoolAccountMismatch,
        has_one = mint @ VigilError::AssetNotListed,
    )]
    pub asset: Box<Account<'info, Asset>>,

    /// CHECK: `asset.mint`; read when the floor rises.
    pub mint: UncheckedAccount<'info>,

    /// CHECK: the pool's `Calendar`; read when the floor rises.
    pub calendar: UncheckedAccount<'info>,

    /// CHECK: `pool.perp_asset_map`; read when the floor rises.
    pub perp_asset_map: UncheckedAccount<'info>,
}

/// The owner's carry floor on the position of `asset`: at most 10,000 bps.
/// Lowering is always allowed. Raising needs the asset to be hedgeable and
/// the pool able to lend, now, the whole margin of a hedge at the new floor
/// (initial `hedge_margin` of the applicable rows): the same refusals as new
/// debt (pause 6083, cash 6081, caps 6084 and 6085). `rebalance_hedge` then
/// applies it.
pub fn handle_set_hedge_floor(ctx: Context<SetHedgeFloor>, floor_bps: u16) -> Result<()> {
    let accounts = &ctx.accounts;
    let margin = &accounts.margin_account;
    require!(
        margin.layout_version == MARGIN_LAYOUT_VERSION,
        VigilError::MarginLayoutOutdated
    );
    let asset = &accounts.asset;
    let slot = margin
        .positions
        .iter()
        .position(|p| p.mint == asset.mint && p.amount > 0)
        .filter(|_| floor_bps <= BPS)
        .ok_or(VigilError::InvalidHedgeFloor)?;
    if floor_bps > margin.hedge_floor_bps[slot] {
        require!(
            hedge_configured(&asset.hedge),
            VigilError::HedgeNotConfigured
        );
        let pool = &accounts.pool;
        require!(
            *accounts.perp_asset_map.key == pool.perp_asset_map
                && *accounts.perp_asset_map.owner == phoenix_cpi::PHOENIX_PROGRAM_ID,
            VigilError::PerpAssetMapInvalid
        );
        require_keys_eq!(
            *accounts.calendar.owner,
            crate::ID,
            VigilError::PoolAccountMismatch
        );
        let calendar = {
            let data = accounts.calendar.try_borrow_data()?;
            Calendar::try_deserialize(&mut &data[..])?
        };
        require_keys_eq!(calendar.pool, pool.key(), VigilError::PoolAccountMismatch);
        require_keys_eq!(
            *accounts.mint.owner,
            asset.token_program,
            VigilError::MintNotOwnedByTokenProgram
        );
        let clock = Clock::get()?;
        let entry = {
            let map = accounts.perp_asset_map.try_borrow_data()?;
            decode_perp_entry(&map, asset.perp.perp_asset_index)
                .map_err(|_| error!(VigilError::PerpEntryInvalid))?
        };
        let assessed = {
            let mint_data = accounts.mint.try_borrow_data()?;
            assess_position(
                asset,
                &mint_data,
                asset.token_program == TOKEN_2022_ID,
                &entry,
                &clock_inputs(&calendar, clock.slot, clock.unix_timestamp, None),
                margin.positions[slot].amount,
            )
            .map_err(|code| error!(code))?
        };
        let lots = floor_lots(
            assessed.value_init,
            floor_bps,
            assessed.init_ticks.saturating_mul(entry.tick_size),
        );
        let need = required_margin(
            lots,
            assessed.maint_ticks.saturating_mul(entry.tick_size),
            margin_for_rows(&asset.hedge, assessed.rows).initial,
        );
        if need > 0 {
            require!(!pool.borrowing_paused, VigilError::BorrowingPaused);
            let mut ledger = pool.ledger;
            let mut shares = margin.debt_shares;
            crate::lending::add_debt(
                &mut ledger,
                &pool.lending,
                &mut shares,
                need,
                clock.unix_timestamp,
            )?;
        }
    }
    let margin_key = accounts.margin_account.key();
    let mint = accounts.asset.mint;
    ctx.accounts.margin_account.hedge_floor_bps[slot] = floor_bps;
    emit!(HedgeFloorSet {
        margin_account: margin_key,
        mint,
        floor_bps,
    });
    Ok(())
}

// ---------------------------------------------------------------------------
// withdraw_from_hedge (3 Dec)
// ---------------------------------------------------------------------------

/// `withdraw_from_hedge()`: `rebalance_hedge`'s accounts, `caller` the
/// margin account's owner and `caller_usdc` the owner's USDC account; the
/// asset accounts are any listed asset of the pool (not read). Remaining
/// accounts: GTI list then ATB list only.
pub fn handle_withdraw_from_hedge<'info>(ctx: Context<'info, RebalanceHedge<'info>>) -> Result<()> {
    let bump = ctx.bumps.hedge_phusd;
    let accounts = &mut *ctx.accounts;
    require_keys_eq!(
        accounts.caller.key(),
        accounts.margin_account.owner,
        VigilError::NotMarginOwner
    );
    accounts
        .cash
        .check(&accounts.pool, &accounts.margin_account)?;
    {
        let data = accounts.caller_usdc.try_borrow_data()?;
        let info =
            parse_token_account(&data).map_err(|_| error!(VigilError::TokenAccountMismatch))?;
        require!(
            *accounts.caller_usdc.owner == token::ID
                && info.mint == accounts.pool.usdc_mint
                && info.owner == accounts.caller.key(),
            VigilError::TokenAccountMismatch
        );
    }
    {
        let data = accounts.hedge_trader.try_borrow_data()?;
        let (entries, _) =
            trader_perp_activity(&data).map_err(|_| error!(VigilError::TraderDataInvalid))?;
        let header =
            decode_trader_header(&data).map_err(|_| error!(VigilError::TraderDataInvalid))?;
        require!(
            entries == 0 && header.capability_flags & phoenix_cpi::CAPABILITY_HOT == 0,
            VigilError::HedgeAccountNotFlat
        );
    }
    let now = Clock::get()?.unix_timestamp;
    accounts.pool.accrue(now)?;
    let index = TraderIndexAccounts::from_remaining(ctx.remaining_accounts, true)?;
    let trader = accounts.hedge_trader.to_account_info();
    let amount =
        view_margin_of(&accounts.health_infos(&[]), &trader, &index)?.withdrawable_collateral;
    require!(amount > 0, VigilError::NothingWithdrawn);

    let signers = Signers::new(
        accounts.pool.key(),
        &accounts.pool,
        &accounts.margin_account,
    );
    let side = accounts.hedge_side(&signers, bump)?;
    let pool_info = accounts.pool.to_account_info();
    let received = pull_from_phoenix(&accounts.cash, &pool_info, &signers, &side, &index, amount)?;
    // The debt first, capped at what is owed; the rest is the owner's.
    let repaid = accounts
        .pool
        .reduce_debt(&mut accounts.margin_account, received, now)?;
    accounts.pool.usdc_defunded = accounts
        .pool
        .usdc_defunded
        .checked_add(repaid)
        .ok_or(VigilError::MathOverflow)?;
    accounts.margin_account.usdc_defunded = accounts
        .margin_account
        .usdc_defunded
        .checked_add(repaid)
        .ok_or(VigilError::MathOverflow)?;
    let to_owner = received
        .checked_sub(repaid)
        .ok_or(VigilError::MathOverflow)?;
    if to_owner > 0 {
        transfer(
            &accounts.cash.token_program,
            &accounts.cash.usdc_mint.to_account_info(),
            &accounts.cash.usdc_vault.to_account_info(),
            &accounts.caller_usdc.to_account_info(),
            &pool_info,
            &[&signers.pool()],
            to_owner,
        )?;
    }
    let debt = accounts
        .pool
        .ledger
        .debt_of(accounts.margin_account.debt_shares)?;
    emit!(HedgeCashWithdrawn {
        margin_account: accounts.margin_account.key(),
        withdrawn: received,
        repaid,
        to_owner,
        debt_after: u64::try_from(debt).map_err(|_| error!(VigilError::MathOverflow))?,
    });
    Ok(())
}
