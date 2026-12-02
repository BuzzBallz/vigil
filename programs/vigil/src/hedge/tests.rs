//! Unit and property tests of the hedging rules. Every property is checked
//! on random inputs against a brute-force reference, with a positive control
//! that shows the property is not vacuous.

use super::*;
use crate::registry::validate_weight_table;
use crate::state::WeightRow;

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

fn all_rows() -> RowSet {
    Row::ALL
        .iter()
        .fold(RowSet::default(), |set, row| set.with(*row))
}

/// A valid random table. With `monotone`, every hedged weight beats every
/// row's tier-0 weight by at least `gap` bps, so hedging a dollar always
/// gains more initial credit than `gap` bps of cost (the module doc's
/// condition for a globally minimal answer).
fn random_table(rng: &mut Rng, monotone: bool, gap: u16) -> WeightTable {
    let t0 = rng.range(1_000_000, 50_000_000_000);
    let t1 = t0 + rng.range(1, 100_000_000_000);
    let mut rows = [WeightRow::default(); 5];
    let mut top = 0u16;
    for row in rows.iter_mut() {
        let mut cap = rng.range(2_000, 9_000) as u16;
        let mut cap_m = 10_000u16;
        for cell in row.tiers.iter_mut() {
            let initial = rng.range(u64::from(cap) / 2, u64::from(cap)) as u16;
            let top_m = (u64::from(initial) + 800).min(u64::from(cap_m));
            let maintenance = rng.range(u64::from(initial), top_m) as u16;
            *cell = WeightPair {
                initial,
                maintenance,
            };
            cap = initial;
            cap_m = maintenance;
        }
        top = top.max(row.tiers[0].initial).max(row.tiers[0].maintenance);
    }
    for row in rows.iter_mut() {
        let floor = if monotone {
            top.saturating_add(gap)
        } else {
            row.tiers[0].initial.max(row.tiers[0].maintenance)
        };
        let initial = rng.range(u64::from(floor), 10_000).max(u64::from(floor)) as u16;
        let maintenance = rng
            .range(u64::from(initial), 10_000)
            .max(u64::from(initial)) as u16;
        row.hedged = WeightPair {
            initial: initial.min(10_000),
            maintenance: maintenance.min(10_000),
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

/// A random input whose `Lmax` stays small enough to brute-force.
fn random_input<'a>(rng: &mut Rng, table: &'a WeightTable, cost: u32) -> TargetInput<'a> {
    let lot_value = rng.range(1, 5_000_000);
    let max_lots = rng.range(0, 1_500);
    let value = max_lots * lot_value + rng.below(lot_value);
    let base = i128::from(rng.below(2 * value.max(1))) - i128::from(value) * 2;
    TargetInput {
        table,
        rows: random_rows(rng),
        value,
        lot_value,
        withheld: false,
        base,
        current_lots: rng.below(max_lots + 3),
        floor_bps: if rng.below(3) == 0 {
            rng.below(10_001) as u16
        } else {
            0
        },
        cost_bps: cost,
    }
}

/// The module doc's target, by trying every lot count.
fn brute_force(input: &TargetInput) -> (u64, bool) {
    let q = input.lot_value;
    let max = input.value / q;
    let l0 = input.current_lots;
    let f = |l: u64| input.surplus(l);
    if f(l0) < 0 {
        match (l0 + 1..=max).find(|&l| f(l) >= 0) {
            Some(l) if l0 < max => (l, false),
            _ => (max, true),
        }
    } else {
        let buffer = i128::from(trade_cost(l0, q, input.cost_bps));
        if f(l0) < buffer {
            (l0, false)
        } else {
            ((0..=l0).find(|&l| f(l) >= buffer).unwrap_or(l0), false)
        }
    }
}

#[test]
fn the_target_is_the_smallest_hedge_that_satisfies_the_condition() {
    let mut rng = Rng(11);
    let (mut grown, mut shrunk, mut full, mut floors) = (0, 0, 0, 0);
    for case in 0..3_000 {
        let cost = rng.range(0, 300) as u32;
        let table = random_table(&mut rng, true, cost as u16 + 1);
        let input = random_input(&mut rng, &table, cost);
        let t = hedge_target(&input);
        let (need, full_flag) = brute_force(&input);
        assert_eq!(
            (t.need_lots, t.full_not_enough),
            (need, full_flag),
            "case {case}: {input:?}"
        );
        let floor = floor_lots(input.value, input.floor_bps, input.lot_value).min(t.max_lots);
        assert_eq!(t.floor_lots, floor, "case {case}");
        assert_eq!(t.lots, need.max(floor).min(t.max_lots), "case {case}");
        let l0 = input.current_lots;
        if need > l0 && !full_flag {
            grown += 1;
            // Satisfied, and one lot less fails it.
            assert!(input.surplus(need) >= 0, "case {case}");
            assert!(input.surplus(need - 1) < 0, "case {case}");
        }
        if need < l0 && !full_flag {
            shrunk += 1;
            let buffer = i128::from(trade_cost(l0, input.lot_value, cost));
            assert!(input.surplus(need) >= buffer, "case {case}");
            if need > 0 {
                assert!(input.surplus(need - 1) < buffer, "case {case}");
            }
        }
        full += usize::from(full_flag);
        floors += usize::from(floor > need);
    }
    // Positive controls: every branch is exercised many times.
    assert!(
        grown > 300 && shrunk > 100 && full > 100 && floors > 50,
        "{grown} {shrunk} {full} {floors}"
    );
}

#[test]
fn one_lot_less_fails_whatever_the_table() {
    // Tables that do not satisfy the monotone condition: the binary search's
    // invariant still gives a feasible answer whose predecessor is not.
    let mut rng = Rng(12);
    let mut checked = 0;
    for case in 0..3_000 {
        let cost = rng.range(0, 2_000) as u32;
        let table = random_table(&mut rng, false, 0);
        let input = random_input(&mut rng, &table, cost);
        let t = hedge_target(&input);
        let l0 = input.current_lots;
        if t.need_lots > l0 && !t.full_not_enough {
            checked += 1;
            assert!(input.surplus(t.need_lots) >= 0, "case {case}");
            assert!(input.surplus(t.need_lots - 1) < 0, "case {case}");
        }
        assert!(t.lots <= t.max_lots, "case {case}");
    }
    assert!(checked > 100, "{checked}");
}

#[test]
fn the_target_is_monotone_in_debt() {
    let mut rng = Rng(13);
    let mut strictly = 0;
    for case in 0..2_000 {
        let cost = rng.range(0, 200) as u32;
        let table = random_table(&mut rng, true, cost as u16 + 1);
        let input = random_input(&mut rng, &table, cost);
        let mut previous = hedge_target(&input).lots;
        let step = rng.range(1, input.value.max(1));
        for k in 1..20i128 {
            let more_debt = TargetInput {
                base: input.base - k * i128::from(step),
                ..input
            };
            let lots = hedge_target(&more_debt).lots;
            assert!(
                lots >= previous,
                "case {case}, step {k}: {previous} -> {lots}"
            );
            strictly += usize::from(lots > previous);
            previous = lots;
        }
    }
    assert!(
        strictly > 1_000,
        "positive control: more debt does ask more hedge ({strictly})"
    );
}

#[test]
fn zero_when_healthy_with_no_floor_full_when_even_full_is_not_enough() {
    let mut rng = Rng(14);
    for case in 0..1_000 {
        let table = random_table(&mut rng, true, 51);
        let mut input = random_input(&mut rng, &table, 50);
        input.floor_bps = 0;
        input.current_lots = 0;
        // Healthy without a hedge: nothing to hedge.
        input.base = i128::from(input.value);
        let t = hedge_target(&input);
        assert_eq!((t.lots, t.full_not_enough), (0, false), "case {case}");
        // So far below that even the whole position does not suffice.
        input.base = -2 * i128::from(input.value) - 1;
        let t = hedge_target(&input);
        assert_eq!(
            (t.lots, t.full_not_enough),
            (t.max_lots, true),
            "case {case}"
        );
        // Positive control: one micro-USD short without a hedge, a partial
        // hedge that is not flagged.
        if t.max_lots >= 10 {
            let base_credit = i128::from(credit_of(
                &table,
                input.rows,
                input.value,
                0,
                Level::Initial,
            ));
            input.base = -base_credit - 1;
            let t = hedge_target(&input);
            assert!(
                !t.full_not_enough && t.lots > 0 && t.lots < t.max_lots,
                "case {case}: {t:?}"
            );
        }
    }
}

#[test]
fn the_floor_rounds_up_and_is_capped_at_the_position() {
    // $15,000 at $1.50 a lot: 10% is exactly 1,000 lots, a hair more is 1,001.
    assert_eq!(floor_lots(15_000_000_000, 1_000, 1_500_000), 1_000);
    assert_eq!(floor_lots(15_000_000_001, 1_000, 1_500_000), 1_001);
    assert_eq!(floor_lots(15_000_000_000, 0, 1_500_000), 0);
    assert_eq!(floor_lots(15_000_000_000, 1_000, 0), 0);
    let table = random_table(&mut Rng(15), true, 1);
    let input = TargetInput {
        table: &table,
        rows: all_rows(),
        value: 15_000_000_001,
        lot_value: 1_500_000,
        withheld: false,
        base: i128::from(u64::MAX),
        current_lots: 0,
        floor_bps: 10_000,
        cost_bps: 0,
    };
    let t = hedge_target(&input);
    // ceil would ask 10,001 lots: capped at the 10,000 the position is worth.
    assert_eq!(
        (t.need_lots, t.floor_lots, t.max_lots, t.lots),
        (0, 10_000, 10_000, 10_000)
    );
}

#[test]
fn withheld_relief_makes_the_hedge_worthless_to_the_initial_level() {
    let table = random_table(&mut Rng(16), true, 1);
    let mut input = TargetInput {
        table: &table,
        rows: all_rows(),
        value: 15_000_000_000,
        lot_value: 1_500_000,
        withheld: false,
        base: -1,
        current_lots: 0,
        floor_bps: 0,
        cost_bps: 0,
    };
    input.base = -i128::from(credit_of(
        &table,
        input.rows,
        input.value,
        0,
        Level::Initial,
    )) - 1;
    let open = hedge_target(&input);
    assert!(
        !open.full_not_enough && open.lots > 0,
        "positive control: {open:?}"
    );
    input.withheld = true;
    let banded = hedge_target(&input);
    assert!(banded.full_not_enough && banded.lots == banded.max_lots);
}

#[test]
fn no_flapping_after_a_grow_whose_cost_was_below_the_allowance() {
    let mut rng = Rng(17);
    let mut grows = 0;
    for case in 0..3_000 {
        let cost = rng.range(1, 300) as u32;
        let table = random_table(&mut rng, true, cost as u16 + 1);
        let mut input = random_input(&mut rng, &table, cost);
        input.floor_bps = 0;
        let t = hedge_target(&input);
        let l0 = input.current_lots;
        if t.lots <= l0 + 1 || t.full_not_enough {
            continue;
        }
        grows += 1;
        // The grow happened; the real cost was any fraction of the allowance.
        let allowance = trade_cost(t.lots - l0, input.lot_value, cost);
        let real = rng.below(allowance + 1);
        let next = TargetInput {
            base: input.base - i128::from(real),
            current_lots: t.lots,
            ..input
        };
        let again = hedge_target(&next);
        let action = size_action(&again, t.lots, true, false).unwrap();
        assert_eq!(action, SizeAction::Keep, "case {case}: {again:?}");
    }
    assert!(grows > 300, "{grows}");
}

fn target(lots: u64, floor_lots: u64) -> Target {
    Target {
        lots,
        need_lots: lots,
        floor_lots,
        max_lots: 10_000,
        full_not_enough: false,
    }
}

#[test]
fn growing_needs_a_maintenance_breach_or_the_floor_and_a_reliable_price() {
    use SizeAction::*;
    // Unhealthy: grow.
    assert_eq!(
        size_action(&target(100, 0), 10, false, false),
        Ok(Grow(100))
    );
    // Healthy and the floor met: no growth (the initial gap alone does not grow it).
    assert_eq!(size_action(&target(100, 0), 10, true, false), Ok(Keep));
    // Healthy but below the floor: grow.
    assert_eq!(
        size_action(&target(100, 50), 10, true, false),
        Ok(Grow(100))
    );
    assert_eq!(size_action(&target(100, 10), 10, true, false), Ok(Keep));
    // Stale price or saturated band: no new hedge.
    assert_eq!(
        size_action(&target(100, 0), 10, false, true),
        Err(VigilError::HedgePriceUnreliable)
    );
    // Within one lot: nothing moves.
    assert_eq!(size_action(&target(11, 0), 10, false, false), Ok(Keep));
    assert_eq!(size_action(&target(9, 0), 10, false, false), Ok(Keep));
    assert_eq!(size_action(&target(10, 0), 10, false, false), Ok(Keep));
    // Shrinks are allowed on any price (the instruction checks the after-state).
    assert_eq!(size_action(&target(5, 0), 10, true, true), Ok(Shrink(5)));
    assert_eq!(size_action(&target(5, 0), 10, false, false), Ok(Shrink(5)));
    // A last lot is closed (target 0 is never "within one lot").
    assert_eq!(size_action(&target(0, 0), 1, true, false), Ok(Shrink(0)));
    assert_eq!(size_action(&target(2, 0), 0, false, false), Ok(Grow(2)));
}

#[test]
fn margin_is_topped_up_below_maintenance_and_returned_above_the_band() {
    use MarginMove::*;
    let m = WeightPair {
        initial: 2_000,
        maintenance: 1_500,
    };
    // 1,000 lots of $10: $10,000 notional; initial $2,000, maintenance $1,500, band $500.
    let n = 10_000_000;
    assert_eq!(required_margin(1_000, n, 2_000), 2_000_000_000);
    assert_eq!(
        margin_move(1_000, n, m, 1_499_999_999, u64::MAX),
        Add(500_000_001)
    );
    assert_eq!(margin_move(1_000, n, m, 1_500_000_000, u64::MAX), Keep);
    assert_eq!(margin_move(1_000, n, m, 2_500_000_000, u64::MAX), Keep);
    assert_eq!(
        margin_move(1_000, n, m, 2_500_000_001, u64::MAX),
        Return(500_000_001)
    );
    // Phoenix's withdrawable caps the return; under the minimum nothing moves.
    assert_eq!(
        margin_move(1_000, n, m, 3_000_000_000, 7_000_000),
        Return(7_000_000)
    );
    assert_eq!(margin_move(1_000, n, m, 3_000_000_000, 999_999), Keep);
    // Negative equity: brought back to the initial margin.
    assert_eq!(margin_move(1_000, n, m, -5, u64::MAX), Add(2_000_000_005));
    // Flat: everything Phoenix lets go, from the minimum up.
    assert_eq!(margin_move(0, n, m, 1_234_567, u64::MAX), Return(1_234_567));
    assert_eq!(margin_move(0, n, m, 999_999, u64::MAX), Keep);
    assert_eq!(margin_move(0, n, m, -3, u64::MAX), Keep);
    // A narrow band is widened to the minimum return.
    let narrow = WeightPair {
        initial: 1_000,
        maintenance: 1_000,
    };
    // Required 100,000, band widened to 1,000,000: up to 1,100,000 nothing moves.
    assert_eq!(margin_move(1, 1_000_000, narrow, 1_100_000, u64::MAX), Keep);
    assert_eq!(
        margin_move(1, 1_000_000, narrow, 1_100_001, u64::MAX),
        Return(1_000_001)
    );
}

#[test]
fn a_release_to_zero_returns_everything_phoenix_lets_go_with_no_minimum() {
    use MarginMove::*;
    // The dust a 5-lot hedge left on LiteSVM: below the band's minimum...
    assert_eq!(
        margin_move(0, 1_500_000, WeightPair::default(), 681_249, u64::MAX),
        Keep
    );
    // ...returned whole by a release, to the atom.
    assert_eq!(release_all(681_249, u64::MAX), Return(681_249));
    assert_eq!(release_all(1, 1), Return(1));
    // Capped by what Phoenix lets go; nothing to return is nothing.
    assert_eq!(release_all(681_249, 500_000), Return(500_000));
    assert_eq!(release_all(681_249, 0), Keep);
    assert_eq!(release_all(0, 7), Keep);
    assert_eq!(release_all(-3, u64::MAX), Keep);
    // The other positions' initial margin is taken off first.
    assert_eq!(own_equity(1_000, 400), 600);
    assert_eq!(own_equity(100, 400), -300);
    assert_eq!(own_equity(i64::MIN, u64::MAX), i64::MIN);
    assert_eq!(own_equity(5, 0), 5);
}

#[test]
fn margin_sizes_round_for_the_pool() {
    let mut rng = Rng(18);
    for _ in 0..5_000 {
        let lot_notional = rng.range(1, 10_000_000_000);
        let bps = rng.range(1, u64::from(MAX_HEDGE_MARGIN_BPS)) as u16;
        let margin = i128::from(rng.below(1_000_000_000_000));
        let lots = lots_supported(margin, lot_notional, bps);
        // The size the margin supports: it fits, one more lot does not.
        assert!(i128::from(required_margin(lots, lot_notional, bps)) <= margin);
        assert!(i128::from(required_margin(lots + 1, lot_notional, bps)) > margin);
        // Required margin rounds up: never below the exact product.
        let lots = rng.below(1_000_000);
        let exact = u128::from(lots) * u128::from(lot_notional) * u128::from(bps);
        let m = u128::from(required_margin(lots, lot_notional, bps));
        assert!(m * 10_000 >= exact && (m * 10_000 < exact + 10_000));
    }
    assert_eq!(lots_supported(0, 5, 5), 0);
    assert_eq!(lots_supported(-1, 5, 5), 0);
}

#[test]
fn the_limit_never_exceeds_the_slippage_cap() {
    let mut rng = Rng(19);
    for _ in 0..20_000 {
        let reference = rng.range(1, 1_000_000_000);
        let s = rng.range(0, u64::from(MAX_HEDGE_SLIPPAGE_BPS)) as u16;
        let r = u128::from(reference);
        let s128 = u128::from(s);
        // Sell: limit ≥ ref·(1 − s), the smallest such tick.
        let sell = u128::from(limit_ticks(reference, s, true));
        assert!(sell * 10_000 >= r * (10_000 - s128));
        assert!((sell - 1) * 10_000 < r * (10_000 - s128) || sell == 0);
        // Buy: limit ≤ ref·(1 + s), the largest such tick.
        let buy = u128::from(limit_ticks(reference, s, false));
        assert!(buy * 10_000 <= r * (10_000 + s128));
        assert!((buy + 1) * 10_000 > r * (10_000 + s128));
    }
    assert_eq!(limit_ticks(150_000, 100, true), 148_500);
    assert_eq!(limit_ticks(150_000, 100, false), 151_500);
    assert_eq!(limit_ticks(150_001, 100, true), 148_501); // 148,500.99 rounds up
    assert_eq!(limit_ticks(150_001, 100, false), 151_501); // 151,501.01 rounds down
}

#[test]
fn hedge_parameters_are_bounded_on_write() {
    let cell = |initial, maintenance| WeightPair {
        initial,
        maintenance,
    };
    let good = HedgeParams {
        margin_bps: [cell(982, 694); 5],
        max_slippage_bps: 100,
        rebalance_fee_bps: 5,
        liq_bonus_bps: 164,
    };
    assert_eq!(validate_hedge_params(&good), Ok(()));
    assert_eq!(
        validate_hedge_params(&HedgeParams::default()),
        Ok(()),
        "unset"
    );
    assert!(!hedge_configured(&HedgeParams::default()) && hedge_configured(&good));
    let bad = |f: &dyn Fn(&mut HedgeParams)| {
        let mut p = good;
        f(&mut p);
        validate_hedge_params(&p)
    };
    let refused = Err(VigilError::InvalidHedgeParams);
    assert_eq!(bad(&|p| p.margin_bps[4] = cell(14_400, 9_645)), Ok(()));
    assert_eq!(bad(&|p| p.margin_bps[4] = cell(50_000, 50_000)), Ok(()));
    assert_eq!(bad(&|p| p.margin_bps[4] = cell(50_001, 1)), refused);
    assert_eq!(bad(&|p| p.margin_bps[2] = cell(600, 601)), refused);
    assert_eq!(
        bad(&|p| p.margin_bps[3] = cell(0, 0)),
        refused,
        "partly unset"
    );
    assert_eq!(bad(&|p| p.margin_bps[3] = cell(5, 0)), refused);
    assert_eq!(bad(&|p| p.max_slippage_bps = 2_000), Ok(()));
    assert_eq!(bad(&|p| p.max_slippage_bps = 2_001), refused);
    assert_eq!(bad(&|p| p.rebalance_fee_bps = 100), Ok(()));
    assert_eq!(bad(&|p| p.rebalance_fee_bps = 101), refused);
    assert_eq!(bad(&|p| p.liq_bonus_bps = 2_000), Ok(()));
    assert_eq!(bad(&|p| p.liq_bonus_bps = 2_001), refused);
    // The margin of a set of rows is the largest of theirs.
    let mut p = good;
    p.margin_bps[3] = cell(1_829, 1_352);
    let open_weekend = RowSet::single(Row::Open).with(Row::Weekend);
    assert_eq!(margin_for_rows(&p, open_weekend), cell(1_829, 1_352));
    assert_eq!(
        margin_for_rows(&p, RowSet::single(Row::Open)),
        cell(982, 694)
    );
    assert_eq!(margin_for_rows(&p, RowSet::default()), cell(0, 0));
}

#[test]
fn an_exact_tie_satisfies_the_condition() {
    // Every row: 50% unhedged, 100% hedged; a lot is worth 10,000 micro-USD.
    // credit(L) = V / 2 + L · 5,000, so with base = −(V/2 + 40 · 5,000) the
    // condition holds with equality at 40 lots and fails at 39.
    let flat = WeightPair {
        initial: 5_000,
        maintenance: 5_000,
    };
    let row = WeightRow {
        tiers: [flat; 3],
        hedged: WeightPair {
            initial: 10_000,
            maintenance: 10_000,
        },
    };
    let table = WeightTable {
        size_thresholds_usd: [u64::MAX - 1, u64::MAX],
        rows: [row; 5],
    };
    validate_weight_table(&table).unwrap();
    let value = 1_000_000;
    let input = TargetInput {
        table: &table,
        rows: all_rows(),
        value,
        lot_value: 10_000,
        withheld: false,
        base: -(i128::from(value) / 2 + 40 * 5_000),
        current_lots: 0,
        floor_bps: 0,
        cost_bps: 0,
    };
    assert_eq!(input.surplus(40), 0);
    assert!(input.surplus(39) < 0);
    assert_eq!(hedge_target(&input).lots, 40);
}
