//! Health engine and borrowing (P07, P08) on LiteSVM against the mainnet
//! Phoenix binaries: `borrow`, `repay`, `withdraw_from_trade`, the health
//! check of `withdraw_collateral`, `view_health` and its session override,
//! and hedge margin booked as debt (since the hedging slice the short and
//! its margin come from `rebalance_hedge` with the owner's carry floor; the
//! admin's `move_to_hedge` and `hedge_order` are gone).
//!
//! The collateral is the real mainnet `TSLAx` mint (Token-2022, multiplier
//! exactly 1.0 at the test's instant) listed on the fixture exchange's `SOL`
//! perp ($150), so that the same scenario deposits real mint collateral,
//! borrows, trades as delegate, shorts in the hedge account, and reads `H`,
//! `E`, `C` and `D` (`vigil_tests::desk`). Every refusal sits next to a
//! positive control on the same state; the figures are checked against an
//! independent computation written out in the test.

use phoenix_cpi::ix::{IocOrder, Side};
use phoenix_cpi::HAWKEYE_PROGRAM_ID;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use vigil::error::VigilError;
use vigil::lending;
use vigil::state::{AssetStatus, LendingParams, TimeWindow};
use vigil::valuation::flag;
use vigil::RepaySource;
use vigil_tests::client::{self, asset_address, error_code};
use vigil_tests::desk::{synthetic_mint, utc, Desk, HealthView, SEEDS, T0, USDC};
use vigil_tests::harness::{assert_custom_error, compute_unit_limit, program_compute_units};
use vigil_tests::mints::MintFixture;

/// One TSLAx (8 decimals).
const TSLA: u64 = 100_000_000;
/// SOL at $150 on the fixture: 150,000 ticks of 10 quote lots, 2 base-lot decimals.
const SOL_TICKS: u64 = 150_000;
const SOL_TICK_SIZE: u64 = 10;
/// Anchor `AccountDiscriminatorMismatch`.
const ANCHOR_ACCOUNT_DISCRIMINATOR_MISMATCH: u32 = 3002;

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

/// `n` TSLAx deposited on a desk with `lent` USDC in the pool.
fn desk(lent: u64, n: u64) -> (Desk, MintFixture) {
    let mut d = Desk::new(lent);
    let tsla = d.list_tslax();
    d.deposit(&tsla, n * TSLA);
    (d, tsla)
}

/// Bracket credit of the test table, tier 0 only (values below $100k): `w` bps of `value`.
fn credit(value: u64, w: u64) -> u64 {
    value * w / 10_000
}

/// Phoenix's equity of a trader account, asked of Hawkeye directly (top
/// level, no Vigil) and decoded by the SDK.
fn hawkeye_equity(d: &mut Desk, trader: &Pubkey) -> i64 {
    let ix = phoenix_cpi::hawkeye::view_margin(
        &d.world.perp_asset_map,
        trader,
        d.world.trader_index.index(),
    );
    let meta = d.world.send_ok("Hawkeye ViewMargin", vec![ix], SEEDS.user);
    assert_eq!(meta.return_data.program_id, HAWKEYE_PROGRAM_ID);
    match phoenix_rise_ix::hawkeye::decode_hawkeye_return_data(&meta.return_data.data) {
        Ok(phoenix_rise_ix::hawkeye::HawkeyeReturnData::Margin(v)) => {
            v.effective_collateral_quote_lots
        }
        other => panic!("not a margin answer: {other:?}"),
    }
}

/// Short (negative) or long base lots of a trader on `asset_id`, by the SDK decoder.
fn sdk_base_lots(d: &Desk, trader: &Pubkey, asset_id: u64) -> i128 {
    d.world
        .open_positions(trader)
        .into_iter()
        .find(|(id, _)| *id == asset_id)
        .map(|(_, b)| b)
        .unwrap_or(0)
}

/// A short of `floor_bps` of the TSLAx position (100 TSLAx at $150: 1,000
/// bps is 1,000 lots), opened by `rebalance_hedge` sent by the keeper after
/// the owner sets the carry floor; the margin arrives by direct deposit.
fn hedge_by_floor(d: &mut Desk, mint: &Pubkey, floor_bps: u16) {
    d.ok("set_hedge_floor", d.floor_ix(mint, floor_bps), SEEDS.user);
    d.ok("rebalance_hedge", d.rebalance_ix(mint), SEEDS.keeper);
}

/// The four figures and the flags, for before/after comparisons.
fn figures(v: &HealthView) -> (u64, u64, i64, u64) {
    (v.credit_init, v.credit_maint, v.equity, v.debt)
}

// ---------------------------------------------------------------------------
// The scenario: collateral, borrow, trade as delegate, hedge; H, E, C, D move
// ---------------------------------------------------------------------------

#[test]
fn scenario_collateral_borrow_delegate_trade_and_hedge_move_the_four_figures() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    let sol = u64::from(d.entry_index("SOL"));

    // 100 TSLAx at $150 (the SOL perp's index, multiplier 1.0): $15,000.
    let value = 15_000 * USDC;
    let v = d.health();
    assert_eq!(v.positions.len(), 1);
    let p = v.positions[0];
    assert_eq!(
        (p.mint, p.amount, p.multiplier),
        (tsla.address, 100 * TSLA, 1_000_000_000_000)
    );
    assert_eq!((p.price_init, p.price_maint), (150 * USDC, 150 * USDC));
    assert_eq!((p.value_init, p.value), (value, value));
    // OPEN row, tier 0: 80% initial, 85% maintenance.
    assert_eq!(
        figures(&v),
        (credit(value, 8_000), credit(value, 8_500), 0, 0)
    );
    assert_eq!(
        (v.credit_init, v.credit_maint),
        (12_000 * USDC, 12_750 * USDC)
    );
    assert_eq!((p.hedged_init, p.hedged_maint, p.flags), (0, 0, 0));
    assert_eq!(
        (v.flags, v.session, v.next_session, v.session_override),
        (0, 0, 1, 255)
    );
    assert!(v.initial_ok && v.healthy && v.linked);
    assert_eq!(v.initial_excess, 12_000 * USDC as i64);

    // Borrow 4,000: the debt, the pool's books and the trading account move.
    let vault = d.world.token_amount(&d.pool.usdc_vault);
    let cash = d.pool_state().ledger.cash;
    let cu_borrow = d.ok("borrow", d.borrow_ix(4_000 * USDC), SEEDS.user);
    assert_eq!(
        d.world.token_amount(&d.pool.usdc_vault),
        vault - 4_000 * USDC
    );
    assert_eq!(d.pool_state().ledger.cash, cash - 4_000 * USDC);
    assert_eq!(d.collateral(&d.keys.trade_trader), 4_000 * USDC as i64);
    assert_eq!(d.world.token_amount(&d.pool.phusd_transit), 0);
    assert_eq!(d.world.token_amount(&d.keys.trade_phusd), 0);
    assert_eq!(
        (d.pool_state().usdc_funded, d.margin_state().usdc_funded),
        (4_000 * USDC, 4_000 * USDC)
    );
    let v = d.health();
    assert_eq!(figures(&v), (12_000 * USDC, 12_750 * USDC, 0, 4_000 * USDC));
    assert_eq!(v.initial_excess, 8_000 * USDC as i64);

    // The owner trades on the trading account as delegate: nothing counted moves.
    let buy = IocOrder {
        min_base_lots_to_fill: 1_000,
        ..IocOrder::market(Side::Bid, 1_000, Some(d.world.price_ticks("SOL", 151.0)))
    };
    let order = d
        .world
        .direct_market_order(&d.user, &d.keys.trade_trader, "SOL", &buy);
    d.world
        .send_ok("delegate buys 10 SOL", vec![order], SEEDS.user);
    assert_eq!(sdk_base_lots(&d, &d.keys.trade_trader, sol), 1_000);
    assert!(
        d.collateral(&d.keys.trade_trader) < 4_000 * USDC as i64,
        "taker fee paid"
    );
    assert_eq!(
        figures(&d.health()),
        (12_000 * USDC, 12_750 * USDC, 0, 4_000 * USDC),
        "the trading account is never counted"
    );

    // Hedge margin is pool money: D and E rise by the same amount (less the
    // trade's costs on E), the trading account is not touched. A 10% carry
    // floor: a 10 SOL short (1,000 lots), its margin 15% of $1,500 (the OPEN
    // row's `hedge_margin`), deposited directly into the hedge account, on
    // the fixture's own 150-slot deposit cooldown.
    let trade_before = d.collateral(&d.keys.trade_trader);
    hedge_by_floor(&mut d, &tsla.address, 1_000);
    assert_eq!(
        d.collateral(&d.keys.trade_trader),
        trade_before,
        "the trading account is not touched"
    );
    assert_eq!(sdk_base_lots(&d, &d.keys.hedge_trader, sol), -1_000);
    let margin = 225 * USDC;
    let h = 1_000 * SOL_TICKS * SOL_TICK_SIZE;
    assert_eq!(h, 1_500 * USDC);
    let v = d.health();
    let p = v.positions[0];
    assert_eq!((p.hedged_init, p.hedged_maint), (h, h));
    // C = w_hedged · H + w · (V − H): 95% / 98% on $1,500, 80% / 85% on $13,500.
    assert_eq!(p.credit_init, credit(h, 9_500) + credit(value - h, 8_000));
    assert_eq!(p.credit_maint, credit(h, 9_800) + credit(value - h, 8_500));
    assert_eq!(
        (v.credit_init, v.credit_maint),
        (12_225 * USDC, 12_945 * USDC)
    );
    // E is Phoenix's own figure: below the margin by the fee and the fill
    // below the mark (10 SOL at $149.50 against a $150 mark: $5, fee $0.52).
    let e = {
        let hedge_trader = d.keys.hedge_trader;
        hawkeye_equity(&mut d, &hedge_trader)
    };
    assert_eq!(v.equity, e);
    assert!(
        e < margin as i64 && e > (margin - 10 * USDC) as i64,
        "E {e}"
    );
    assert_eq!(v.debt, 4_000 * USDC + margin);
    assert_eq!(
        v.initial_excess,
        (12_225 * USDC) as i64 + e - (4_000 * USDC + margin) as i64
    );
    assert_eq!(v.flags, 0);

    println!("SCENARIO | borrow CU (1 position) | {cu_borrow}");
}

// ---------------------------------------------------------------------------
// Borrowing: the limit, the ceiling, the allowlist
// ---------------------------------------------------------------------------

/// The debt `amount` of new borrowing would leave, by the pool's pure functions.
fn debt_after(d: &Desk, existing_shares: u128, amount: u64) -> u128 {
    let pool = d.pool_state();
    let mut ledger = pool.ledger;
    let mut shares = existing_shares;
    lending::add_debt(&mut ledger, &pool.lending, &mut shares, amount, d.now()).unwrap();
    ledger.debt_of(shares).unwrap()
}

#[test]
fn borrow_up_to_the_initial_limit_and_one_atom_beyond() {
    let (mut d, _) = desk(100_000 * USDC, 100);
    // An hour later the index is above 1 (the base rate runs with no debt), so
    // rounding matters: find the largest amount whose debt, rounded up, fits.
    d.set_time(T0 + 3_600);
    let limit = d.health().credit_init;
    assert_eq!(limit, 12_000 * USDC);
    let (mut lo, mut hi) = (0u64, limit + 10);
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        if debt_after(&d, 0, mid) <= u128::from(limit) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let max = lo;
    assert!(
        max <= limit && max + 2 >= limit,
        "the largest borrow is the limit within rounding: {max}"
    );
    assert!(debt_after(&d, 0, max + 1) > u128::from(limit));

    d.refuse(
        "one atom beyond the limit",
        d.borrow_ix(max + 1),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
    assert_eq!(d.margin_state().debt_shares, 0, "nothing booked");
    assert_eq!(d.collateral(&d.keys.trade_trader), 0, "nothing moved");
    d.ok("exactly the limit", d.borrow_ix(max), SEEDS.user);
    let v = d.health();
    assert_eq!(u128::from(v.debt), debt_after_existing(&d));
    assert!(v.debt <= limit);
    assert!(
        v.initial_ok && v.initial_excess >= 0 && v.initial_excess <= 2,
        "excess {}",
        v.initial_excess
    );
    // Now not one more atom.
    d.refuse(
        "one atom after the limit",
        d.borrow_ix(1),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
}

/// The account's debt now, by the pure function on the stored books.
fn debt_after_existing(d: &Desk) -> u128 {
    let pool = d.pool_state();
    let mut ledger = pool.ledger;
    lending::accrue(&mut ledger, &pool.lending, d.now()).unwrap();
    ledger.debt_of(d.margin_state().debt_shares).unwrap()
}

#[test]
fn the_borrowing_ceiling_binds_borrow_but_not_the_hedge() {
    // 10,000 USDC lent, $150,000 of collateral: the 50% ceiling binds first.
    let (mut d, _) = desk(10_000 * USDC, 1_000);
    assert_eq!(
        d.pool_state().lending.max_utilisation_bps,
        5_000,
        "the launch default"
    );
    d.refuse(
        "50% plus one atom",
        d.borrow_ix(5_000 * USDC + 1),
        SEEDS.user,
        VigilError::UtilisationCeilingExceeded,
    );
    d.ok("exactly 50%", d.borrow_ix(5_000 * USDC), SEEDS.user);
    assert_eq!(
        d.pool_state().ledger.utilisation().unwrap(),
        lending::WAD / 2
    );
    d.refuse(
        "one atom above 50%",
        d.borrow_ix(1),
        SEEDS.user,
        VigilError::UtilisationCeilingExceeded,
    );

    // The hedge instruction may draw beyond it: an 8% carry floor on
    // $150,000 is an 80 SOL short (8,000 lots, $12,000), whose margin (15%,
    // $1,800) takes the utilisation to 68%.
    let tsla = d.held[0];
    hedge_by_floor(&mut d, &tsla, 800);
    assert_eq!(d.margin_state().hedge_floor_bps[0], 800);
    assert_eq!(d.health().debt, 6_800 * USDC);
    assert_eq!(
        d.pool_state().ledger.utilisation().unwrap(),
        lending::WAD * 68 / 100
    );

    // The admin raises the ceiling through the lending-parameters setter.
    let admin = d.admin;
    let mut params: LendingParams = d.pool_state().lending;
    params.max_utilisation_bps = 10_001;
    let failed = d.world.send_err(
        "ceiling above one",
        vec![client::set_lending_params(&d.world, &admin, params)],
        SEEDS.admin,
    );
    assert_custom_error(
        "ceiling above one",
        &failed,
        0,
        error_code(VigilError::UtilisationCeilingAboveOne),
    );
    params.max_utilisation_bps = 8_000;
    d.ok(
        "ceiling 80%",
        client::set_lending_params(&d.world, &admin, params),
        SEEDS.admin,
    );
    d.ok("borrow up to 80%", d.borrow_ix(1_200 * USDC), SEEDS.user);
    d.refuse(
        "above 80%",
        d.borrow_ix(1),
        SEEDS.user,
        VigilError::UtilisationCeilingExceeded,
    );
}

#[test]
fn borrow_needs_the_allowlist_while_guarded_and_the_owner_signature() {
    let (mut d, _) = desk(100_000 * USDC, 100);
    let admin = d.admin;
    let user = d.user;
    d.ok(
        "revoke_owner",
        client::revoke_owner(&d.world, &admin, &user),
        SEEDS.admin,
    );
    d.refuse(
        "revoked while guarded",
        d.borrow_ix(USDC),
        SEEDS.user,
        VigilError::NotAllowlisted,
    );
    d.ok(
        "guard off",
        client::set_pool_switches(&d.world, &admin, false, false, false),
        SEEDS.admin,
    );
    d.ok("borrow without the guard", d.borrow_ix(USDC), SEEDS.user);
    // Someone else signing in the owner's place derives another margin account.
    let outsider = d.world.add_signer("health-outsider", 10_000_000_000);
    let mut ix = d.borrow_ix(USDC);
    ix.accounts[0].pubkey = outsider;
    let failed = d.world.send_err("outsider", vec![ix], "health-outsider");
    assert!(vigil_tests::harness::instruction_error(&failed).is_some());
    assert_eq!(d.health().debt, USDC);
}

// ---------------------------------------------------------------------------
// Freezes: no new credit, maintenance still counts, repayment always works
// ---------------------------------------------------------------------------

#[test]
fn each_freeze_reason_gives_no_new_credit_while_maintenance_still_counts() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    d.set_deposit_cooldown(0);
    d.ok("borrow", d.borrow_ix(1_000 * USDC), SEEDS.user);
    d.fund_user(100 * USDC);
    let (admin, user) = (d.admin, d.user);
    let mint = tsla.address;
    let map = d.world.perp_asset_map;
    let entry = d.entry_index("SOL") as usize;
    let at = phoenix_cpi::PERP_ASSET_MAP_HEADER_LEN + entry * phoenix_cpi::PERP_ASSET_MAP_ENTRY_LEN;
    let slot = d.world.slot();
    let calendar = client::calendar_address(&d.pool.pool);

    type Apply = Box<dyn Fn(&mut Desk)>;
    let forge = |f: fn(&mut [u8], u64)| -> Apply {
        Box::new(move |d: &mut Desk| {
            let mut account = d.world.account(&map).unwrap();
            f(
                &mut account.data[at..at + phoenix_cpi::PERP_ASSET_MAP_ENTRY_LEN],
                slot,
            );
            d.world.set_account(map, account);
        })
    };
    let status = |s: AssetStatus| -> Apply {
        Box::new(move |d: &mut Desk| {
            let ix = client::set_asset_config(&d.world, &admin, &mint, s, u64::MAX);
            d.ok("set_asset_config", ix, SEEDS.admin);
        })
    };
    // (label, apply, the flag that names the reason, C_maint expected)
    let weekend_maint = credit(15_000 * USDC, 5_500); // every session row: the lowest is WEEKEND
    let cases: Vec<(&str, Apply, u16, u64)> = vec![
        (
            "stale: three oracle writes older than 50 slots",
            forge(|e, slot| {
                for k in [0usize, 2, 3] {
                    e[48 + 16 * k..56 + 16 * k].copy_from_slice(&(slot - 51).to_le_bytes());
                }
            }),
            flag::STALE,
            12_750 * USDC,
        ),
        (
            "deviation: mark 2% above the index",
            forge(|e, _| e[40..48].copy_from_slice(&153_000u64.to_le_bytes())),
            flag::DEVIATION,
            12_750 * USDC,
        ),
        (
            "two clocks: Phoenix internal on a weekday",
            forge(|e, _| {
                e[1472] |= phoenix_cpi::ASSET_FLAG_AFTER_HOURS;
                e[1488..1496].copy_from_slice(&150_000u64.to_le_bytes());
                e[1496..1504].copy_from_slice(&((T0 + 3_600) as u64).to_le_bytes());
            }),
            flag::TWO_CLOCK_DISAGREEMENT,
            weekend_maint,
        ),
        (
            "reopen",
            forge(|e, _| e[1472] |= phoenix_cpi::ASSET_FLAG_REOPEN),
            flag::REOPEN,
            12_750 * USDC,
        ),
        (
            "calendar does not cover the instant",
            // Forged: coverage may only grow, so no instruction can shrink it.
            Box::new(move |d: &mut Desk| {
                let mut account = d.world.account(&calendar).unwrap();
                let tomorrow = (T0 / 86_400 + 1) as u32;
                account.data[40..44].copy_from_slice(&tomorrow.to_le_bytes());
                d.world.set_account(calendar, account);
            }),
            flag::CLOCK_UNAVAILABLE,
            weekend_maint,
        ),
        (
            "corporate-action window (admin)",
            Box::new(move |d: &mut Desk| {
                let w = TimeWindow {
                    start: T0 - 60,
                    end: T0 + 3_600,
                };
                let ix = client::set_corporate_action_window(&d.world, &admin, &mint, w);
                d.ok("set_corporate_action_window", ix, SEEDS.admin);
            }),
            flag::CORPORATE_ACTION,
            12_750 * USDC,
        ),
        (
            "asset borrowing frozen",
            status(AssetStatus {
                borrowing_frozen: true,
                ..AssetStatus::default()
            }),
            flag::ASSET_FROZEN,
            12_750 * USDC,
        ),
        (
            "asset delisted",
            status(AssetStatus {
                delisted: true,
                ..AssetStatus::default()
            }),
            flag::ASSET_FROZEN,
            12_750 * USDC,
        ),
        (
            "pool borrowing paused",
            Box::new(move |d: &mut Desk| {
                let ix = client::set_pool_switches(&d.world, &admin, true, false, true);
                d.ok("pause", ix, SEEDS.admin);
            }),
            flag::POOL_PAUSED,
            12_750 * USDC,
        ),
    ];

    // Restored after each case: the map, the calendar, the asset (repayments
    // change the pool's books, so the pool is unpaused by instruction instead).
    let saved: Vec<Pubkey> = vec![map, calendar, asset_address(&d.pool.pool, &mint)];
    for (label, apply, reason, maint) in cases {
        let before = d.snapshot(&saved);
        let healthy_view = d.health();
        assert_eq!(
            healthy_view.credit_init,
            12_000 * USDC,
            "{label}: positive control before"
        );
        apply(&mut d);
        let v = d.health();
        assert_ne!(v.flags & reason, 0, "{label}: flag");
        assert_ne!(v.flags & flag::BORROWING_FROZEN, 0, "{label}: frozen");
        assert_eq!(v.credit_init, 0, "{label}: no new credit");
        assert_eq!(v.credit_maint, maint, "{label}: maintenance still counts");
        assert!(
            v.healthy && !v.initial_ok,
            "{label}: healthy, not at the initial level"
        );
        let borrow_code = if reason == flag::POOL_PAUSED {
            VigilError::BorrowingPaused
        } else {
            VigilError::InitialHealthViolated
        };
        d.refuse(
            &format!("{label}: borrow"),
            d.borrow_ix(1),
            SEEDS.user,
            borrow_code,
        );
        d.refuse(
            &format!("{label}: withdraw_from_trade"),
            d.withdraw_from_trade_ix(1),
            SEEDS.user,
            VigilError::InitialHealthViolated,
        );
        let source = d.user_token(&tsla);
        let held = d.held.clone();
        let withdraw = client::withdraw_collateral_with_health(
            &d.world,
            &user,
            &mint,
            &tsla.owner,
            &source,
            1,
            &held,
        );
        let code = if reason == flag::CORPORATE_ACTION {
            VigilError::CorporateActionWithdrawalBlocked
        } else {
            VigilError::InitialHealthViolated
        };
        d.refuse(
            &format!("{label}: withdraw_collateral"),
            withdraw,
            SEEDS.user,
            code,
        );
        // Repayment is never blocked.
        d.ok(
            &format!("{label}: repay from the wallet"),
            d.repay_ix(USDC, RepaySource::Wallet),
            SEEDS.user,
        );
        d.ok(
            &format!("{label}: repay from the trading account"),
            d.repay_ix(USDC, RepaySource::TradeAccount),
            SEEDS.user,
        );
        // Undo: the same accounts as before (and the clock), then the positive control.
        for (key, account) in saved.iter().zip(before) {
            d.world.set_account(*key, account.expect("saved account"));
        }
        d.ok(
            "unpause",
            client::set_pool_switches(&d.world, &admin, true, false, false),
            SEEDS.admin,
        );
        assert_eq!(d.health().credit_init, 12_000 * USDC, "{label}: restored");
        d.ok(
            &format!("{label}: borrow after the undo"),
            d.borrow_ix(2 * USDC),
            SEEDS.user,
        );
    }
}

// ---------------------------------------------------------------------------
// Repayment
// ---------------------------------------------------------------------------

#[test]
fn repay_from_the_wallet_and_from_the_trading_account_capped_at_the_debt() {
    let (mut d, _) = desk(100_000 * USDC, 100);
    d.set_deposit_cooldown(0);
    d.fund_user(10_000 * USDC);
    d.refuse(
        "nothing owed",
        d.repay_ix(USDC, RepaySource::Wallet),
        SEEDS.user,
        VigilError::NoDebt,
    );
    d.refuse(
        "zero",
        d.repay_ix(0, RepaySource::Wallet),
        SEEDS.user,
        VigilError::ZeroAmount,
    );
    d.ok("borrow 2,000", d.borrow_ix(2_000 * USDC), SEEDS.user);

    // From the wallet, partly.
    let (wallet, vault, cash) = (
        d.world.token_amount(&d.user_usdc),
        d.world.token_amount(&d.pool.usdc_vault),
        d.pool_state().ledger.cash,
    );
    let cu_wallet = d.ok(
        "repay 500 from the wallet",
        d.repay_ix(500 * USDC, RepaySource::Wallet),
        SEEDS.user,
    );
    assert_eq!(d.world.token_amount(&d.user_usdc), wallet - 500 * USDC);
    assert_eq!(d.world.token_amount(&d.pool.usdc_vault), vault + 500 * USDC);
    assert_eq!(d.pool_state().ledger.cash, cash + 500 * USDC);
    assert_eq!(d.health().debt, 1_500 * USDC);
    // More than owed: only the debt leaves the wallet, the excess stays there.
    let wallet = d.world.token_amount(&d.user_usdc);
    d.ok(
        "repay 5,000 owing 1,500",
        d.repay_ix(5_000 * USDC, RepaySource::Wallet),
        SEEDS.user,
    );
    assert_eq!(d.world.token_amount(&d.user_usdc), wallet - 1_500 * USDC);
    assert_eq!((d.health().debt, d.margin_state().debt_shares), (0, 0));
    assert_eq!(d.pool_state().ledger.total_debt_shares, 0);
    d.refuse(
        "nothing owed any more",
        d.repay_ix(USDC, RepaySource::Wallet),
        SEEDS.user,
        VigilError::NoDebt,
    );

    // From the trading account: Phoenix withdraw, Ember, the pool. The first
    // 2,000 borrowed are still there (repaid from the wallet).
    d.ok("borrow 3,000", d.borrow_ix(3_000 * USDC), SEEDS.user);
    d.ok(
        "repay 1,000 from the wallet",
        d.repay_ix(1_000 * USDC, RepaySource::Wallet),
        SEEDS.user,
    );
    assert_eq!(d.collateral(&d.keys.trade_trader), 5_000 * USDC as i64);
    let (vault, defunded) = (
        d.world.token_amount(&d.pool.usdc_vault),
        d.pool_state().usdc_defunded,
    );
    let cu_trade = d.ok(
        "repay 500 from the trading account",
        d.repay_ix(500 * USDC, RepaySource::TradeAccount),
        SEEDS.user,
    );
    assert_eq!(d.collateral(&d.keys.trade_trader), 4_500 * USDC as i64);
    assert_eq!(d.world.token_amount(&d.pool.usdc_vault), vault + 500 * USDC);
    assert_eq!(d.pool_state().usdc_defunded, defunded + 500 * USDC);
    assert_eq!(d.health().debt, 1_500 * USDC);
    // More than owed from the trading account: only the debt is withdrawn,
    // the excess stays in the trading account.
    d.ok(
        "repay 10,000 from the trading account owing 1,500",
        d.repay_ix(10_000 * USDC, RepaySource::TradeAccount),
        SEEDS.user,
    );
    assert_eq!(d.collateral(&d.keys.trade_trader), 3_000 * USDC as i64);
    assert_eq!(d.health().debt, 0);
    assert_eq!(d.world.token_amount(&d.pool.phusd_transit), 0);
    assert_eq!(d.world.token_amount(&d.keys.trade_phusd), 0);

    // A Phoenix withdrawal fee, forged in the withdraw queue header: the debt
    // falls by what reached the pool, measured, never by what was asked.
    d.set_withdrawal_fee(500_000);
    d.ok("borrow 1,000", d.borrow_ix(1_000 * USDC), SEEDS.user);
    let (vault, debt, trade) = (
        d.world.token_amount(&d.pool.usdc_vault),
        d.health().debt,
        d.collateral(&d.keys.trade_trader),
    );
    d.ok(
        "repay 400 from the trading account, fee set",
        d.repay_ix(400 * USDC, RepaySource::TradeAccount),
        SEEDS.user,
    );
    let reached = d.world.token_amount(&d.pool.usdc_vault) - vault;
    let charged = (trade - d.collateral(&d.keys.trade_trader)) as u64 - reached;
    assert_eq!(
        debt - d.health().debt,
        reached,
        "the debt falls by what reached the pool"
    );
    println!("REPAY | Phoenix withdrawal fee forged at 500,000 quote lots | asked 400 USDC | reached the pool {reached} | charged {charged}");
    println!("REPAY | CU | wallet {cu_wallet} | trading account {cu_trade}");
}

#[test]
fn repayment_is_never_blocked() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    d.set_deposit_cooldown(0);
    d.fund_user(1_000 * USDC);
    d.ok("borrow", d.borrow_ix(5_000 * USDC), SEEDS.user);
    let (admin, user, mint) = (d.admin, d.user, tsla.address);
    // Everything that can stop borrowing, at once.
    d.ok(
        "pause",
        client::set_pool_switches(&d.world, &admin, true, true, true),
        SEEDS.admin,
    );
    let s = AssetStatus {
        deposits_paused: true,
        borrowing_frozen: true,
        delisted: true,
    };
    d.ok(
        "freeze and delist",
        client::set_asset_config(&d.world, &admin, &mint, s, u64::MAX),
        SEEDS.admin,
    );
    let w = TimeWindow {
        start: T0 - 60,
        end: T0 + 3_600,
    };
    d.ok(
        "corporate action",
        client::set_corporate_action_window(&d.world, &admin, &mint, w),
        SEEDS.admin,
    );
    d.ok(
        "revoke allowlist",
        client::revoke_owner(&d.world, &admin, &user),
        SEEDS.admin,
    );
    // The delegate revoked (migrated with the recovery slice: the admin's
    // `revoke_delegate` is gone, `sweep` revokes): the stock gaps so far that
    // even a full hedge would leave the account unhealthy, a third party
    // opens the sweep, then the price comes back. The account stays
    // `Sweeping`: repayment must work there too.
    d.set_price("SOL", Some(40_000));
    d.ok("sweep opened", d.sweep_ix(None), SEEDS.keeper);
    assert_eq!(
        d.world.trader(&d.keys.trade_trader).position_authority,
        d.keys.trade_authority
    );
    assert_eq!(d.margin_state().recovery, vigil::RecoveryState::Sweeping);
    d.set_price("SOL", None);
    d.refuse(
        "borrow is blocked",
        d.borrow_ix(1),
        SEEDS.user,
        VigilError::NotAllowlisted,
    );
    d.ok(
        "repay from the wallet",
        d.repay_ix(1_000 * USDC, RepaySource::Wallet),
        SEEDS.user,
    );
    d.ok(
        "repay from the trading account",
        d.repay_ix(4_000 * USDC, RepaySource::TradeAccount),
        SEEDS.user,
    );
    assert_eq!(d.health().debt, 0);
    // With no debt, collateral leaves whatever the freezes (it always succeeds).
    let source = d.user_token(&tsla);
    d.ok(
        "withdraw all collateral",
        client::withdraw_collateral(&d.world, &user, &mint, &tsla.owner, &source, 100 * TSLA),
        SEEDS.user,
    );
    assert_eq!(d.world.token_amount(&source), 100 * TSLA);
}

// ---------------------------------------------------------------------------
// Withdrawals at the limit
// ---------------------------------------------------------------------------

#[test]
fn cash_leaves_the_trading_account_whenever_the_initial_condition_holds() {
    let (mut d, _) = desk(100_000 * USDC, 100);
    d.set_deposit_cooldown(0);
    // Borrow to 1 USDC below the limit: the cash is not counted, so all of it can leave.
    d.ok("borrow 11,999", d.borrow_ix(11_999 * USDC), SEEDS.user);
    let before = figures(&d.health());
    let wallet = d.world.token_amount(&d.user_usdc);
    let cu = d.ok(
        "withdraw all the cash but 1 USDC",
        d.withdraw_from_trade_ix(11_998 * USDC),
        SEEDS.user,
    );
    assert_eq!(d.world.token_amount(&d.user_usdc), wallet + 11_998 * USDC);
    assert_eq!(d.collateral(&d.keys.trade_trader), USDC as i64);
    assert_eq!(figures(&d.health()), before, "the cash was never counted");
    // Below the initial level (a 1.3% price fall): no cash leaves, even 1 atom.
    d.set_price("SOL", Some(148_000));
    let v = d.health();
    assert!(!v.initial_ok && v.healthy, "{v:?}");
    d.refuse(
        "1 atom below the initial level",
        d.withdraw_from_trade_ix(1),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
    // Positive control: the price back, the same withdrawal passes.
    d.set_price("SOL", Some(SOL_TICKS));
    d.ok(
        "1 atom at the initial level",
        d.withdraw_from_trade_ix(1),
        SEEDS.user,
    );
    // The destination must be the owner's USDC account.
    let other = d.lender_usdc;
    let ix = client::withdraw_from_trade(&d.world, &d.user, &other, &d.held.clone(), 1);
    d.refuse(
        "someone else's USDC account",
        ix,
        SEEDS.user,
        VigilError::TokenAccountMismatch,
    );
    println!("WITHDRAW_FROM_TRADE | CU (1 position) | {cu}");
}

#[test]
fn collateral_leaves_at_the_initial_limit_and_not_one_unit_beyond() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    d.ok("borrow 6,000", d.borrow_ix(6_000 * USDC), SEEDS.user);
    let (user, mint) = (d.user, tsla.address);
    let source = d.user_token(&tsla);
    let held = d.held.clone();
    // C_init(q) = floor(floor(q · 1.5) · 0.8) micro-USD for q raw units: the
    // smallest q whose credit covers D = 6,000 USDC.
    let c_init = |q: u64| (q * 3 / 2) * 8 / 10;
    let debt = d.health().debt;
    let (mut lo, mut hi) = (0u64, 100 * TSLA);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if c_init(mid) >= debt {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    let q_min = lo;
    assert!(c_init(q_min) >= debt && c_init(q_min - 1) < debt);
    let max_out = 100 * TSLA - q_min;
    let withdraw = |d: &Desk, amount: u64| {
        client::withdraw_collateral_with_health(
            &d.world,
            &user,
            &mint,
            &tsla.owner,
            &source,
            amount,
            &held,
        )
    };
    d.refuse(
        "one unit beyond",
        withdraw(&d, max_out + 1),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
    let cu = d.ok("exactly the limit", withdraw(&d, max_out), SEEDS.user);
    let v = d.health();
    assert_eq!(v.positions[0].amount, q_min);
    assert_eq!(
        v.credit_init,
        c_init(q_min),
        "the on-chain credit is the independent one"
    );
    assert!(v.initial_ok && v.initial_excess < 2);
    d.refuse(
        "one more unit",
        withdraw(&d, 1),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
    println!("WITHDRAW_COLLATERAL | CU at the limit (1 position) | {cu}");
}

#[test]
fn a_corporate_action_window_blocks_collateral_withdrawal_only_while_debt_is_owed() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    d.fund_user(1_000 * USDC);
    d.ok("borrow 100", d.borrow_ix(100 * USDC), SEEDS.user);
    let (admin, user, mint) = (d.admin, d.user, tsla.address);
    let source = d.user_token(&tsla);
    let held = d.held.clone();
    let w = TimeWindow {
        start: T0 - 60,
        end: T0 + 3_600,
    };
    d.ok(
        "window",
        client::set_corporate_action_window(&d.world, &admin, &mint, w),
        SEEDS.admin,
    );
    let withdraw = |d: &Desk| {
        client::withdraw_collateral_with_health(
            &d.world,
            &user,
            &mint,
            &tsla.owner,
            &source,
            TSLA,
            &held,
        )
    };
    d.refuse(
        "window open, debt owed",
        withdraw(&d),
        SEEDS.user,
        VigilError::CorporateActionWithdrawalBlocked,
    );
    d.ok(
        "repay all",
        d.repay_ix(1_000 * USDC, RepaySource::Wallet),
        SEEDS.user,
    );
    d.ok("window open, no debt", withdraw(&d), SEEDS.user);
    // The open window also freezes borrowing against the asset.
    d.refuse(
        "borrow inside the window",
        d.borrow_ix(100 * USDC),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
    // Positive control of the rule's scope: window closed, debt owed again, it passes.
    d.ok(
        "close window",
        client::set_corporate_action_window(&d.world, &admin, &mint, TimeWindow::default()),
        SEEDS.admin,
    );
    d.ok("borrow 100", d.borrow_ix(100 * USDC), SEEDS.user);
    d.ok("window closed, debt owed", withdraw(&d), SEEDS.user);
}

// ---------------------------------------------------------------------------
// Interest on real debt
// ---------------------------------------------------------------------------

#[test]
fn interest_accrues_on_real_debt_over_warped_time_and_the_reserve_grows() {
    let (mut d, _) = desk(100_000 * USDC, 1_000);
    d.ok("borrow 40,000", d.borrow_ix(40_000 * USDC), SEEDS.user);
    let shares = d.margin_state().debt_shares;
    let start = d.pool_state();
    assert_eq!(start.ledger.reserve_scaled, 0);

    // Thirty days later (no Phoenix refresh: the fixture cannot replay a jump that large).
    let later = T0 + 30 * 86_400;
    d.set_time(later);
    let mut expected = start.ledger;
    let accrual = lending::accrue(&mut expected, &start.lending, later).unwrap();
    let owed = expected.debt_of(shares).unwrap();
    // 40% utilisation: 2% + 10% · 40/80 = 7% a year, about 230 USDC over 30 days.
    assert!(
        owed > 40_229 * USDC as u128 && owed < 40_232 * USDC as u128,
        "owed {owed}"
    );
    assert_eq!(
        u128::from(d.health().debt),
        owed,
        "view_health = the pure function"
    );
    let outsider = d.world.add_signer("health-accruer", 10_000_000_000);
    d.ok(
        "accrue",
        client::accrue(&d.world, &outsider),
        "health-accruer",
    );
    let books = d.pool_state().ledger;
    assert_eq!(books, expected);
    assert!(books.reserve_scaled > 0);
    assert_eq!(books.reserve_scaled, accrual.reserve_scaled);
    assert_eq!(
        accrual.reserve_scaled,
        accrual.interest_scaled / 10,
        "reserve factor 10%"
    );

    // Repay it all from the wallet; the lender redeems more than it lent.
    d.fund_user(50_000 * USDC);
    d.ok(
        "repay all",
        d.repay_ix(50_000 * USDC, RepaySource::Wallet),
        SEEDS.user,
    );
    assert_eq!(d.health().debt, 0);
    let books = d.pool_state().ledger;
    assert_eq!(books.total_debt_shares, 0);
    assert_eq!(u128::from(books.cash), 60_000 * USDC as u128 + owed);
    let lender = d.lender;
    let position: vigil::state::LenderPosition = client::read_account(
        &d.world,
        &client::lender_position_address(&d.pool.pool, &lender),
    );
    let lender_usdc = d.lender_usdc;
    d.ok(
        "redeem all",
        client::redeem(&d.world, &lender, &lender_usdc, position.shares),
        SEEDS.lender,
    );
    let paid = d.world.token_amount(&d.lender_usdc);
    let interest = (owed - 40_000 * USDC as u128) as u64;
    let reserve = lending::unscale(d.pool_state().ledger.reserve_scaled, false) as u64;
    assert!(paid > 100_000 * USDC, "the lender earned interest: {paid}");
    assert!(
        paid <= 100_000 * USDC + interest - reserve + 1,
        "the reserve stays in the pool"
    );
    println!(
        "INTEREST | 40,000 USDC for 30 days | owed {owed} | reserve {reserve} | lender paid {paid}"
    );
}

// ---------------------------------------------------------------------------
// Hedge relief: only a short, only in the hedge account, never counted twice
// ---------------------------------------------------------------------------

/// Byte offset of the hedge account's position entry on perp `asset_id`.
fn position_entry(d: &Desk, asset_id: u64) -> usize {
    let data = d.world.account_data(&d.keys.hedge_trader);
    let len = u64::from_le_bytes(data[224..232].try_into().unwrap()) as usize;
    (0..len)
        .map(|i| phoenix_cpi::TRADER_POSITION_ENTRIES_START + 40 * i)
        .find(|&at| u64::from_le_bytes(data[at..at + 8].try_into().unwrap()) == asset_id)
        .expect("a position on the perp")
}

/// Since the hedging slice no instruction can open a long in the hedge
/// account (`rebalance_hedge` only sells to grow and buys reduce-only), so
/// the long is produced with `set_account`: the short `rebalance_hedge`
/// opened, its signs flipped (base and virtual quote lots).
#[test]
fn a_long_in_the_hedge_account_gives_no_relief() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    let before = d.health();
    hedge_by_floor(&mut d, &tsla.address, 1_000);
    let sol = u64::from(d.entry_index("SOL"));
    assert_eq!(sdk_base_lots(&d, &d.keys.hedge_trader, sol), -1_000);
    let short = d.world.account(&d.keys.hedge_trader).unwrap();
    let at = position_entry(&d, sol);
    let mut long = short.clone();
    for field in [at + 8, at + 16] {
        let v = i64::from_le_bytes(long.data[field..field + 8].try_into().unwrap());
        long.data[field..field + 8].copy_from_slice(&(-v).to_le_bytes());
    }
    d.world.set_account(d.keys.hedge_trader, long);
    assert_eq!(sdk_base_lots(&d, &d.keys.hedge_trader, sol), 1_000);
    let v = d.health();
    assert_eq!(
        (v.positions[0].hedged_init, v.positions[0].hedged_maint),
        (0, 0)
    );
    assert_eq!(
        (v.credit_init, v.credit_maint),
        (before.credit_init, before.credit_maint)
    );
    // Positive control: the short gives relief.
    d.world.set_account(d.keys.hedge_trader, short);
    let v = d.health();
    assert_eq!(
        v.positions[0].hedged_init,
        1_000 * SOL_TICKS * SOL_TICK_SIZE
    );
    assert!(v.credit_init > before.credit_init);
}

#[test]
fn a_short_counts_once_for_the_first_position_on_its_perp_and_never_for_another_perp() {
    let (mut d, _) = desk(100_000 * USDC, 100);
    let other = synthetic_mint("SYN-SOL", 0x51, 6);
    d.list(&other, "SOL");
    d.deposit(&other, 100_000_000); // 100 units at $150
    let btc_linked = synthetic_mint("SYN-BTC", 0x52, 6);
    d.list(&btc_linked, "BTC");
    d.deposit(&btc_linked, 1_000_000); // 1 unit at $100,000
    let tsla = d.held[0];
    hedge_by_floor(&mut d, &tsla, 1_000);
    let v = d.health();
    let h = 1_000 * SOL_TICKS * SOL_TICK_SIZE;
    assert_eq!(v.positions.len(), 3);
    assert_eq!(
        v.positions[0].hedged_maint, h,
        "first position on SOL takes the short"
    );
    assert_eq!(
        v.positions[1].hedged_maint, 0,
        "second position on SOL: already given"
    );
    assert_eq!(
        v.positions[2].hedged_maint, 0,
        "a BTC-linked position: no SOL short counts"
    );
    let total: u64 = v.positions.iter().map(|p| p.credit_init).sum();
    assert_eq!(v.credit_init, total);
    // So the second SOL position cannot be hedged on its own: its short
    // would count for the first.
    d.ok(
        "floor on the second",
        d.floor_ix(&other.address, 1_000),
        SEEDS.user,
    );
    d.refuse(
        "rebalance the second position on SOL",
        d.rebalance_ix(&other.address),
        SEEDS.keeper,
        VigilError::HedgePerpShared,
    );
}

// ---------------------------------------------------------------------------
// Below maintenance after a price drop
// ---------------------------------------------------------------------------

#[test]
fn an_account_below_maintenance_is_unhealthy_refused_every_risk_adding_action_and_can_repay() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    d.set_deposit_cooldown(0);
    d.fund_user(5_000 * USDC);
    d.ok("borrow 11,000", d.borrow_ix(11_000 * USDC), SEEDS.user);
    assert!(d.health().healthy);
    // SOL from $150 to $100: the collateral is worth $10,000, C_maint $8,500 < D.
    d.set_price("SOL", Some(100_000));
    let v = d.health();
    assert_eq!(
        (v.positions[0].value, v.credit_maint, v.credit_init),
        (10_000 * USDC, 8_500 * USDC, 8_000 * USDC)
    );
    assert!(!v.healthy && !v.initial_ok);
    let (user, mint) = (d.user, tsla.address);
    let source = d.user_token(&tsla);
    let held = d.held.clone();
    d.refuse(
        "borrow",
        d.borrow_ix(1),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
    d.refuse(
        "withdraw_from_trade",
        d.withdraw_from_trade_ix(1),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
    let w = client::withdraw_collateral_with_health(
        &d.world,
        &user,
        &mint,
        &tsla.owner,
        &source,
        1,
        &held,
    );
    d.refuse(
        "withdraw_collateral",
        w,
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
    // Repayment works from both sources and restores health.
    d.ok(
        "repay 2,000 from the wallet",
        d.repay_ix(2_000 * USDC, RepaySource::Wallet),
        SEEDS.user,
    );
    d.ok(
        "repay 1,000 from the trading account",
        d.repay_ix(1_000 * USDC, RepaySource::TradeAccount),
        SEEDS.user,
    );
    let v = d.health();
    assert_eq!(v.debt, 8_000 * USDC);
    assert!(
        v.healthy && v.initial_ok,
        "C_init 8,000 covers D 8,000 exactly"
    );
    d.ok(
        "withdraw 1 atom of cash at the initial level",
        d.withdraw_from_trade_ix(1),
        SEEDS.user,
    );
}

// ---------------------------------------------------------------------------
// view_health: read-only, and the session override never reaches a state change
// ---------------------------------------------------------------------------

#[test]
fn the_session_override_answers_what_ifs_and_never_reaches_a_state_change() {
    let (mut d, _) = desk(100_000 * USDC, 100);
    let value = 15_000 * USDC;
    // Each forced session at today's prices (OPEN 80%, EXTENDED 70%, NIGHT 60%, WEEKEND 50%, EVENT 40%).
    for (code, w, session) in [
        (0u8, 8_000, 0u8),
        (1, 7_000, 1),
        (2, 6_000, 2),
        (3, 5_000, 3),
        (4, 4_000, 2),
    ] {
        let (v, _) = d.view(Some(code));
        assert_eq!(v.credit_init, credit(value, w), "override {code}");
        assert_eq!(
            (v.session, v.next_session, v.session_override),
            (session, session, code)
        );
        assert_ne!(v.flags & flag::SESSION_OVERRIDE, 0);
        assert_eq!(
            v.flags & flag::TWO_CLOCK_DISAGREEMENT,
            0,
            "the hypothetical clocks agree"
        );
        assert_eq!(v.flags & flag::EVENT_ACTIVE != 0, code == 4);
    }
    let failed = d
        .world
        .send_err("override 5", vec![d.view_ix(Some(5))], SEEDS.user);
    assert_custom_error(
        "override 5",
        &failed,
        0,
        error_code(VigilError::InvalidSessionOverride),
    );

    // The view has no signer and no writable account, and changes nothing.
    let ix = d.view_ix(Some(3));
    assert!(ix.accounts.iter().all(|m| !m.is_signer && !m.is_writable));
    let watched: Vec<Pubkey> = ix.accounts.iter().map(|m| m.pubkey).collect();
    let before = d.snapshot(&watched);
    d.view(Some(3));
    assert_eq!(d.snapshot(&watched), before);

    // A weekday night: the real session is NIGHT (60%); the OPEN what-if says 80%.
    d.set_time(utc(2026, 12, 3, 3, 0));
    d.warp_by(10);
    let real = d.health();
    assert_eq!((real.session, real.credit_init), (2, credit(value, 6_000)));
    let what_if = d.view(Some(0)).0;
    assert_eq!(what_if.credit_init, credit(value, 8_000));
    // Borrowing follows the real clock: above the NIGHT limit is refused.
    d.refuse(
        "borrow above the real limit",
        d.borrow_ix(9_001 * USDC),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
    d.ok(
        "borrow under the real limit",
        d.borrow_ix(8_999 * USDC),
        SEEDS.user,
    );

    // No state-changing instruction of the IDL takes a session override.
    let idl: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            vigil_tests::harness::repo_root().join("docs/contracts/vigil.idl.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let mut with_override = Vec::new();
    for ix in idl["instructions"].as_array().unwrap() {
        let args = ix["args"].as_array().unwrap();
        if args.iter().any(|a| a["name"] == "session_override") {
            with_override.push(ix["name"].as_str().unwrap().to_string());
            fn flat(accounts: &serde_json::Value, out: &mut Vec<serde_json::Value>) {
                for a in accounts.as_array().unwrap() {
                    if a.get("accounts").is_some() {
                        flat(&a["accounts"], out);
                    } else {
                        out.push(a.clone());
                    }
                }
            }
            let mut accounts = Vec::new();
            flat(&ix["accounts"], &mut accounts);
            for a in accounts {
                assert!(
                    a.get("writable").is_none() && a.get("signer").is_none(),
                    "{a}"
                );
            }
        }
    }
    assert_eq!(with_override, vec!["view_health"]);
}

#[test]
fn an_unlinked_account_has_no_hedge_and_no_equity() {
    let mut d = Desk::new(100_000 * USDC);
    // A second owner, margin account opened, never linked.
    let other = d.world.add_signer("health-unlinked", 10_000_000_000);
    let admin = d.admin;
    d.ok(
        "allow",
        client::allow_owner(&d.world, &admin, &other),
        SEEDS.admin,
    );
    d.ok(
        "open",
        client::open_margin_account(&d.world, &other),
        "health-unlinked",
    );
    let ix = client::view_health(&d.world, &other, &[], None);
    let meta = d.world.send_ok("view unlinked", vec![ix], SEEDS.user);
    let v = vigil_tests::desk::decode_health(&meta.return_data.data);
    assert_eq!(figures(&v), (0, 0, 0, 0));
    assert_ne!(v.flags & flag::NOT_LINKED, 0);
    assert!(!v.linked && v.initial_ok && v.healthy);
    let b = client::borrow(&d.world, &other, &[], USDC);
    let failed = d
        .world
        .send_err("borrow unlinked", vec![b], "health-unlinked");
    assert!(vigil_tests::harness::instruction_error(&failed).is_some());
}

// ---------------------------------------------------------------------------
// Account substitution
// ---------------------------------------------------------------------------

#[test]
fn health_refuses_accounts_that_are_not_the_recorded_ones() {
    let (mut d, tsla) = desk(100_000 * USDC, 100);
    let template = d.borrow_ix(USDC);
    let position_of = |key: &Pubkey| {
        template
            .accounts
            .iter()
            .position(|m| m.pubkey == *key)
            .unwrap()
    };
    let taker_trader = d.world.ctx.actor_trader("taker0");
    let other_mint = synthetic_mint("SYN-X", 0x61, 6);
    d.world.install_mint(&other_mint);
    let pairs_at = template.accounts.len() - 2 - 2;
    let cases: Vec<(&str, usize, Pubkey, VigilError)> = vec![
        (
            "a stranger's trader account as hedge account",
            position_of(&d.keys.hedge_trader),
            taker_trader,
            VigilError::MarginAccountMismatch,
        ),
        (
            "the trading account as hedge account",
            position_of(&d.keys.hedge_trader),
            d.keys.trade_trader,
            VigilError::MarginAccountMismatch,
        ),
        (
            "an account of another program as calendar",
            position_of(&client::calendar_address(&d.pool.pool)),
            d.world.usdc_mint,
            VigilError::PoolAccountMismatch,
        ),
        (
            "another mint in the pair",
            pairs_at + 1,
            other_mint.address,
            VigilError::ValuationAccountsMismatch,
        ),
        (
            "the pool as asset",
            pairs_at,
            d.pool.pool,
            VigilError::AssetNotListed,
        ),
    ];
    for (label, at, substitute, code) in cases {
        let mut ix = template.clone();
        ix.accounts[at].pubkey = substitute;
        d.refuse(label, ix, SEEDS.user, code);
    }
    // A Vigil account of another type as calendar: Anchor's discriminator check.
    let mut ix = template.clone();
    ix.accounts[position_of(&client::calendar_address(&d.pool.pool))].pubkey = d.pool.pool;
    let failed = d
        .world
        .send_err("the pool as calendar", vec![ix], SEEDS.user);
    assert_custom_error(
        "the pool as calendar",
        &failed,
        0,
        ANCHOR_ACCOUNT_DISCRIMINATOR_MISMATCH,
    );
    // A missing pair, and an extra one.
    let mut short = template.clone();
    short.accounts.drain(pairs_at..pairs_at + 2);
    let failed = d.world.send_err("pair missing", vec![short], SEEDS.user);
    assert!(vigil_tests::harness::instruction_error(&failed).is_some());
    assert_eq!(d.health().debt, 0);
    // Positive control.
    d.ok("borrow", template, SEEDS.user);
    let _ = tsla;
}

// ---------------------------------------------------------------------------
// Compute units for 1, 4 and 8 positions
// ---------------------------------------------------------------------------

fn send_cu(d: &mut Desk, label: &str, ix: Instruction, signer: &str) -> u64 {
    let meta = d
        .world
        .send_ok(label, vec![compute_unit_limit(1_400_000), ix], signer);
    program_compute_units(&meta.logs, &vigil::ID)
}

#[test]
fn compute_units_for_one_four_and_eight_positions() {
    let mut table = Vec::new();
    for n in [1usize, 4, 8] {
        let mut d = Desk::new(1_000_000 * USDC);
        d.set_deposit_cooldown(0);
        d.fund_user(100_000 * USDC);
        let tsla = d.list_tslax();
        d.deposit(&tsla, 100 * TSLA);
        let symbols = ["SOL", "ETH", "BTC"];
        for i in 1..n {
            let mint = synthetic_mint(&format!("SYN-{i}"), 0x70 + i as u8, 6);
            d.list(&mint, symbols[i % 3]);
            d.deposit(&mint, 10_000_000);
        }
        assert_eq!(d.held.len(), n);
        // A short in the hedge account, so that Hawkeye and the position
        // read have work: a 5% floor, 500 lots.
        hedge_by_floor(&mut d, &tsla.address, 500);
        let mut row = vec![];
        let view = d.view_ix(None);
        row.push((
            "view_health",
            send_cu(&mut d, "view_health", view, SEEDS.user),
        ));
        let view = d.view_ix(Some(3));
        row.push((
            "view_health (override)",
            send_cu(&mut d, "view_health override", view, SEEDS.user),
        ));
        let b = d.borrow_ix(1_000 * USDC);
        row.push(("borrow", send_cu(&mut d, "borrow", b, SEEDS.user)));
        let w = d.withdraw_from_trade_ix(100 * USDC);
        row.push((
            "withdraw_from_trade",
            send_cu(&mut d, "withdraw_from_trade", w, SEEDS.user),
        ));
        let (user, mint) = (d.user, tsla.address);
        let source = d.user_token(&tsla);
        let held = d.held.clone();
        let wc = client::withdraw_collateral_with_health(
            &d.world,
            &user,
            &mint,
            &tsla.owner,
            &source,
            TSLA,
            &held,
        );
        row.push((
            "withdraw_collateral (with debt)",
            send_cu(&mut d, "withdraw_collateral", wc, SEEDS.user),
        ));
        let r = d.repay_ix(100 * USDC, RepaySource::Wallet);
        row.push((
            "repay (wallet)",
            send_cu(&mut d, "repay wallet", r, SEEDS.user),
        ));
        let r = d.repay_ix(100 * USDC, RepaySource::TradeAccount);
        row.push((
            "repay (trading account)",
            send_cu(&mut d, "repay trade", r, SEEDS.user),
        ));
        // `rebalance_hedge`'s own figures are in tests/hedge.rs.
        // Hawkeye alone, top level, on the same hedge account.
        let hawkeye = phoenix_cpi::hawkeye::view_margin(
            &d.world.perp_asset_map,
            &d.keys.hedge_trader,
            d.world.trader_index.index(),
        );
        let meta = d.world.send_ok("hawkeye", vec![hawkeye], SEEDS.user);
        row.push((
            "Hawkeye ViewMargin (top level)",
            program_compute_units(&meta.logs, &HAWKEYE_PROGRAM_ID),
        ));
        table.push((n, row));
    }
    for (n, row) in &table {
        for (label, cu) in row {
            println!("CU | {label} | {n} positions | {cu}");
        }
    }
    // Every instruction fits the limits recommended in the interface document.
    for (n, row) in &table {
        for (label, cu) in row {
            assert!(*cu < 400_000, "{label} with {n} positions: {cu}");
        }
    }
}
