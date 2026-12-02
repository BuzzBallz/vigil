//! Lender pool and debt accounting (P01, gate G4): plain functions on the
//! pool's books, called by the instructions and, for debt, by the next slice.
//!
//! **The books** (`state::Ledger`). `cash` is what the books hold in the
//! pool's USDC account; a direct transfer to that account (a donation) is not
//! counted. Debt is in shares of a borrow index: an account owes
//! `debt_shares · borrow_index / WAD` atoms. The insurance reserve is a claim
//! on the pool kept in atoms × `WAD`.
//!
//! ```text
//! lender assets   A = cash + debt − reserve
//! share value       = (A + VIRTUAL_ASSETS) / (total_shares + VIRTUAL_SHARES)
//! utilisation     U = debt / (cash + debt)            (0 when both are 0)
//! ```
//!
//! **Rounding: every rounding favours the pool.**
//! - shares minted by `lend` round down, priced with A rounded up;
//! - USDC paid out by `redeem` rounds down, priced with A rounded down;
//! - debt shares issued for new debt round up;
//! - debt forgiven by a repayment (shares burned) rounds down; a repayment of
//!   at least the debt rounded up clears every share;
//! - an account's debt is reported rounded up;
//! - the borrow index grows by an amount rounded up, at a utilisation and a
//!   rate rounded up;
//! - the reserve's share of interest rounds down (the remainder stays with
//!   the lenders: both are the pool).
//!
//! **First-deposit inflation attack.** Two defences: donations do not move
//! the share price (the books ignore them), and the price carries 1,000
//! virtual shares against 1 virtual atom, so rounding can take at most one
//! share's worth (`(A + 1) / (S + 1000)` atoms) from a depositor, and raising
//! that worth through interest costs the attacker 1,000 times what it takes.
//!
//! Every function accrues first (`accrue` is idempotent within one second).
//! Errors are `VigilError`, which converts into Anchor's error with `?`.

use crate::constants::{
    CAP_LIMIT, MAX_BORROW_RATE_BPS, SECONDS_PER_YEAR, VIRTUAL_ASSETS, VIRTUAL_SHARES,
};
use crate::error::VigilError;
use crate::state::{Ledger, LendingParams, MarginAccount, Pool};

/// Fixed-point scale of the borrow index, the reserve and utilisation.
pub const WAD: u128 = 1_000_000_000_000_000_000;
const BPS: u128 = 10_000;
/// Denominator of one accrual, `10,000 · SECONDS_PER_YEAR · WAD` (3.15 × 10^29),
/// evaluated at compile time.
const YEAR_BPS_WAD: u128 = BPS * SECONDS_PER_YEAR as u128 * WAD;

pub type PoolResult<T> = core::result::Result<T, VigilError>;

// ---------------------------------------------------------------------------
// 256-bit multiply-divide
// ---------------------------------------------------------------------------

/// `a · b / c` with a 256-bit intermediate, rounded down or up. `None` when
/// `c = 0` or the quotient does not fit in u128.
pub fn mul_div(a: u128, b: u128, c: u128, round_up: bool) -> Option<u128> {
    if c == 0 {
        return None;
    }
    let (high, low) = mul_wide(a, b);
    let (quotient, remainder) = if high == 0 {
        (low / c, low % c)
    } else {
        // The quotient fits in 128 bits only if high < c.
        if high >= c {
            return None;
        }
        // Restoring division of (high, low) by c, one bit of `low` at a time.
        // `rem < c` holds before each step, so `rem · 2 + bit < 2c ≤ 2^129`:
        // the bit shifted out of `rem` is the 2^128 place, and the wrapping
        // subtraction is the exact difference modulo 2^128.
        let mut rem = high;
        let mut quotient: u128 = 0;
        for i in (0..128).rev() {
            let carry = rem >> 127;
            rem = (rem << 1) | ((low >> i) & 1);
            quotient <<= 1;
            if carry == 1 || rem >= c {
                rem = rem.wrapping_sub(c);
                quotient |= 1;
            }
        }
        (quotient, rem)
    };
    if round_up && remainder != 0 {
        quotient.checked_add(1)
    } else {
        Some(quotient)
    }
}

/// The 256-bit product `a · b` as `(high, low)` 128-bit halves.
pub fn mul_wide(a: u128, b: u128) -> (u128, u128) {
    const MASK: u128 = u64::MAX as u128;
    let (a1, a0) = (a >> 64, a & MASK);
    let (b1, b0) = (b >> 64, b & MASK);
    // Wrapping operations that cannot wrap (so no overflow-check panic path):
    // a product of two 64-bit halves is below 2^128; `mid` is at most
    // 3 · (2^64 − 1); `high` is the top half of a product below 2^256.
    let lo = a0.wrapping_mul(b0);
    let m1 = a0.wrapping_mul(b1);
    let m2 = a1.wrapping_mul(b0);
    let hi = a1.wrapping_mul(b1);
    let mid = (lo >> 64).wrapping_add(m1 & MASK).wrapping_add(m2 & MASK);
    let low = (lo & MASK) | (mid << 64);
    let high = hi
        .wrapping_add(m1 >> 64)
        .wrapping_add(m2 >> 64)
        .wrapping_add(mid >> 64);
    (high, low)
}

fn mul_div_or_overflow(a: u128, b: u128, c: u128, round_up: bool) -> PoolResult<u128> {
    mul_div(a, b, c, round_up).ok_or(VigilError::MathOverflow)
}

fn add(a: u128, b: u128) -> PoolResult<u128> {
    a.checked_add(b).ok_or(VigilError::MathOverflow)
}

fn sub(a: u128, b: u128) -> PoolResult<u128> {
    a.checked_sub(b).ok_or(VigilError::MathOverflow)
}

fn mul(a: u128, b: u128) -> PoolResult<u128> {
    a.checked_mul(b).ok_or(VigilError::MathOverflow)
}

fn to_u64(value: u128) -> PoolResult<u64> {
    u64::try_from(value).map_err(|_| VigilError::MathOverflow)
}

/// `value / WAD`, rounded down or up.
pub fn unscale(value: u128, round_up: bool) -> u128 {
    if round_up {
        value.div_ceil(WAD)
    } else {
        value / WAD
    }
}

// ---------------------------------------------------------------------------
// Parameters
// ---------------------------------------------------------------------------

impl LendingParams {
    /// The values `init_pool` writes (constants `LAUNCH_*`).
    pub fn launch() -> Self {
        use crate::constants::*;
        Self {
            curve: crate::state::RateCurve {
                base_rate_bps: LAUNCH_BASE_RATE_BPS,
                slope_below_bps: LAUNCH_SLOPE_BELOW_BPS,
                kink_utilisation_bps: LAUNCH_KINK_BPS,
                slope_above_bps: LAUNCH_SLOPE_ABOVE_BPS,
            },
            reserve_factor_bps: LAUNCH_RESERVE_FACTOR_BPS,
            max_total_lent: LAUNCH_MAX_TOTAL_LENT,
            max_total_debt: LAUNCH_MAX_TOTAL_DEBT,
            max_debt_per_account: LAUNCH_MAX_DEBT_PER_ACCOUNT,
            max_utilisation_bps: LAUNCH_MAX_UTILISATION_BPS,
            sweep_slippage_bps: LAUNCH_SWEEP_SLIPPAGE_BPS,
        }
    }

    /// Bounds checked on write: kink in 1..=9,999 bps, rate at full
    /// utilisation (base + both slopes) at most `MAX_BORROW_RATE_BPS`,
    /// reserve factor at most 10,000 bps, every cap at most `CAP_LIMIT`,
    /// borrowing ceiling at most 10,000 bps, sweep slippage cap at most
    /// `MAX_HEDGE_SLIPPAGE_BPS`.
    pub fn validate(&self) -> PoolResult<()> {
        let curve = &self.curve;
        let max_rate = u32::from(curve.base_rate_bps)
            + u32::from(curve.slope_below_bps)
            + u32::from(curve.slope_above_bps);
        if curve.kink_utilisation_bps == 0
            || u128::from(curve.kink_utilisation_bps) >= BPS
            || max_rate > MAX_BORROW_RATE_BPS
        {
            return Err(VigilError::InvalidRateCurve);
        }
        if u128::from(self.reserve_factor_bps) > BPS {
            return Err(VigilError::ReserveFactorAboveOne);
        }
        if u128::from(self.max_utilisation_bps) > BPS {
            return Err(VigilError::UtilisationCeilingAboveOne);
        }
        if self.sweep_slippage_bps > crate::constants::MAX_HEDGE_SLIPPAGE_BPS {
            return Err(VigilError::InvalidSweepSlippage);
        }
        if self.max_total_lent > CAP_LIMIT
            || self.max_total_debt > CAP_LIMIT
            || self.max_debt_per_account > CAP_LIMIT
        {
            return Err(VigilError::CapAboveLimit);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// The books
// ---------------------------------------------------------------------------

impl Ledger {
    /// A pool's books at creation.
    pub fn new(now: i64) -> Self {
        Self {
            cash: 0,
            total_shares: 0,
            total_debt_shares: 0,
            borrow_index: WAD,
            reserve_scaled: 0,
            last_accrual_ts: now,
        }
    }

    /// True when the utilisation (rounded up) is at most `ceiling_bps`: the
    /// borrowing ceiling of spec 4.7, checked by `borrow` after its debt is booked.
    pub fn within_utilisation(&self, ceiling_bps: u16) -> PoolResult<bool> {
        Ok(self.utilisation()? <= mul(u128::from(ceiling_bps), WAD / BPS)?)
    }

    /// Total debt, atoms × `WAD` (exact).
    pub fn debt_scaled(&self) -> PoolResult<u128> {
        mul(self.total_debt_shares, self.borrow_index)
    }

    /// Lender assets `cash + debt − reserve`, atoms × `WAD` (exact).
    pub fn assets_scaled(&self) -> PoolResult<u128> {
        let gross = add(mul(u128::from(self.cash), WAD)?, self.debt_scaled()?)?;
        sub(gross, self.reserve_scaled)
    }

    /// Utilisation `debt / (cash + debt)`, × `WAD`, rounded up; 0 when empty.
    pub fn utilisation(&self) -> PoolResult<u128> {
        let debt = self.debt_scaled()?;
        let total = add(mul(u128::from(self.cash), WAD)?, debt)?;
        if total == 0 {
            return Ok(0);
        }
        mul_div_or_overflow(debt, WAD, total, true)
    }

    /// Debt of `debt_shares` at the current index, atoms, rounded up.
    pub fn debt_of(&self, debt_shares: u128) -> PoolResult<u128> {
        Ok(unscale(mul(debt_shares, self.borrow_index)?, true))
    }
}

/// Borrow rate at utilisation `util` (× `WAD`), in bps per year × `WAD`,
/// rounded up. The kink must be inside (0, 10,000) bps.
pub fn borrow_rate(params: &LendingParams, util: u128) -> PoolResult<u128> {
    let curve = &params.curve;
    let kink_bps = u128::from(curve.kink_utilisation_bps);
    if kink_bps == 0 || kink_bps >= BPS {
        return Err(VigilError::InvalidRateCurve);
    }
    let kink = mul(kink_bps, WAD / BPS)?;
    let base = mul(u128::from(curve.base_rate_bps), WAD)?;
    let below = mul(u128::from(curve.slope_below_bps), WAD)?;
    let above = mul(u128::from(curve.slope_above_bps), WAD)?;
    if util <= kink {
        add(base, mul_div_or_overflow(below, util, kink, true)?)
    } else {
        let past_kink = mul_div_or_overflow(above, sub(util, kink)?, sub(WAD, kink)?, true)?;
        add(add(base, below)?, past_kink)
    }
}

/// What one accrual did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Accrual {
    /// Seconds accrued (0 when the clock has not moved past the last accrual).
    pub seconds: u64,
    /// Borrow rate used, bps per year × `WAD`.
    pub rate: u128,
    /// Interest added to the debt, atoms × `WAD`.
    pub interest_scaled: u128,
    /// Part of it added to the reserve, atoms × `WAD`.
    pub reserve_scaled: u128,
}

/// Bring the books to `now`: the index grows by
/// `index · rate · dt / (10,000 · SECONDS_PER_YEAR)` (rounded up), at the rate
/// of the utilisation before the step; `reserve_factor` of the interest goes
/// to the reserve. Nothing changes when `now` is not after the last accrual,
/// so accruing twice in the same second is a no-op and a clock going back
/// never moves the books.
pub fn accrue(ledger: &mut Ledger, params: &LendingParams, now: i64) -> PoolResult<Accrual> {
    if now <= ledger.last_accrual_ts {
        return Ok(Accrual::default());
    }
    let seconds = now
        .checked_sub(ledger.last_accrual_ts)
        .and_then(|dt| u64::try_from(dt).ok())
        .ok_or(VigilError::MathOverflow)?;
    let rate = borrow_rate(params, ledger.utilisation()?)?;
    let growth = mul_div_or_overflow(
        ledger.borrow_index,
        mul(rate, u128::from(seconds))?,
        YEAR_BPS_WAD,
        true,
    )?;
    let interest_scaled = mul(ledger.total_debt_shares, growth)?;
    let reserve_scaled = mul_div_or_overflow(
        interest_scaled,
        u128::from(params.reserve_factor_bps),
        BPS,
        false,
    )?;
    ledger.borrow_index = add(ledger.borrow_index, growth)?;
    ledger.reserve_scaled = add(ledger.reserve_scaled, reserve_scaled)?;
    ledger.last_accrual_ts = now;
    Ok(Accrual {
        seconds,
        rate,
        interest_scaled,
        reserve_scaled,
    })
}

// ---------------------------------------------------------------------------
// Lender side
// ---------------------------------------------------------------------------

/// Book a deposit of `amount` atoms and return the shares minted:
/// `floor(amount · (S + 1000) / (ceil(A) + 1))`. Refused when the lenders'
/// assets would exceed `max_total_lent` (a cap below the current level blocks
/// every deposit) or when no share would be minted. The pause and the
/// allowlist are the instruction's (they need accounts).
pub fn lend(
    ledger: &mut Ledger,
    params: &LendingParams,
    amount: u64,
    now: i64,
) -> PoolResult<u128> {
    if amount == 0 {
        return Err(VigilError::ZeroAmount);
    }
    accrue(ledger, params, now)?;
    let assets_up = unscale(ledger.assets_scaled()?, true);
    if add(assets_up, u128::from(amount))? > u128::from(params.max_total_lent) {
        return Err(VigilError::LendCapExceeded);
    }
    let shares = mul_div_or_overflow(
        u128::from(amount),
        add(ledger.total_shares, VIRTUAL_SHARES)?,
        add(assets_up, VIRTUAL_ASSETS)?,
        false,
    )?;
    if shares == 0 {
        return Err(VigilError::ZeroShares);
    }
    ledger.total_shares = add(ledger.total_shares, shares)?;
    ledger.cash = ledger
        .cash
        .checked_add(amount)
        .ok_or(VigilError::MathOverflow)?;
    Ok(shares)
}

/// Value of `shares` now, atoms, rounded down: what `redeem` would pay
/// before the cash limit. Does not change the books.
pub fn share_value(ledger: &Ledger, shares: u128) -> PoolResult<u128> {
    let assets_down = unscale(ledger.assets_scaled()?, false);
    mul_div_or_overflow(
        shares,
        add(assets_down, VIRTUAL_ASSETS)?,
        add(ledger.total_shares, VIRTUAL_SHARES)?,
        false,
    )
}

/// Book the redemption of `shares` (of the `held` a lender owns) and return
/// the atoms to pay: `floor(shares · (floor(A) + 1) / (S + 1000))`. Limited by
/// the cash actually there, `min(cash, vault_balance)`
/// (`InsufficientPoolCash`); never by a cap, a pause or the allowlist.
pub fn redeem(
    ledger: &mut Ledger,
    params: &LendingParams,
    held: u128,
    shares: u128,
    vault_balance: u64,
    now: i64,
) -> PoolResult<u64> {
    if shares == 0 {
        return Err(VigilError::ZeroAmount);
    }
    if shares > held {
        return Err(VigilError::InsufficientShares);
    }
    accrue(ledger, params, now)?;
    let out = to_u64(share_value(ledger, shares)?)?;
    if out == 0 {
        return Err(VigilError::ZeroShares);
    }
    if out > ledger.cash.min(vault_balance) {
        return Err(VigilError::InsufficientPoolCash);
    }
    ledger.total_shares = sub(ledger.total_shares, shares)?;
    ledger.cash = ledger
        .cash
        .checked_sub(out)
        .ok_or(VigilError::MathOverflow)?;
    Ok(out)
}

// ---------------------------------------------------------------------------
// Debt side: the seams of the borrowing slice
// ---------------------------------------------------------------------------

/// Book new debt of `amount` atoms leaving the pool's cash for an account
/// holding `account_shares`, and return the debt shares issued:
/// `ceil(amount · WAD / index)`. Refused without the cash
/// (`InsufficientPoolCash`), or when the account's debt (rounded up) would
/// exceed `max_debt_per_account` or the pool's would exceed `max_total_debt`
/// (a cap below the current level blocks all new debt). The pool's pause is
/// checked by [`Pool::add_debt`].
pub fn add_debt(
    ledger: &mut Ledger,
    params: &LendingParams,
    account_shares: &mut u128,
    amount: u64,
    now: i64,
) -> PoolResult<u128> {
    if amount == 0 {
        return Err(VigilError::ZeroAmount);
    }
    accrue(ledger, params, now)?;
    if amount > ledger.cash {
        return Err(VigilError::InsufficientPoolCash);
    }
    let shares = mul_div_or_overflow(u128::from(amount), WAD, ledger.borrow_index, true)?;
    let account_after = add(*account_shares, shares)?;
    let total_after = add(ledger.total_debt_shares, shares)?;
    if ledger.debt_of(account_after)? > u128::from(params.max_debt_per_account) {
        return Err(VigilError::AccountDebtCapExceeded);
    }
    if ledger.debt_of(total_after)? > u128::from(params.max_total_debt) {
        return Err(VigilError::TotalDebtCapExceeded);
    }
    *account_shares = account_after;
    ledger.total_debt_shares = total_after;
    ledger.cash = ledger
        .cash
        .checked_sub(amount)
        .ok_or(VigilError::MathOverflow)?;
    Ok(shares)
}

/// Book a repayment of up to `amount` atoms into the pool's cash and return
/// what was applied. Paying at least the debt rounded up applies exactly that
/// and clears every share; paying less burns `floor(amount · WAD / index)`
/// shares. More than owed is capped, never refused; 0, or an account without
/// debt, applies 0. Never blocked by a cap or a pause.
pub fn reduce_debt(
    ledger: &mut Ledger,
    params: &LendingParams,
    account_shares: &mut u128,
    amount: u64,
    now: i64,
) -> PoolResult<u64> {
    accrue(ledger, params, now)?;
    if amount == 0 || *account_shares == 0 {
        return Ok(0);
    }
    let owed = ledger.debt_of(*account_shares)?;
    let (applied, burned) = if u128::from(amount) >= owed {
        (to_u64(owed)?, *account_shares)
    } else {
        // amount < ceil(shares · index / WAD), so the floor below is < shares.
        let burned = mul_div_or_overflow(u128::from(amount), WAD, ledger.borrow_index, false)?;
        (amount, burned)
    };
    *account_shares = sub(*account_shares, burned)?;
    ledger.total_debt_shares = sub(ledger.total_debt_shares, burned)?;
    ledger.cash = ledger
        .cash
        .checked_add(applied)
        .ok_or(VigilError::MathOverflow)?;
    Ok(applied)
}

/// What [`write_off`] removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Loss {
    /// The account's debt written off, atoms × `WAD`.
    pub debt_scaled: u128,
    /// Part absorbed by the insurance reserve, atoms × `WAD`.
    pub absorbed_scaled: u128,
    /// Remainder borne by the lenders (the share price falls), atoms × `WAD`.
    pub socialised_scaled: u128,
}

/// Realise the loss on an account's remaining debt (the liquidation slice
/// calls it after applying what it recovered with [`reduce_debt`]): every
/// share of the account is removed, the reserve absorbs first, the remainder
/// lowers the lenders' assets. Not exposed as an instruction.
pub fn write_off(
    ledger: &mut Ledger,
    params: &LendingParams,
    account_shares: &mut u128,
    now: i64,
) -> PoolResult<Loss> {
    accrue(ledger, params, now)?;
    let debt_scaled = mul(*account_shares, ledger.borrow_index)?;
    let absorbed_scaled = debt_scaled.min(ledger.reserve_scaled);
    ledger.reserve_scaled = sub(ledger.reserve_scaled, absorbed_scaled)?;
    ledger.total_debt_shares = sub(ledger.total_debt_shares, *account_shares)?;
    *account_shares = 0;
    Ok(Loss {
        debt_scaled,
        absorbed_scaled,
        socialised_scaled: sub(debt_scaled, absorbed_scaled)?,
    })
}

// ---------------------------------------------------------------------------
// The same, on the accounts (what the next slice calls)
// ---------------------------------------------------------------------------

impl Pool {
    pub fn accrue(&mut self, now: i64) -> PoolResult<Accrual> {
        accrue(&mut self.ledger, &self.lending, now)
    }

    /// [`add_debt`] for `margin`, refused while `borrowing_paused`. The
    /// allowlist, the asset freezes and the health check are the borrowing
    /// instruction's (they need accounts).
    pub fn add_debt(
        &mut self,
        margin: &mut MarginAccount,
        amount: u64,
        now: i64,
    ) -> PoolResult<u128> {
        if self.borrowing_paused {
            return Err(VigilError::BorrowingPaused);
        }
        add_debt(
            &mut self.ledger,
            &self.lending,
            &mut margin.debt_shares,
            amount,
            now,
        )
    }

    /// [`reduce_debt`] for `margin`.
    pub fn reduce_debt(
        &mut self,
        margin: &mut MarginAccount,
        amount: u64,
        now: i64,
    ) -> PoolResult<u64> {
        reduce_debt(
            &mut self.ledger,
            &self.lending,
            &mut margin.debt_shares,
            amount,
            now,
        )
    }

    /// The most new debt [`Pool::add_debt`] accepts for `margin` at `now`,
    /// atoms, from below: 0 while paused, else the least of the cash and the
    /// two caps' headroom, less `ceil(index) + 1` atoms for the rounding of
    /// shares (an issue rounds the shares up, a debt rounds up again: at most
    /// `ceil(index)` atoms over the amount, plus the old debt's own rounding).
    /// Writes nothing.
    pub fn debt_headroom(&self, margin: &MarginAccount, now: i64) -> PoolResult<u64> {
        if self.borrowing_paused {
            return Ok(0);
        }
        let mut ledger = self.ledger;
        accrue(&mut ledger, &self.lending, now)?;
        let account = ledger.debt_of(margin.debt_shares)?;
        let total = ledger.debt_of(ledger.total_debt_shares)?;
        let room = |cap: u64, used: u128| u128::from(cap).saturating_sub(used);
        let headroom = u128::from(ledger.cash)
            .min(room(self.lending.max_debt_per_account, account))
            .min(room(self.lending.max_total_debt, total))
            .saturating_sub(ledger.borrow_index.div_ceil(WAD).saturating_add(1));
        to_u64(headroom)
    }

    /// Debt of `margin` at `now`, atoms, rounded up, without writing the
    /// accrual (the books are accrued on a copy).
    pub fn debt_of(&self, margin: &MarginAccount, now: i64) -> PoolResult<u128> {
        let mut ledger = self.ledger;
        accrue(&mut ledger, &self.lending, now)?;
        ledger.debt_of(margin.debt_shares)
    }

    /// [`write_off`] for `margin`.
    pub fn write_off_debt(&mut self, margin: &mut MarginAccount, now: i64) -> PoolResult<Loss> {
        write_off(
            &mut self.ledger,
            &self.lending,
            &mut margin.debt_shares,
            now,
        )
    }
}

#[cfg(test)]
mod tests;
