//! The rule of 3 Dec on LiteSVM: **a hedge that the program placed to
//! protect an account must not give that account new borrowing power.**
//!
//! Three measures (`programs/vigil/src/health.rs`): maintenance and the
//! restoring measure keep full hedge relief; the borrowing measure caps,
//! per position, the hedged notional earning the hedged weight at the
//! owner's floor (`floor_bps · V_init / 10,000`). `borrow`,
//! `withdraw_from_trade`, `withdraw_collateral` with debt and
//! `restore_delegate` are judged on the borrowing measure; `view_health`
//! reports it (status bit 3 and each position's byte 114 bit 0: relief
//! capped).
//!
//! The desk of `vigil_tests::desk`: 100 TSLAx (multiplier 1.0) on the
//! fixture's SOL perp at $150 ($15,000; a lot is 0.01 SOL, $1.50), the desk's
//! weight table (tier 0 initial: `OPEN` 80%, `EXTENDED` 70%, `NIGHT` 60%,
//! `WEEKEND` 50%, `EVENT` 40%; hedged 95% / 98%), hedge parameters (margin
//! 15% / 10% on weekdays, 30% / 25% on `EVENT`; slippage cap 1%, fee 0),
//! Phoenix's deposit cooldown at mainnet's 0. Every refusal sits next to a
//! positive control; every figure is written out here, not read back.

use anchor_lang::{AnchorDeserialize, Discriminator};
use litesvm::types::TransactionMetadata;
use solana_instruction::Instruction;
use vigil::error::VigilError;
use vigil::events::HedgeRebalanced;
use vigil::state::TimeWindow;
use vigil::valuation::flag;
use vigil::RepaySource;
use vigil_tests::client::{self, error_code};
use vigil_tests::desk::{Desk, HealthView, SEEDS, USDC};
use vigil_tests::harness::assert_custom_error;
use vigil_tests::mints::{base64_decode, MintFixture};

/// One TSLAx (8 decimals).
const TSLA: u64 = 100_000_000;
/// One lot of SOL at $150, micro-USD.
const LOT: u64 = 1_500_000;
/// $15,000: 100 TSLAx at $150.
const VALUE: u64 = 15_000 * USDC;
/// Hedged initial weight, bps.
const W_HEDGED: u64 = 9_500;
/// Tier-0 initial weights, bps: `OPEN` and `EVENT`.
const W_OPEN: u64 = 8_000;
const W_EVENT: u64 = 4_000;
/// Worst trading cost the target counts: slippage cap 100 bps + fee 0 +
/// Phoenix taker allowance 10 bps.
const COST_BPS: u64 = 110;

/// Initial credit of `VALUE` with `hedged` micro-USD earning the hedged
/// weight and the rest `w` (tier 0), each part floored (the health condition).
fn credit(hedged: u64, w: u64) -> u64 {
    let h = hedged.min(VALUE);
    h * W_HEDGED / 10_000 + (VALUE - h) * w / 10_000
}

/// `cost(n) = ceil(n · q · 110 / 10,000)` (`hedge::trade_cost`).
fn cost(lots: u64) -> u64 {
    (lots * LOT * COST_BPS).div_ceil(10_000)
}

fn event(meta: &TransactionMetadata) -> HedgeRebalanced {
    meta.logs
        .iter()
        .filter_map(|line| line.strip_prefix("Program data: "))
        .map(base64_decode)
        .find(|bytes| bytes.starts_with(HedgeRebalanced::DISCRIMINATOR))
        .map(|bytes| HedgeRebalanced::deserialize(&mut &bytes[8..]).expect("event layout"))
        .expect("a HedgeRebalanced event")
}

trait Ops {
    fn refuse(&mut self, label: &str, ix: Instruction, signer: &str, code: VigilError);
    fn rebalance(&mut self, mint: &MintFixture) -> HedgeRebalanced;
    fn withdraw_collateral_ix(&self, mint: &MintFixture, amount: u64) -> Instruction;
    /// `borrow`, `withdraw_from_trade` and `withdraw_collateral` of one
    /// atom (one raw unit) each refused with 6089, nothing booked.
    fn refuse_risk(&mut self, mint: &MintFixture, why: &str);
}

impl Ops for Desk {
    fn refuse(&mut self, label: &str, ix: Instruction, signer: &str, code: VigilError) {
        let failed = self.world.send_err(label, vec![ix], signer);
        assert_custom_error(label, &failed, 0, error_code(code));
    }

    fn rebalance(&mut self, mint: &MintFixture) -> HedgeRebalanced {
        let ix = self.rebalance_ix(&mint.address);
        let meta = self
            .world
            .send_ok("rebalance_hedge", vec![ix], SEEDS.keeper);
        self.freshen_oracles();
        event(&meta)
    }

    fn withdraw_collateral_ix(&self, mint: &MintFixture, amount: u64) -> Instruction {
        client::withdraw_collateral_with_health(
            &self.world,
            &self.user,
            &mint.address,
            &mint.owner,
            &self.user_token(mint),
            amount,
            &self.held,
        )
    }

    fn refuse_risk(&mut self, mint: &MintFixture, why: &str) {
        let before = self.snapshot(&[
            self.keys.margin_account,
            self.pool.pool,
            self.pool.usdc_vault,
            self.user_usdc,
        ]);
        let ix = self.borrow_ix(1);
        self.refuse(
            &format!("borrow one atom: {why}"),
            ix,
            SEEDS.user,
            VigilError::InitialHealthViolated,
        );
        let ix = self.withdraw_from_trade_ix(1);
        self.refuse(
            &format!("withdraw_from_trade one atom: {why}"),
            ix,
            SEEDS.user,
            VigilError::InitialHealthViolated,
        );
        let ix = self.withdraw_collateral_ix(mint, 1);
        self.refuse(
            &format!("withdraw_collateral one raw unit: {why}"),
            ix,
            SEEDS.user,
            VigilError::InitialHealthViolated,
        );
        let after = self.snapshot(&[
            self.keys.margin_account,
            self.pool.pool,
            self.pool.usdc_vault,
            self.user_usdc,
        ]);
        assert_eq!(before, after, "nothing moved: {why}");
    }
}

/// 100 TSLAx deposited; Phoenix's deposit cooldown 0.
fn desk() -> (Desk, MintFixture) {
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * TSLA);
    (d, tsla)
}

/// The restoring measure's excess, written out: `credit(H, w) + E − D`.
fn restoring_excess(v: &HealthView, w: u64) -> i64 {
    credit(v.positions[0].hedged_init, w) as i64 + v.equity - v.debt as i64
}

/// The borrowing measure's excess, written out with the hedge relief capped
/// at `floor_bps` of the value.
fn borrowing_excess(v: &HealthView, w: u64, floor_bps: u64) -> i64 {
    let cap = VALUE * floor_bps / 10_000;
    credit(v.positions[0].hedged_init.min(cap), w) as i64 + v.equity - v.debt as i64
}

fn assert_prices_pinned(v: &HealthView) {
    let p = &v.positions[0];
    assert_eq!(
        (p.price_init, p.value_init),
        (150 * USDC, VALUE),
        "the price stays $150"
    );
}

#[test]
fn a_keepers_hedge_gives_no_borrowing_power_and_is_released_when_the_weights_rise() {
    let (mut d, tsla) = desk();
    let sol = d.entry_index("SOL");

    // 1. The weekday limit: 80% of $15,000. One atom beyond is refused.
    let limit = credit(0, W_OPEN);
    assert_eq!(limit, 12_000 * USDC);
    d.refuse(
        "one atom beyond the weekday limit",
        d.borrow_ix(limit + 1),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
    d.ok(
        "borrow to the weekday limit",
        d.borrow_ix(limit),
        SEEDS.user,
    );
    let v = d.health();
    assert_eq!((v.credit_init, v.debt, v.initial_excess), (limit, limit, 0));
    assert!(v.initial_ok && v.healthy && !v.relief_capped);

    // 2. An earnings window opens: the EVENT row (40% / 45%) applies and the
    //    account falls below maintenance.
    let start = d.now();
    let end = start + 3_600;
    let admin = d.admin;
    d.ok(
        "set_event_windows",
        client::set_event_windows(
            &d.world,
            &admin,
            &tsla.address,
            vec![TimeWindow { start, end }],
        ),
        SEEDS.admin,
    );
    let v = d.health();
    assert_ne!(v.flags & flag::EVENT_ACTIVE, 0);
    assert_eq!(v.credit_maint, 6_750 * USDC);
    assert!(!v.healthy && !v.initial_ok);

    // 3. A third party's rebalance_hedge hedges it: the smallest whole lot
    //    count that restores the restoring measure after the worst cost.
    let debt_pre = v.debt;
    let e = d.rebalance(&tsla);
    assert_eq!(e.caller, d.keeper);
    let lots = e.lots_after;
    let need = (1..=10_000u64)
        .find(|&l| credit(l * LOT, W_EVENT) >= debt_pre + cost(l))
        .expect("a hedge restores the initial condition");
    assert_eq!((e.lots_before, e.lots_target, lots), (0, need, need));
    assert_eq!(d.short_lots(sol), need);
    let v = d.health();
    assert_prices_pinned(&v);
    assert_eq!(v.positions[0].hedged_init, need * LOT);
    assert!(v.healthy, "maintenance restored: {v:?}");
    // The restoring measure is met with room to spare (the cost allowance
    // above the real cost): an action of one atom would pass it.
    let restoring = restoring_excess(&v, W_EVENT);
    assert!(restoring >= 2, "restoring excess {restoring}");
    // The borrowing measure gives the keeper's hedge nothing (floor 0): the
    // unhedged 40% of $15,000, and the flag says so.
    assert_eq!(v.credit_init, credit(0, W_EVENT));
    assert_eq!(v.positions[0].credit_init, 6_000 * USDC);
    assert_eq!(v.initial_excess, borrowing_excess(&v, W_EVENT, 0));
    assert!(v.initial_excess < 0 && !v.initial_ok);
    assert!(v.relief_capped && v.positions[0].relief_capped);

    // 4. The owner can add no risk: one atom more than the unhedged credit
    //    allows (it allows nothing) is refused three ways; repay works.
    d.refuse_risk(&tsla, "right after the keeper's hedge");
    // The repayment: enough that, once the weights rise, the hedge can be
    // released whole: f(0) ≥ cost(L0) on the OPEN row, i.e.
    // 12,000 + E − D ≥ 2·cost(L0); plus 1 USDC for the interest to come.
    let shortfall = (v.debt as i64 - v.equity - limit as i64).max(0) as u64;
    let repaid = shortfall + 2 * cost(lots) + USDC;
    d.fund_user(repaid);
    d.ok(
        "repay from the wallet",
        d.repay_ix(repaid, RepaySource::Wallet),
        SEEDS.user,
    );
    let v = d.health();
    assert!(v.debt + repaid >= e.debt_after && v.debt + repaid <= e.debt_after + 1);
    d.refuse_risk(&tsla, "after the repayment, still inside the event");

    // 5. The window ends (one hour later, OPEN): the borrowing measure is the
    //    unhedged OPEN credit; the hedge still earns it nothing.
    d.set_time(end);
    d.warp_by(1);
    let v = d.health();
    assert_eq!((v.session, v.flags & flag::EVENT_ACTIVE), (0, 0));
    assert_prices_pinned(&v);
    assert_eq!(v.credit_init, limit);
    assert!(v.relief_capped);
    let headroom = v.initial_excess;
    assert_eq!(headroom, borrowing_excess(&v, W_OPEN, 0));
    assert!(headroom > 0 && headroom < restoring_excess(&v, W_OPEN));
    // One atom beyond the unhedged headroom is refused (the restoring
    // measure would have lent about 15% of the hedge's notional more).
    d.refuse(
        "one atom beyond the unhedged headroom",
        d.borrow_ix(headroom as u64 + 1),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
    // Positive control: with headroom, cash leaves the trading account.
    d.ok(
        "withdraw_from_trade 1 USDC",
        d.withdraw_from_trade_ix(USDC),
        SEEDS.user,
    );

    // 6. rebalance_hedge releases the hedge to zero and the margin returns:
    //    everything Phoenix lets go, the debt falls by what arrived.
    let vault_before = d.world.token_amount(&d.pool.usdc_vault);
    let r = d.rebalance(&tsla);
    assert_eq!(
        (r.lots_before, r.lots_target, r.lots_after, r.filled_lots),
        (lots, 0, 0, lots)
    );
    let arrived = d.world.token_amount(&d.pool.usdc_vault) - vault_before;
    assert!(arrived > 0);
    assert_eq!(r.margin_returned, arrived);
    assert!(r.debt_after + arrived >= r.debt_before && r.debt_after + arrived <= r.debt_before + 1);
    assert_eq!(d.short_lots(sol), 0);
    assert_eq!(d.collateral(&d.keys.hedge_trader), 0, "all the margin back");

    // 7. Back to the weekday limit and no more.
    let v = d.health();
    assert!(!v.relief_capped && !v.positions[0].relief_capped);
    assert_eq!(
        (v.credit_init, v.equity, v.positions[0].hedged_init),
        (limit, 0, 0)
    );
    let headroom = v.initial_excess;
    assert_eq!(headroom, limit as i64 - v.debt as i64);
    assert!(headroom > 0);
    d.refuse(
        "one atom beyond the weekday limit",
        d.borrow_ix(headroom as u64 + 1),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
    d.ok(
        "borrow to the limit",
        d.borrow_ix(headroom as u64),
        SEEDS.user,
    );
    let v = d.health();
    assert!(
        v.initial_ok && v.initial_excess >= 0 && v.initial_excess <= 1,
        "{v:?}"
    );
    assert!(v.debt >= limit - 1 && v.debt <= limit, "debt {}", v.debt);
    println!(
        "KEEPER | debt before {debt_pre} | hedge {lots} lots | margin {} | restoring excess {restoring} | \
         repaid {repaid} | unhedged headroom before release {} | returned {} | final debt {}",
        e.margin_added,
        r.credit_init_before as i64 + r.equity_before - r.debt_before as i64,
        r.margin_returned,
        v.debt
    );
}

#[test]
fn at_the_exact_limit_the_hedges_round_trip_keeps_part_of_it_until_repaid() {
    // The same account and event, and no repayment: once the weights rise,
    // the debt exceeds the unhedged OPEN credit by the hedge's trading
    // costs, so the restoring measure still needs part of the hedge (the
    // shrink keeps the cost of rebuilding it as a buffer). The owner cannot
    // borrow; a repayment of the shortfall and the buffer releases it.
    let (mut d, tsla) = desk();
    let sol = d.entry_index("SOL");
    let limit = credit(0, W_OPEN);
    d.ok(
        "borrow to the weekday limit",
        d.borrow_ix(limit),
        SEEDS.user,
    );
    let start = d.now();
    let admin = d.admin;
    d.ok(
        "set_event_windows",
        client::set_event_windows(
            &d.world,
            &admin,
            &tsla.address,
            vec![TimeWindow {
                start,
                end: start + 60,
            }],
        ),
        SEEDS.admin,
    );
    let e = d.rebalance(&tsla);
    let l0 = e.lots_after;
    assert!(l0 > 0);
    d.set_time(start + 60);
    d.warp_by(1);
    let v = d.health();
    assert_eq!(v.flags & flag::EVENT_ACTIVE, 0);
    // E − D below −12,000 by the costs (and a minute of interest).
    let shortfall = v.debt as i64 - v.equity - limit as i64;
    assert!(
        shortfall > 0,
        "the round trip's costs are the owner's: {shortfall}"
    );
    assert!(!v.initial_ok && v.relief_capped);
    d.refuse_risk(&tsla, "costs not repaid");

    // The release keeps the smallest hedge whose relief the restoring
    // measure still needs: f(L) ≥ cost(L0), written out (f(L − 1) fails).
    let r = d.rebalance(&tsla);
    let f =
        |l: u64| credit(l * LOT, W_OPEN) as i64 + v.equity - v.debt as i64 - cost(l0 - l) as i64;
    let kept = (0..=l0)
        .find(|&l| f(l) >= cost(l0) as i64)
        .expect("L0 qualifies");
    assert!(kept > 0 && kept < l0, "kept {kept} of {l0}");
    assert_eq!((r.lots_target, r.lots_after), (kept, kept));
    assert_eq!(d.short_lots(sol), kept);
    let v = d.health();
    assert!(v.healthy && !v.initial_ok && v.relief_capped);
    assert!(restoring_excess(&v, W_OPEN) >= 0);
    d.refuse_risk(&tsla, "part of the hedge kept");

    // Repay the shortfall and twice the cost of the hedge left: released.
    let repaid = (v.debt as i64 - v.equity - limit as i64).max(0) as u64 + 2 * cost(kept) + 1;
    d.fund_user(repaid);
    d.ok("repay", d.repay_ix(repaid, RepaySource::Wallet), SEEDS.user);
    let r = d.rebalance(&tsla);
    assert_eq!((r.lots_before, r.lots_after), (kept, 0));
    let v = d.health();
    assert!(v.initial_ok && !v.relief_capped);
    println!(
        "EXACT LIMIT | hedge {l0} lots | shortfall after the event {shortfall} | kept {kept} lots | repaid {repaid}"
    );
}

#[test]
fn the_owners_floor_still_lends_and_lowering_it_blocks_risk_until_repaid() {
    let (mut d, tsla) = desk();
    let sol = d.entry_index("SOL");

    // 1. A 50% carry floor: the keeper places 5,000 lots ($7,500, exactly
    //    the floor: nothing capped).
    d.ok("floor 50%", d.floor_ix(&tsla.address, 5_000), SEEDS.user);
    let e = d.rebalance(&tsla);
    assert_eq!((e.lots_before, e.lots_after), (0, 5_000));
    assert_ne!(e.flags & vigil::hedge_flag::FLOOR_BINDING, 0);
    let v = d.health();
    assert_prices_pinned(&v);
    assert_eq!(v.positions[0].hedged_init, 7_500 * USDC);
    assert!(!v.relief_capped && !v.positions[0].relief_capped);
    // Relief up to the floor counts: 95% of $7,500 plus 80% of $7,500, the
    // same credit as the restoring measure (nothing beyond the floor).
    let floor_credit = credit(7_500 * USDC, W_OPEN);
    assert_eq!(floor_credit, 13_125 * USDC);
    assert_eq!(v.credit_init, floor_credit);
    assert_eq!(v.initial_excess, restoring_excess(&v, W_OPEN));
    // Positive control of the collateral withdrawal under debt (the margin
    // is debt): one raw unit leaves.
    d.ok(
        "withdraw_collateral one raw unit",
        d.withdraw_collateral_ix(&tsla, 1),
        SEEDS.user,
    );
    d.deposit(&tsla, 1);
    let v = d.health();
    assert_prices_pinned(&v);

    // 2. Borrowing up to the relief of the floor is accepted; one atom beyond
    //    is refused.
    let headroom = v.initial_excess;
    assert_eq!(headroom, borrowing_excess(&v, W_OPEN, 5_000));
    assert!(headroom > credit(0, W_OPEN) as i64 - v.debt as i64 + v.equity);
    d.refuse(
        "one atom beyond the floor's relief",
        d.borrow_ix(headroom as u64 + 1),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
    d.ok(
        "borrow up to the floor's relief",
        d.borrow_ix(headroom as u64),
        SEEDS.user,
    );
    let v = d.health();
    assert!(v.initial_ok && v.initial_excess >= 0 && v.initial_excess <= 1);
    assert!(
        v.debt > credit(0, W_OPEN),
        "debt drawn against the floor's relief"
    );

    // 3. Lowering the floor to 0 with that debt outstanding: accepted.
    d.ok("floor 0", d.floor_ix(&tsla.address, 0), SEEDS.user);
    assert_eq!(d.margin_state().hedge_floor_bps[0], 0);
    let v = d.health();
    assert!(v.healthy && !v.initial_ok && v.relief_capped);
    assert_eq!(v.credit_init, credit(0, W_OPEN));
    assert_eq!(v.initial_excess, borrowing_excess(&v, W_OPEN, 0));
    assert!(restoring_excess(&v, W_OPEN) >= 0);

    // 4. Further risk is refused; nothing else is.
    d.refuse_risk(&tsla, "floor lowered under debt");
    // The hedge stays as far as the restoring measure needs it: it needs
    // all of it here (no lot can go and keep f(L) ≥ cost(L0)), so a
    // keeper's call has nothing to do.
    let f =
        |l: u64| credit(l * LOT, W_OPEN) as i64 + v.equity - v.debt as i64 - cost(5_000 - l) as i64;
    assert!(f(4_999) < cost(5_000) as i64);
    d.refuse(
        "rebalance: the restoring measure needs the whole hedge",
        d.rebalance_ix(&tsla.address),
        SEEDS.keeper,
        VigilError::NothingToRebalance,
    );
    assert_eq!(d.short_lots(sol), 5_000);
    // Repayment is not blocked.
    d.fund_user(USDC);
    d.ok(
        "repay 1 USDC",
        d.repay_ix(USDC, RepaySource::Wallet),
        SEEDS.user,
    );
    d.refuse_risk(&tsla, "still below the borrowing measure");

    // 5. After a repayment that covers the relief drawn and the cost of
    //    rebuilding the hedge, the keeper releases it whole.
    let v = d.health();
    let repaid =
        (v.debt as i64 - v.equity - credit(0, W_OPEN) as i64).max(0) as u64 + 2 * cost(5_000) + 1;
    d.fund_user(repaid);
    d.ok("repay", d.repay_ix(repaid, RepaySource::Wallet), SEEDS.user);
    let r = d.rebalance(&tsla);
    assert_eq!((r.lots_before, r.lots_target, r.lots_after), (5_000, 0, 0));
    assert!(r.margin_returned > 0);
    assert_eq!(d.short_lots(sol), 0);
    let v = d.health();
    assert!(v.initial_ok && !v.relief_capped);
    assert_eq!(v.credit_init, credit(0, W_OPEN));
    println!(
        "FLOOR | floor credit {floor_credit} | borrowed against it {headroom} | repaid {} | returned {}",
        repaid + USDC,
        r.margin_returned
    );
}

#[test]
fn view_health_reports_the_borrowing_measure_under_every_session_override_and_flags_the_cap() {
    let (mut d, tsla) = desk();
    // A 30% floor's hedge (3,000 lots, $4,500), then the floor lowered to 0:
    // the same hedge is now beyond the floor.
    d.ok("floor 30%", d.floor_ix(&tsla.address, 3_000), SEEDS.user);
    let e = d.rebalance(&tsla);
    assert_eq!(e.lots_after, 3_000);
    let hedged = 3_000 * LOT;
    // Tier-0 initial weights of the forced sessions: OPEN, EXTENDED, NIGHT,
    // WEEKEND, EVENT (NIGHT with the EVENT row: the lower, 40%).
    let weights = [8_000u64, 7_000, 6_000, 5_000, 4_000];
    let check = |d: &mut Desk, floor_bps: u64, capped: bool| {
        let mut seen = Vec::new();
        for code in [None, Some(0u8), Some(1), Some(2), Some(3), Some(4)] {
            let (v, _) = d.view(code);
            assert_prices_pinned(&v);
            let w = code.map_or(W_OPEN, |c| weights[usize::from(c)]);
            let cap = VALUE * floor_bps / 10_000;
            let expected = credit(hedged.min(cap), w);
            assert_eq!(
                v.credit_init, expected,
                "override {code:?}, floor {floor_bps}"
            );
            assert_eq!(v.positions[0].credit_init, expected);
            assert_eq!(
                v.positions[0].hedged_init, hedged,
                "the short's notional, uncapped"
            );
            assert_eq!(v.relief_capped, capped, "override {code:?}");
            assert_eq!(v.positions[0].relief_capped, capped);
            assert_eq!(v.initial_excess, expected as i64 + v.equity - v.debt as i64);
            assert_eq!(v.initial_ok, v.initial_excess >= 0);
            assert_eq!(v.flags & flag::SESSION_OVERRIDE != 0, code.is_some());
            seen.push(v.credit_init);
        }
        seen
    };
    // At the floor: full relief at every session, flag clear.
    let at_floor = check(&mut d, 3_000, false);
    d.ok("floor 0", d.floor_ix(&tsla.address, 0), SEEDS.user);
    // Beyond the floor: the unhedged credit at every session, flag set.
    let beyond = check(&mut d, 0, true);
    for (a, b) in at_floor.iter().zip(&beyond) {
        assert!(a > b, "the relief is what the cap removes: {a} > {b}");
    }
    // A floor of 20% caps the 30% hedge at $3,000 of relief.
    d.ok("floor 20%", d.floor_ix(&tsla.address, 2_000), SEEDS.user);
    let partial = check(&mut d, 2_000, true);
    for ((a, p), b) in at_floor.iter().zip(&partial).zip(&beyond) {
        assert!(a > p && p > b, "{a} > {p} > {b}");
    }
    // Maintenance is the same whatever the floor (the keeper reads it).
    let maint: Vec<u64> = [3_000u16, 0]
        .iter()
        .map(|&f| {
            d.ok("floor", d.floor_ix(&tsla.address, f), SEEDS.user);
            d.health().credit_maint
        })
        .collect();
    assert_eq!(maint[0], maint[1]);
}
