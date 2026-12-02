//! Hedging (P10, P12): the pure rules of `rebalance_hedge` (spec 4.4, "How
//! the three defences are built", points 1 to 5). No account access, no
//! floating point; the instruction (`instructions::rebalance_hedge`) reads
//! the accounts, calls these functions and moves the money.
//!
//! ## Units
//!
//! A hedge is a short of whole **base lots** on the asset's linked perp. Its
//! notional is `lots · ticks · tick_size` micro-USD (a tick is `tick_size`
//! quote lots per base lot, a quote lot one micro-USD), at `P_init` for the
//! initial credit (as `health::apply_hedge`) and at the index (`P_maint`)
//! for margin, order limits and fees.
//!
//! ## Target ([`hedge_target`])
//!
//! `f(L) = credit_init(V, L·q) + base − cost(|L − L0|)`, with `V` the
//! position's value at `P_init`, `q` one lot's notional at `P_init`, `base`
//! the other positions' initial credit plus `E − D`, `L0` the current short
//! and `cost(n) = ceil(n · q · cost_bps / 10,000)` the worst cost of trading
//! `n` lots (slippage cap, rebalance fee, Phoenix taker allowance), which
//! lands on `E` or `D` after the trade. `f` is non-decreasing on `[0, L0]`;
//! on `[L0, Lmax]` it is non-decreasing while hedging a dollar gains more
//! credit than it costs (`w_hedged − w_tier0 ≥ cost_bps` in every row: 12 of
//! the 13 calibrated tables of v2 at 110 bps, the 13th has a row at zero for
//! both). Where it is not, the answer still satisfies the condition and one
//! lot less still fails it (the binary search's invariant), but a smaller
//! hedge further down may exist.
//!
//! - **Grow side** (`f(L0) < 0`): the smallest `L` in `(L0, Lmax]` with
//!   `f(L) ≥ 0` (binary search: `f(L − 1) < 0` always holds of the answer);
//!   if `f(Lmax) < 0`, `Lmax` and `full_not_enough`.
//! - **Shrink side** (`f(L0) ≥ 0`): the smallest `L` in `[0, L0]` with
//!   `f(L) ≥ B`, `B = cost(L0)`: a shrink keeps a surplus equal to the cost
//!   of rebuilding the hedge, so the surplus a grow leaves (its cost
//!   allowance minus the real cost) never triggers a shrink on the next call
//!   (no flapping). If `f(L0) < B` the hedge stays.
//! - Then the owner's floor `ceil(V · floor_bps / (10,000 · q))`, the larger
//!   of the two, capped at `Lmax = floor(V / q)` (never short more than the
//!   collateral).
//!
//! Rounding: lots are whole, the answer is the smallest that satisfies the
//! condition, so the account ends at or above it, never just below; costs
//! and margins round up, the margin-limited size down.

use crate::constants::{
    BPS, MAX_HEDGE_MARGIN_BPS, MAX_HEDGE_SLIPPAGE_BPS, MAX_LIQ_BONUS_BPS, MAX_REBALANCE_FEE_BPS,
    MIN_MARGIN_RETURN, TAKER_FEE_ALLOWANCE_BPS,
};
use crate::error::VigilError;
use crate::registry::{Level, Row, RowSet};
use crate::state::{HedgeParams, WeightPair, WeightTable};
use crate::valuation::credit_of;

/// Bounds of [`HedgeParams`], checked on write: every margin cell 1 to
/// `MAX_HEDGE_MARGIN_BPS` with `maintenance ≤ initial`, or all ten zero (the
/// asset cannot be hedged); slippage, fee and bonus under their maxima.
pub fn validate_hedge_params(p: &HedgeParams) -> Result<(), VigilError> {
    let unset = p
        .margin_bps
        .iter()
        .all(|c| c.initial == 0 && c.maintenance == 0);
    let cells_ok = unset
        || p.margin_bps.iter().all(|c| {
            c.maintenance >= 1 && c.maintenance <= c.initial && c.initial <= MAX_HEDGE_MARGIN_BPS
        });
    if !cells_ok
        || p.max_slippage_bps > MAX_HEDGE_SLIPPAGE_BPS
        || p.rebalance_fee_bps > MAX_REBALANCE_FEE_BPS
        || p.liq_bonus_bps > MAX_LIQ_BONUS_BPS
    {
        return Err(VigilError::InvalidHedgeParams);
    }
    Ok(())
}

/// True when the asset has hedge margins.
pub fn hedge_configured(p: &HedgeParams) -> bool {
    p.margin_bps.iter().any(|c| c.initial != 0)
}

/// The margin of the applicable rows: the largest over the set, per level
/// (the row whose short needs the most margin governs). Empty set: zero.
pub fn margin_for_rows(p: &HedgeParams, rows: RowSet) -> WeightPair {
    let mut out = WeightPair::default();
    for row in Row::ALL {
        if rows.contains(row) {
            let cell = p.margin_bps[row as usize];
            out.initial = out.initial.max(cell.initial);
            out.maintenance = out.maintenance.max(cell.maintenance);
        }
    }
    out
}

/// `ceil(a · b · c / d)` in u128, saturated to u64 (`d > 0`).
fn mul3_div_ceil(a: u64, b: u64, c: u64, d: u64) -> u64 {
    let n = u128::from(a)
        .saturating_mul(u128::from(b))
        .saturating_mul(u128::from(c));
    u64::try_from(n.div_ceil(u128::from(d.max(1)))).unwrap_or(u64::MAX)
}

/// Worst cost of trading `lots` lots of notional `lot_value` each, micro-USD,
/// rounded up.
pub fn trade_cost(lots: u64, lot_value: u64, cost_bps: u32) -> u64 {
    mul3_div_ceil(lots, lot_value, u64::from(cost_bps), u64::from(BPS))
}

/// The cost rate of a hedge trade: slippage cap, rebalance fee, taker allowance.
pub fn cost_bps(p: &HedgeParams) -> u32 {
    u32::from(p.max_slippage_bps) + u32::from(p.rebalance_fee_bps) + TAKER_FEE_ALLOWANCE_BPS
}

/// Margin `lots` lots of notional `lot_notional` each require at `bps`,
/// micro-USD, rounded up.
pub fn required_margin(lots: u64, lot_notional: u64, bps: u16) -> u64 {
    mul3_div_ceil(lots, lot_notional, u64::from(bps), u64::from(BPS))
}

/// The largest hedge, lots, that `margin` micro-USD supports at `bps`
/// (rounded down). `bps = 0` or a zero notional: unbounded.
pub fn lots_supported(margin: i128, lot_notional: u64, bps: u16) -> u64 {
    if bps == 0 || lot_notional == 0 {
        return u64::MAX;
    }
    if margin <= 0 {
        return 0;
    }
    let per_lot = u128::from(lot_notional) * u128::from(bps);
    let lots = (margin as u128).saturating_mul(u128::from(BPS)) / per_lot;
    u64::try_from(lots).unwrap_or(u64::MAX)
}

/// The order's limit, ticks: the reference moved `slippage_bps` against us,
/// rounded so that the cap is never exceeded (a sell's floor rounds up, a
/// buy's ceiling down).
pub fn limit_ticks(reference: u64, slippage_bps: u16, sell: bool) -> u64 {
    let bps = u128::from(BPS);
    let s = u128::from(slippage_bps.min(BPS));
    let r = u128::from(reference);
    let limit = if sell {
        (r * (bps - s)).div_ceil(bps)
    } else {
        r * (bps + s) / bps
    };
    u64::try_from(limit).unwrap_or(u64::MAX)
}

/// The rebalance fee on `lots` lots traded, micro-USD, rounded up.
pub fn rebalance_fee(lots: u64, lot_notional: u64, fee_bps: u16) -> u64 {
    required_margin(lots, lot_notional, fee_bps)
}

/// The owner's floor in lots: `ceil(V · floor_bps / (10,000 · q))`, so that
/// the floor is met, never just missed (0 when a lot is worth nothing).
pub fn floor_lots(value: u64, floor_bps: u16, lot_value: u64) -> u64 {
    if lot_value == 0 {
        return 0;
    }
    let n = u128::from(value) * u128::from(floor_bps);
    let d = u128::from(BPS) * u128::from(lot_value);
    u64::try_from(n.div_ceil(d)).unwrap_or(u64::MAX)
}

/// What [`hedge_target`] needs about one position.
#[derive(Clone, Copy, Debug)]
pub struct TargetInput<'a> {
    pub table: &'a WeightTable,
    /// The rows that apply (valuation's set).
    pub rows: RowSet,
    /// Value of the position at `P_init`, micro-USD.
    pub value: u64,
    /// Notional of one base lot at `P_init`, micro-USD (`ticks · tick_size`).
    pub lot_value: u64,
    /// The initial credit gives this position no hedge relief (saturated band).
    pub withheld: bool,
    /// The other positions' initial credit (frozen or not) plus `E − D`.
    pub base: i128,
    /// The current short, base lots.
    pub current_lots: u64,
    /// The owner's carry floor, bps of the position's value.
    pub floor_bps: u16,
    /// [`cost_bps`] of the asset.
    pub cost_bps: u32,
}

/// The answer of [`hedge_target`], base lots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Target {
    /// Where the hedge should be: `max(need, floor)`, at most `max_lots`.
    pub lots: u64,
    /// What health alone asks (see the module doc), before the floor.
    pub need_lots: u64,
    /// The owner's floor, lots.
    pub floor_lots: u64,
    /// The whole position, lots (`floor(V / q)`).
    pub max_lots: u64,
    /// Even `max_lots` does not restore the initial condition.
    pub full_not_enough: bool,
}

impl TargetInput<'_> {
    /// `f(L)` of the module doc, i128.
    pub fn surplus(&self, lots: u64) -> i128 {
        let hedged = if self.withheld {
            0
        } else {
            u64::try_from(u128::from(lots) * u128::from(self.lot_value)).unwrap_or(u64::MAX)
        };
        let credit = credit_of(self.table, self.rows, self.value, hedged, Level::Initial);
        let cost = trade_cost(
            lots.abs_diff(self.current_lots),
            self.lot_value,
            self.cost_bps,
        );
        i128::from(credit) + self.base - i128::from(cost)
    }
}

/// The smallest `x` in `(lo, hi]` with `ok(x)`, given `!ok(lo)` and `ok(hi)`.
pub(crate) fn first_ok(mut lo: u64, mut hi: u64, ok: impl Fn(u64) -> bool) -> u64 {
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if ok(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

/// The target hedge of one position (module doc).
pub fn hedge_target(input: &TargetInput) -> Target {
    let q = input.lot_value;
    let max_lots = input.value.checked_div(q).unwrap_or(0);
    let floor_lots = floor_lots(input.value, input.floor_bps, q).min(max_lots);
    let l0 = input.current_lots;
    let (need_lots, full_not_enough) = if input.surplus(l0) < 0 {
        if l0 >= max_lots || input.surplus(max_lots) < 0 {
            (max_lots, true)
        } else {
            (first_ok(l0, max_lots, |l| input.surplus(l) >= 0), false)
        }
    } else {
        let buffer = i128::from(trade_cost(l0, q, input.cost_bps));
        if input.surplus(0) >= buffer {
            (0, false)
        } else if input.surplus(l0) < buffer {
            (l0, false)
        } else {
            (first_ok(0, l0, |l| input.surplus(l) >= buffer), false)
        }
    };
    Target {
        lots: need_lots.max(floor_lots).min(max_lots),
        need_lots,
        floor_lots,
        max_lots,
        full_not_enough,
    }
}

/// What the size of the hedge does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeAction {
    Keep,
    /// Sell up to this many lots of short in total.
    Grow(u64),
    /// Buy back, reduce-only, down to this many lots.
    Shrink(u64),
}

/// The permission rules (spec 4.4 point 1): growing only when the account is
/// unhealthy at maintenance or below the owner's floor, never on an
/// unreliable price (stale or saturated band); shrinking down to the
/// target; within one lot of the target nothing moves (except a close to 0).
pub fn size_action(
    target: &Target,
    current_lots: u64,
    healthy: bool,
    price_unreliable: bool,
) -> Result<SizeAction, VigilError> {
    let t = target.lots;
    if t > current_lots {
        if t - current_lots <= 1 || (healthy && current_lots >= target.floor_lots) {
            return Ok(SizeAction::Keep);
        }
        if price_unreliable {
            return Err(VigilError::HedgePriceUnreliable);
        }
        return Ok(SizeAction::Grow(t));
    }
    if t < current_lots && (t == 0 || current_lots - t > 1) {
        return Ok(SizeAction::Shrink(t));
    }
    Ok(SizeAction::Keep)
}

/// What the hedge account's margin does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarginMove {
    Keep,
    /// From the pool, micro-USD.
    Add(u64),
    /// To the pool, micro-USD.
    Return(u64),
}

/// The hedge account's equity attributable to one position: `equity` less
/// the initial margin `reserved` for the shorts of the other positions
/// (`health::Focus::other_margin`), which no call on this position touches.
pub fn own_equity(equity: i64, reserved: u64) -> i64 {
    equity.saturating_sub(i64::try_from(reserved).unwrap_or(i64::MAX))
}

/// Margin when the position's hedge has ended at zero (target 0, no short
/// left on its perp) and the hedge account holds no other position: every
/// micro-USD of `equity` Phoenix lets go (`withdrawable`), **no minimum**.
/// The 1 USDC minimum of [`margin_move`] prevents churn while a hedge
/// lives; on a release it would leave the dust lent by the pool in an
/// account no instruction could empty (`docs/hedge.md`, addendum of
/// 2 Dec 2026). The instruction caps the return at the debt.
pub fn release_all(equity: i64, withdrawable: u64) -> MarginMove {
    match u64::try_from(equity).unwrap_or(0).min(withdrawable) {
        0 => MarginMove::Keep,
        amount => MarginMove::Return(amount),
    }
}

/// Margin of a hedge of `lots` lots (spec 4.4 point 2): below the
/// maintenance margin it is brought to the initial margin; above the initial
/// margin by more than the band (`max(initial − maintenance, MIN_MARGIN_RETURN)`)
/// the excess goes back, at most what Phoenix lets go; a flat position
/// returns everything Phoenix lets go, from `MIN_MARGIN_RETURN` up (a hedge
/// account left with no position at all is [`release_all`]'s instead).
/// `equity` is the position's own ([`own_equity`]).
pub fn margin_move(
    lots: u64,
    lot_notional: u64,
    margin: WeightPair,
    equity: i64,
    withdrawable: u64,
) -> MarginMove {
    let equity = i128::from(equity);
    let ret = |excess: i128| -> MarginMove {
        let amount = u64::try_from(excess.max(0))
            .unwrap_or(u64::MAX)
            .min(withdrawable);
        if amount >= MIN_MARGIN_RETURN {
            MarginMove::Return(amount)
        } else {
            MarginMove::Keep
        }
    };
    if lots == 0 {
        return ret(equity);
    }
    let init = i128::from(required_margin(lots, lot_notional, margin.initial));
    let maint = i128::from(required_margin(lots, lot_notional, margin.maintenance));
    if equity < maint {
        return MarginMove::Add(u64::try_from(init - equity).unwrap_or(u64::MAX));
    }
    let band = (init - maint).max(i128::from(MIN_MARGIN_RETURN));
    if equity > init + band {
        return ret(equity - init);
    }
    MarginMove::Keep
}

#[cfg(test)]
mod tests;
