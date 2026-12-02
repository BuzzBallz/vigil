//! Recovery (P09, P11): the pure rules of `sweep`, `restore_delegate` and
//! `liquidate` (spec 4.4, "How the three defences are built", points 6 and
//! 7; spec 8.6, "For the last slice"). No account access, no floating point;
//! the instructions (`instructions::recovery`) read the accounts, call these
//! functions and move the money.
//!
//! ## Sweep condition ([`sweep_allowed`])
//!
//! `sweep` opens only when the account would be unhealthy at maintenance
//! **even if every position were fully hedged**: each position's whole value
//! at `w_hedged` (maintenance, the applicable rows), plus `E`, below `D`.
//! A validated table has `w_hedged ≥` every unhedged weight of its row, so
//! the fully hedged credit is at least the credit with any hedge; the
//! condition therefore implies "unhealthy at maintenance" and is strictly
//! harder to meet (tested both ways). `E` is the hedge account's equity as
//! it is: a hypothetical full hedge would add margin to `E` and `D` alike.
//!
//! ## Liquidation ([`LiquidationInput`])
//!
//! A liquidator repays `r` USDC atoms and receives
//! `s(r) = floor(r · (10,000 + bonus) · 10^d · 10^12 / (10,000 · P_maint · m))`
//! raw tokens: collateral worth `r · (1 + bonus)` at the maintenance
//! valuation price and the effective multiplier, rounded down (the borrower
//! keeps the remainder). The debt falls by what the pool received, with the
//! pool's own rounding ([`debt_after_repay`], the same as `lending::reduce_debt`).
//!
//! **Cap.** The smallest `r` that restores the initial condition, at most
//! the debt and at most the repayment that buys the whole position
//! ([`LiquidationInput::max_repay_for_position`]; the seizure never exceeds
//! the position). The initial condition is
//! measured as the hedge restores it (`C_init` with frozen collateral
//! counted, `+ E − D`) **after the trim** `rebalance_hedge` then performs: a
//! short larger than the position left (`floor(V' / q)` lots at `P_init`) is
//! cut to it and the cut costs `cost_bps` (slippage cap, rebalance fee,
//! taker allowance), the same worst cost the hedge target uses. So a
//! liquidation followed by the trim leaves the account at or above the
//! initial level, never just below. The search is the hedge target's binary
//! search: `f(cap) ≥ 0` and `f(cap − 1) < 0` always hold of the answer. At
//! atom scale `f` is not monotone (one more raw token seized can cost more
//! than the atom repaid, by less than one raw token's value); the cap is then
//! the binary search's answer, never more than that value above the
//! smallest one. When even the largest repayment does not restore the
//! condition, the cap is that largest repayment.
//!
//! **Safety.** `C_maint + E − D` must not be lower after a liquidation than
//! before ([`LiquidationInput::maint_margin_after`]): a bonus larger than the
//! haircut (`(1 + bonus) · w > 1`) would lower it, and is refused.

use crate::constants::{BPS, MULTIPLIER_SCALE};
use crate::error::VigilError;
use crate::hedge::{first_ok, trade_cost};
use crate::lending::{mul_div, WAD};
use crate::registry::{Level, RowSet};
use crate::state::WeightTable;
use crate::valuation::{credit_of, token_value};

/// `credit + E − D` in i128.
pub fn margin(credit: u64, equity: i64, debt: u64) -> i128 {
    i128::from(credit) + i128::from(equity) - i128::from(debt)
}

/// Maintenance credit of a position of `value` micro-USD if all of it were
/// hedged: `floor(value · w_hedged(maintenance, rows))`.
pub fn fully_hedged_credit(table: &WeightTable, rows: RowSet, value: u64) -> u64 {
    credit_of(table, rows, value, value, Level::Maintenance)
}

/// The sweep condition: `C_maint(fully hedged) + E < D`.
pub fn sweep_allowed(fully_hedged_credit_maint: u64, equity: i64, debt: u64) -> bool {
    margin(fully_hedged_credit_maint, equity, debt) < 0
}

/// Debt of `shares` at `index`, atoms, rounded up (`Ledger::debt_of`).
fn debt_of(shares: u128, index: u128) -> Option<u128> {
    Some(shares.checked_mul(index)?.div_ceil(WAD))
}

/// The debt left after the pool receives `amount` atoms against `shares`
/// at `index`, exactly as `lending::reduce_debt` books it: paying at least
/// the debt clears it, less burns `floor(amount · WAD / index)` shares.
pub fn debt_after_repay(shares: u128, index: u128, amount: u64) -> Option<u128> {
    let owed = debt_of(shares, index)?;
    if u128::from(amount) >= owed {
        return Some(0);
    }
    let burned = mul_div(u128::from(amount), WAD, index, false)?;
    debt_of(shares.checked_sub(burned)?, index)
}

/// What [`LiquidationInput::cap`] answers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cap {
    /// The most a liquidator may repay now, USDC atoms.
    pub amount: u64,
    /// `amount` restores the initial condition (false: the position or the
    /// debt runs out first, and `amount` is that limit).
    pub restores: bool,
}

/// One position of an unhealthy account, as `liquidate` sees it.
#[derive(Clone, Copy, Debug)]
pub struct LiquidationInput<'a> {
    pub table: &'a WeightTable,
    /// The rows that apply (valuation's set).
    pub rows: RowSet,
    pub decimals: u8,
    /// Multiplier the valuation used, `floor(m · 10^12)`.
    pub multiplier: u64,
    /// `P_init` and `P_maint`, micro-USD per share.
    pub price_init: u64,
    pub price_maint: u64,
    /// Raw tokens escrowed.
    pub amount: u64,
    /// The hedge account's short given to this position, base lots.
    pub short_lots: u64,
    /// Notional of one lot at `P_init` and at `P_maint`, micro-USD.
    pub lot_init: u64,
    pub lot_maint: u64,
    /// The initial credit gives this position no hedge relief (saturated band).
    pub withheld: bool,
    /// `hedge::cost_bps` of the asset.
    pub cost_bps: u32,
    pub bonus_bps: u16,
    /// The other positions' initial credit (frozen counted) plus `E`.
    pub base_init: i128,
    /// The other positions' maintenance credit plus `E`.
    pub base_maint: i128,
    /// The account's debt shares and the pool's borrow index (accrued).
    pub debt_shares: u128,
    pub borrow_index: u128,
}

impl LiquidationInput<'_> {
    /// `(10,000 + bonus) · 10^d · 10^12` and `10,000 · P_maint · m`: the
    /// seizure is `floor(r · A / C)`. `None` when either is zero or overflows.
    fn rate(&self) -> Option<(u128, u128)> {
        let unit = 10u128.checked_pow(u32::from(self.decimals))?;
        let a = (u128::from(BPS) + u128::from(self.bonus_bps))
            .checked_mul(unit)?
            .checked_mul(u128::from(MULTIPLIER_SCALE))?;
        let c = u128::from(BPS)
            .checked_mul(u128::from(self.price_maint))?
            .checked_mul(u128::from(self.multiplier))?;
        (c > 0).then_some((a, c))
    }

    /// Raw tokens a repayment of `repay` atoms buys, rounded down, at most
    /// the position.
    pub fn seized(&self, repay: u64) -> Option<u64> {
        let (a, c) = self.rate()?;
        let raw = mul_div(u128::from(repay), a, c, false)?;
        Some(u64::try_from(raw).unwrap_or(u64::MAX).min(self.amount))
    }

    /// The repayment that buys the whole position: `ceil(q · C / A)`, the
    /// smallest `r` with `floor(r · A / C) ≥ q`. At it the liquidator pays at
    /// least the position's worth with the bonus (the rounding favours the
    /// borrower), and no dust is left that would block the write-off.
    pub fn max_repay_for_position(&self) -> u64 {
        let Some((a, c)) = self.rate() else {
            return 0;
        };
        let x = mul_div(u128::from(self.amount), c, a, true).unwrap_or(u128::MAX);
        u64::try_from(x).unwrap_or(u64::MAX)
    }

    /// The account's debt now, atoms, rounded up.
    pub fn debt(&self) -> Option<u128> {
        debt_of(self.debt_shares, self.borrow_index)
    }

    /// The position left after a repayment of `repay` (`None`: the position
    /// cannot pay for it).
    fn left(&self, repay: u64) -> Option<u64> {
        self.amount.checked_sub(self.seized(repay)?)
    }

    /// `C_init + E − D` (frozen collateral counted) after a repayment of
    /// `repay` and the trim of the short to the position left, at its worst cost.
    pub fn init_excess_after(&self, repay: u64) -> Option<i128> {
        let value = token_value(
            self.left(repay)?,
            self.multiplier,
            self.price_init,
            self.decimals,
        )
        .ok()?;
        let lots = self
            .short_lots
            .min(value.checked_div(self.lot_init).unwrap_or(0));
        let hedged = if self.withheld {
            0
        } else {
            u64::try_from(u128::from(lots) * u128::from(self.lot_init)).ok()?
        };
        let credit = credit_of(self.table, self.rows, value, hedged, Level::Initial);
        let cost = trade_cost(self.short_lots - lots, self.lot_init, self.cost_bps);
        let debt = debt_after_repay(self.debt_shares, self.borrow_index, repay)?;
        Some(self.base_init + i128::from(credit) - i128::from(cost) - i128::try_from(debt).ok()?)
    }

    /// `C_maint + E − D` right after a repayment of `repay` (the hedge as it
    /// stands), with `debt_after` the debt the pool booked.
    pub fn maint_margin_after(&self, repay: u64, debt_after: u128) -> Option<i128> {
        let value = token_value(
            self.left(repay)?,
            self.multiplier,
            self.price_maint,
            self.decimals,
        )
        .ok()?;
        let hedged =
            u64::try_from(u128::from(self.short_lots) * u128::from(self.lot_maint)).ok()?;
        let credit = credit_of(self.table, self.rows, value, hedged, Level::Maintenance);
        Some(self.base_maint + i128::from(credit) - i128::try_from(debt_after).ok()?)
    }

    /// The liquidation cap (module doc).
    pub fn cap(&self) -> Option<Cap> {
        let debt = u64::try_from(self.debt()?).ok()?;
        let hi = debt.min(self.max_repay_for_position());
        let ok = |r: u64| self.init_excess_after(r).is_some_and(|e| e >= 0);
        Some(if ok(0) {
            Cap {
                amount: 0,
                restores: true,
            }
        } else if !ok(hi) {
            Cap {
                amount: hi,
                restores: false,
            }
        } else {
            Cap {
                amount: first_ok(0, hi, ok),
                restores: true,
            }
        })
    }

    /// The cap, or `LiquidationAboveCap` when `repay` exceeds it (and
    /// `ZeroAmount` for a repayment that buys nothing).
    pub fn check_repay(&self, repay: u64) -> Result<Cap, VigilError> {
        let cap = self.cap().ok_or(VigilError::MathOverflow)?;
        if repay > cap.amount {
            return Err(VigilError::LiquidationAboveCap);
        }
        if self.seized(repay).unwrap_or(0) == 0 {
            return Err(VigilError::ZeroAmount);
        }
        Ok(cap)
    }
}

#[cfg(test)]
mod tests;
