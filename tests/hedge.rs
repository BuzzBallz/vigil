//! `rebalance_hedge` and `set_hedge_floor` on LiteSVM against the
//! mainnet Phoenix binaries, on the fixture exchange of `vigil_tests::desk`:
//! 100 TSLAx (Token-2022, multiplier 1.0) listed on the fixture's SOL perp
//! at $150 (150,000 ticks of 10 quote lots, 2 base-lot decimals: a lot is
//! 0.01 SOL, $1.50), the desk's weight table (`OPEN` 80% / 85%, `EXTENDED`
//! 70%, `NIGHT` 60%, `WEEKEND` 50% / 55%, hedged 95% / 98%) and hedge
//! parameters (`hedge_margin` 15% / 10% on weekdays, 20% / 19% on
//! `WEEKEND`; slippage cap 1%; fee 0). The fixture's SOL book: bids 40 SOL
//! at $149.50 and 50 at $149, asks 40 at $150.50 and 50 at $151, taker fee
//! 3.5 bps. Phoenix's deposit cooldown is the fixture's 150 slots unless a
//! test says otherwise (mainnet: 0).
//!
//! The narrated scenario comes first, then the edges, the compute units and
//! the layout paths. Every refusal sits next to a positive control.

use anchor_lang::{AnchorDeserialize, Discriminator};
use litesvm::types::TransactionMetadata;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use vigil::error::VigilError;
use vigil::events::HedgeRebalanced;
use vigil::hedge_flag;
use vigil::state::{Asset, HedgeParams, MarginAccount, TimeWindow};
use vigil::valuation::flag;
use vigil_tests::client::{self, error_code};
use vigil_tests::desk::{hedge_params, synthetic_mint, utc, weight_table, Desk, SEEDS, USDC};
use vigil_tests::harness::{assert_custom_error, compute_unit_limit, program_compute_units};
use vigil_tests::mints::base64_decode;

/// One TSLAx (8 decimals).
const TSLA: u64 = 100_000_000;
/// One lot of SOL at $150, micro-USD.
const LOT: u64 = 1_500_000;
/// Phoenix `WithdrawDepositCooldownActive`.
const PHOENIX_DEPOSIT_COOLDOWN_ACTIVE: u32 = 37_123;
/// Hawkeye `OracleMarkPriceUnavailable` (0x3001).
const HAWKEYE_ORACLE_MARK_UNAVAILABLE: u32 = 0x3001;
/// Slots of the fixture's deposit cooldown.
const COOLDOWN: u64 = 150;

/// The `HedgeRebalanced` event of a transaction.
fn event(meta: &TransactionMetadata) -> HedgeRebalanced {
    meta.logs
        .iter()
        .filter_map(|line| line.strip_prefix("Program data: "))
        .map(base64_decode)
        .find(|bytes| bytes.starts_with(HedgeRebalanced::DISCRIMINATOR))
        .map(|bytes| HedgeRebalanced::deserialize(&mut &bytes[8..]).expect("event layout"))
        .expect("a HedgeRebalanced event")
}

/// The keeper sends `rebalance_hedge` on the owner's position of `mint`.
fn rebalance(d: &mut Desk, mint: &Pubkey) -> (HedgeRebalanced, u64) {
    let ix = d.rebalance_ix(mint);
    let meta = d.world.send_ok("rebalance_hedge", vec![ix], SEEDS.keeper);
    (event(&meta), program_compute_units(&meta.logs, &vigil::ID))
}

trait Refuse {
    /// Send and require failure with `code` in instruction 0.
    fn refuse(&mut self, label: &str, ix: Instruction, signer: &str, code: VigilError);
}

impl Refuse for Desk {
    fn refuse(&mut self, label: &str, ix: Instruction, signer: &str, code: VigilError) {
        let failed = self.world.send_err(label, vec![ix], signer);
        assert_custom_error(label, &failed, 0, error_code(code));
    }
}

/// Rewrite the asset's hedge parameters (same risk-parameters version and hash).
fn set_hedge(d: &mut Desk, mint: &Pubkey, edit: impl FnOnce(&mut HedgeParams)) {
    let mut p = hedge_params();
    edit(&mut p);
    let admin = d.admin;
    let ix = client::set_weight_table(&d.world, &admin, mint, weight_table(), 1, [3; 32], p);
    d.ok("set_weight_table (hedge)", ix, SEEDS.admin);
}

fn asset(d: &Desk, mint: &Pubkey) -> Asset {
    client::read_account(&d.world, &client::asset_address(&d.pool.pool, mint))
}

/// `n` TSLAx deposited on a desk with `lent` USDC in the pool.
fn desk(lent: u64, n: u64) -> (Desk, Pubkey) {
    let mut d = Desk::new(lent);
    let tsla = d.list_tslax();
    d.deposit(&tsla, n * TSLA);
    (d, tsla.address)
}

/// The SOL perp's entry (and Phoenix asset id) on the fixture.
fn sol(d: &Desk) -> u32 {
    d.entry_index("SOL")
}

fn vault(d: &Desk) -> u64 {
    d.world.token_amount(&d.pool.usdc_vault)
}

// ---------------------------------------------------------------------------
// The scenario
// ---------------------------------------------------------------------------

/// Credit of 100 TSLAx ($15,000 at $150) under the rows `{EXTENDED,
/// WEEKEND}` with `lots` hedged, by the formula written out: 95% on the
/// hedged slice, the lower of 70% and 50% (tier 0) on the rest, each floored.
fn credit_pre_weekend(value: u64, lots: u64) -> u64 {
    let hedged = (lots * LOT).min(value);
    hedged * 9_500 / 10_000 + (value - hedged) * 5_000 / 10_000
}

/// Worst cost of trading `lots` lots: slippage cap 100 bps + fee 0 + taker
/// allowance 10 bps, rounded up.
fn cost(lots: u64) -> u64 {
    (lots * LOT * 110).div_ceil(10_000)
}

#[test]
fn scenario_weekend_hedge_top_up_and_release_reconcile_to_the_atom() {
    // 1. Collateral deposited, a loan near the weekday limit. `tsla` is the
    // collateral mint; its hedge trades the fixture's SOL perp (module doc).
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    let value = 15_000 * USDC;
    let vault0 = vault(&d);
    let cash0 = d.pool_state().ledger.cash;
    let ember0 = d.world.token_amount(&phoenix_cpi::EMBER_VAULT);
    let keeper0 = d.world.token_amount(&d.keeper_usdc);
    d.ok("borrow 11,500", d.borrow_ix(11_500 * USDC), SEEDS.user);
    let v = d.health();
    assert_eq!(
        (v.session, v.credit_init, v.debt),
        (0, 12_000 * USDC, 11_500 * USDC)
    );
    assert!(v.initial_ok && v.healthy);

    // 2. Friday 4 Dec 2026, 19:50 ET: the PRE window before the weekend. The
    //    weekend row already applies: C_maint = 55% of $15,000 < D.
    d.set_time(utc(2026, 12, 5, 0, 50));
    d.warp_by(10);
    let v = d.health();
    assert_eq!(
        (v.session, v.next_session),
        (1, 3),
        "EXTENDED, then WEEKEND"
    );
    assert_ne!(v.flags & flag::PRE, 0);
    assert_eq!(v.credit_maint, 8_250 * USDC);
    assert!(!v.healthy && !v.initial_ok);
    let debt_pre = v.debt;
    assert!(debt_pre > 11_500 * USDC, "interest since Wednesday");
    d.refuse_borrow();

    // 3. A third party (the keeper) calls rebalance_hedge.
    let hedge_phusd = client::hedge_phusd_address(&d.keys.margin_account);
    assert!(d.world.account(&hedge_phusd).is_none());
    let (e, cu_grow) = rebalance(&mut d, &tsla);
    assert_eq!(e.caller, d.keeper);
    // The computed size: the smallest whole lot count whose initial credit,
    // after the worst trading cost, covers the debt (written out here).
    let need = (1..=10_000u64)
        .find(|&l| credit_pre_weekend(value, l) >= debt_pre + cost(l))
        .expect("a hedge restores the initial condition");
    assert!(credit_pre_weekend(value, need - 1) < debt_pre + cost(need - 1));
    assert_eq!(
        (e.lots_before, e.lots_target, e.filled_lots, e.lots_after),
        (0, need, need, need)
    );
    assert_eq!(e.debt_before, debt_pre);
    assert_eq!(d.short_lots(sol(&d)), need, "the SDK reads the same short");
    // The margin, by direct deposit: 20% (the larger of the two rows'
    // `hedge_margin`, WEEKEND's) of the notional at the index, rounded up.
    let margin = (need * LOT * 2_000).div_ceil(10_000);
    assert_eq!((e.margin_added, e.margin_returned, e.fee), (margin, 0, 0));
    assert_eq!(e.hedged_after, need * LOT);
    assert_eq!(vault(&d), vault0 - 11_500 * USDC - margin);
    assert_eq!(d.world.token_amount(&hedge_phusd), 0, "a transit account");
    assert_eq!(d.world.token_owner(&hedge_phusd), d.keys.hedge_authority);
    // Debt and hedge equity rise together (E less the trade's costs).
    assert!(e.debt_after - e.debt_before >= margin && e.debt_after - e.debt_before <= margin + 2);
    let costs = margin as i64 - (e.equity_after - e.equity_before);
    assert!(costs > 0 && (costs as u64) < cost(need), "costs {costs}");
    // The limit was the index moved 1% against us; the fills were above it.
    assert_eq!(e.limit_ticks, 148_500);
    assert!(e.avg_fill_price >= 148_500_000 && e.avg_fill_price < 150 * USDC);
    assert_eq!(e.flags, 0);
    // The account meets the initial condition on the restoring measure (full
    // hedge relief, written out), and view_health agrees with the event.
    // Rule of 3 Dec: the keeper's hedge is beyond the owner's floor (none),
    // so the borrowing measure view_health reports gives it no relief:
    // C_init is the unhedged 50% of $15,000 (was 11,603,325,000 with the
    // relief, initial excess +56,747,956).
    let v = d.health();
    assert!(v.healthy && !v.initial_ok && v.relief_capped, "{v:?}");
    assert_eq!(
        (v.credit_init, v.credit_maint, v.equity, v.debt),
        (
            e.credit_init_after,
            e.credit_maint_after,
            e.equity_after,
            e.debt_after
        )
    );
    assert_eq!(v.credit_init, credit_pre_weekend(value, 0));
    assert_eq!(v.credit_init, 7_500 * USDC);
    assert!(v.positions[0].relief_capped);
    assert_eq!(v.positions[0].hedged_init, need * LOT);
    let excess_after_grow = credit_pre_weekend(value, need) as i64 + v.equity - v.debt as i64;
    assert!(excess_after_grow >= 0, "restoring measure met");
    assert_eq!(
        v.initial_excess,
        credit_pre_weekend(value, 0) as i64 + v.equity - v.debt as i64
    );
    assert!(v.initial_excess < 0);
    d.refuse_borrow();

    // 4. A second call: nothing to do (no free spam, no flapping).
    d.refuse(
        "a second call",
        d.rebalance_ix(&tsla),
        SEEDS.keeper,
        VigilError::NothingToRebalance,
    );

    // 5. The stock rallies 1%: the short loses, the margin falls below 19%;
    //    a call tops it up to 20% and the size does not move.
    d.set_time(utc(2026, 12, 5, 0, 55));
    d.set_price("SOL", Some(151_500));
    let before = d.health();
    let (t, _) = rebalance(&mut d, &tsla);
    assert_eq!(
        (t.lots_before, t.lots_after, t.filled_lots),
        (need, need, 0)
    );
    let notional = need * 151_500 * 10;
    assert!(
        t.equity_before < ((notional * 1_900) / 10_000) as i64,
        "below maintenance margin"
    );
    assert_eq!(
        t.margin_added as i64,
        (notional * 2_000).div_ceil(10_000) as i64 - before.equity
    );
    assert_eq!(t.equity_after - t.equity_before, t.margin_added as i64);
    assert!(t.debt_after - t.debt_before >= t.margin_added);
    assert!(t.debt_after - t.debt_before <= t.margin_added + 2);
    let topped_up = t.margin_added;

    // 6. Monday 7 Dec, 10:00 ET (OPEN), after the cooldown of the top-up's
    //    deposit: the weights rise, a call shrinks the hedge to zero and the
    //    margin goes back to the pool; the debt falls by what arrived.
    d.set_time(utc(2026, 12, 7, 15, 0));
    d.warp_by(COOLDOWN + 1);
    let v = d.health();
    assert_eq!(v.session, 0);
    let vault_before = vault(&d);
    let (r, cu_shrink) = rebalance(&mut d, &tsla);
    assert_eq!(
        (r.lots_before, r.lots_target, r.lots_after, r.filled_lots),
        (need, 0, 0, need)
    );
    assert_eq!(r.limit_ticks, 153_015, "151,500 moved up 1%, rounded down");
    let arrived = vault(&d) - vault_before;
    assert_eq!(r.margin_returned, arrived);
    assert!(arrived > 0);
    let debt_before_return = r.debt_before;
    assert!(
        r.debt_after + arrived >= debt_before_return
            && r.debt_after + arrived <= debt_before_return + 1
    );
    assert_eq!(d.short_lots(sol(&d)), 0);
    let hedge_cash_end = d.collateral(&d.keys.hedge_trader);
    let v = d.health();
    assert_eq!(v.debt, r.debt_after);
    assert!(v.initial_ok && v.healthy);

    // 7. Balances reconcile to the atom over the whole scenario.
    let added = margin + topped_up;
    let returned = r.margin_returned;
    let pool = d.pool_state();
    assert_eq!(vault(&d), vault0 - 11_500 * USDC - added + returned);
    assert_eq!(pool.ledger.cash, cash0 - 11_500 * USDC - added + returned);
    assert_eq!(
        d.world.token_amount(&phoenix_cpi::EMBER_VAULT),
        ember0 + 11_500 * USDC + added - returned
    );
    assert_eq!(
        (pool.usdc_funded, pool.usdc_defunded),
        (11_500 * USDC + added, returned)
    );
    let m: MarginAccount = d.margin_state();
    assert_eq!(
        (m.usdc_funded, m.usdc_defunded),
        (11_500 * USDC + added, returned)
    );
    assert_eq!(d.world.token_amount(&hedge_phusd), 0);
    assert_eq!(d.world.token_amount(&d.pool.phusd_transit), 0);
    assert_eq!(
        d.world.token_amount(&d.keeper_usdc),
        keeper0,
        "no fee configured"
    );
    // The hedge account: what went in, less what came out, plus the two
    // fills' all-in quote (sold for, bought back for) is what is left.
    let traded = e.fill_quote_lots as i64 - r.fill_quote_lots as i64;
    assert_eq!(
        hedge_cash_end,
        added as i64 - returned as i64 + traded,
        "hedge account: in {added}, out {returned}, sold {}, bought {}",
        e.fill_quote_lots,
        r.fill_quote_lots
    );
    // The debt: borrowed plus margin drawn, less margin returned, plus the
    // interest of five days (at most a few dollars at these rates).
    let principal = 11_500 * USDC + added - returned;
    assert!(
        v.debt > principal && v.debt < principal + 10 * USDC,
        "{}",
        v.debt
    );

    println!(
        "SCENARIO | debt before {debt_pre} | hedge {need} lots ({} micro-USD) | margin {margin} | \
         E after {} | D after {} | C_init after {} | excess {excess_after_grow} | avg fill {} | \
         top-up {topped_up} | returned {returned} | sold {} bought {} | hedge cash left {hedge_cash_end} | \
         final debt {} | CU grow {cu_grow} shrink {cu_shrink}",
        need * LOT,
        e.equity_after,
        e.debt_after,
        e.credit_init_after,
        e.avg_fill_price,
        e.fill_quote_lots,
        r.fill_quote_lots,
        v.debt
    );
}

trait RefuseBorrow {
    fn refuse_borrow(&mut self);
}

impl RefuseBorrow for Desk {
    /// Borrowing is refused below the initial level (positive control of the
    /// account's state before the hedge).
    fn refuse_borrow(&mut self) {
        let ix = self.borrow_ix(USDC);
        self.refuse("borrow", ix, SEEDS.user, VigilError::InitialHealthViolated);
    }
}

// ---------------------------------------------------------------------------
// The edges
// ---------------------------------------------------------------------------

#[test]
fn a_healthy_account_with_no_floor_is_refused_and_nothing_moves() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    d.ok("borrow", d.borrow_ix(5_000 * USDC), SEEDS.user);
    let watched = [
        d.pool.pool,
        d.keys.margin_account,
        d.keys.hedge_trader,
        d.pool.usdc_vault,
    ];
    let snapshot = d.snapshot(&watched);
    d.refuse(
        "healthy, no floor",
        d.rebalance_ix(&tsla),
        SEEDS.keeper,
        VigilError::NothingToRebalance,
    );
    assert_eq!(d.snapshot(&watched), snapshot);
    // Even below the initial level but healthy at maintenance: no growth.
    // At the limit, then SOL at $149: C_init $11,920 < D $12,000 ≤ C_maint $12,665.
    d.ok("borrow to 12,000", d.borrow_ix(7_000 * USDC), SEEDS.user);
    d.set_price("SOL", Some(149_000));
    let v = d.health();
    assert!(!v.initial_ok && v.healthy, "{v:?}");
    d.refuse(
        "healthy at maintenance, below initial",
        d.rebalance_ix(&tsla),
        SEEDS.keeper,
        VigilError::NothingToRebalance,
    );
    // Positive control: a floor makes the same call hedge.
    d.ok("floor", d.floor_ix(&tsla, 1_000), SEEDS.user);
    let (e, _) = rebalance(&mut d, &tsla);
    assert_eq!(e.lots_after, 1_000);
}

#[test]
fn the_carry_floor_is_set_applied_topped_up_lowered_and_released() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    d.ok("borrow", d.borrow_ix(2_000 * USDC), SEEDS.user);
    // Only the owner sets it, at most 100%, on a position it holds.
    let mut stranger = d.floor_ix(&tsla, 2_000);
    stranger.accounts[0].pubkey = d.keeper;
    let failed = d
        .world
        .send_err("a stranger's floor", vec![stranger], SEEDS.keeper);
    assert!(vigil_tests::harness::instruction_error(&failed).is_some());
    d.refuse(
        "above 100%",
        d.floor_ix(&tsla, 10_001),
        SEEDS.user,
        VigilError::InvalidHedgeFloor,
    );
    let other = synthetic_mint("SYN-UNHELD", 0x41, 6);
    d.list(&other, "ETH");
    d.refuse(
        "a position not held",
        d.floor_ix(&other.address, 1_000),
        SEEDS.user,
        VigilError::InvalidHedgeFloor,
    );

    // 20%: $3,000 of the $15,000, 2,000 lots.
    let meta = d
        .world
        .send_ok("floor 20%", vec![d.floor_ix(&tsla, 2_000)], SEEDS.user);
    assert!(vigil_tests::harness::logs_contain(
        &meta.logs,
        "Program data:"
    ));
    assert_eq!(d.margin_state().hedge_floor_bps[0], 2_000);
    let (e, _) = rebalance(&mut d, &tsla);
    assert_eq!((e.lots_target, e.lots_after), (2_000, 2_000));
    assert_ne!(e.flags & hedge_flag::FLOOR_BINDING, 0);
    assert_eq!(e.margin_added, 2_000 * LOT * 1_500 / 10_000, "15% at OPEN");
    d.refuse(
        "floor met",
        d.rebalance_ix(&tsla),
        SEEDS.keeper,
        VigilError::NothingToRebalance,
    );

    // A 6% rally: the floor's lots do not depend on the price, so the call is
    // a pure top-up (the margin fell below 10%; back to 15%).
    d.set_price("SOL", Some(159_000));
    let (t, _) = rebalance(&mut d, &tsla);
    assert_eq!(
        (t.lots_before, t.lots_target, t.lots_after, t.filled_lots),
        (2_000, 2_000, 2_000, 0)
    );
    assert!(t.margin_added > 0 && t.margin_returned == 0);
    assert_eq!(
        t.equity_before + t.margin_added as i64,
        (2_000 * 159_000 * 10 * 1_500u64).div_ceil(10_000) as i64
    );

    // Lowered (always allowed, even with the pool paused), then released.
    let admin = d.admin;
    d.ok(
        "pause",
        client::set_pool_switches(&d.world, &admin, true, false, true),
        SEEDS.admin,
    );
    d.refuse(
        "raise while paused",
        d.floor_ix(&tsla, 3_000),
        SEEDS.user,
        VigilError::BorrowingPaused,
    );
    d.ok("lower while paused", d.floor_ix(&tsla, 0), SEEDS.user);
    d.ok(
        "unpause",
        client::set_pool_switches(&d.world, &admin, true, false, false),
        SEEDS.admin,
    );
    d.warp_by(COOLDOWN + 1);
    let debt = d.health().debt;
    let (r, _) = rebalance(&mut d, &tsla);
    assert_eq!((r.lots_target, r.lots_after), (0, 0));
    assert!(r.margin_returned > 0);
    assert!(d.health().debt + r.margin_returned <= debt + 1);
    // A freed slot starts again with no floor.
    let user = d.user;
    let source = d.user_token(&vigil_tests::mints::load_mint("TSLAx"));
    d.ok("floor 5%", d.floor_ix(&tsla, 500), SEEDS.user);
    let left = d.health().debt + USDC;
    d.fund_user(left);
    d.ok(
        "repay all from the wallet",
        d.repay_ix(left, vigil::RepaySource::Wallet),
        SEEDS.user,
    );
    assert_eq!(d.health().debt, 0);
    let tsla_fixture = vigil_tests::mints::load_mint("TSLAx");
    d.ok(
        "withdraw all",
        client::withdraw_collateral(
            &d.world,
            &user,
            &tsla,
            &tsla_fixture.owner,
            &source,
            100 * TSLA,
        ),
        SEEDS.user,
    );
    assert_eq!(d.margin_state().hedge_floor_bps[0], 0);
}

#[test]
fn a_full_hedge_that_is_not_enough_hedges_fully_and_says_so() {
    // 50 TSLAx ($7,500), 5,900 borrowed; SOL falls to $120: $6,000 of
    // collateral, C_maint $5,100 < D, and even fully hedged C_init is $5,700.
    let (mut d, tsla) = desk(100_000 * USDC, 50);
    d.ok("borrow", d.borrow_ix(5_900 * USDC), SEEDS.user);
    d.set_price("SOL", Some(120_000));
    let v = d.health();
    assert!(!v.healthy);
    let (e, _) = rebalance(&mut d, &tsla);
    assert_ne!(e.flags & hedge_flag::FULL_NOT_ENOUGH, 0);
    assert_eq!(
        (e.lots_target, e.lots_after),
        (5_000, 5_000),
        "the whole position"
    );
    let v = d.health();
    assert_eq!(v.positions[0].hedged_init, v.positions[0].value_init);
    // Positive control: with less debt the same drop asks a partial hedge, unflagged.
    let (mut d, tsla) = desk(100_000 * USDC, 50);
    d.ok("borrow", d.borrow_ix(5_400 * USDC), SEEDS.user);
    d.set_price("SOL", Some(120_000));
    let (e, _) = rebalance(&mut d, &tsla);
    assert_eq!(e.flags & hedge_flag::FULL_NOT_ENOUGH, 0);
    assert!(e.lots_after > 0 && e.lots_after < 5_000);
}

#[test]
fn a_pool_short_of_cash_hedges_what_the_margin_supports_and_says_so() {
    // The floor is set while the pool can fund it (100%: $15,000, margin $2,250).
    let (mut d, tsla) = desk(10_000 * USDC, 100);
    d.ok("floor 100%", d.floor_ix(&tsla, 10_000), SEEDS.user);
    // Then the lender takes 9,000 out: 1,000 USDC of cash left.
    let shares = client::read_account::<vigil::state::Pool>(&d.world, &d.pool.pool)
        .ledger
        .total_shares
        * 9
        / 10;
    let lender = d.lender;
    let redeem = client::redeem(&d.world, &lender, &d.lender_usdc, shares);
    d.ok("redeem 90%", redeem, SEEDS.lender);
    let cash = d.pool_state().ledger.cash;
    assert!(cash < 1_001 * USDC && cash > 999 * USDC);
    let (e, _) = rebalance(&mut d, &tsla);
    assert_ne!(e.flags & hedge_flag::MARGIN_LIMITED, 0);
    assert_eq!(
        e.lots_target, 10_000,
        "the floor asks for the whole position"
    );
    assert!(e.lots_after > 0 && e.lots_after < 10_000);
    // The size the margin supports: 15% of it fits in what was lent, one lot more would not.
    let supported = e.lots_after;
    assert!(e.margin_added <= cash);
    assert!((supported * LOT * 1_500).div_ceil(10_000) <= e.margin_added);
    // (the headroom is the cash less two atoms of share rounding)
    assert!(((supported + 1) * LOT * 1_500).div_ceil(10_000) > cash - 3);
    // Raising a floor is refused while the pool cannot fund its margin.
    d.ok("floor 0", d.floor_ix(&tsla, 0), SEEDS.user);
    d.refuse(
        "raise unfundable",
        d.floor_ix(&tsla, 10_000),
        SEEDS.user,
        VigilError::InsufficientPoolCash,
    );
}

#[test]
fn a_slippage_cap_too_tight_for_the_book_is_refused_and_nothing_changes() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    d.ok("floor", d.floor_ix(&tsla, 1_000), SEEDS.user);
    // 1 bp: a sell limited at 149,985 ticks, above the best bid ($149.50).
    set_hedge(&mut d, &tsla, |p| p.max_slippage_bps = 1);
    let watched = [
        d.pool.pool,
        d.keys.margin_account,
        d.keys.hedge_trader,
        d.pool.usdc_vault,
        phoenix_cpi::EMBER_VAULT,
    ];
    let snapshot = d.snapshot(&watched);
    d.refuse(
        "1 bp cap",
        d.rebalance_ix(&tsla),
        SEEDS.keeper,
        VigilError::HedgeNotFilled,
    );
    assert_eq!(
        d.snapshot(&watched),
        snapshot,
        "the deposit reverted with the order"
    );
    // Positive control: the desk's 1%.
    set_hedge(&mut d, &tsla, |_| {});
    let (e, _) = rebalance(&mut d, &tsla);
    assert_eq!(e.lots_after, 1_000);
}

/// Forge the SOL entry's five oracle writes 100 slots old: fewer than three
/// fresh writes, the price is stale.
fn make_sol_stale(d: &mut Desk) {
    let slot = d.world.slot();
    d.forge_entry("SOL", |e| {
        for k in 0..5 {
            let at = 48 + 16 * k;
            e[at..at + 8].copy_from_slice(&(slot - 100).to_le_bytes());
        }
    });
}

#[test]
fn a_stale_price_or_a_saturated_band_opens_no_hedge_but_a_safe_shrink_goes_through() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    d.ok("floor", d.floor_ix(&tsla, 1_000), SEEDS.user);
    make_sol_stale(&mut d);
    assert_ne!(d.health().positions[0].flags & flag::STALE, 0);
    d.refuse(
        "stale",
        d.rebalance_ix(&tsla),
        SEEDS.keeper,
        VigilError::HedgePriceUnreliable,
    );

    // Internal regime, the mark at the band's edge (radius 1 tick).
    d.freshen_oracles();
    let expiry = (d.now() + 3_600) as u64;
    d.forge_entry("SOL", |e| {
        e[1472] |= phoenix_cpi::ASSET_FLAG_AFTER_HOURS;
        e[1480..1488].copy_from_slice(&1u64.to_le_bytes());
        e[1488..1496].copy_from_slice(&150_000u64.to_le_bytes());
        e[1496..1504].copy_from_slice(&expiry.to_le_bytes());
    });
    assert_ne!(d.health().positions[0].flags & flag::BAND_SATURATED, 0);
    d.refuse(
        "band saturated",
        d.rebalance_ix(&tsla),
        SEEDS.keeper,
        VigilError::HedgePriceUnreliable,
    );

    // Positive control: a reliable price opens it.
    d.forge_entry("SOL", |e| e[1472] &= !phoenix_cpi::ASSET_FLAG_AFTER_HOURS);
    let (e, _) = rebalance(&mut d, &tsla);
    assert_eq!(e.lots_after, 1_000);

    // With the short open, a stale price stops Phoenix's own margin view:
    // Hawkeye refuses (0x3001 `OracleMarkPriceUnavailable`), so no health
    // evaluation of this account runs, the shrink included.
    d.set_deposit_cooldown(0);
    d.ok("floor 0", d.floor_ix(&tsla, 0), SEEDS.user);
    make_sol_stale(&mut d);
    let failed = d.world.send_err(
        "shrink on a stale price",
        vec![d.rebalance_ix(&tsla)],
        SEEDS.keeper,
    );
    assert_custom_error(
        "Hawkeye on a stale price",
        &failed,
        0,
        HAWKEYE_ORACLE_MARK_UNAVAILABLE,
    );
    assert!(vigil_tests::harness::logs_contain(
        &failed.meta.logs,
        "OracleMarkPriceUnavailable"
    ));

    // A shrink on a saturated band: reduce-only, and the account (no debt)
    // stays above its initial level, so it goes through. Band 1,000 ticks
    // around a last known index of $149.50 (Phoenix trades inside
    // [$148.50, $150.50]); the mark ($150) is 500 ticks from it, plus the
    // 50 bps margin (748 ticks): saturated.
    d.freshen_oracles();
    let expiry = (d.now() + 3_600) as u64;
    d.forge_entry("SOL", |e| {
        e[1472] |= phoenix_cpi::ASSET_FLAG_AFTER_HOURS;
        e[1480..1488].copy_from_slice(&1_000u64.to_le_bytes());
        e[1488..1496].copy_from_slice(&149_500u64.to_le_bytes());
        e[1496..1504].copy_from_slice(&expiry.to_le_bytes());
    });
    assert_ne!(d.health().positions[0].flags & flag::BAND_SATURATED, 0);
    let (s, _) = rebalance(&mut d, &tsla);
    assert_ne!(s.position_flags & flag::BAND_SATURATED, 0);
    assert_eq!((s.lots_after, s.filled_lots), (0, 1_000));
    assert!(s.margin_returned > 0);
}

#[test]
fn a_corporate_action_window_freezes_borrowing_but_not_the_hedge() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    d.ok("borrow", d.borrow_ix(4_000 * USDC), SEEDS.user);
    let now = d.now();
    let admin = d.admin;
    let window = TimeWindow {
        start: now - 60,
        end: now + 86_400,
    };
    d.ok(
        "corporate action",
        client::set_corporate_action_window(&d.world, &admin, &tsla, window),
        SEEDS.admin,
    );
    let v = d.health();
    assert_ne!(v.positions[0].flags & flag::CORPORATE_ACTION, 0);
    assert_eq!(v.credit_init, 0, "frozen: no new credit");
    d.refuse_borrow();
    // The hedge is de-risking, measured with the frozen collateral counted.
    d.ok("floor", d.floor_ix(&tsla, 1_000), SEEDS.user);
    let (e, _) = rebalance(&mut d, &tsla);
    assert_ne!(e.position_flags & flag::CORPORATE_ACTION, 0);
    assert_eq!(e.lots_after, 1_000);
}

#[test]
fn the_fee_is_paid_to_the_caller_and_booked_as_the_borrowers_debt() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    set_hedge(&mut d, &tsla, |p| p.rebalance_fee_bps = 10);
    d.ok("floor", d.floor_ix(&tsla, 1_000), SEEDS.user);
    // The fee goes to a USDC account of the caller, nobody else's.
    let mut wrong = d.rebalance_ix(&tsla);
    let at = wrong
        .accounts
        .iter()
        .position(|m| m.pubkey == d.keeper_usdc)
        .unwrap();
    wrong.accounts[at].pubkey = d.user_usdc;
    d.refuse(
        "the owner's account as the caller's",
        wrong,
        SEEDS.keeper,
        VigilError::TokenAccountMismatch,
    );
    let keeper0 = d.world.token_amount(&d.keeper_usdc);
    let vault0 = vault(&d);
    let (e, _) = rebalance(&mut d, &tsla);
    // 10 bps of 1,000 lots at $1.50: $1.50.
    let fee = 1_500_000;
    assert_eq!(e.fee, fee);
    assert_eq!(d.world.token_amount(&d.keeper_usdc), keeper0 + fee);
    assert_eq!(vault(&d), vault0 - e.margin_added - fee);
    let debt_delta = e.debt_after - e.debt_before;
    assert!(debt_delta >= e.margin_added + fee && debt_delta <= e.margin_added + fee + 3);
    // Positive control of the default: no fee configured, none paid.
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    d.ok("floor", d.floor_ix(&tsla, 1_000), SEEDS.user);
    let keeper0 = d.world.token_amount(&d.keeper_usdc);
    let (e, _) = rebalance(&mut d, &tsla);
    assert_eq!(e.fee, 0);
    assert_eq!(d.world.token_amount(&d.keeper_usdc), keeper0);
}

#[test]
fn two_positions_on_different_perps_are_hedged_independently() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    let eth_linked = synthetic_mint("SYN-ETH", 0x45, 6);
    d.list(&eth_linked, "ETH");
    d.deposit(&eth_linked, 4_000_000); // 4 units at $3,500: $14,000
    let (sol_id, eth_id) = (d.entry_index("SOL"), d.entry_index("ETH"));
    d.ok("floor SOL", d.floor_ix(&tsla, 1_000), SEEDS.user);
    d.ok(
        "floor ETH",
        d.floor_ix(&eth_linked.address, 1_000),
        SEEDS.user,
    );
    let (a, _) = rebalance(&mut d, &tsla);
    assert_eq!((d.short_lots(sol_id), d.short_lots(eth_id)), (1_000, 0));
    let (b, _) = rebalance(&mut d, &eth_linked.address);
    // 10% of $14,000 at $3,500 per unit (3 base-lot decimals, $3.50 a lot): 400 lots.
    assert_eq!(b.lots_after, 400);
    assert_eq!((d.short_lots(sol_id), d.short_lots(eth_id)), (1_000, 400));
    assert_eq!(
        b.equity_before, a.equity_after,
        "one hedge account, one equity"
    );
    let v = d.health();
    assert_eq!(v.positions[0].hedged_maint, 1_000 * LOT);
    assert_eq!(v.positions[1].hedged_maint, 400 * 3_500_000);
    d.refuse(
        "SOL again",
        d.rebalance_ix(&tsla),
        SEEDS.keeper,
        VigilError::NothingToRebalance,
    );
}

#[test]
fn the_deposit_cooldown_never_blocks_the_direct_deposit_and_delays_only_the_margin_return() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    // The fixture's 150 slots: deposit and order in one instruction go through.
    d.ok("floor", d.floor_ix(&tsla, 1_000), SEEDS.user);
    let (e, _) = rebalance(&mut d, &tsla);
    assert!(e.margin_added > 0 && e.lots_after == 1_000);
    let deposit_slot = d.world.trader(&d.keys.hedge_trader).last_deposit_slot;
    assert_eq!(deposit_slot, d.world.slot());
    // The release within the cooldown: Phoenix refuses the hedge account's
    // withdrawal (37123) and the whole release reverts, order included.
    d.ok("floor 0", d.floor_ix(&tsla, 0), SEEDS.user);
    d.warp_by(COOLDOWN - 10);
    let failed = d.world.send_err(
        "release within 150 slots",
        vec![d.rebalance_ix(&tsla)],
        SEEDS.keeper,
    );
    assert_custom_error("cooldown", &failed, 0, PHOENIX_DEPOSIT_COOLDOWN_ACTIVE);
    assert_eq!(d.short_lots(sol(&d)), 1_000);
    // After it, the same call goes through.
    d.warp_by(11);
    let (r, _) = rebalance(&mut d, &tsla);
    assert_eq!(r.lots_after, 0);
    assert!(r.margin_returned > 0);
}

#[test]
fn hedge_parameters_are_bounded_on_write_and_an_unconfigured_asset_cannot_be_hedged() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    let admin = d.admin;
    for (label, edit) in [
        (
            "margin above 50,000",
            Box::new(|p: &mut HedgeParams| p.margin_bps[4].initial = 50_001)
                as Box<dyn Fn(&mut HedgeParams)>,
        ),
        (
            "maintenance above initial",
            Box::new(|p: &mut HedgeParams| p.margin_bps[0].maintenance = 1_501),
        ),
        (
            "one row unset",
            Box::new(|p: &mut HedgeParams| p.margin_bps[2] = Default::default()),
        ),
        (
            "slippage",
            Box::new(|p: &mut HedgeParams| p.max_slippage_bps = 2_001),
        ),
        (
            "fee",
            Box::new(|p: &mut HedgeParams| p.rebalance_fee_bps = 101),
        ),
        (
            "bonus",
            Box::new(|p: &mut HedgeParams| p.liq_bonus_bps = 2_001),
        ),
    ] {
        let mut p = hedge_params();
        edit(&mut p);
        let ix = client::set_weight_table(&d.world, &admin, &tsla, weight_table(), 1, [3; 32], p);
        d.refuse(label, ix, SEEDS.admin, VigilError::InvalidHedgeParams);
    }
    assert_eq!(asset(&d, &tsla).hedge, hedge_params(), "nothing written");
    // All zero: the asset cannot be hedged.
    let ix = client::set_weight_table(
        &d.world,
        &admin,
        &tsla,
        weight_table(),
        1,
        [3; 32],
        HedgeParams::default(),
    );
    d.ok("unset", ix, SEEDS.admin);
    d.refuse(
        "floor on an unhedgeable asset",
        d.floor_ix(&tsla, 1_000),
        SEEDS.user,
        VigilError::HedgeNotConfigured,
    );
    d.refuse(
        "rebalance",
        d.rebalance_ix(&tsla),
        SEEDS.keeper,
        VigilError::HedgeNotConfigured,
    );
}

// ---------------------------------------------------------------------------
// Compute units
// ---------------------------------------------------------------------------

#[test]
fn compute_units_for_one_four_and_eight_positions() {
    let mut table = Vec::new();
    for n in [1usize, 4, 8] {
        let mut d = Desk::new(1_000_000 * USDC);
        d.set_deposit_cooldown(0);
        let tsla = d.list_tslax();
        d.deposit(&tsla, 100 * TSLA);
        let symbols = ["SOL", "ETH", "BTC"];
        for i in 1..n {
            let mint = synthetic_mint(&format!("SYN-{i}"), 0x70 + i as u8, 6);
            d.list(&mint, symbols[i % 3]);
            d.deposit(&mint, 10_000_000);
        }
        assert_eq!(d.held.len(), n);
        let floor_up = d.ok("floor", d.floor_ix(&tsla.address, 1_000), SEEDS.user);
        let cu = |d: &mut Desk, label: &str| {
            let ix = d.rebalance_ix(&tsla.address);
            let meta =
                d.world
                    .send_ok(label, vec![compute_unit_limit(1_400_000), ix], SEEDS.keeper);
            (event(&meta), program_compute_units(&meta.logs, &vigil::ID))
        };
        let (g, grow) = cu(&mut d, "grow");
        assert!(g.filled_lots > 0 && g.margin_added > 0);
        d.set_price("SOL", Some(165_000));
        let (t, top_up) = cu(&mut d, "top-up");
        assert!(t.filled_lots == 0 && t.margin_added > 0);
        d.set_price("SOL", None);
        let floor_down = d.ok("floor 0", d.floor_ix(&tsla.address, 0), SEEDS.user);
        let (s, shrink) = cu(&mut d, "shrink");
        assert!(s.filled_lots > 0 && s.margin_returned > 0);
        table.push((n, grow, top_up, shrink, floor_up, floor_down));
    }
    for (n, grow, top_up, shrink, floor_up, floor_down) in &table {
        println!(
            "CU | rebalance_hedge | {n} positions | grow {grow} | top-up {top_up} | shrink {shrink} \
             | set_hedge_floor up {floor_up} down {floor_down}"
        );
        assert!(*grow < 700_000 && *shrink < 700_000 && *top_up < 700_000);
    }
}

// ---------------------------------------------------------------------------
// Layouts: an asset listed before the hedge fields, a version 3 margin account
// ---------------------------------------------------------------------------

#[test]
fn an_asset_listed_before_the_hedging_slice_loads_and_takes_hedge_parameters() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    let address = client::asset_address(&d.pool.pool, &tsla);
    let admin = d.admin;
    // What the previous program left: a 508-byte account. Listing writes
    // `PhoenixIndex` (5 bytes of a 37-byte enum slot), so its Borsh data ended
    // 32 zero bytes before the account; the 26 new bytes were zero at listing.
    let ix = client::set_weight_table(
        &d.world,
        &admin,
        &tsla,
        weight_table(),
        1,
        [3; 32],
        HedgeParams::default(),
    );
    d.ok("hedge unset", ix, SEEDS.admin);
    let mut account = d.world.account(&address).unwrap();
    assert_eq!(account.data.len(), 534);
    assert!(
        account.data[476..].iter().all(|&b| b == 0),
        "the tail is zero"
    );
    account.data.truncate(508);
    account.lamports = d.world.ctx.svm.minimum_balance_for_rent_exemption(508);
    d.world.set_account(address, account);
    let old = asset(&d, &tsla);
    assert_eq!(old.hedge, HedgeParams::default(), "reads as not configured");
    d.refuse(
        "not configured",
        d.rebalance_ix(&tsla),
        SEEDS.keeper,
        VigilError::HedgeNotConfigured,
    );
    // The setter writes the parameters into the same 508 bytes.
    let ix = client::set_weight_table(
        &d.world,
        &admin,
        &tsla,
        weight_table(),
        1,
        [3; 32],
        hedge_params(),
    );
    d.ok("hedge set on the old account", ix, SEEDS.admin);
    assert_eq!(d.world.account(&address).unwrap().data.len(), 508);
    assert_eq!(asset(&d, &tsla).hedge, hedge_params());
    d.ok("floor", d.floor_ix(&tsla, 1_000), SEEDS.user);
    let (e, _) = rebalance(&mut d, &tsla);
    assert_eq!(e.lots_after, 1_000);
}

#[test]
fn a_version_3_margin_account_is_migrated_to_the_current_version_with_no_floor() {
    // Migrated with the recovery slice: the current layout is version 5
    // (543 bytes, `recovery` appended), one step from version 3 as before.
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    d.ok("borrow", d.borrow_ix(1_000 * USDC), SEEDS.user);
    let address = d.keys.margin_account;
    let current = d.world.account(&address).unwrap();
    assert_eq!(current.data.len(), 543);
    let mut v3 = current.clone();
    v3.data.truncate(vigil::constants::MARGIN_ACCOUNT_V3_LEN);
    v3.data[vigil::constants::MARGIN_ACCOUNT_V1_LEN] = 3;
    v3.lamports = d.world.ctx.svm.minimum_balance_for_rent_exemption(526);
    d.world.set_account(address, v3.clone());
    // Unreadable until migrated.
    let failed = d
        .world
        .send_err("floor on v3", vec![d.floor_ix(&tsla, 1_000)], SEEDS.user);
    assert!(vigil_tests::harness::instruction_error(&failed).is_some());
    let (keeper, user) = (d.keeper, d.user);
    d.ok(
        "migrate v3 -> v5",
        client::migrate_margin_account(&d.world, &keeper, &user),
        SEEDS.keeper,
    );
    let migrated = d.world.account(&address).unwrap();
    assert_eq!(migrated.data.len(), 543);
    assert_eq!(
        &migrated.data[..vigil::constants::MARGIN_ACCOUNT_V1_LEN],
        &v3.data[..vigil::constants::MARGIN_ACCOUNT_V1_LEN]
    );
    assert_eq!(
        &migrated.data[vigil::constants::MARGIN_ACCOUNT_V1_LEN + 1..526],
        &v3.data[vigil::constants::MARGIN_ACCOUNT_V1_LEN + 1..]
    );
    let m = d.margin_state();
    assert_eq!((m.layout_version, m.hedge_floor_bps), (5, [0; 8]));
    assert_eq!(m.recovery, vigil::RecoveryState::Active);
    assert!(m.debt_shares > 0, "the debt survived");
    d.ok(
        "floor after migration",
        d.floor_ix(&tsla, 1_000),
        SEEDS.user,
    );
}

#[test]
fn a_hedge_larger_than_the_book_fills_partly_and_says_so() {
    // A 100% floor: 10,000 lots (100 SOL); the fixture's bids within the 1%
    // limit hold 90 SOL ($149.50 and $149).
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    d.ok("floor 100%", d.floor_ix(&tsla, 10_000), SEEDS.user);
    let (e, _) = rebalance(&mut d, &tsla);
    assert_eq!(
        (e.lots_target, e.filled_lots, e.lots_after),
        (10_000, 9_000, 9_000)
    );
    assert_ne!(e.flags & hedge_flag::PARTIAL_FILL, 0);
    // The margin was for the target; the next call (the book unchanged, its
    // bids taken) fills nothing: refused, nothing changes.
    d.refuse(
        "nothing left to sell into",
        d.rebalance_ix(&tsla),
        SEEDS.keeper,
        VigilError::HedgeNotFilled,
    );
    assert_eq!(d.short_lots(sol(&d)), 9_000);
}

#[test]
fn an_orphaned_short_is_closed_and_the_owners_margin_stays() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    d.ok("floor", d.floor_ix(&tsla, 1_000), SEEDS.user);
    let (e, _) = rebalance(&mut d, &tsla);
    assert_eq!(e.lots_after, 1_000);
    // The owner repays the margin's debt from the wallet, then takes its
    // collateral out (no debt: no health check): the short has no position.
    let debt = d.health().debt;
    d.fund_user(debt + USDC);
    d.ok(
        "repay",
        d.repay_ix(debt + USDC, vigil::RepaySource::Wallet),
        SEEDS.user,
    );
    let fixture = vigil_tests::mints::load_mint("TSLAx");
    let (user, source) = (d.user, d.user_token(&fixture));
    d.ok(
        "withdraw all",
        client::withdraw_collateral(&d.world, &user, &tsla, &fixture.owner, &source, 100 * TSLA),
        SEEDS.user,
    );
    assert_eq!(d.short_lots(sol(&d)), 1_000);
    d.held.clear();
    let ix = client::rebalance_hedge(&d.world, &d.keeper, &d.keeper_usdc, &user, &tsla, &[]);
    let meta = d.world.send_ok("close the orphan", vec![ix], SEEDS.keeper);
    let r = event(&meta);
    assert_ne!(r.flags & hedge_flag::NO_POSITION, 0);
    assert_eq!((r.lots_target, r.lots_after), (0, 0));
    // No debt: the margin left in the hedge account is the owner's; none goes to the pool.
    assert_eq!(r.margin_returned, 0);
    assert!(d.collateral(&d.keys.hedge_trader) > 0);
    assert_eq!(d.health().debt, 0);
}

// ---------------------------------------------------------------------------
// The margin of a released hedge (addendum of 2 Dec 2026, `docs/hedge.md`)
// ---------------------------------------------------------------------------

/// Half a TSLAx ($75 at $150) on a desk with Phoenix's deposit cooldown at
/// mainnet's 0, and 5 USDC borrowed: the operator tool's launch account.
fn small_desk() -> (Desk, Pubkey) {
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    d.deposit(&tsla, TSLA / 2);
    d.ok("borrow 5", d.borrow_ix(5 * USDC), SEEDS.user);
    (d, tsla.address)
}

#[test]
fn a_small_hedge_fully_released_leaves_nothing_in_the_hedge_account_and_the_debt_takes_it_all() {
    let (mut d, tsla) = small_desk();
    // 8% of $75 at $1.50 a lot: 4 lots, margin 15% of $6 = 0.9 USDC (on
    // the fixture's static book a 5-lot hedge ends just above 1 USDC; the
    // operator tool's run, its oracles refreshed, ended below).
    d.ok("floor 8%", d.floor_ix(&tsla, 800), SEEDS.user);
    let (g, _) = rebalance(&mut d, &tsla);
    assert_eq!((g.lots_after, g.margin_added), (4, 900_000));
    d.ok("floor 0", d.floor_ix(&tsla, 0), SEEDS.user);

    let pool0 = d.pool_state();
    let shares0 = d.margin_state().debt_shares;
    let (vault0, ember0) = (vault(&d), d.world.token_amount(&phoenix_cpi::EMBER_VAULT));
    let (r, _) = rebalance(&mut d, &tsla);
    assert_eq!(
        (r.lots_before, r.lots_target, r.lots_after, r.filled_lots),
        (4, 0, 0, 4)
    );
    // Below the 1 USDC the band asks for (the operator tool's run left
    // 0.681249 USDC here), and still returned whole.
    let arrived = vault(&d) - vault0;
    assert!(arrived > 0 && arrived < USDC, "{arrived}");
    assert_eq!(r.margin_returned, arrived);
    assert_eq!(
        ember0 - d.world.token_amount(&phoenix_cpi::EMBER_VAULT),
        arrived
    );
    // Nothing left in the hedge account: no cash, no equity, so nothing
    // Phoenix could release (Hawkeye's view is the event's `equity_after`).
    assert_eq!(d.collateral(&d.keys.hedge_trader), 0);
    assert_eq!(r.equity_after, 0);
    assert_eq!(d.short_lots(sol(&d)), 0);
    // The debt falls by exactly what arrived, with the pool's own rounding.
    let pool1 = d.pool_state();
    let expected =
        vigil::recovery::debt_after_repay(shares0, pool1.ledger.borrow_index, arrived).unwrap();
    assert_eq!(u128::from(r.debt_after), expected);
    let burned = shares0 - d.margin_state().debt_shares;
    assert_eq!(
        burned,
        u128::from(arrived) * vigil::lending::WAD / pool1.ledger.borrow_index
    );
    assert_eq!(pool1.ledger.cash, pool0.ledger.cash + arrived);
    assert_eq!(pool1.usdc_defunded, pool0.usdc_defunded + arrived);
    // The hedge account to the atom: in, out, sold, bought.
    let traded = g.fill_quote_lots as i64 - r.fill_quote_lots as i64;
    assert_eq!(900_000 - arrived as i64 + traded, 0);
    // A further call has nothing to move.
    d.refuse(
        "released",
        d.rebalance_ix(&tsla),
        SEEDS.keeper,
        VigilError::NothingToRebalance,
    );
    println!(
        "RELEASE | 4 lots | margin 900000 | sold {} bought {} | returned {arrived} | hedge cash 0 | debt {} -> {}",
        g.fill_quote_lots, r.fill_quote_lots, r.debt_before, r.debt_after
    );
}

#[test]
fn releasing_one_of_two_hedges_keeps_the_margin_the_other_needs() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    d.set_deposit_cooldown(0);
    let eth_linked = synthetic_mint("SYN-ETH", 0x45, 6);
    d.list(&eth_linked, "ETH");
    d.deposit(&eth_linked, 4_000_000); // 4 units at $3,500: $14,000
    let (sol_id, eth_id) = (d.entry_index("SOL"), d.entry_index("ETH"));
    d.ok("floor SOL", d.floor_ix(&tsla, 1_000), SEEDS.user);
    d.ok(
        "floor ETH",
        d.floor_ix(&eth_linked.address, 1_000),
        SEEDS.user,
    );
    let (a, _) = rebalance(&mut d, &tsla);
    let (b, _) = rebalance(&mut d, &eth_linked.address);
    assert_eq!((d.short_lots(sol_id), d.short_lots(eth_id)), (1_000, 400));
    // ETH's own margin: 15% of 400 lots at $3.50, whatever SOL's left.
    let eth_init = (400 * 3_500_000u64 * 1_500).div_ceil(10_000);
    let sol_init = 1_000 * LOT * 1_500 / 10_000;
    assert_eq!(b.equity_before, a.equity_after);
    assert_eq!(
        b.equity_before + b.margin_added as i64,
        (sol_init + eth_init) as i64,
        "ETH's grow brought the account to both initial margins"
    );

    // SOL released: its short closes, ETH's initial margin stays.
    d.ok("floor SOL 0", d.floor_ix(&tsla, 0), SEEDS.user);
    let (r, _) = rebalance(&mut d, &tsla);
    assert_eq!((r.lots_target, r.lots_after), (0, 0));
    assert!(r.margin_returned >= USDC);
    assert_eq!(
        r.equity_after, eth_init as i64,
        "exactly ETH's initial margin left"
    );
    assert_eq!((d.short_lots(sol_id), d.short_lots(eth_id)), (0, 400));
    // Nothing to take from ETH, nothing to give it, nothing left for SOL.
    for (label, mint) in [("ETH", eth_linked.address), ("SOL again", tsla)] {
        d.refuse(
            label,
            d.rebalance_ix(&mint),
            SEEDS.keeper,
            VigilError::NothingToRebalance,
        );
    }

    // ETH released last: the account is flat, everything comes back.
    d.ok(
        "floor ETH 0",
        d.floor_ix(&eth_linked.address, 0),
        SEEDS.user,
    );
    let (e, _) = rebalance(&mut d, &eth_linked.address);
    assert_eq!(e.lots_after, 0);
    assert_eq!(e.equity_after, 0);
    assert_eq!(d.collateral(&d.keys.hedge_trader), 0);
}

#[test]
fn a_partial_shrink_keeps_the_one_usdc_minimum() {
    let (mut d, tsla) = small_desk();
    // Initial equal to maintenance in every row: the band is the 1 USDC minimum alone.
    set_hedge(&mut d, &tsla, |p| {
        for cell in p.margin_bps.iter_mut() {
            cell.maintenance = cell.initial;
        }
    });
    // 100%: the whole $75, 50 lots, margin 15% = 11.25 USDC.
    d.ok("floor 100%", d.floor_ix(&tsla, 10_000), SEEDS.user);
    let (g, _) = rebalance(&mut d, &tsla);
    assert_eq!((g.lots_after, g.margin_added), (50, 11_250_000));
    // 94%: 47 lots, initial margin 10.575 USDC; the equity left above it is
    // under 1 USDC, so it stays.
    d.ok("floor 94%", d.floor_ix(&tsla, 9_400), SEEDS.user);
    let (s, _) = rebalance(&mut d, &tsla);
    assert_eq!((s.lots_target, s.lots_after, s.filled_lots), (47, 47, 3));
    let init47 = (47 * LOT * 1_500).div_ceil(10_000) as i64;
    let excess = s.equity_after - init47;
    assert!(excess > 0 && excess < USDC as i64, "excess {excess}");
    assert_eq!(s.margin_returned, 0);
    // Positive control: the release to zero returns it all.
    d.ok("floor 0", d.floor_ix(&tsla, 0), SEEDS.user);
    let (r, _) = rebalance(&mut d, &tsla);
    assert_eq!(r.lots_after, 0);
    assert_eq!(r.equity_after, 0);
    assert_eq!(d.collateral(&d.keys.hedge_trader), 0);
}
