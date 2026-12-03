//! Unit and property tests of the pure health functions. Every property is
//! checked on random inputs with a positive control that shows the property
//! is not vacuous (the quantity really moves).

use super::*;
use crate::constants::{BPS, MAX_EVENT_WINDOWS};
use crate::sessions::Session;
use crate::state::{
    AssetClass, AssetStatus, PerpLink, TimeWindow, ValuationKind, WeightPair, WeightRow,
    WeightTable,
};
use crate::valuation::{assess_position, flag, ClockInputs};
use phoenix_cpi::{PerpPriceEntry, TicksAtSlot, ASSET_FLAG_AFTER_HOURS};

const SLOT: u64 = 1_000;
const NOW: i64 = 1_796_200_000;
const ORDERBOOK: [u8; 32] = [7; 32];
/// `floor(1.0 * 10^12)`.
const M1: u64 = 1_000_000_000_000;

fn table() -> WeightTable {
    let mut rows = [WeightRow::default(); 5];
    for (r, row) in rows.iter_mut().enumerate() {
        for (t, cell) in row.tiers.iter_mut().enumerate() {
            let initial = 8000 - 1000 * r as u16 - 500 * t as u16;
            *cell = WeightPair {
                initial,
                maintenance: initial + 500,
            };
        }
        row.hedged = WeightPair {
            initial: 9500,
            maintenance: 9800,
        };
    }
    WeightTable {
        size_thresholds_usd: [100_000_000_000, 1_000_000_000_000],
        rows,
    }
}

fn asset() -> Asset {
    Asset {
        pool: Pubkey::default(),
        mint: Pubkey::default(),
        token_program: Pubkey::default(),
        decimals: 8,
        class: AssetClass::Stock,
        issuer_id: 0,
        valuation: ValuationKind::PhoenixIndex {
            perp_asset_index: 39,
        },
        perp: PerpLink {
            perp_asset_index: 39,
            orderbook: Pubkey::new_from_array(ORDERBOOK),
            spline_collection: Pubkey::default(),
        },
        status: AssetStatus::default(),
        cap_raw: 0,
        total_escrowed_raw: 0,
        params_version: 1,
        weights: table(),
        event_windows: [TimeWindow::default(); MAX_EVENT_WINDOWS],
        event_window_count: 0,
        corporate_action: TimeWindow::default(),
        bump: 0,
        last_multiplier: M1,
        corporate_action_until: 0,
        corporate_action_multiplier: 0,
        deviation_limit_bps: 100,
        band_margin_bps: 50,
        corporate_action_threshold_bps: 100,
        hedge: crate::state::HedgeParams::default(),
    }
}

/// A legacy SPL mint with 8 decimals (multiplier 1).
fn mint() -> Vec<u8> {
    let mut data = vec![0u8; 82];
    data[44] = 8;
    data[45] = 1;
    data
}

/// NVDA-like: tick size 10, bld 3 (one tick = $0.01), five fresh oracles.
fn entry(mark: u64, index: u64) -> PerpPriceEntry {
    let mut spot = [TicksAtSlot::default(); 5];
    for (i, p) in spot.iter_mut().enumerate() {
        *p = TicksAtSlot {
            slot: SLOT - i as u64,
            ticks: index,
        };
    }
    PerpPriceEntry {
        index: 39,
        symbol: *b"NVDA\0\0\0\0\0\0\0\0\0\0\0\0",
        mark: TicksAtSlot {
            slot: SLOT,
            ticks: mark,
        },
        spot,
        spot_stale_threshold: 50,
        market_account: Pubkey::new_from_array(ORDERBOOK),
        tick_size: 10,
        asset_id: 39,
        base_lot_decimals: 3,
        asset_flags: 1,
        after_hours_radius_ticks: 0,
        last_known_index_ticks: 0,
        last_index_expiry_timestamp: 0,
        after_hours_radius_bps: 500,
    }
}

fn clock(session: Session) -> ClockInputs {
    ClockInputs::real(
        SLOT,
        NOW,
        Ok(SessionState {
            ts: NOW,
            session,
            next_boundary: NOW + 3_600,
            next_session: session,
            pre: false,
        }),
    )
}

fn assessed(a: &Asset, e: &PerpPriceEntry, session: Session, amount: u64) -> Assessed {
    assess_position(a, &mint(), false, e, &clock(session), amount).unwrap()
}

/// One base lot of the NVDA-like perp is 0.001 share; `lots` shares-worth helper.
fn hedged(
    a: &Asset,
    e: &PerpPriceEntry,
    session: Session,
    amount: u64,
    short: u64,
) -> HedgedPosition {
    // Floor 100%: every hedge earns relief in the borrowing measure too, so
    // the tests written before the floor cap see the same credits.
    hedged_floor(a, e, session, amount, short, BPS)
}

/// As [`hedged`], with the owner's floor `floor_bps`.
fn hedged_floor(
    a: &Asset,
    e: &PerpPriceEntry,
    session: Session,
    amount: u64,
    short: u64,
    floor_bps: u16,
) -> HedgedPosition {
    apply_hedge(
        &assessed(a, e, session, amount),
        a,
        short,
        e.tick_size,
        floor_bps,
    )
    .unwrap()
}

fn rng(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

const SESSIONS: [Session; 4] = [
    Session::Open,
    Session::Extended,
    Session::Night,
    Session::Weekend,
];

#[test]
fn the_hedged_notional_is_the_exact_product() {
    // 1,000 base lots (one share) at 15,300 ticks of 10 quote lots: $153.
    assert_eq!(hedge_notional(1_000, 15_300, 10), Ok(153_000_000));
    assert_eq!(hedge_notional(0, 15_300, 10), Ok(0));
    assert_eq!(
        hedge_notional(u64::MAX, 2, 1),
        Err(VigilError::MathOverflow)
    );
    // On the position: the short is valued at P_init for the initial level
    // and at P_maint for maintenance (mark below the index here).
    let h = hedged(
        &asset(),
        &entry(15_280, 15_300),
        Session::Open,
        100_000_000_000,
        50_000,
    );
    assert_eq!(h.hedged_init, 50_000 * 15_280 * 10);
    assert_eq!(h.hedged_maint, 50_000 * 15_300 * 10);
}

#[test]
fn a_saturated_band_withholds_the_initial_relief_only() {
    let a = asset();
    // Internal regime, mark at the band edge: lki 15,000, band 5% = 750 ticks.
    let mut e = entry(14_250, 15_000);
    e.asset_flags |= ASSET_FLAG_AFTER_HOURS;
    e.last_known_index_ticks = 15_000;
    e.last_index_expiry_timestamp = (NOW + 600) as u64;
    let amount = 100_000_000_000; // 1,000 shares
    let short = 500_000; // 500 shares
    let saturated = hedged(&a, &e, Session::Weekend, amount, short);
    assert_ne!(saturated.value.flags & flag::BAND_SATURATED, 0);
    assert_ne!(saturated.value.flags & flag::HEDGE_WITHHELD, 0);
    assert_eq!(saturated.hedged_init, 0);
    assert_eq!(saturated.hedged_maint, short * 14_250 * 10);
    let unhedged = hedged(&a, &e, Session::Weekend, amount, 0);
    assert_eq!(saturated.value.credit_init, unhedged.value.credit_init);
    assert!(saturated.value.credit_maint > unhedged.value.credit_maint);
    assert_eq!(
        unhedged.value.flags & flag::HEDGE_WITHHELD,
        0,
        "no short, nothing withheld"
    );
    // Positive control: the same short inside the band (mark near the lki) counts at both levels.
    let mut inside = e;
    inside.mark.ticks = 15_000;
    let relieved = hedged(&a, &inside, Session::Weekend, amount, short);
    assert_eq!(relieved.value.flags & flag::BAND_SATURATED, 0);
    assert_eq!(relieved.hedged_init, short * 15_000 * 10);
    assert!(
        relieved.value.credit_init
            > hedged(&a, &inside, Session::Weekend, amount, 0)
                .value
                .credit_init
    );
}

#[test]
fn more_collateral_never_lowers_health() {
    let a = asset();
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    let mut moved = 0;
    for _ in 0..2_000 {
        let session = SESSIONS[(rng(&mut seed) % 4) as usize];
        let index = 1_000 + rng(&mut seed) % 50_000;
        let e = entry(index - rng(&mut seed) % 50, index);
        let small = rng(&mut seed) % 2_000_000_000_000;
        let large = small + rng(&mut seed) % 2_000_000_000_000;
        let short = rng(&mut seed) % 5_000_000;
        let equity = (rng(&mut seed) % 2_000_000_000) as i64 - 1_000_000_000;
        let debt = rng(&mut seed) % 2_000_000_000_000;
        let health = |amount: u64| {
            let mut h = Health::new(equity, debt, false);
            h.add(&hedged(&a, &e, session, amount, short)).unwrap();
            h
        };
        let (s, l) = (health(small), health(large));
        assert!(l.credit_init >= s.credit_init && l.credit_maint >= s.credit_maint);
        assert!(l.initial_excess() >= s.initial_excess());
        assert!(!s.healthy() || l.healthy());
        if l.credit_init > s.credit_init {
            moved += 1;
        }
    }
    assert!(
        moved > 1_200,
        "positive control: more collateral usually adds credit ({moved})"
    );
}

#[test]
fn more_debt_never_raises_health() {
    let mut seed = 0x2545_f491_4f6c_dd1d;
    let mut flipped = 0;
    for _ in 0..5_000 {
        let credit_maint = rng(&mut seed) % 1_000_000_000_000;
        let credit_init = credit_maint - credit_maint % (1 + rng(&mut seed) % 1_000);
        let equity = (rng(&mut seed) % 2_000_000_000) as i64 - 1_000_000_000;
        let d1 = rng(&mut seed) % 1_000_000_000_000;
        let d2 = d1 + rng(&mut seed) % 1_000_000_000;
        let at = |debt: u64| Health {
            credit_init,
            credit_maint,
            equity,
            debt,
            flags: 0,
            ..Health::default()
        };
        let (h1, h2) = (at(d1), at(d2));
        assert!(h2.initial_excess() <= h1.initial_excess());
        assert!(!h2.initial_ok() || h1.initial_ok());
        assert!(!h2.healthy() || h1.healthy());
        if h1.healthy() != h2.healthy() || h1.initial_ok() != h2.initial_ok() {
            flipped += 1;
        }
    }
    // Positive control at the edge: one atom of debt more turns it.
    let edge = Health {
        credit_init: 100,
        credit_maint: 120,
        equity: -20,
        debt: 80,
        flags: 0,
        ..Health::default()
    };
    assert!(edge.initial_ok());
    assert!(!Health { debt: 81, ..edge }.initial_ok());
    assert!(Health { debt: 100, ..edge }.healthy());
    assert!(!Health { debt: 101, ..edge }.healthy());
    let _ = flipped;
}

#[test]
fn a_larger_hedge_never_lowers_credit_when_the_hedged_weight_is_higher() {
    let a = asset();
    // The table's invariant: w_hedged >= every unhedged weight of its row.
    for row in a.weights.rows.iter() {
        for tier in row.tiers.iter() {
            assert!(
                row.hedged.initial >= tier.initial && row.hedged.maintenance >= tier.maintenance
            );
        }
    }
    let mut seed = 0xdead_beef_1234_5678;
    let mut moved = 0;
    for _ in 0..2_000 {
        let session = SESSIONS[(rng(&mut seed) % 4) as usize];
        let index = 1_000 + rng(&mut seed) % 50_000;
        let e = entry(index - rng(&mut seed) % 50, index);
        let amount = rng(&mut seed) % 2_000_000_000_000;
        let s1 = rng(&mut seed) % 20_000_000;
        let s2 = s1 + rng(&mut seed) % 20_000_000;
        let (h1, h2) = (
            hedged(&a, &e, session, amount, s1),
            hedged(&a, &e, session, amount, s2),
        );
        assert!(h2.value.credit_init >= h1.value.credit_init);
        assert!(h2.value.credit_maint >= h1.value.credit_maint);
        // Never above the value.
        assert!(
            h2.value.credit_init <= h2.value.value_init && h2.value.credit_maint <= h2.value.value
        );
        if h2.value.credit_init > h1.value.credit_init {
            moved += 1;
        }
    }
    assert!(
        moved > 800,
        "positive control: a larger hedge usually adds credit ({moved})"
    );
    // A hedge larger than the value is capped at the value.
    let e = entry(15_300, 15_300);
    let full = hedged(&a, &e, Session::Weekend, 100_000_000_000, 1_000_000);
    let double = hedged(&a, &e, Session::Weekend, 100_000_000_000, 2_000_000);
    assert_eq!(full.value.credit_init, double.value.credit_init);
    assert_eq!(
        full.value.credit_init,
        full.value.value_init * u64::from(a.weights.rows[3].hedged.initial) / u64::from(BPS)
    );
}

#[test]
fn the_initial_condition_implies_the_maintenance_one() {
    let a = asset();
    let mut seed = 0x0123_4567_89ab_cdef;
    let mut initial_true = 0;
    let mut only_maint = 0;
    for _ in 0..3_000 {
        let mut h = Health::new(
            (rng(&mut seed) % 4_000_000_000) as i64 - 2_000_000_000,
            rng(&mut seed) % 3_000_000_000_000,
            rng(&mut seed).is_multiple_of(8),
        );
        for _ in 0..(1 + rng(&mut seed) % 4) {
            let session = SESSIONS[(rng(&mut seed) % 4) as usize];
            let index = 1_000 + rng(&mut seed) % 50_000;
            let mut e = entry(index - rng(&mut seed) % 200, index);
            if rng(&mut seed).is_multiple_of(5) {
                // Stale: borrowing frozen for this position.
                e.mark.ticks = 0;
            }
            let amount = rng(&mut seed) % 1_000_000_000_000;
            let short = rng(&mut seed) % 5_000_000;
            h.add(&hedged(&a, &e, session, amount, short)).unwrap();
        }
        assert!(h.credit_init <= h.credit_maint);
        if h.initial_ok() {
            assert!(h.healthy(), "{h:?}");
            initial_true += 1;
        } else if h.healthy() {
            only_maint += 1;
        }
    }
    assert!(
        initial_true > 100 && only_maint > 100,
        "both regions reached: {initial_true} / {only_maint}"
    );
}

#[test]
fn frozen_collateral_can_only_lower_the_initial_credit() {
    let a = asset();
    let mut frozen_asset = a.clone();
    frozen_asset.status.borrowing_frozen = true;
    let e = entry(15_300, 15_300);
    let mut seed = 0xfeed_face_cafe_beef;
    for _ in 0..1_000 {
        let amount = rng(&mut seed) % 1_000_000_000_000;
        let short = rng(&mut seed) % 5_000_000;
        let equity = (rng(&mut seed) % 2_000_000_000) as i64 - 1_000_000_000;
        let debt = rng(&mut seed) % 1_000_000_000_000;
        let live_h = hedged(&a, &e, Session::Open, amount, short);
        let frozen_h = hedged(&frozen_asset, &e, Session::Open, amount, short);
        let (live, frozen) = (live_h.value, frozen_h.value);
        assert_ne!(frozen.flags & flag::BORROWING_FROZEN, 0);
        assert_eq!(live.flags & flag::BORROWING_FROZEN, 0);
        // The position's own credits do not change; health counts them differently.
        assert_eq!(
            (frozen.credit_init, frozen.credit_maint),
            (live.credit_init, live.credit_maint)
        );
        let mut h_live = Health::new(equity, debt, false);
        h_live.add(&live_h).unwrap();
        let mut h_frozen = Health::new(equity, debt, false);
        h_frozen.add(&frozen_h).unwrap();
        let mut h_paused = Health::new(equity, debt, true);
        h_paused.add(&live_h).unwrap();
        for h in [h_frozen, h_paused] {
            assert_eq!(h.credit_init, 0);
            assert_eq!(
                h.credit_maint, h_live.credit_maint,
                "maintenance still counts"
            );
            assert!(h.initial_excess() <= h_live.initial_excess());
            assert_eq!(h.healthy(), h_live.healthy());
            assert_ne!(h.flags & flag::BORROWING_FROZEN, 0);
        }
    }
    // Positive control: a non-zero live credit really is removed.
    let live = hedged(&a, &e, Session::Open, 100_000_000_000, 0).value;
    assert!(live.credit_init > 0);
}

#[test]
fn negative_equity_lowers_health_by_its_size() {
    let base = Health {
        credit_init: 1_000,
        credit_maint: 1_200,
        equity: 0,
        debt: 900,
        flags: 0,
        ..Health::default()
    };
    assert_eq!(base.initial_excess(), 100);
    let under = Health {
        equity: -150,
        ..base
    };
    assert_eq!(under.initial_excess(), -50);
    assert!(!under.initial_ok() && under.healthy());
    // Extremes do not overflow.
    let extreme = Health {
        credit_init: u64::MAX,
        credit_maint: u64::MAX,
        equity: i64::MIN,
        debt: u64::MAX,
        flags: 0,
        ..Health::default()
    };
    assert!(!extreme.initial_ok());
}

#[test]
fn the_session_override_codes() {
    assert_eq!(
        what_if_from_code(0),
        Ok(WhatIf {
            session: Session::Open,
            event: false
        })
    );
    assert_eq!(
        what_if_from_code(3).map(|w| w.session),
        Ok(Session::Weekend)
    );
    assert_eq!(
        what_if_from_code(4),
        Ok(WhatIf {
            session: Session::Night,
            event: true
        })
    );
    for code in [5u8, 9, 255] {
        assert_eq!(
            what_if_from_code(code),
            Err(VigilError::InvalidSessionOverride)
        );
    }
}

#[test]
fn a_weekend_what_if_takes_the_weekend_row_without_a_clock_disagreement() {
    let a = asset();
    // Phoenix external today; ask about the weekend.
    let e = entry(15_300, 15_300);
    let calendar = crate::state::Calendar {
        pool: Pubkey::default(),
        first_day: 0,
        last_day: 0,
        closure_count: 0,
        early_close_count: 0,
        closures: [0; crate::constants::MAX_CALENDAR_CLOSURES],
        early_closes: [0; crate::constants::MAX_CALENDAR_EARLY_CLOSES],
        revision: 0,
        bump: 0,
    };
    let what_if = what_if_from_code(3).unwrap();
    let inputs = clock_inputs(&calendar, SLOT, NOW, Some(what_if));
    let v = assess_position(&a, &mint(), false, &e, &inputs, 100_000_000_000).unwrap();
    assert_eq!(v.flags & flag::TWO_CLOCK_DISAGREEMENT, 0);
    let weekend = assessed(&a, &e, Session::Weekend, 100_000_000_000);
    assert_eq!(
        v.with_hedge(&a, 0, 0).credit_init,
        weekend.with_hedge(&a, 0, 0).credit_init
    );
    // The calendar does not cover NOW: without the override the clock is unavailable.
    let real = clock_inputs(&calendar, SLOT, NOW, None);
    let v = assess_position(&a, &mint(), false, &e, &real, 100_000_000_000).unwrap();
    assert_ne!(v.flags & flag::CLOCK_UNAVAILABLE, 0);
    // The earnings what-if adds the EVENT row: lower than NIGHT alone.
    let event = clock_inputs(&calendar, SLOT, NOW, Some(what_if_from_code(4).unwrap()));
    let v = assess_position(&a, &mint(), false, &e, &event, 100_000_000_000).unwrap();
    let night = assessed(&a, &e, Session::Night, 100_000_000_000);
    assert!(v.with_hedge(&a, 0, 0).credit_init < night.with_hedge(&a, 0, 0).credit_init);
    assert_ne!(v.flags & flag::EVENT_ACTIVE, 0);
}

// ---------------------------------------------------------------------------
// The three measures (rule of 3 Dec): a hedge beyond the owner's floor gives
// no borrowing power.
// ---------------------------------------------------------------------------

/// 500 shares at $100 (OPEN, tier 0: 80% / 85%, hedged 95% / 98%).
fn five_hundred_at_100(short: u64, floor_bps: u16) -> HedgedPosition {
    hedged_floor(
        &asset(),
        &entry(10_000, 10_000),
        Session::Open,
        50_000_000_000,
        short,
        floor_bps,
    )
}

#[test]
fn the_floor_cap_rounds_down_and_never_exceeds_the_value() {
    assert_eq!(floor_cap(15_000_000_000, 5_000), 7_500_000_000);
    assert_eq!(floor_cap(3, 5_000), 1, "1.5 rounds down");
    assert_eq!(floor_cap(9_999, 1), 0, "0.9999 rounds down");
    assert_eq!(floor_cap(12_345, 0), 0);
    assert_eq!(floor_cap(12_345, 10_000), 12_345);
    assert_eq!(
        floor_cap(12_345, u16::MAX),
        12_345,
        "above 100% counts as 100%"
    );
    assert_eq!(floor_cap(u64::MAX, 10_000), u64::MAX, "no overflow");
    assert_eq!(
        floor_cap(u64::MAX, 9_999),
        u64::MAX / 10_000 * 9_999 + (u64::MAX % 10_000) * 9_999 / 10_000
    );
}

#[test]
fn a_hedge_beyond_the_floor_earns_no_borrowing_relief_written_out() {
    // The whole position hedged: 500,000 lots of 0.001 share at $100 = $50,000.
    let full = 500_000;
    let keeper = five_hundred_at_100(full, 0);
    assert_eq!(keeper.value.value_init, 50_000_000_000);
    assert_eq!(keeper.hedged_init, 50_000_000_000);
    // Restoring measure (the position's own credit): 95% of $50,000.
    assert_eq!(keeper.value.credit_init, 47_500_000_000);
    // Borrowing measure with no floor: the unhedged 80%.
    assert_eq!(keeper.credit_borrow, 40_000_000_000);
    assert!(keeper.relief_capped);
    // A 50% floor: 95% of $25,000 plus 80% of $25,000.
    let floor = five_hundred_at_100(full, 5_000);
    assert_eq!(floor.credit_borrow, 23_750_000_000 + 20_000_000_000);
    assert!(floor.relief_capped);
    // Exactly the floor's hedge (250,000 lots): nothing capped, full relief.
    let at_floor = five_hundred_at_100(250_000, 5_000);
    assert_eq!(at_floor.hedged_init, 25_000_000_000);
    assert!(!at_floor.relief_capped);
    assert_eq!(at_floor.credit_borrow, at_floor.value.credit_init);
    assert_eq!(at_floor.credit_borrow, 43_750_000_000);
    // One lot beyond the floor (0.001 share, $0.10): in the borrowing measure
    // it earns 80%, in the restoring one 95% (15,000 micro-USD more).
    let one_more = five_hundred_at_100(250_001, 5_000);
    assert!(one_more.relief_capped);
    assert_eq!(one_more.credit_borrow, 43_750_000_000);
    assert_eq!(one_more.value.credit_init, 43_750_000_000 + 15_000);
    // Maintenance keeps the full relief whatever the floor.
    assert_eq!(keeper.value.credit_maint, floor.value.credit_maint);
    assert_eq!(keeper.value.credit_maint, 49_000_000_000);
    // No hedge: nothing to cap.
    let none = five_hundred_at_100(0, 0);
    assert!(!none.relief_capped);
    assert_eq!(none.credit_borrow, 40_000_000_000);
}

#[test]
fn the_three_measures_on_random_accounts() {
    let a = asset();
    let mut seed = 0x51f1_5eed_0bad_cafe;
    let (mut capped_lower, mut floor_moved, mut equal_cases) = (0, 0, 0);
    for _ in 0..3_000 {
        let equity = (rng(&mut seed) % 2_000_000_000) as i64 - 1_000_000_000;
        let debt = rng(&mut seed) % 3_000_000_000_000;
        let paused = rng(&mut seed).is_multiple_of(10);
        let mut h_lo = Health::new(equity, debt, paused);
        let mut h_hi = Health::new(equity, debt, paused);
        let mut h_full = Health::new(equity, debt, paused);
        let mut any_capped = false;
        let mut any_frozen = paused;
        for _ in 0..(1 + rng(&mut seed) % 4) {
            let session = SESSIONS[(rng(&mut seed) % 4) as usize];
            let index = 1_000 + rng(&mut seed) % 50_000;
            let mut e = entry(index - rng(&mut seed) % 200, index);
            if rng(&mut seed).is_multiple_of(6) {
                e.mark.ticks = 0; // stale: frozen
            }
            let amount = rng(&mut seed) % 1_000_000_000_000;
            let short = rng(&mut seed) % 5_000_000;
            let f_lo = (rng(&mut seed) % 10_001) as u16;
            let f_hi = f_lo + (rng(&mut seed) % (10_001 - u64::from(f_lo))) as u16;
            let lo = hedged_floor(&a, &e, session, amount, short, f_lo);
            let hi = hedged_floor(&a, &e, session, amount, short, f_hi);
            let full = hedged_floor(&a, &e, session, amount, short, BPS);
            // Per position: maintenance and the restoring credit do not see the floor.
            assert_eq!(lo.value, full.value);
            assert_eq!(hi.value, full.value);
            // Borrowing credit: at most the restoring one, non-decreasing in the floor.
            assert!(lo.credit_borrow <= hi.credit_borrow);
            assert!(hi.credit_borrow <= full.value.credit_init);
            assert_eq!(full.credit_borrow, full.value.credit_init);
            // Equal exactly when nothing was capped.
            if !lo.relief_capped {
                assert_eq!(lo.credit_borrow, lo.value.credit_init);
            }
            assert_eq!(
                lo.relief_capped,
                lo.hedged_init > floor_cap(lo.value.value_init, f_lo)
            );
            if lo.credit_borrow < hi.credit_borrow {
                floor_moved += 1;
            }
            any_capped |= lo.relief_capped;
            any_frozen |= lo.value.flags & flag::BORROWING_FROZEN != 0;
            h_lo.add(&lo).unwrap();
            h_hi.add(&hi).unwrap();
            h_full.add(&full).unwrap();
        }
        // Account level: maintenance and the restoring measure are the same
        // whatever the floors; the borrowing measure never exceeds the
        // restoring one and is non-decreasing in the floors.
        assert_eq!(h_lo.credit_maint, h_full.credit_maint);
        assert_eq!(h_lo.credit_init_all, h_full.credit_init_all);
        assert_eq!(h_lo.healthy(), h_full.healthy());
        assert_eq!(h_lo.hedge_excess(), h_full.hedge_excess());
        assert!(h_lo.credit_init <= h_hi.credit_init);
        assert!(h_hi.credit_init <= h_full.credit_init);
        assert!(h_full.credit_init <= h_full.credit_init_all);
        assert!(h_lo.initial_excess() <= h_lo.hedge_excess());
        assert!(!h_lo.initial_ok() || h_hi.initial_ok());
        assert_eq!(h_lo.relief_capped, any_capped);
        // Equal to the restoring measure when no position is hedged beyond
        // its floor and none is frozen (frozen collateral counts there).
        if !any_capped && !any_frozen {
            assert_eq!(h_lo.credit_init, h_lo.credit_init_all);
            equal_cases += 1;
        }
        if any_capped && !any_frozen && h_lo.credit_init < h_lo.credit_init_all {
            capped_lower += 1;
        }
    }
    // Positive controls: the cap really lowers the borrowing measure, the
    // floor really moves it, and the equality case is reached.
    assert!(
        capped_lower > 300,
        "capped below the restoring measure: {capped_lower}"
    );
    assert!(
        floor_moved > 300,
        "the floor moved the borrowing credit: {floor_moved}"
    );
    assert!(equal_cases > 50, "equality reached: {equal_cases}");
}

#[test]
fn a_keepers_hedge_gives_no_borrowing_power_and_the_floor_gives_its_own() {
    let a = asset();
    let mut seed = 0x0dd5_eed5_1234_9876;
    let mut relief = 0;
    for _ in 0..2_000 {
        let session = SESSIONS[(rng(&mut seed) % 4) as usize];
        let index = 1_000 + rng(&mut seed) % 50_000;
        let e = entry(index - rng(&mut seed) % 50, index);
        let amount = rng(&mut seed) % 1_000_000_000_000;
        let short = rng(&mut seed) % 5_000_000;
        let unhedged = hedged_floor(&a, &e, session, amount, 0, 0);
        let keeper = hedged_floor(&a, &e, session, amount, short, 0);
        // No floor: the borrowing credit is the unhedged one, whatever the hedge.
        assert_eq!(keeper.credit_borrow, unhedged.value.credit_init);
        assert_eq!(keeper.relief_capped, keeper.hedged_init > 0);
        // A floor: at most the relief of a hedge exactly at the floor.
        let floor = (rng(&mut seed) % 10_001) as u16;
        let with_floor = hedged_floor(&a, &e, session, amount, short, floor);
        let cap = floor_cap(unhedged.value.value_init, floor);
        let s = assessed(&a, &e, session, amount);
        assert_eq!(
            with_floor.credit_borrow,
            credit_of(
                &a.weights,
                s.rows,
                s.value_init,
                with_floor.hedged_init.min(cap),
                Level::Initial
            )
        );
        assert!(with_floor.credit_borrow >= keeper.credit_borrow);
        assert!(with_floor.credit_borrow <= with_floor.value.credit_init);
        if keeper.value.credit_init > unhedged.value.credit_init {
            relief += 1;
        }
    }
    assert!(
        relief > 800,
        "positive control: the hedge does relieve the restoring credit ({relief})"
    );
}

#[test]
fn a_withheld_hedge_is_not_reported_as_capped() {
    let a = asset();
    let mut e = entry(14_250, 15_000);
    e.asset_flags |= ASSET_FLAG_AFTER_HOURS;
    e.last_known_index_ticks = 15_000;
    e.last_index_expiry_timestamp = (NOW + 600) as u64;
    let h = hedged_floor(&a, &e, Session::Weekend, 100_000_000_000, 500_000, 0);
    assert_ne!(h.value.flags & flag::HEDGE_WITHHELD, 0);
    assert_eq!(h.hedged_init, 0);
    assert!(!h.relief_capped);
    assert_eq!(h.credit_borrow, h.value.credit_init);
    // Positive control: inside the band the same hedge is capped with no floor.
    let mut inside = e;
    inside.mark.ticks = 15_000;
    assert!(hedged_floor(&a, &inside, Session::Weekend, 100_000_000_000, 500_000, 0).relief_capped);
}
