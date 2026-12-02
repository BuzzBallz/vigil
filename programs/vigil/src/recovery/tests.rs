//! Unit and property tests of the recovery rules. Every property is checked
//! on random inputs against an independent computation or a brute force,
//! with a positive control that shows the property is not vacuous.

use super::*;
use crate::lending::reduce_debt;
use crate::registry::{validate_weight_table, Row};
use crate::state::{Ledger, LendingParams, RateCurve, WeightPair, WeightRow};

/// splitmix64, as `lending::tests`: a failing case replays from its seed.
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
    fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.below(hi - lo + 1)
    }
}

/// A valid random table: tiers non-increasing, `w_hedged ≥` tier 0 per row.
fn random_table(rng: &mut Rng) -> WeightTable {
    let t0 = rng.range(1_000_000, 50_000_000_000);
    let t1 = t0 + rng.range(1, 100_000_000_000);
    let mut rows = [WeightRow::default(); 5];
    for row in rows.iter_mut() {
        let mut cap_i = rng.range(2_000, 9_000);
        let mut cap_m = 10_000u64;
        for cell in row.tiers.iter_mut() {
            let initial = rng.range(cap_i / 2, cap_i);
            let maintenance = rng.range(initial, (initial + 800).min(cap_m));
            *cell = WeightPair {
                initial: initial as u16,
                maintenance: maintenance as u16,
            };
            cap_i = initial;
            cap_m = maintenance;
        }
        let hi = rng.range(u64::from(row.tiers[0].initial), 9_800);
        let hm = rng.range(hi.max(u64::from(row.tiers[0].maintenance)), 9_900);
        row.hedged = WeightPair {
            initial: hi as u16,
            maintenance: hm as u16,
        };
    }
    let table = WeightTable {
        size_thresholds_usd: [t0, t1],
        rows,
    };
    validate_weight_table(&table).expect("generated table is valid");
    table
}

fn random_rows(rng: &mut Rng) -> RowSet {
    let mut rows = RowSet::default();
    while rows.is_empty() {
        for row in Row::ALL {
            if rng.below(3) == 0 {
                rows = rows.with(row);
            }
        }
    }
    rows
}

// ---------------------------------------------------------------------------
// Sweep condition
// ---------------------------------------------------------------------------

#[test]
fn the_sweep_condition_implies_unhealthy_and_is_strictly_harder() {
    let mut rng = Rng(0x5EE9);
    let (mut sweepable, mut unhealthy_only) = (0, 0);
    for _ in 0..20_000 {
        let table = random_table(&mut rng);
        let rows = random_rows(&mut rng);
        let value = rng.range(0, 2_000_000_000_000);
        let hedged = rng.range(0, value.saturating_mul(2));
        let equity = rng.range(0, 200_000_000_000) as i64 - 100_000_000_000;
        let debt = rng.range(0, 3_000_000_000_000);
        let credit = credit_of(&table, rows, value, hedged, Level::Maintenance);
        let full = fully_hedged_credit(&table, rows, value);
        assert!(full >= credit, "full hedge never gives less credit");
        let unhealthy = margin(credit, equity, debt) < 0;
        if sweep_allowed(full, equity, debt) {
            assert!(unhealthy, "the sweep condition implies unhealthy");
            sweepable += 1;
        } else if unhealthy {
            unhealthy_only += 1;
        }
    }
    // Positive controls: both cases occur, so the implication is not vacuous
    // and the condition is strictly harder than "unhealthy".
    assert!(sweepable > 100, "{sweepable}");
    assert!(unhealthy_only > 100, "{unhealthy_only}");
}

#[test]
fn the_sweep_condition_at_its_edge() {
    // $10,000 fully hedged at 98%: $9,800 of credit. With E = 200 the
    // account is just healthy at D = 10,000 and sweepable one atom above.
    let mut table = WeightTable {
        size_thresholds_usd: [100_000_000_000, 1_000_000_000_000],
        ..WeightTable::default()
    };
    for row in table.rows.iter_mut() {
        for cell in row.tiers.iter_mut() {
            *cell = WeightPair {
                initial: 7_000,
                maintenance: 7_500,
            };
        }
        row.hedged = WeightPair {
            initial: 9_500,
            maintenance: 9_800,
        };
    }
    let rows = RowSet::single(Row::Open);
    let full = fully_hedged_credit(&table, rows, 10_000_000_000);
    assert_eq!(full, 9_800_000_000);
    assert!(!sweep_allowed(full, 200_000_000, 10_000_000_000));
    assert!(sweep_allowed(full, 200_000_000, 10_000_000_001));
    assert!(sweep_allowed(full, -1, 9_800_000_000));
}

// ---------------------------------------------------------------------------
// Debt rounding
// ---------------------------------------------------------------------------

#[test]
fn debt_after_repay_is_what_the_pool_books() {
    let mut rng = Rng(0xDE87);
    let params = LendingParams {
        curve: RateCurve {
            base_rate_bps: 200,
            slope_below_bps: 1_000,
            kink_utilisation_bps: 8_000,
            slope_above_bps: 6_000,
        },
        ..LendingParams::launch()
    };
    for _ in 0..20_000 {
        let index = WAD + u128::from(rng.below(WAD as u64 / 2));
        let shares = u128::from(rng.range(0, 10_000_000_000_000));
        let ledger0 = Ledger {
            cash: 0,
            total_shares: 0,
            total_debt_shares: shares,
            borrow_index: index,
            reserve_scaled: 0,
            last_accrual_ts: 7,
        };
        let owed = ledger0.debt_of(shares).unwrap();
        let amount = match rng.below(3) {
            0 => rng.below(owed as u64 + 3),
            1 => owed as u64,
            _ => (owed as u64).saturating_sub(rng.below(3)),
        };
        let mut ledger = ledger0;
        let mut account = shares;
        reduce_debt(&mut ledger, &params, &mut account, amount, 7).unwrap();
        assert_eq!(
            debt_after_repay(shares, index, amount),
            Some(ledger.debt_of(account).unwrap()),
            "shares {shares} index {index} amount {amount}"
        );
    }
}

// ---------------------------------------------------------------------------
// Liquidation
// ---------------------------------------------------------------------------

/// A random liquidation input (values up to about $1M, debts up to $1.5M).
fn random_input<'a>(rng: &mut Rng, table: &'a WeightTable) -> LiquidationInput<'a> {
    let decimals = rng.range(0, 9) as u8;
    let price_maint = rng.range(1_000_000, 1_000_000_000);
    let price_init = price_maint - rng.below(price_maint / 50);
    let multiplier = rng.range(500_000_000_000, 2_000_000_000_000);
    let unit = 10u64.pow(u32::from(decimals));
    // Up to ~$1M of value.
    let shares = rng.range(0, 1_000_000_000_000 / price_maint.max(1));
    let amount = shares.saturating_mul(unit) + rng.below(unit);
    let lot_maint = rng.range(1, 5_000_000);
    let lot_init = lot_maint - rng.below(lot_maint / 50 + 1).min(lot_maint - 1);
    let value = token_value(amount, multiplier, price_maint, decimals).unwrap();
    let short_lots = rng.below(value / lot_maint + 3);
    let index = WAD + u128::from(rng.below(WAD as u64 / 10));
    let debt_target = rng.range(0, value.saturating_mul(3) / 2 + 1);
    LiquidationInput {
        table,
        rows: random_rows(rng),
        decimals,
        multiplier,
        price_init,
        price_maint,
        amount,
        short_lots,
        lot_init,
        lot_maint,
        withheld: false,
        cost_bps: rng.range(0, 300) as u32,
        bonus_bps: rng.range(0, 500) as u16,
        base_init: i128::from(rng.below(value / 2 + 1)) - i128::from(value / 4),
        base_maint: i128::from(rng.below(value / 2 + 1)) - i128::from(value / 4),
        debt_shares: u128::from(debt_target) * WAD / index,
        borrow_index: index,
    }
}

/// `floor(r · (1 + bonus) · 10^d · 10^12 / (P · m))`, written out in u128
/// for the ranges of [`random_input`].
fn seized_reference(input: &LiquidationInput, r: u64) -> u64 {
    let n = u128::from(r)
        * (10_000 + u128::from(input.bonus_bps))
        * 10u128.pow(u32::from(input.decimals))
        * 1_000_000_000_000;
    let d = 10_000 * u128::from(input.price_maint) * u128::from(input.multiplier);
    ((n / d) as u64).min(input.amount)
}

#[test]
fn seizure_rounds_down_and_the_position_limit_is_tight() {
    let mut rng = Rng(0x5E12);
    for _ in 0..5_000 {
        let table = random_table(&mut rng);
        let input = random_input(&mut rng, &table);
        for _ in 0..8 {
            let r = rng.below(2_000_000_000_000);
            assert_eq!(input.seized(r), Some(seized_reference(&input, r)), "r {r}");
        }
        let max = input.max_repay_for_position();
        assert_eq!(
            input.seized(max),
            Some(input.amount),
            "buys the whole position"
        );
        if max > 0 {
            assert!(
                input.seized(max - 1).unwrap() < input.amount,
                "one atom less does not"
            );
        }
        // At the limit the liquidator pays at least the position's worth
        // with the bonus: the rounding never favours the liquidator.
        let worth = token_value(
            input.amount,
            input.multiplier,
            input.price_maint,
            input.decimals,
        )
        .unwrap();
        assert!(
            u128::from(max) * (10_000 + u128::from(input.bonus_bps)) >= u128::from(worth) * 10_000,
            "max {max} worth {worth}"
        );
        // Worth `r · (1 + bonus)` or less: never more than paid plus bonus.
        let r = rng.below(max + 1);
        let s = input.seized(r).unwrap();
        let worth = token_value(s, input.multiplier, input.price_maint, input.decimals).unwrap();
        let ceiling = u128::from(r) * (10_000 + u128::from(input.bonus_bps)) / 10_000;
        assert!(u128::from(worth) <= ceiling, "worth {worth} for {r}");
    }
}

#[test]
fn the_cap_restores_the_initial_condition_with_the_least_the_search_finds() {
    let mut rng = Rng(0xCA9);
    let (mut restores, mut short, mut zero) = (0, 0, 0);
    for _ in 0..3_000 {
        let table = random_table(&mut rng);
        let input = random_input(&mut rng, &table);
        let cap = input.cap().unwrap();
        let debt = u64::try_from(input.debt().unwrap()).unwrap();
        let hi = debt.min(input.max_repay_for_position());
        let f = |r: u64| input.init_excess_after(r).unwrap();
        assert!(cap.amount <= hi, "at most the debt and the position");
        if cap.restores {
            assert!(f(cap.amount) >= 0);
            if cap.amount == 0 {
                zero += 1;
            } else {
                assert!(f(cap.amount - 1) < 0, "one atom less does not restore");
                restores += 1;
            }
        } else {
            assert_eq!(cap.amount, hi);
            assert!(f(hi) < 0);
            short += 1;
        }
        // One atom more than the cap is refused; the cap itself is not
        // (unless it buys nothing).
        assert_eq!(
            input.check_repay(cap.amount + 1),
            Err(VigilError::LiquidationAboveCap)
        );
        if input.seized(cap.amount).unwrap_or(0) > 0 {
            assert_eq!(input.check_repay(cap.amount), Ok(cap));
        } else {
            assert_eq!(input.check_repay(cap.amount), Err(VigilError::ZeroAmount));
        }
    }
    assert!(
        restores > 100 && short > 100 && zero > 100,
        "{restores} {short} {zero}"
    );
}

#[test]
fn the_cap_is_within_one_raw_token_of_the_smallest_restoring_repayment() {
    // Brute force on small accounts: the binary search's answer is never
    // more than one raw token's value (plus one atom) above the true minimum.
    let mut rng = Rng(0xB7);
    let mut checked = 0;
    for _ in 0..3_000 {
        let table = random_table(&mut rng);
        let mut input = random_input(&mut rng, &table);
        input.debt_shares = input.debt_shares.min(30_000 * WAD / input.borrow_index);
        let cap = input.cap().unwrap();
        if !cap.restores {
            continue;
        }
        let smallest = (0..=cap.amount)
            .find(|&r| input.init_excess_after(r).unwrap() >= 0)
            .unwrap();
        let one_token =
            token_value(1, input.multiplier, input.price_maint, input.decimals).unwrap() + 1;
        assert!(
            cap.amount - smallest <= one_token * 2,
            "cap {} smallest {smallest} token {one_token}",
            cap.amount
        );
        checked += 1;
    }
    assert!(checked > 200, "{checked}");
}

#[test]
fn the_cap_is_monotone_in_the_debt_and_zero_when_the_initial_condition_holds() {
    let mut rng = Rng(0x40_40);
    let mut steps = 0;
    for _ in 0..1_000 {
        let table = random_table(&mut rng);
        let mut input = random_input(&mut rng, &table);
        // Zero when the initial condition already holds (a large base).
        let mut healthy = input;
        healthy.base_init = i128::from(u64::MAX);
        assert_eq!(
            healthy.cap(),
            Some(Cap {
                amount: 0,
                restores: true
            })
        );
        // Non-decreasing as the debt grows, the rest unchanged (one raw
        // token's value of slack, the search's own, module doc).
        let one_token =
            token_value(1, input.multiplier, input.price_maint, input.decimals).unwrap() + 1;
        let mut previous = 0u64;
        for _ in 0..6 {
            input.debt_shares += u128::from(rng.below(200_000_000_000));
            let cap = input.cap().unwrap().amount;
            assert!(
                cap + 2 * one_token >= previous,
                "cap {cap} after {previous} (token {one_token})"
            );
            previous = cap;
            steps += 1;
        }
    }
    assert!(steps > 1_000);
}

#[test]
fn maintenance_health_never_falls_unless_the_bonus_beats_the_haircut() {
    let mut rng = Rng(0x5AFE);
    let mut lowered = 0;
    for _ in 0..3_000 {
        let table = random_table(&mut rng);
        let mut input = random_input(&mut rng, &table);
        input.short_lots = 0;
        input.bonus_bps = rng.range(0, 150) as u16;
        let debt = input.debt().unwrap();
        // Before: the position at P_maint, no hedge.
        let value = token_value(
            input.amount,
            input.multiplier,
            input.price_maint,
            input.decimals,
        )
        .unwrap();
        let before = input.base_maint
            + i128::from(credit_of(&table, input.rows, value, 0, Level::Maintenance))
            - i128::try_from(debt).unwrap();
        let hi = u64::try_from(debt)
            .unwrap()
            .min(input.max_repay_for_position());
        let r = rng.below(hi + 1);
        let after_debt = debt_after_repay(input.debt_shares, input.borrow_index, r).unwrap();
        let after = input.maint_margin_after(r, after_debt).unwrap();
        // Every maintenance weight of the tables here is at most 9,900 bps
        // and the bonus at most 150: (1 + b) · w < 1, so health never falls
        // by more than the pool's own rounding (one atom).
        assert!(after + 1 >= before, "r {r}: {after} < {before}");
        // Positive control: weights forged to 100% with a bonus: health falls.
        let mut full = table;
        for row in full.rows.iter_mut() {
            for cell in row.tiers.iter_mut() {
                cell.maintenance = 10_000;
            }
        }
        let mut forged = input;
        forged.table = &full;
        forged.bonus_bps = 500;
        let before = forged.base_maint
            + i128::from(credit_of(&full, input.rows, value, 0, Level::Maintenance))
            - i128::try_from(debt).unwrap();
        // Where one raw token is worth less than a fortieth of the repayment
        // (the seizure's rounding down is then smaller than the 5% bonus).
        let one_token =
            token_value(1, input.multiplier, input.price_maint, input.decimals).unwrap();
        if r > 10_000 && one_token * 40 < r && forged.seized(r).unwrap() <= forged.amount {
            let after = forged.maint_margin_after(r, after_debt).unwrap();
            assert!(
                after < before,
                "a bonus above the haircut lowers health: r {r}"
            );
            lowered += 1;
        }
    }
    assert!(lowered > 100, "{lowered}");
}

#[test]
fn the_trim_is_part_of_the_initial_condition() {
    // A $1,000 position fully hedged (lots of $1), D = $1,000: after a
    // repayment the short exceeds the position and its trim costs 1%.
    let mut table = WeightTable {
        size_thresholds_usd: [100_000_000_000, 1_000_000_000_000],
        ..WeightTable::default()
    };
    for row in table.rows.iter_mut() {
        for cell in row.tiers.iter_mut() {
            *cell = WeightPair {
                initial: 8_000,
                maintenance: 8_500,
            };
        }
        row.hedged = WeightPair {
            initial: 9_500,
            maintenance: 9_800,
        };
    }
    let input = LiquidationInput {
        table: &table,
        rows: RowSet::single(Row::Open),
        decimals: 6,
        multiplier: 1_000_000_000_000,
        price_init: 1_000_000,
        price_maint: 1_000_000,
        amount: 1_000_000_000,
        short_lots: 1_000,
        lot_init: 1_000_000,
        lot_maint: 1_000_000,
        withheld: false,
        cost_bps: 100,
        bonus_bps: 0,
        base_init: 0,
        base_maint: 0,
        debt_shares: 1_000_000_000,
        borrow_index: WAD,
    };
    // f(r) = 0.95 (1000 − r) − 0.01 · r − (1000 − r) = 0.04 r − 50 (in $):
    // the smallest r is $1,250, more than the debt: the cap is the debt.
    let cap = input.cap().unwrap();
    assert_eq!(cap.amount, 1_000_000_000);
    // Without the trim cost the condition would read 0.05 r − 50 ≥ 0:
    // restored at exactly $1,000 by the debt; with it, not restored.
    assert!(!cap.restores);
    let no_cost = LiquidationInput {
        cost_bps: 0,
        ..input
    };
    assert_eq!(
        no_cost.cap(),
        Some(Cap {
            amount: 1_000_000_000,
            restores: true
        })
    );
    assert_eq!(no_cost.init_excess_after(999_999_999), Some(-1));
}
