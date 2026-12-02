//! Unit and property tests of `crate::lending` (gate G4, "pool invariants").
//!
//! Floating point appears only here, as an independent reference for the
//! closed forms; the program never uses it.

use super::*;
use crate::constants::{CAP_LIMIT, MAX_BORROW_RATE_BPS, SECONDS_PER_YEAR};
use crate::state::{Ledger, LendingParams, RateCurve};
use anchor_lang::prelude::Pubkey;

const USDC: u64 = 1_000_000;
const YEAR: i64 = SECONDS_PER_YEAR as i64;
const T0: i64 = 1_764_633_600; // 2025-12-02 00:00 UTC

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// splitmix64: a small deterministic generator, so a failing sequence can be
/// replayed from its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        if n == 0 {
            0
        } else {
            self.next() % n
        }
    }
    fn u128(&mut self) -> u128 {
        (u128::from(self.next()) << 64) | u128::from(self.next())
    }
}

fn params(base: u16, below: u16, kink: u16, above: u16, reserve: u16) -> LendingParams {
    LendingParams {
        curve: RateCurve {
            base_rate_bps: base,
            slope_below_bps: below,
            kink_utilisation_bps: kink,
            slope_above_bps: above,
        },
        reserve_factor_bps: reserve,
        max_total_lent: CAP_LIMIT,
        max_total_debt: CAP_LIMIT,
        max_debt_per_account: CAP_LIMIT,
        max_utilisation_bps: 10_000,
        sweep_slippage_bps: 0,
    }
}

/// A flat rate: the same at every utilisation.
fn flat(rate_bps: u16, reserve: u16) -> LendingParams {
    params(rate_bps, 0, 5_000, 0, reserve)
}

/// 256-bit `a · b` compared with `c · d`.
fn cmp_products(a: u128, b: u128, c: u128, d: u128) -> core::cmp::Ordering {
    mul_wide(a, b).cmp(&mul_wide(c, d))
}

/// Exact share price as a fraction `(A + VA) · WAD / (S + VS)` numerator and denominator.
fn price(ledger: &Ledger) -> (u128, u128) {
    (
        ledger.assets_scaled().unwrap() + VIRTUAL_ASSETS * WAD,
        ledger.total_shares + VIRTUAL_SHARES,
    )
}

// ---------------------------------------------------------------------------
// 256-bit arithmetic
// ---------------------------------------------------------------------------

/// Schoolbook product on 32-bit limbs: an implementation independent of `mul_wide`.
fn reference_product(a: u128, b: u128) -> [u32; 8] {
    let limbs = |x: u128| {
        [
            x as u32,
            (x >> 32) as u32,
            (x >> 64) as u32,
            (x >> 96) as u32,
        ]
    };
    let (a, b) = (limbs(a), limbs(b));
    let mut out = [0u64; 9];
    for i in 0..4 {
        let mut carry = 0u64;
        for j in 0..4 {
            let cur = out[i + j] + u64::from(a[i]) * u64::from(b[j]) + carry;
            out[i + j] = cur & 0xFFFF_FFFF;
            carry = cur >> 32;
        }
        out[i + 4] += carry;
    }
    let mut result = [0u32; 8];
    for (r, o) in result.iter_mut().zip(out) {
        *r = o as u32;
    }
    result
}

fn wide_to_limbs((high, low): (u128, u128)) -> [u32; 8] {
    let mut out = [0u32; 8];
    for (i, limb) in out.iter_mut().enumerate() {
        let word = if i < 4 { low } else { high };
        *limb = (word >> (32 * (i % 4))) as u32;
    }
    out
}

#[test]
fn mul_wide_matches_a_schoolbook_product() {
    let mut rng = Rng(1);
    let edges = [
        0,
        1,
        2,
        u64::MAX as u128,
        u128::MAX,
        u128::MAX - 1,
        1 << 64,
        1 << 127,
    ];
    for &a in &edges {
        for &b in &edges {
            assert_eq!(
                wide_to_limbs(mul_wide(a, b)),
                reference_product(a, b),
                "{a} * {b}"
            );
        }
    }
    for _ in 0..20_000 {
        let (a, b) = (rng.u128() >> rng.below(128), rng.u128() >> rng.below(128));
        assert_eq!(wide_to_limbs(mul_wide(a, b)), reference_product(a, b));
    }
}

#[test]
fn mul_div_is_the_exact_quotient_and_rounds_both_ways() {
    // Small values: against u128 directly.
    let mut rng = Rng(2);
    for _ in 0..20_000 {
        let (a, b, c) = (
            u128::from(rng.next()),
            u128::from(rng.next()),
            u128::from(rng.next()) + 1,
        );
        assert_eq!(mul_div(a, b, c, false), Some(a * b / c));
        assert_eq!(mul_div(a, b, c, true), Some((a * b).div_ceil(c)));
    }
    // Large values: q·c ≤ a·b < (q + 1)·c, checked with the 256-bit product.
    for _ in 0..20_000 {
        let (a, b) = (rng.u128() >> rng.below(64), rng.u128() >> rng.below(64));
        let c = (rng.u128() >> rng.below(127)).max(1);
        match mul_div(a, b, c, false) {
            Some(q) => {
                assert!(mul_wide(q, c) <= mul_wide(a, b), "q·c > a·b");
                let next = q.checked_add(1).unwrap();
                assert!(cmp_products(next, c, a, b).is_gt(), "(q+1)·c ≤ a·b");
                let up = mul_div(a, b, c, true);
                let exact = mul_wide(q, c) == mul_wide(a, b);
                assert_eq!(up, if exact { Some(q) } else { q.checked_add(1) });
            }
            // Refused only when the quotient really exceeds u128: a·b ≥ 2^128·c.
            None => assert!(mul_wide(a, b).0 >= c),
        }
    }
    assert_eq!(
        mul_div(u128::MAX, u128::MAX, u128::MAX, false),
        Some(u128::MAX)
    );
    assert_eq!(mul_div(u128::MAX, 2, 2, true), Some(u128::MAX));
    assert_eq!(mul_div(u128::MAX, 2, 1, false), None);
    assert_eq!(mul_div(1, 1, 0, false), None);
    assert_eq!(mul_div(7, 3, 2, false), Some(10));
    assert_eq!(mul_div(7, 3, 2, true), Some(11));
}

// ---------------------------------------------------------------------------
// Parameters and the curve
// ---------------------------------------------------------------------------

#[test]
fn parameters_are_bounded_on_write() {
    let ok = LendingParams::launch();
    assert_eq!(ok.validate(), Ok(()));
    assert_eq!(ok.max_total_lent, 200 * USDC);
    let mut p = ok;
    p.curve.kink_utilisation_bps = 0;
    assert_eq!(p.validate(), Err(VigilError::InvalidRateCurve));
    p.curve.kink_utilisation_bps = 10_000;
    assert_eq!(p.validate(), Err(VigilError::InvalidRateCurve));
    p.curve.kink_utilisation_bps = 9_999;
    assert_eq!(p.validate(), Ok(()));
    p.curve = RateCurve {
        base_rate_bps: 1_000,
        slope_below_bps: 4_000,
        kink_utilisation_bps: 1,
        slope_above_bps: 5_000,
    };
    assert_eq!(p.validate(), Ok(()), "exactly the maximum rate");
    p.curve.slope_above_bps = 5_001;
    assert_eq!(p.validate(), Err(VigilError::InvalidRateCurve));
    let mut p = ok;
    p.reserve_factor_bps = 10_000;
    assert_eq!(p.validate(), Ok(()));
    p.reserve_factor_bps = 10_001;
    assert_eq!(p.validate(), Err(VigilError::ReserveFactorAboveOne));
    // The sweep's slippage cap: the launch value, the maximum, one above.
    assert_eq!(
        ok.sweep_slippage_bps,
        crate::constants::LAUNCH_SWEEP_SLIPPAGE_BPS
    );
    let mut p = ok;
    p.sweep_slippage_bps = crate::constants::MAX_HEDGE_SLIPPAGE_BPS;
    assert_eq!(p.validate(), Ok(()));
    p.sweep_slippage_bps += 1;
    assert_eq!(p.validate(), Err(VigilError::InvalidSweepSlippage));
    for field in 0..3 {
        let mut p = ok;
        let cap = match field {
            0 => &mut p.max_total_lent,
            1 => &mut p.max_total_debt,
            _ => &mut p.max_debt_per_account,
        };
        *cap = CAP_LIMIT;
        assert_eq!(p.validate(), Ok(()));
        let cap = match field {
            0 => &mut p.max_total_lent,
            1 => &mut p.max_total_debt,
            _ => &mut p.max_debt_per_account,
        };
        *cap = CAP_LIMIT + 1;
        assert_eq!(p.validate(), Err(VigilError::CapAboveLimit), "cap {field}");
    }
}

#[test]
fn the_curve_is_kinked_continuous_and_monotone() {
    let p = params(200, 1_000, 8_000, 6_000, 0);
    let at = |u_bps: u128| borrow_rate(&p, u_bps * (WAD / 10_000)).unwrap();
    assert_eq!(at(0), 200 * WAD);
    assert_eq!(at(4_000), 700 * WAD);
    assert_eq!(at(8_000), 1_200 * WAD);
    assert_eq!(at(9_000), 4_200 * WAD);
    assert_eq!(at(10_000), 7_200 * WAD);
    let mut previous = 0;
    for u in (0..=WAD).step_by((WAD / 997) as usize) {
        let rate = borrow_rate(&p, u).unwrap();
        assert!(rate >= previous, "monotone at {u}");
        previous = rate;
    }
    // Rounded up: one WAD unit of utilisation is charged ceil(1000 · WAD / 0.8 WAD).
    assert_eq!(borrow_rate(&p, 1).unwrap(), 200 * WAD + 1_250);
    assert_eq!(borrow_rate(&p, 3).unwrap(), 200 * WAD + 3_750);
    assert_eq!(
        borrow_rate(&params(0, 3, 8_000, 0, 0), 1).unwrap(),
        4,
        "3 · 10^18 / (8 · 10^17) = 3.75, rounded up"
    );
    assert_eq!(
        borrow_rate(&params(0, 0, 0, 0, 0), 0),
        Err(VigilError::InvalidRateCurve)
    );
}

// ---------------------------------------------------------------------------
// Accrual: closed forms and precision
// ---------------------------------------------------------------------------

/// A pool with `lent` atoms of cash, then `borrowed` of them out to one account.
fn pool_with_debt(p: &LendingParams, lent: u64, borrowed: u64) -> (Ledger, u128) {
    let mut ledger = Ledger::new(T0);
    lend(&mut ledger, p, lent, T0).unwrap();
    let mut account = 0;
    if borrowed > 0 {
        add_debt(&mut ledger, p, &mut account, borrowed, T0).unwrap();
    }
    (ledger, account)
}

#[test]
fn one_usdc_of_debt_accrues_correctly_over_one_slot_and_over_one_year() {
    // 5% a year, flat: the closed form of one step is exact.
    let p = flat(500, 0);
    let (mut ledger, account) = pool_with_debt(&p, 10 * USDC, USDC);
    assert_eq!(account, 1_000_000, "one share per atom at index 1");

    // One slot: the Clock moves by at most one second. The index grows by
    // ceil(WAD · 0.05 / 31,536,000) and the debt, rounded up, by one atom.
    let mut one_second = ledger;
    accrue(&mut one_second, &p, T0 + 1).unwrap();
    let growth = one_second.borrow_index - WAD;
    assert_eq!(growth, (WAD * 500).div_ceil(10_000 * 31_536_000));
    assert_eq!(growth, 1_585_489_600);
    // Exact debt: 1e6 · (1 + 0.05/31,536,000) = 1,000,000.00158… atoms.
    assert_eq!(one_second.debt_of(account).unwrap(), 1_000_001);
    assert_eq!(
        unscale(mul(account, one_second.borrow_index).unwrap(), false),
        1_000_000
    );
    // A second accrual in the same second changes nothing.
    let before = one_second;
    accrue(&mut one_second, &p, T0 + 1).unwrap();
    assert_eq!(one_second, before);
    // Nor does a clock going back.
    accrue(&mut one_second, &p, T0).unwrap();
    assert_eq!(one_second, before);

    // One year in one step: exactly 5%.
    accrue(&mut ledger, &p, T0 + YEAR).unwrap();
    assert_eq!(ledger.borrow_index, WAD + WAD / 20);
    assert_eq!(ledger.debt_of(account).unwrap(), 1_050_000);

    // One year accrued every hour: (1 + 0.05/8760)^8760, within rounding.
    let (mut hourly, account) = pool_with_debt(&p, 10 * USDC, USDC);
    for h in 1..=8_760 {
        accrue(&mut hourly, &p, T0 + h * 3_600).unwrap();
    }
    let expected = (8_760.0 * (0.05 / 8_760.0f64).ln_1p()).exp();
    let index = hourly.borrow_index as f64 / WAD as f64;
    assert!((index - expected).abs() < 1e-12, "{index} vs {expected}");
    assert!(hourly.borrow_index >= (expected * WAD as f64) as u128 - 10_000);
    // The index is rounded up at every step: never below the exact product.
    let debt = hourly.debt_of(account).unwrap();
    assert_eq!(debt, (1e6 * expected).ceil() as u128);
}

#[test]
fn accrual_matches_the_closed_form_at_every_step() {
    // Random utilisation, rate and step: each step is
    // index' = index + ceil(index · rate(U) · dt / (10,000 · year · WAD)),
    // and the debt grows by exactly shares · (index' − index).
    let mut rng = Rng(3);
    for case in 0..300 {
        let p = params(
            rng.below(2_000) as u16,
            rng.below(3_000) as u16,
            1 + rng.below(9_998) as u16,
            rng.below(5_000) as u16,
            rng.below(10_001) as u16,
        );
        let lent = 1 + rng.below(1_000_000 * USDC);
        let borrowed = rng.below(lent);
        let (mut ledger, _) = pool_with_debt(&p, lent, borrowed);
        let mut now = T0;
        for _ in 0..20 {
            now += rng.below(40 * 86_400) as i64;
            let before = ledger;
            let util = before.utilisation().unwrap();
            let rate = borrow_rate(&p, util).unwrap();
            let dt = (now - before.last_accrual_ts).max(0) as u128;
            let accrual = accrue(&mut ledger, &p, now).unwrap();
            let growth = mul_div(
                before.borrow_index,
                rate * dt,
                10_000 * u128::from(SECONDS_PER_YEAR) * WAD,
                true,
            )
            .unwrap();
            assert_eq!(
                ledger.borrow_index,
                before.borrow_index + growth,
                "case {case}"
            );
            assert_eq!(
                ledger.debt_scaled().unwrap(),
                before.debt_scaled().unwrap() + accrual.interest_scaled
            );
            assert_eq!(
                accrual.reserve_scaled,
                accrual.interest_scaled * u128::from(p.reserve_factor_bps) / 10_000
            );
            // Against floating point: within 1e-12 relative.
            let expected = before.borrow_index as f64
                * (1.0
                    + (rate as f64 / WAD as f64) / 10_000.0 * dt as f64 / SECONDS_PER_YEAR as f64);
            let got = ledger.borrow_index as f64;
            assert!(((got - expected) / expected).abs() < 1e-12);
            // Lender assets rise by the interest less the reserve's part.
            assert_eq!(
                ledger.assets_scaled().unwrap(),
                before.assets_scaled().unwrap() + accrual.interest_scaled - accrual.reserve_scaled
            );
        }
    }
}

#[test]
fn ten_years_at_the_maximum_rate_and_the_caps_do_not_overflow() {
    // Worst case of the bounds: rate at full utilisation = 10,000 bps, every
    // cap at CAP_LIMIT, the whole pool lent out, reserve factor 100%.
    let p = LendingParams {
        curve: RateCurve {
            base_rate_bps: 0,
            slope_below_bps: 0,
            kink_utilisation_bps: 5_000,
            slope_above_bps: MAX_BORROW_RATE_BPS as u16,
        },
        reserve_factor_bps: 10_000,
        max_total_lent: CAP_LIMIT,
        max_total_debt: CAP_LIMIT,
        max_debt_per_account: CAP_LIMIT,
        max_utilisation_bps: 10_000,
        sweep_slippage_bps: crate::constants::MAX_HEDGE_SLIPPAGE_BPS,
    };
    assert_eq!(p.validate(), Ok(()));
    let (mut ledger, account) = pool_with_debt(&p, CAP_LIMIT, CAP_LIMIT);
    assert_eq!(ledger.utilisation().unwrap(), WAD);
    // Accrued every hour for ten years (87,600 steps): (1 + 1/8760)^87600 ≈ e^10.
    let mut now = T0;
    for _ in 0..87_600 {
        now += 3_600;
        accrue(&mut ledger, &p, now).unwrap();
    }
    let growth = ledger.borrow_index as f64 / WAD as f64;
    assert!(growth > 21_900.0 && growth < 22_027.0, "growth {growth}");
    // Every quantity of the books still computes, with room to spare.
    let debt = ledger.debt_of(account).unwrap();
    let assets = ledger.assets_scaled().unwrap();
    assert!(debt < 2.21e17 as u128, "debt {debt}");
    assert!(ledger.reserve_scaled < u128::MAX / 100);
    assert!(assets < u128::MAX / 100);
    // The borrower can still repay it all and the lender redeem.
    let mut shares = account;
    let mut l2 = ledger;
    l2.cash = u64::MAX - u64::try_from(debt).unwrap(); // room to book the repayment
    assert_eq!(
        u128::from(reduce_debt(&mut l2, &p, &mut shares, u64::MAX, now).unwrap()),
        debt
    );
    // The bound on the reserve over ten years of re-borrowing: the cumulative
    // interest is at most rate · time · peak debt = 10 · 2.21e17 atoms, so
    // reserve_scaled ≤ 2.21e36 < u128::MAX = 3.4e38.
    assert!(10.0 * 2.21e17 * 1e18 < u128::MAX as f64 / 100.0);
    // One ten-year step at once: 1 + 10 = 11 times.
    let (mut once, _) = pool_with_debt(&p, CAP_LIMIT, CAP_LIMIT);
    accrue(&mut once, &p, T0 + 10 * YEAR).unwrap();
    assert_eq!(once.borrow_index, 11 * WAD);
    // One second at a time for a day stays exact against the closed form.
    let (mut fine, _) = pool_with_debt(&p, CAP_LIMIT, CAP_LIMIT);
    for s in 1..=86_400 {
        accrue(&mut fine, &p, T0 + s).unwrap();
    }
    // (1 + 1/year)^86,400, computed with ln_1p: `1.0 + 1/year` loses nine
    // digits in f64.
    let expected = (86_400.0 * (1.0 / SECONDS_PER_YEAR as f64).ln_1p()).exp();
    let got = fine.borrow_index as f64 / WAD as f64;
    assert!((got - expected).abs() < 1e-12, "{got} vs {expected}");
}

// ---------------------------------------------------------------------------
// Lender side
// ---------------------------------------------------------------------------

#[test]
fn shares_are_priced_with_virtual_shares_and_round_for_the_pool() {
    let p = flat(500, 1_000);
    let mut ledger = Ledger::new(T0);
    // First lender: 1,000 shares per atom.
    assert_eq!(
        lend(&mut ledger, &p, 100 * USDC, T0).unwrap(),
        100_000_000_000
    );
    assert_eq!(ledger.cash, 100 * USDC);
    // Redeeming everything at once returns everything (no interest yet).
    let mut copy = ledger;
    assert_eq!(
        redeem(
            &mut copy,
            &p,
            100_000_000_000,
            100_000_000_000,
            u64::MAX,
            T0
        )
        .unwrap(),
        100 * USDC
    );
    // 999 shares are worth (A+1)·999/(S+1000) < 1 atom: refused, nothing burned.
    let mut copy = ledger;
    assert_eq!(
        redeem(&mut copy, &p, 100_000_000_000, 999, u64::MAX, T0),
        Err(VigilError::ZeroShares)
    );
    assert_eq!(copy, ledger);
    // Errors leave the books as they were.
    assert_eq!(lend(&mut ledger, &p, 0, T0), Err(VigilError::ZeroAmount));
    assert_eq!(
        redeem(&mut ledger, &p, 10, 11, u64::MAX, T0),
        Err(VigilError::InsufficientShares)
    );
    assert_eq!(
        redeem(&mut ledger, &p, 10, 0, u64::MAX, T0),
        Err(VigilError::ZeroAmount)
    );
}

#[test]
fn the_lending_cap_blocks_deposits_only_and_can_be_lowered_below_the_level() {
    let mut p = LendingParams::launch();
    let mut ledger = Ledger::new(T0);
    let a = lend(&mut ledger, &p, 150 * USDC, T0).unwrap();
    assert_eq!(
        lend(&mut ledger, &p, 50 * USDC + 1, T0),
        Err(VigilError::LendCapExceeded)
    );
    lend(&mut ledger, &p, 50 * USDC, T0).unwrap();
    assert_eq!(
        lend(&mut ledger, &p, 1, T0),
        Err(VigilError::LendCapExceeded)
    );
    // Lowered below the current level: deposits stop, redemptions do not.
    p.max_total_lent = 100 * USDC;
    assert_eq!(
        lend(&mut ledger, &p, 1, T0),
        Err(VigilError::LendCapExceeded)
    );
    assert_eq!(
        redeem(&mut ledger, &p, a, a, u64::MAX, T0).unwrap(),
        150 * USDC
    );
    // Back under the cap: deposits resume.
    lend(&mut ledger, &p, 50 * USDC, T0).unwrap();
}

#[test]
fn redemption_is_limited_by_the_cash_actually_there() {
    let p = flat(500, 0);
    let mut ledger = Ledger::new(T0);
    let shares = lend(&mut ledger, &p, 100 * USDC, T0).unwrap();
    let mut debt = 0;
    add_debt(&mut ledger, &p, &mut debt, 60 * USDC, T0).unwrap();
    assert_eq!(ledger.cash, 40 * USDC);
    assert_eq!(
        redeem(&mut ledger, &p, shares, shares, u64::MAX, T0),
        Err(VigilError::InsufficientPoolCash)
    );
    // The books say 40, the account holds 30 (e.g. the admin scaffolding moved 10 out).
    let half = shares * 2 / 5; // worth 40 USDC
    assert_eq!(
        redeem(&mut ledger, &p, shares, half, 30 * USDC, T0),
        Err(VigilError::InsufficientPoolCash)
    );
    let worth_30 = shares * 3 / 10;
    assert_eq!(
        redeem(&mut ledger, &p, shares, worth_30, 30 * USDC, T0).unwrap(),
        30 * USDC
    );
    // A donation to the account (balance above the books) does not raise the limit.
    assert_eq!(
        redeem(
            &mut ledger,
            &p,
            shares - worth_30,
            shares / 5,
            1_000 * USDC,
            T0
        ),
        Err(VigilError::InsufficientPoolCash)
    );
}

#[test]
fn a_first_depositor_cannot_take_from_the_next_one() {
    // Classic attack: deposit 1 atom, inflate the share price, the victim's
    // shares round down to nothing. Donations do not reach the books, and
    // with 1,000 virtual shares the victim loses at most one share's worth.
    let p = flat(500, 1_000);
    let mut ledger = Ledger::new(T0);
    let attacker = lend(&mut ledger, &p, 1, T0).unwrap();
    assert_eq!(attacker, 1_000);
    // "Donation": the pool's token account receives 1,000 USDC; the books do not.
    let vault = 1 + 1_000 * USDC;
    let victim = lend(&mut ledger, &p, 100 * USDC, T0).unwrap();
    assert_eq!(
        victim, 100_000_000_000,
        "the victim is priced as if nothing was donated"
    );
    let mut copy = ledger;
    let out = redeem(&mut copy, &p, victim, victim, vault + 100 * USDC, T0).unwrap();
    assert_eq!(out, 100 * USDC);
    let out = redeem(&mut copy, &p, attacker, attacker, vault, T0).unwrap();
    assert_eq!(out, 1, "the attacker gets its atom back, not the donation");

    // The only lever left is interest (the attacker borrowing from itself).
    // Even a share price pushed to 1 USDC per share costs the attacker 1,000
    // times what the victim can lose.
    let mut ledger = Ledger::new(T0);
    lend(&mut ledger, &p, 1, T0).unwrap();
    ledger.cash += 1_000 * USDC; // as if 1,000 USDC of interest had been paid in
    let one_share = share_value(&ledger, 1).unwrap();
    let share_worth = (ledger.assets_scaled().unwrap() / WAD + 1) / (ledger.total_shares + 1_000);
    assert_eq!(share_worth, 500_000, "one share is worth 0.5 USDC now");
    assert_eq!(one_share, 500_000);
    let victim = lend(&mut ledger, &p, 100 * USDC + 1, T0).unwrap();
    let out = redeem(&mut ledger, &p, victim, victim, u64::MAX, T0).unwrap();
    let loss = u128::from(100 * USDC + 1 - out);
    assert!(loss <= share_worth, "loss {loss} above one share's worth");
    assert!(loss * 1_000 <= u128::from(1_000 * USDC + 1), "loss {loss}");
}

// ---------------------------------------------------------------------------
// Debt side
// ---------------------------------------------------------------------------

#[test]
fn debt_shares_round_up_on_issue_and_down_on_repayment() {
    let p = flat(1_000, 0);
    let (mut ledger, _) = pool_with_debt(&p, 1_000 * USDC, 0);
    accrue(&mut ledger, &p, T0 + YEAR).unwrap(); // index 1.1, no debt yet
    assert_eq!(ledger.borrow_index, WAD + WAD / 10);
    let mut account = 0;
    let shares = add_debt(&mut ledger, &p, &mut account, 1, T0 + YEAR).unwrap();
    // 1 atom at index 1.1 is 0.909… shares: issued as 1.
    assert_eq!(shares, mul_div(1, WAD, ledger.borrow_index, true).unwrap());
    assert!(ledger.debt_of(account).unwrap() >= 1);
    let shares = add_debt(&mut ledger, &p, &mut account, 11 * USDC, T0 + YEAR).unwrap();
    assert_eq!(shares, 10 * u128::from(USDC));
    let owed = ledger.debt_of(account).unwrap();
    assert_eq!(owed, 11 * u128::from(USDC) + 2);
    // A partial repayment burns floor(amount / index) shares: 1 atom burns 0.
    let before = account;
    assert_eq!(
        reduce_debt(&mut ledger, &p, &mut account, 1, T0 + YEAR).unwrap(),
        1
    );
    assert_eq!(
        account, before,
        "1 atom forgives less than one share: nothing"
    );
    // Repaying more than owed is capped and clears everything.
    let cash = ledger.cash;
    let owed = ledger.debt_of(account).unwrap();
    let applied = reduce_debt(&mut ledger, &p, &mut account, u64::MAX, T0 + YEAR).unwrap();
    assert_eq!(u128::from(applied), owed);
    assert_eq!((account, ledger.total_debt_shares), (0, 0));
    assert_eq!(ledger.cash, cash + applied);
    // Nothing owed: 0 applied, not an error.
    assert_eq!(
        reduce_debt(&mut ledger, &p, &mut account, 5, T0 + YEAR),
        Ok(0)
    );
    assert_eq!(
        reduce_debt(&mut ledger, &p, &mut account, 0, T0 + YEAR),
        Ok(0)
    );
}

#[test]
fn debt_caps_cash_and_pause_bound_new_debt_never_repayment() {
    let mut p = LendingParams::launch();
    p.max_debt_per_account = 50 * USDC;
    p.max_total_debt = 80 * USDC;
    let mut ledger = Ledger::new(T0);
    lend(&mut ledger, &p, 200 * USDC, T0).unwrap();
    let (mut a, mut b) = (0u128, 0u128);
    assert_eq!(
        add_debt(&mut ledger, &p, &mut a, 50 * USDC + 1, T0),
        Err(VigilError::AccountDebtCapExceeded)
    );
    add_debt(&mut ledger, &p, &mut a, 50 * USDC, T0).unwrap();
    assert_eq!(
        add_debt(&mut ledger, &p, &mut b, 30 * USDC + 1, T0),
        Err(VigilError::TotalDebtCapExceeded)
    );
    add_debt(&mut ledger, &p, &mut b, 30 * USDC, T0).unwrap();
    assert_eq!(
        add_debt(&mut ledger, &p, &mut b, 0, T0),
        Err(VigilError::ZeroAmount)
    );
    // Interest takes the account above its cap: no new debt, repayment works.
    accrue(&mut ledger, &p, T0 + YEAR).unwrap();
    assert!(ledger.debt_of(a).unwrap() > u128::from(p.max_debt_per_account));
    assert_eq!(
        add_debt(&mut ledger, &p, &mut a, 1, T0 + YEAR),
        Err(VigilError::AccountDebtCapExceeded)
    );
    // Caps lowered to zero: still no error on repayment.
    p.max_debt_per_account = 0;
    p.max_total_debt = 0;
    assert!(reduce_debt(&mut ledger, &p, &mut a, 10 * USDC, T0 + YEAR).unwrap() == 10 * USDC);
    // Without the cash: refused.
    let mut p = LendingParams::launch();
    p.max_debt_per_account = CAP_LIMIT;
    p.max_total_debt = CAP_LIMIT;
    let mut c = 0;
    let cash = ledger.cash;
    assert_eq!(
        add_debt(&mut ledger, &p, &mut c, cash + 1, T0 + YEAR),
        Err(VigilError::InsufficientPoolCash)
    );
    add_debt(&mut ledger, &p, &mut c, cash, T0 + YEAR).unwrap();
    assert_eq!(ledger.cash, 0);
}

fn test_pool(params: LendingParams) -> Pool {
    Pool {
        admin: Pubkey::default(),
        usdc_mint: Pubkey::default(),
        phusd_mint: Pubkey::default(),
        usdc_vault: Pubkey::default(),
        phusd_transit: Pubkey::default(),
        phoenix_global_vault: Pubkey::default(),
        perp_asset_map: Pubkey::default(),
        withdraw_queue: Pubkey::default(),
        usdc_funded: 0,
        usdc_defunded: 0,
        bump: 0,
        usdc_vault_bump: 0,
        phusd_transit_bump: 0,
        guarded: true,
        deposits_paused: false,
        borrowing_paused: false,
        risk_params_version: 0,
        risk_params_hash: [0; 32],
        pending_admin: Pubkey::default(),
        lending: params,
        ledger: Ledger::new(T0),
    }
}

fn test_margin() -> MarginAccount {
    MarginAccount {
        pool: Pubkey::default(),
        owner: Pubkey::default(),
        trade_phusd: Pubkey::default(),
        trade_trader: Pubkey::default(),
        hedge_trader: Pubkey::default(),
        usdc_funded: 0,
        usdc_defunded: 0,
        linked: false,
        bump: 0,
        trade_bump: 0,
        hedge_bump: 0,
        trade_phusd_bump: 0,
        layout_version: crate::constants::MARGIN_LAYOUT_VERSION,
        positions: Default::default(),
        debt_shares: 0,
        hedge_floor_bps: Default::default(),
        recovery: Default::default(),
    }
}

#[test]
fn the_account_seams_apply_the_pause_and_project_the_debt() {
    let mut pool = test_pool(flat(1_000, 0));
    let mut margin = test_margin();
    lend(&mut pool.ledger, &pool.lending, 100 * USDC, T0).unwrap();
    pool.borrowing_paused = true;
    assert_eq!(
        pool.add_debt(&mut margin, USDC, T0),
        Err(VigilError::BorrowingPaused)
    );
    pool.borrowing_paused = false;
    assert_eq!(
        pool.add_debt(&mut margin, 10 * USDC, T0),
        Ok(10 * u128::from(USDC))
    );
    assert_eq!(margin.debt_shares, 10 * u128::from(USDC));
    // The projected debt does not write the accrual.
    let books = pool.ledger;
    assert_eq!(pool.debt_of(&margin, T0 + YEAR), Ok(11 * u128::from(USDC)));
    assert_eq!(pool.ledger, books);
    // Repayment is never paused.
    pool.borrowing_paused = true;
    assert_eq!(
        pool.reduce_debt(&mut margin, 5 * USDC, T0 + YEAR),
        Ok(5 * USDC)
    );
    // 5 USDC burned floor(5e6 / 1.1) = 4,545,454 shares: 5,454,546 remain,
    // owing 6,000,000.6 atoms (the repayment's rounding stays with the pool).
    assert_eq!(margin.debt_shares, 5_454_546);
    let loss = pool.write_off_debt(&mut margin, T0 + YEAR).unwrap();
    assert_eq!(loss.debt_scaled, 5_454_546 * (WAD + WAD / 10));
    assert_eq!(unscale(loss.debt_scaled, true), 6_000_001);
    assert_eq!((margin.debt_shares, pool.ledger.total_debt_shares), (0, 0));
}

#[test]
fn a_loss_is_absorbed_by_the_reserve_first_then_by_the_lenders() {
    let p = flat(1_000, 5_000); // 10% a year, half to the reserve
    let mut ledger = Ledger::new(T0);
    let shares = lend(&mut ledger, &p, 100 * USDC, T0).unwrap();
    let (mut small, mut big) = (0, 0);
    add_debt(&mut ledger, &p, &mut small, USDC, T0).unwrap();
    add_debt(&mut ledger, &p, &mut big, 50 * USDC, T0).unwrap();
    accrue(&mut ledger, &p, T0 + YEAR).unwrap();
    // Interest 5.1 USDC: 2.55 to the reserve, 2.55 to the lenders.
    assert_eq!(unscale(ledger.reserve_scaled, false), 2_550_000);
    let value = |l: &Ledger| share_value(l, shares).unwrap();
    let before = value(&ledger);
    // A = 49 cash + 56.1 debt − 2.55 reserve = 102.55 USDC.
    assert_eq!(unscale(ledger.assets_scaled().unwrap(), false), 102_550_000);
    assert_eq!(
        before,
        mul_div(shares, 102_550_001, shares + 1_000, false).unwrap()
    );

    // 1.1 USDC written off: the reserve takes it all, the price does not move.
    let loss = write_off(&mut ledger, &p, &mut small, T0 + YEAR).unwrap();
    assert_eq!(loss.debt_scaled, 1_100_000 * WAD);
    assert_eq!(
        (loss.absorbed_scaled, loss.socialised_scaled),
        (loss.debt_scaled, 0)
    );
    assert_eq!(unscale(ledger.reserve_scaled, false), 1_450_000);
    assert_eq!(value(&ledger), before);

    // 55 USDC written off: 1.45 from the reserve, 53.55 from the lenders.
    let assets_before = ledger.assets_scaled().unwrap();
    let loss = write_off(&mut ledger, &p, &mut big, T0 + YEAR).unwrap();
    assert_eq!(loss.absorbed_scaled, 1_450_000 * WAD);
    assert_eq!(loss.socialised_scaled, 53_550_000 * WAD);
    assert_eq!(ledger.reserve_scaled, 0);
    assert_eq!(ledger.total_debt_shares, 0);
    // The lenders' assets fall by exactly the socialised part.
    assert_eq!(
        assets_before - ledger.assets_scaled().unwrap(),
        loss.socialised_scaled
    );
    let after = value(&ledger);
    assert!(after < before);
    // The lenders redeem what is left, exactly the cash.
    assert_eq!(ledger.cash, 49 * USDC);
    assert!(after <= u128::from(ledger.cash));
}

// ---------------------------------------------------------------------------
// Property test: random sequences on the pure model
// ---------------------------------------------------------------------------

const LENDERS: usize = 4;
const BORROWERS: usize = 3;

#[derive(Default)]
struct World {
    ledger: Ledger,
    vault: u64,
    lender_shares: [u128; LENDERS],
    put_in: [u128; LENDERS],
    taken_out: [u128; LENDERS],
    debt: [u128; BORROWERS],
    lender_interest_scaled: u128,
    socialised_scaled: u128,
    accrued: bool,
    /// Successful operations by kind: lend, redeem, borrow, repay (> 0),
    /// accrual with interest, loss reaching the lenders, refused redemption
    /// for want of cash, lend refused by the cap.
    counts: [u64; 8],
}

/// Value the holders could redeem now (before the cash limit), summed.
fn holders_value(w: &World) -> u128 {
    w.lender_shares
        .iter()
        .map(|&s| share_value(&w.ledger, s).unwrap())
        .sum()
}

fn check_invariants(w: &World, label: &str) {
    let l = &w.ledger;
    // Total shares equal the sum of the positions; debt shares likewise.
    assert_eq!(
        l.total_shares,
        w.lender_shares.iter().sum::<u128>(),
        "{label}: shares"
    );
    assert_eq!(
        l.total_debt_shares,
        w.debt.iter().sum::<u128>(),
        "{label}: debt shares"
    );
    // A = cash + debt − reserve never goes below zero.
    let assets = l
        .assets_scaled()
        .unwrap_or_else(|e| panic!("{label}: assets {e:?}"));
    // The value of all shares is A, within rounding: the holders' floors sum
    // to at most floor(A), and miss it by at most one atom per holder plus
    // the virtual shares' claim.
    let a_down = unscale(assets, false);
    let held = holders_value(w);
    let virtual_claim = mul_div(
        VIRTUAL_SHARES,
        a_down + VIRTUAL_ASSETS,
        l.total_shares + VIRTUAL_SHARES,
        true,
    )
    .unwrap();
    assert!(held <= a_down, "{label}: holders {held} > assets {a_down}");
    assert!(
        a_down - held <= LENDERS as u128 + virtual_claim + 1,
        "{label}: holders {held} vs assets {a_down}, virtual {virtual_claim}"
    );
    // Utilisation stays within [0, 1].
    let u = l.utilisation().unwrap();
    assert!(u <= WAD, "{label}: utilisation {u}");
    // The account holds at least what the books say.
    assert!(
        w.vault >= l.cash,
        "{label}: vault {} < cash {}",
        w.vault,
        l.cash
    );
}

fn run_sequence(seed: u64, steps: usize) -> [u64; 8] {
    let mut rng = Rng(seed);
    let p = params(
        rng.below(1_000) as u16,
        rng.below(3_000) as u16,
        1 + rng.below(9_998) as u16,
        rng.below(6_000) as u16,
        rng.below(10_001) as u16,
    );
    let mut w = World {
        ledger: Ledger::new(T0),
        ..World::default()
    };
    let mut now = T0;
    let scale = 10u64.pow(rng.below(9) as u32); // atoms to hundreds of USDC per op
    for step in 0..steps {
        let op = rng.below(9);
        let before = w.ledger;
        let label = format!("seed {seed} step {step} op {op}");
        let mut loss_op = false;
        match op {
            0 | 1 => {
                // Lend, sometimes a dust amount.
                let i = rng.below(LENDERS as u64) as usize;
                let dust = rng.below(4) == 0;
                let amount = 1 + rng.below(if dust { 3 } else { scale * 100 });
                // A deposit immediately redeemed never returns more.
                let mut probe = w.ledger;
                if let Ok(shares) = lend(&mut probe, &p, amount, now) {
                    if let Ok(out) = redeem(&mut probe, &p, shares, shares, u64::MAX, now) {
                        assert!(u128::from(out) <= u128::from(amount), "{label}: round trip");
                    }
                }
                if let Ok(shares) = lend(&mut w.ledger, &p, amount, now) {
                    w.counts[0] += 1;
                    w.lender_shares[i] += shares;
                    w.put_in[i] += u128::from(amount);
                    w.vault += amount;
                }
            }
            2 => {
                let i = rng.below(LENDERS as u64) as usize;
                let held = w.lender_shares[i];
                let shares = if rng.below(3) == 0 {
                    held
                } else {
                    rng.below(held as u64 + 1) as u128
                };
                match redeem(&mut w.ledger, &p, held, shares, w.vault, now) {
                    Ok(out) => {
                        w.counts[1] += 1;
                        w.lender_shares[i] -= shares;
                        w.taken_out[i] += u128::from(out);
                        w.vault -= out;
                    }
                    Err(VigilError::InsufficientPoolCash) => w.counts[6] += 1,
                    Err(_) => {}
                }
            }
            3 => {
                let j = rng.below(BORROWERS as u64) as usize;
                let amount = 1 + rng.below(scale * 50);
                if add_debt(&mut w.ledger, &p, &mut w.debt[j], amount, now).is_ok() {
                    w.counts[2] += 1;
                    w.vault -= amount;
                }
            }
            4 => {
                let j = rng.below(BORROWERS as u64) as usize;
                let amount = rng.below(scale * 60);
                let applied = reduce_debt(&mut w.ledger, &p, &mut w.debt[j], amount, now).unwrap();
                assert!(applied <= amount, "{label}: applied more than paid");
                w.counts[3] += u64::from(applied > 0);
                w.vault += applied;
            }
            5 | 6 => {
                // Time passes: often 0 or 1 second, sometimes days.
                now += match rng.below(4) {
                    0 => 0,
                    1 => 1,
                    2 => rng.below(3_600) as i64,
                    _ => rng.below(60 * 86_400) as i64,
                };
                let accrual = accrue(&mut w.ledger, &p, now).unwrap();
                w.lender_interest_scaled += accrual.interest_scaled - accrual.reserve_scaled;
                w.accrued |= accrual.interest_scaled > 0;
                w.counts[4] += u64::from(accrual.interest_scaled > 0);
                // Accruing again in the same second changes nothing.
                let again = w.ledger;
                assert_eq!(accrue(&mut w.ledger, &p, now).unwrap(), Accrual::default());
                assert_eq!(w.ledger, again, "{label}: second accrual");
            }
            7 => {
                // A realised loss on one borrower, after a partial recovery.
                let j = rng.below(BORROWERS as u64) as usize;
                let recovered = rng.below(scale * 20);
                let applied =
                    reduce_debt(&mut w.ledger, &p, &mut w.debt[j], recovered, now).unwrap();
                w.vault += applied;
                let loss = write_off(&mut w.ledger, &p, &mut w.debt[j], now).unwrap();
                assert_eq!(
                    loss.absorbed_scaled + loss.socialised_scaled,
                    loss.debt_scaled
                );
                w.socialised_scaled += loss.socialised_scaled;
                loss_op = loss.socialised_scaled > 0;
                w.counts[5] += u64::from(loss_op);
            }
            _ => {
                // A donation to the pool's token account: the books ignore it.
                let gift = rng.below(scale * 1_000);
                w.vault += gift;
            }
        }
        // The share price never falls, except through a realised loss.
        if !loss_op {
            let (n0, d0) = price(&before);
            let (n1, d1) = price(&w.ledger);
            assert!(
                cmp_products(n1, d0, n0, d1).is_ge(),
                "{label}: price fell from {n0}/{d0} to {n1}/{d1}"
            );
        }
        check_invariants(&w, &label);
    }

    // Wind down: every borrower repays, every lender redeems what it can.
    for j in 0..BORROWERS {
        let applied = reduce_debt(&mut w.ledger, &p, &mut w.debt[j], u64::MAX / 4, now).unwrap();
        w.vault += applied;
    }
    for i in 0..LENDERS {
        let held = w.lender_shares[i];
        if held > 0 {
            if let Ok(out) = redeem(&mut w.ledger, &p, held, held, w.vault, now) {
                w.lender_shares[i] = 0;
                w.taken_out[i] += u128::from(out);
                w.vault -= out;
            }
        }
    }
    // Lenders as a whole never take out more than they put in plus the
    // interest credited to them (a single lender may gain the rounding dust
    // the others left in the pool: that is the pool's, not extracted). The
    // attacker's side is `many_dust_round_trips_never_extract_value` and the
    // round-trip probe at every deposit above.
    let put_in: u128 = w.put_in.iter().sum();
    let taken_out: u128 = w.taken_out.iter().sum();
    if !w.accrued {
        assert!(taken_out <= put_in, "seed {seed}: profit without interest");
    }
    assert!(
        taken_out * WAD <= put_in * WAD + w.lender_interest_scaled,
        "seed {seed}: lenders took {taken_out} for {put_in} plus interest {}",
        w.lender_interest_scaled / WAD
    );
    check_invariants(&w, &format!("seed {seed} end"));
    w.counts
}

#[test]
fn random_sequences_keep_the_pool_invariants() {
    let mut totals = [0u64; 8];
    for seed in 0..400 {
        for (t, c) in totals.iter_mut().zip(run_sequence(seed, 250)) {
            *t += c;
        }
    }
    println!("PROPERTY | lend, redeem, borrow, repay, interest, loss, no-cash, _ | {totals:?}");
    // Positive control: the sequences really exercise every path.
    for (kind, &count) in [
        "lend", "redeem", "borrow", "repay", "interest", "loss", "no-cash",
    ]
    .iter()
    .zip(&totals)
    {
        assert!(count >= 100, "{kind}: only {count} occurrences");
    }
}

#[test]
fn many_dust_round_trips_never_extract_value() {
    // Repeated tiny deposits and redemptions by an attacker next to a large
    // lender, with interest accruing: the attacker never ends ahead of what
    // the interest on its own deposits could pay.
    let p = flat(2_000, 1_000);
    let mut ledger = Ledger::new(T0);
    let big = lend(&mut ledger, &p, 1_000 * USDC, T0).unwrap();
    let mut debt = 0;
    add_debt(&mut ledger, &p, &mut debt, 700 * USDC, T0).unwrap();
    let mut rng = Rng(77);
    let (mut put_in, mut taken_out) = (0u128, 0u128);
    let mut now = T0;
    for _ in 0..20_000 {
        now += rng.below(2) as i64;
        let amount = 1 + rng.below(5_000);
        if let Ok(shares) = lend(&mut ledger, &p, amount, now) {
            put_in += u128::from(amount);
            if let Ok(out) = redeem(&mut ledger, &p, shares, shares, u64::MAX, now) {
                taken_out += u128::from(out);
            } else {
                // Too small to redeem: the shares stay stranded, value kept by the pool.
            }
        }
    }
    assert!(taken_out <= put_in, "{taken_out} > {put_in}");
    // The large lender lost nothing to the dust.
    let value = share_value(&ledger, big).unwrap();
    assert!(value >= 1_000 * u128::from(USDC));
}
