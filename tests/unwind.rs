//! The atomic unwind (P15) on LiteSVM: an owner with a debt and no USDC
//! sells escrowed shares and repays with the proceeds in **one**
//! transaction: `begin_unwind(amount)` (the shares leave the escrow, no
//! health check), the swap, `repay(amount, Wallet)`, `end_unwind()` (the
//! check `withdraw_collateral` makes with debt, made last).
//!
//! The swap is a stand-in for any venue: the owner transfers the shares to
//! a "market" account and the market's signer sends USDC back, as two plain
//! top-level token transfers (Token-2022 `TransferChecked` for TSLAx, SPL
//! Token `Transfer` for USDC). No DEX program is involved.
//!
//! The desk of `vigil_tests::desk`: 100 TSLAx (8 decimals, multiplier 1.0)
//! on the fixture's SOL perp, tier-0 weights `OPEN` 80% / 85%, `EVENT`
//! 40% / 45%, hedged 95% / 98%; 12,000 USDC borrowed (the weekday limit at
//! $150). `E` is the hedge account's equity only: the borrowed USDC sitting
//! in the trading account never counts. Every refusal sits next to a
//! positive control, and every refusal leaves the watched accounts
//! byte-identical. Figures are written out here and printed with the prefix
//! `UNWIND |` for `docs/unwind.md`.
//!
//! The CPI cases need the test-only forwarder program, built with the
//! program by `scripts/build-programs.sh` (or `cargo build-sbf
//! --manifest-path tests/cpi-forwarder/Cargo.toml`); without it they fail
//! with that command in the message.

use std::collections::BTreeSet;

use anchor_lang::{AnchorDeserialize, Discriminator};
use litesvm::types::TransactionMetadata;
use phoenix_cpi::SPL_TOKEN_PROGRAM_ID;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use vigil::error::VigilError;
use vigil::events::HedgeRebalanced;
use vigil::state::{AssetStatus, RecoveryState, TimeWindow};
use vigil_tests::client::{self, error_code, UnwindPlan, INSTRUCTIONS_SYSVAR_ID};
use vigil_tests::desk::{Desk, HealthView, SEEDS, USDC};
use vigil_tests::harness::{
    assert_custom_error, associated_token_address, check_cpi_forwarder, compute_unit_limit,
    cpi_forwarder_path, create_ata_idempotent, repo_root,
};
use vigil_tests::mints::{base64_decode, MintFixture};

/// One TSLAx (8 decimals).
const TSLA: u64 = 100_000_000;
/// All the shares of the desk.
const N: u64 = 100 * TSLA;
/// The loan: the weekday limit at $150 (80% of $15,000).
const LIMIT: u64 = 12_000 * USDC;
/// Tier-0 initial weights, bps.
const W_OPEN: u64 = 8_000;
const W_EVENT: u64 = 4_000;
const MARKET: &str = "unwind-market";
/// The compute budget every unwind transaction sets first.
const BUDGET: u32 = 1_400_000;
/// Instruction indices of a plain unwind: budget, begin, two transfers,
/// repay (4), end.
const AT_BEGIN: u8 = 1;
const AT_END: u8 = 5;
/// The CPI forwarder's program id in the test world.
const FORWARDER: Pubkey = Pubkey::new_from_array([0xF0; 32]);

// ---------------------------------------------------------------------------
// The market stand-in and the desk
// ---------------------------------------------------------------------------

struct Market {
    key: Pubkey,
    shares: Pubkey,
    usdc: Pubkey,
}

/// A market with a TSLAx account and 1,000,000 USDC.
fn open_market(d: &mut Desk, tsla: &MintFixture) -> Market {
    let key = d.world.add_signer(MARKET, 10_000_000_000);
    let shares = d.world.forge_token_balance(MARKET, &key, &key, tsla, 0);
    let usdc_mint = d.world.usdc_mint;
    d.world.send_ok(
        "market USDC account",
        vec![create_ata_idempotent(&key, &key, &usdc_mint)],
        MARKET,
    );
    let usdc = associated_token_address(&key, &usdc_mint);
    d.world.mint_usdc(usdc, 1_000_000 * USDC);
    Market { key, shares, usdc }
}

/// USDC atoms for `shares` raw units at `price` micro-USD per TSLAx, floored.
fn proceeds(shares: u64, price: u64) -> u64 {
    (u128::from(shares) * u128::from(price) / u128::from(TSLA)) as u64
}

/// The swap: `shares` to the market, `proceeds(shares, price)` back.
fn swap(d: &Desk, m: &Market, tsla: &MintFixture, shares: u64, price: u64) -> Vec<Instruction> {
    assert_eq!(tsla.decimals(), 8);
    let mut give = vec![12u8];
    give.extend_from_slice(&shares.to_le_bytes());
    give.push(8);
    let mut pay = vec![3u8];
    pay.extend_from_slice(&proceeds(shares, price).to_le_bytes());
    vec![
        Instruction {
            program_id: tsla.owner,
            accounts: vec![
                AccountMeta::new(d.user_token(tsla), false),
                AccountMeta::new_readonly(tsla.address, false),
                AccountMeta::new(m.shares, false),
                AccountMeta::new_readonly(d.user, true),
            ],
            data: give,
        },
        Instruction {
            program_id: SPL_TOKEN_PROGRAM_ID,
            accounts: vec![
                AccountMeta::new(m.usdc, false),
                AccountMeta::new(d.user_usdc, false),
                AccountMeta::new_readonly(m.key, true),
            ],
            data: pay,
        },
    ]
}

/// The composed unwind of `vigil_ix`: budget, `begin_unwind(sell)`, the
/// swap at `price`, `repay(repay)` from the wallet, `end_unwind`.
#[allow(clippy::too_many_arguments)]
fn unwind_ixs(
    d: &Desk,
    m: &Market,
    tsla: &MintFixture,
    sell: u64,
    price: u64,
    repay: u64,
    held_after: &[Pubkey],
) -> Vec<Instruction> {
    let plan = UnwindPlan {
        owner: d.user,
        mint: tsla.address,
        token_program: tsla.owner,
        destination: d.user_token(tsla),
        amount: sell,
        owner_usdc: d.user_usdc,
        repay,
        held_after,
        compute_unit_limit: Some(BUDGET),
    };
    client::unwind(&d.world, &plan, swap(d, m, tsla, sell, price))
}

/// A sale of `sell` at `price` whose whole proceeds are repaid, one position kept.
fn sale(d: &Desk, m: &Market, tsla: &MintFixture, sell: u64, price: u64) -> Vec<Instruction> {
    let held = d.held.clone();
    unwind_ixs(d, m, tsla, sell, price, proceeds(sell, price), &held)
}

/// 100 TSLAx deposited, 12,000 USDC borrowed (in the trading account), a market.
fn at_limit() -> (Desk, MintFixture, Market) {
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    d.deposit(&tsla, N);
    d.ok("borrow to the limit", d.borrow_ix(LIMIT), SEEDS.user);
    let m = open_market(&mut d, &tsla);
    (d, tsla, m)
}

/// Accounts whose bytes a refused transaction must leave unchanged.
fn watched(d: &Desk, tsla: &MintFixture, m: &Market) -> Vec<Pubkey> {
    vec![
        d.keys.margin_account,
        d.pool.pool,
        d.pool.usdc_vault,
        client::asset_address(&d.pool.pool, &tsla.address),
        client::escrow_address(&d.keys.margin_account, &tsla.address),
        d.user_token(tsla),
        d.user_usdc,
        m.shares,
        m.usdc,
        d.keys.trade_trader,
        d.keys.hedge_trader,
    ]
}

/// Send and require failure with `code` at instruction `index`; nothing moves.
fn refuse(
    d: &mut Desk,
    tsla: &MintFixture,
    m: &Market,
    label: &str,
    ixs: Vec<Instruction>,
    index: u8,
    code: u32,
) {
    let keys = watched(d, tsla, m);
    let before = d.snapshot(&keys);
    let failed = d.world.send_err(label, ixs, SEEDS.user);
    assert_custom_error(label, &failed, index, code);
    assert_eq!(before, d.snapshot(&keys), "{label}: nothing moved");
}

fn send(d: &mut Desk, label: &str, ixs: Vec<Instruction>) -> TransactionMetadata {
    d.world.send_ok(label, ixs, SEEDS.user)
}

/// Compute units of each top-level Vigil instruction, in order.
fn vigil_units(meta: &TransactionMetadata) -> Vec<u64> {
    let prefix = format!("Program {} consumed ", vigil::ID);
    meta.logs
        .iter()
        .filter_map(|line| line.strip_prefix(&prefix))
        .filter_map(|rest| rest.split(' ').next()?.parse().ok())
        .collect()
}

/// Distinct accounts a transaction locks: fee payer, program ids, metas.
fn unique_accounts(ixs: &[Instruction], payer: &Pubkey) -> usize {
    let mut keys = BTreeSet::from([*payer]);
    for ix in ixs {
        keys.insert(ix.program_id);
        keys.extend(ix.accounts.iter().map(|a| a.pubkey));
    }
    keys.len()
}

/// Initial (or any) credit of `raw` units at `price`, weight `w`, tier 0:
/// value and credit each floored (`valuation::token_value`, `credit_of`).
fn credit(raw: u64, price: u64, w: u64) -> u64 {
    proceeds(raw, price) * w / 10_000
}

/// The smallest sale at `market` whose proceeds, repaid, satisfy
/// `credit(N − s) + E ≥ D − proceeds(s)`. Per raw unit the condition gains
/// `market − w·price` on average (positive here) and each floor moves it by
/// less than 1 micro-USD, so below the first passing sale found by
/// bisection, nothing more than 64 units lower can pass: the scan of that
/// window gives the smallest.
fn smallest_sale(held: u64, price: u64, w: u64, equity: i64, debt: u64, market: u64) -> u64 {
    let ok = |s: u64| {
        i128::from(credit(held - s, price, w)) + i128::from(equity)
            >= i128::from(debt) - i128::from(proceeds(s, market))
    };
    assert!(!ok(0) && ok(held));
    let (mut lo, mut hi) = (0, held);
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if ok(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let first = (hi.saturating_sub(64)..=hi)
        .find(|&s| ok(s))
        .expect("hi passes");
    assert!(
        (first.saturating_sub(1_000)..first).all(|s| !ok(s)),
        "nothing below {first} passes"
    );
    first
}

fn rebalanced(meta: &TransactionMetadata) -> HedgeRebalanced {
    meta.logs
        .iter()
        .filter_map(|line| line.strip_prefix("Program data: "))
        .map(base64_decode)
        .find(|bytes| bytes.starts_with(HedgeRebalanced::DISCRIMINATOR))
        .map(|bytes| HedgeRebalanced::deserialize(&mut &bytes[8..]).expect("event layout"))
        .expect("a HedgeRebalanced event")
}

fn debt(d: &Desk) -> u64 {
    let pool = d.pool_state();
    pool.ledger
        .debt_of(d.margin_state().debt_shares)
        .expect("debt") as u64
}

fn show(label: &str, v: &HealthView) {
    println!(
        "UNWIND | {label} | C_init {} | C_maint {} | E {} | D {} | initial excess {} | initial_ok {} | healthy {} | position {}",
        v.credit_init,
        v.credit_maint,
        v.equity,
        v.debt,
        v.initial_excess,
        v.initial_ok,
        v.healthy,
        v.positions.first().map_or(0, |p| p.amount)
    );
}

// ---------------------------------------------------------------------------
// Scenarios
// ---------------------------------------------------------------------------

/// Between maintenance and initial: the smallest sale that passes, one raw
/// unit less that fails, and the transaction's accounts and compute.
#[test]
fn an_account_below_initial_sells_the_smallest_amount_that_restores_it() {
    let (mut d, tsla, m) = at_limit();
    // TSLAx falls to $145: C_init 11,600 < D 12,000 ≤ C_maint 12,325.
    d.set_price("SOL", Some(145_000));
    let v = d.health();
    show("at $145", &v);
    let p = 145 * USDC;
    assert_eq!(v.positions[0].price_init, p);
    assert_eq!(
        (v.credit_init, v.credit_maint, v.equity, v.debt),
        (11_600 * USDC, 12_325 * USDC, 0, LIMIT)
    );
    assert!(v.healthy && !v.initial_ok);
    // Today: nothing can leave the escrow, and the wallet is empty.
    let held = d.held.clone();
    let ix = client::withdraw_collateral_with_health(
        &d.world,
        &d.user,
        &tsla.address,
        &tsla.owner,
        &d.user_token(&tsla),
        1,
        &held,
    );
    refuse(
        &mut d,
        &tsla,
        &m,
        "withdraw_collateral of one raw unit",
        vec![ix],
        0,
        error_code(VigilError::InitialHealthViolated),
    );
    assert_eq!(d.world.token_amount(&d.user_usdc), 0);

    // The market buys 1% under the valuation price.
    let market = p * 99 / 100;
    let s = smallest_sale(N, p, W_OPEN, v.equity, v.debt, market);
    println!(
        "UNWIND | smallest sale at ${} | {s} raw units ({}.{:08} TSLAx) | proceeds {}",
        market as f64 / 1e6,
        s / TSLA,
        s % TSLA,
        proceeds(s, market)
    );
    let less = sale(&d, &m, &tsla, s - 1, market);
    refuse(
        &mut d,
        &tsla,
        &m,
        "one raw unit less than the smallest sale",
        less,
        AT_END,
        error_code(VigilError::InitialHealthViolated),
    );
    let ixs = sale(&d, &m, &tsla, s, market);
    let accounts = unique_accounts(&ixs, &d.user);
    // Vigil's part alone (budget, begin, repay, end): what a swap route
    // shares the transaction's account locks with.
    let ours: Vec<Instruction> = [0usize, 1, 4, 5].iter().map(|&i| ixs[i].clone()).collect();
    let vigil_part = unique_accounts(&ours, &d.user);
    println!("UNWIND | distinct accounts of the Vigil part (budget, begin, repay, end, fee payer): {vigil_part}");
    assert_eq!(vigil_part, 35);
    let (begin_n, end_n) = (ixs[1].accounts.len(), ixs[5].accounts.len());
    let meta = send(&mut d, "the smallest sale", ixs);
    let units = vigil_units(&meta);
    println!(
        "UNWIND | one position, no hedge | tx compute {} | Vigil begin/repay/end {:?} | begin_unwind {begin_n} accounts | end_unwind {end_n} accounts | {accounts} distinct accounts in the transaction",
        meta.compute_units_consumed, units
    );
    assert_eq!((begin_n, end_n), (15, 8 + 2 + 2));
    assert_eq!(units.len(), 3);

    let v = d.health();
    show("after the smallest sale", &v);
    assert!(v.initial_ok);
    assert_eq!(v.debt, LIMIT - proceeds(s, market));
    assert_eq!(v.positions[0].amount, N - s);
    assert_eq!(d.world.token_amount(&m.shares), s);
    assert_eq!(d.world.token_amount(&d.user_usdc), 0, "all proceeds repaid");
    assert_eq!(
        d.world.token_amount(&client::escrow_address(
            &d.keys.margin_account,
            &tsla.address
        )),
        N - s
    );
}

/// `begin_unwind` needs a later `end_unwind` of this program for the same
/// margin account, at the top level, with the real instructions sysvar.
#[test]
fn the_end_must_follow_for_the_same_account_from_this_program() {
    let (mut d, tsla, m) = at_limit();
    let price = 148_500_000;
    let end_missing = error_code(VigilError::UnwindEndMissing);
    let held = d.held.clone();
    let good = sale(&d, &m, &tsla, TSLA, price);

    // No end at all.
    refuse(
        &mut d,
        &tsla,
        &m,
        "begin_unwind with no end_unwind",
        good[..AT_END as usize].to_vec(),
        AT_BEGIN,
        end_missing,
    );
    // The end before the begin only (at the limit the end passes alone).
    let mut ixs = good[..AT_END as usize].to_vec();
    ixs.insert(1, good[AT_END as usize].clone());
    refuse(
        &mut d,
        &tsla,
        &m,
        "end_unwind placed before begin_unwind",
        ixs,
        AT_BEGIN + 1,
        end_missing,
    );
    // The end of another margin account (the lender's, opened here).
    let lender = d.lender;
    d.world.send_ok(
        "lender's margin account",
        vec![client::open_margin_account(&d.world, &lender)],
        SEEDS.lender,
    );
    let mut ixs = good.clone();
    ixs[AT_END as usize] = client::end_unwind(&d.world, &lender, &[]);
    refuse(
        &mut d,
        &tsla,
        &m,
        "end_unwind of another margin account",
        ixs,
        AT_BEGIN,
        end_missing,
    );
    // The same bytes and accounts sent to another program.
    let mut ixs = good.clone();
    ixs[AT_END as usize].program_id = SPL_TOKEN_PROGRAM_ID;
    refuse(
        &mut d,
        &tsla,
        &m,
        "end_unwind's bytes to another program",
        ixs,
        AT_BEGIN,
        end_missing,
    );
    // Another account where the instructions sysvar goes.
    let mut ixs = good.clone();
    *ixs[1].accounts.last_mut().expect("sysvar") = AccountMeta::new_readonly(
        solana_pubkey::pubkey!("SysvarC1ock11111111111111111111111111111111"),
        false,
    );
    refuse(
        &mut d,
        &tsla,
        &m,
        "the clock sysvar instead of the instructions sysvar",
        ixs,
        AT_BEGIN,
        end_missing,
    );
    let mut ixs = good.clone();
    ixs[1].accounts.pop();
    refuse(
        &mut d,
        &tsla,
        &m,
        "no remaining account",
        ixs,
        AT_BEGIN,
        end_missing,
    );
    assert_eq!(
        good[1].accounts.last(),
        Some(&AccountMeta::new_readonly(INSTRUCTIONS_SYSVAR_ID, false))
    );

    // Positive control: the same transaction, unchanged, goes through.
    send(&mut d, "one TSLAx sold and repaid", good);
    let v = d.health();
    assert_eq!(v.debt, LIMIT - proceeds(TSLA, price));
    assert_eq!(v.positions[0].amount, N - TSLA);
    assert_eq!(held, d.held);
}

/// Reached by CPI (through a forwarder program), `begin_unwind` is refused;
/// the same accounts at the top level pass.
#[test]
fn begin_unwind_reached_by_cpi_is_refused() {
    let (mut d, tsla, m) = at_limit();
    load_forwarder(&mut d);
    let price = 148_500_000;
    let good = sale(&d, &m, &tsla, TSLA, price);
    let mut by_cpi = good.clone();
    by_cpi[1] = forwarded(&good[1]);
    refuse(
        &mut d,
        &tsla,
        &m,
        "begin_unwind by CPI",
        by_cpi,
        AT_BEGIN,
        error_code(VigilError::UnwindNotTopLevel),
    );
    send(&mut d, "the same begin_unwind at the top level", good);
    assert_eq!(d.health().positions[0].amount, N - TSLA);
}

/// Several `begin_unwind` before one `end_unwind`; `end_unwind` alone is an
/// assertion anyone may send.
#[test]
fn several_begins_share_one_end_and_the_end_alone_is_an_assertion() {
    let (mut d, tsla, m) = at_limit();
    d.set_price("SOL", Some(145_000));
    let market = 143_550_000;
    let held = d.held.clone();
    let user = d.user;
    let first = client::begin_unwind(
        &d.world,
        &user,
        &tsla.address,
        &tsla.owner,
        &d.user_token(&tsla),
        5 * TSLA,
    );
    let mut ixs = sale(&d, &m, &tsla, 15 * TSLA, market);
    ixs[1].data = first.data.clone();
    ixs[1].data[8..].copy_from_slice(&(10 * TSLA).to_le_bytes());
    ixs.insert(1, first);
    send(&mut d, "two begins (5 + 10 TSLAx), one end", ixs);
    let v = d.health();
    assert!(v.initial_ok);
    assert_eq!(v.positions[0].amount, N - 15 * TSLA);
    assert_eq!(v.debt, LIMIT - proceeds(15 * TSLA, market));

    // end_unwind alone, sent and paid by the keeper (no signer in it): it
    // passes while the initial condition holds...
    let end = client::end_unwind(&d.world, &user, &held);
    assert!(end.accounts.iter().all(|a| !a.is_signer && !a.is_writable));
    d.world
        .send_ok("end_unwind alone, healthy", vec![end.clone()], SEEDS.keeper);
    // ...and fails when it does not (TSLAx at $100).
    d.set_price("SOL", Some(100_000));
    let v = d.health();
    assert!(!v.initial_ok);
    let failed = d
        .world
        .send_err("end_unwind alone, below initial", vec![end], SEEDS.keeper);
    assert_custom_error(
        "end_unwind alone",
        &failed,
        0,
        error_code(VigilError::InitialHealthViolated),
    );
}

/// `borrow`, `withdraw_collateral`, `withdraw_from_trade` and
/// `restore_delegate` between the two keep their own checks.
#[test]
fn risk_added_between_the_two_is_judged_by_its_own_check() {
    let (mut d, tsla, m) = at_limit();
    d.set_price("SOL", Some(145_000));
    let market = 143_550_000;
    let sell = 20 * TSLA;
    let held = d.held.clone();
    let user = d.user;
    let base = sale(&d, &m, &tsla, sell, market);
    let after_begin = 2usize;
    let between: Vec<(&str, Instruction, VigilError)> = vec![
        (
            "borrow one atom",
            d.borrow_ix(1),
            VigilError::InitialHealthViolated,
        ),
        (
            "withdraw_collateral one raw unit",
            client::withdraw_collateral_with_health(
                &d.world,
                &user,
                &tsla.address,
                &tsla.owner,
                &d.user_token(&tsla),
                1,
                &held,
            ),
            VigilError::InitialHealthViolated,
        ),
        (
            "withdraw_from_trade one atom",
            d.withdraw_from_trade_ix(1),
            VigilError::InitialHealthViolated,
        ),
        (
            "restore_delegate",
            d.restore_ix(),
            VigilError::RestoreNotAllowed,
        ),
    ];
    for (label, ix, code) in &between {
        let mut ixs = base.clone();
        ixs.insert(after_begin, ix.clone());
        refuse(
            &mut d,
            &tsla,
            &m,
            &format!("{label} right after begin_unwind"),
            ixs,
            after_begin as u8,
            error_code(*code),
        );
    }
    // After the repayment the account is above initial: a borrow within the
    // new headroom passes its own check (and the end's); one atom more fails
    // at the borrow, not at the end.
    let excess = (credit(N - sell, 145 * USDC, W_OPEN) as i64
        - (LIMIT - proceeds(sell, market)) as i64) as u64;
    println!("UNWIND | headroom after selling 20 TSLAx at $143.55: {excess}");
    let mut ixs = base.clone();
    ixs.insert(AT_END as usize, d.borrow_ix(excess + 1));
    refuse(
        &mut d,
        &tsla,
        &m,
        "a borrow one atom above the headroom, after the repayment",
        ixs,
        AT_END,
        error_code(VigilError::InitialHealthViolated),
    );
    let mut ixs = base;
    ixs.insert(AT_END as usize, d.borrow_ix(excess));
    send(&mut d, "sale, repayment, borrow of the headroom", ixs);
    let v = d.health();
    assert_eq!(v.initial_excess, 0);
}

/// A swept account (delegate revoked) may still unwind; the delegate comes
/// back in the same transaction once the initial condition holds.
#[test]
fn a_swept_account_unwinds_and_gets_its_delegate_back_in_the_same_transaction() {
    let (mut d, tsla, m) = at_limit();
    d.ok(
        "withdraw_from_trade",
        d.withdraw_from_trade_ix(9_500 * USDC),
        SEEDS.user,
    );
    let order = phoenix_cpi::IocOrder::market(phoenix_cpi::Side::Bid, 500, Some(152_000));
    let buy = d
        .world
        .direct_market_order(&d.user, &d.keys.trade_trader, "SOL", &order);
    d.world.send_ok("owner buys 5 SOL", vec![buy], SEEDS.user);
    let wallet = d.user_usdc;
    d.world.set_token_amount(&wallet, 0);
    d.move_price("SOL", 100_000);
    for market in [None, Some("SOL"), None] {
        let ix = d.sweep_ix(market);
        d.world.send_ok("sweep", vec![ix], SEEDS.keeper);
        d.freshen_oracles();
    }
    assert_eq!(d.margin_state().recovery, RecoveryState::Swept);
    let v = d.health();
    show("swept, TSLAx at $100", &v);
    assert!(!v.healthy && !v.initial_ok);
    // withdraw_collateral is refused in recovery...
    let held = d.held.clone();
    let user = d.user;
    let ix = client::withdraw_collateral_with_health(
        &d.world,
        &user,
        &tsla.address,
        &tsla.owner,
        &d.user_token(&tsla),
        1,
        &held,
    );
    refuse(
        &mut d,
        &tsla,
        &m,
        "withdraw_collateral of a swept account",
        vec![ix],
        0,
        error_code(VigilError::AccountInRecovery),
    );
    // ...the unwind is not: sell, repay, restore the delegate, end.
    let p = v.positions[0].price_init;
    let market = p * 99 / 100;
    let s = smallest_sale(N, p, W_OPEN, v.equity, v.debt, market);
    println!(
        "UNWIND | swept account | price_init {p} | smallest sale {s} | proceeds {}",
        proceeds(s, market)
    );
    let mut ixs = sale(&d, &m, &tsla, s - 1, market);
    ixs.insert(AT_END as usize, d.restore_ix());
    refuse(
        &mut d,
        &tsla,
        &m,
        "one unit less: restore_delegate refuses",
        ixs,
        AT_END,
        error_code(VigilError::InitialHealthViolated),
    );
    let mut ixs = sale(&d, &m, &tsla, s, market);
    ixs.insert(AT_END as usize, d.restore_ix());
    send(&mut d, "swept: sale, repayment, restore_delegate, end", ixs);
    assert_eq!(d.margin_state().recovery, RecoveryState::Active);
    assert_eq!(
        d.world.trader(&d.keys.trade_trader).position_authority,
        d.user
    );
    assert!(d.health().initial_ok);
}

/// Frozen collateral counts zero in the borrowing measure: only a repayment
/// in full passes. Same for a stale price; a corporate action blocks the
/// unwind like a withdrawal.
#[test]
fn frozen_or_unpriced_collateral_passes_only_with_the_debt_repaid_in_full() {
    for cause in ["borrowing_frozen", "stale price"] {
        let (mut d, tsla, m) = at_limit();
        let market = 148_500_000;
        // Positive control before the freeze: a 10 TSLAx sale passes.
        let ten = sale(&d, &m, &tsla, 10 * TSLA, market);
        let probe = d.world.send(ten.clone(), SEEDS.user);
        assert!(probe.is_ok(), "{cause}: a 10 TSLAx sale passes unfrozen");
        let (mut d, tsla, m) = at_limit();
        let admin = d.admin;
        match cause {
            "borrowing_frozen" => {
                d.ok(
                    "freeze borrowing on TSLAx",
                    client::set_asset_config(
                        &d.world,
                        &admin,
                        &tsla.address,
                        AssetStatus {
                            deposits_paused: false,
                            borrowing_frozen: true,
                            delisted: false,
                        },
                        u64::MAX,
                    ),
                    SEEDS.admin,
                );
            }
            _ => {
                let slot = d.world.slot();
                d.forge_entry("SOL", |e| {
                    for k in 0..5 {
                        let at = 48 + 16 * k;
                        e[at..at + 8].copy_from_slice(&(slot - 100).to_le_bytes());
                    }
                });
            }
        }
        let v = d.health();
        show(cause, &v);
        assert_eq!(v.credit_init, 0, "{cause}: no borrowing credit");
        assert!(v.healthy && !v.initial_ok);
        let ten = sale(&d, &m, &tsla, 10 * TSLA, market);
        refuse(
            &mut d,
            &tsla,
            &m,
            &format!("{cause}: a 10 TSLAx sale"),
            ten,
            AT_END,
            error_code(VigilError::InitialHealthViolated),
        );
        // 81 TSLAx bring 12,028.50: one atom short of the debt fails...
        let held = d.held.clone();
        let sell = 81 * TSLA;
        let short = unwind_ixs(&d, &m, &tsla, sell, market, LIMIT - 1, &held);
        refuse(
            &mut d,
            &tsla,
            &m,
            &format!("{cause}: repaid one atom short"),
            short,
            AT_END,
            error_code(VigilError::InitialHealthViolated),
        );
        // ...the whole debt passes, 19 TSLAx stay in the escrow.
        let full = unwind_ixs(&d, &m, &tsla, sell, market, LIMIT, &held);
        send(&mut d, &format!("{cause}: repaid in full"), full);
        assert_eq!(debt(&d), 0);
        assert_eq!(d.margin_state().positions[0].amount, N - sell);
        assert_eq!(
            d.world.token_amount(&d.user_usdc),
            proceeds(sell, market) - LIMIT
        );
    }

    // A corporate-action window blocks begin_unwind as it blocks
    // withdraw_collateral while debt is owed.
    let (mut d, tsla, m) = at_limit();
    let now = d.now();
    let admin = d.admin;
    d.ok(
        "corporate action",
        client::set_corporate_action_window(
            &d.world,
            &admin,
            &tsla.address,
            TimeWindow {
                start: now - 60,
                end: now + 86_400,
            },
        ),
        SEEDS.admin,
    );
    let held = d.held.clone();
    let full = unwind_ixs(&d, &m, &tsla, 81 * TSLA, 148_500_000, LIMIT, &held);
    refuse(
        &mut d,
        &tsla,
        &m,
        "corporate action",
        full,
        AT_BEGIN,
        error_code(VigilError::CorporateActionWithdrawalBlocked),
    );
}

/// The desk at the limit, an earnings window open (`EVENT` 40% / 45%) and
/// a keeper's hedge placed (no owner floor). Returns the hedge's lots.
fn hedged() -> (Desk, MintFixture, Market, u64) {
    let (mut d, tsla, m) = at_limit();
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
                end: start + 3_600,
            }],
        ),
        SEEDS.admin,
    );
    let e = keeper_rebalance(&mut d, &tsla);
    assert_eq!((e.lots_before, e.debt_before), (0, LIMIT));
    (d, tsla, m, e.lots_after)
}

fn keeper_rebalance(d: &mut Desk, tsla: &MintFixture) -> HedgeRebalanced {
    let ix = d.rebalance_ix(&tsla.address);
    let meta = d
        .world
        .send_ok("keeper's rebalance_hedge", vec![ix], SEEDS.keeper);
    d.freshen_oracles();
    let e = rebalanced(&meta);
    println!(
        "UNWIND | hedge | rebalance_hedge: lots {} -> {} (target {}) | margin returned {} | debt {} -> {}",
        e.lots_before, e.lots_after, e.lots_target, e.margin_returned, e.debt_before, e.debt_after
    );
    e
}

/// Debt, short lots, hedge cash, escrowed shares, owner's USDC.
fn leaves(d: &Desk, tsla: &MintFixture, label: &str) -> (u64, u64, i64, u64, u64) {
    let sol = d.entry_index("SOL");
    let state = (
        debt(d),
        d.short_lots(sol),
        d.collateral(&d.keys.hedge_trader),
        d.world.token_amount(&client::escrow_address(
            &d.keys.margin_account,
            &tsla.address,
        )),
        d.world.token_amount(&d.user_usdc),
    );
    println!(
        "UNWIND | hedge | {label} | debt {} | short {} lots | hedge cash {} | escrow {} | owner USDC {}",
        state.0, state.1, state.2, state.3, state.4
    );
    state
}

// ---------------------------------------------------------------------------
// The full exit and the invariant: no debt written off where an unwind runs
// ---------------------------------------------------------------------------

/// All shares sold, the debt repaid to zero, the rest of the USDC kept:
/// `begin_unwind` of everything, the swap, the repayment, `end_unwind`.
#[test]
fn a_full_exit_repays_everything_and_the_rest_stays_with_the_owner() {
    let (mut d, tsla, m) = at_limit();
    d.set_price("SOL", Some(145_000));
    let market = 143_550_000;
    let got = proceeds(N, market);
    // A repayment one atom short of the debt: end_unwind refuses.
    let short = unwind_ixs(&d, &m, &tsla, N, market, LIMIT - 1, &[]);
    refuse(
        &mut d,
        &tsla,
        &m,
        "every share sold, one atom of debt left",
        short,
        AT_END,
        error_code(VigilError::InitialHealthViolated),
    );
    let ixs = unwind_ixs(&d, &m, &tsla, N, market, got, &[]);
    assert_eq!(ixs.len(), 6);
    let accounts = unique_accounts(&ixs, &d.user);
    let meta = send(&mut d, "full exit", ixs);
    println!(
        "UNWIND | full exit | sold {N} raw units for {got} | repaid {LIMIT} | owner keeps {} | tx compute {} | {accounts} distinct accounts",
        got - LIMIT,
        meta.compute_units_consumed
    );
    assert_eq!((debt(&d), d.margin_state().debt_shares), (0, 0));
    assert!(d
        .margin_state()
        .positions
        .iter()
        .all(|p| p.mint == Pubkey::default() && p.amount == 0));
    assert_eq!(d.world.token_amount(&d.user_usdc), got - LIMIT);
    assert_eq!(d.world.token_amount(&d.user_token(&tsla)), 0);
    assert_eq!(d.world.token_amount(&m.shares), N);
    assert_eq!(
        d.world.token_amount(&client::escrow_address(
            &d.keys.margin_account,
            &tsla.address
        )),
        0
    );
}

/// The forwarder program, loaded into the desk's world; a missing or stale
/// artifact fails with the command that builds it.
fn load_forwarder(d: &mut Desk) {
    let path = cpi_forwarder_path();
    if let Err(message) = check_cpi_forwarder(&path) {
        panic!("{message}");
    }
    d.world
        .ctx
        .svm
        .add_program_from_file(FORWARDER, &path)
        .expect("load the forwarder");
}

/// A fresh checkout (no forwarder built) is told what to run.
#[test]
fn a_missing_forwarder_is_reported_with_the_command_that_builds_it() {
    // Positive control: the built artifact passes.
    assert_eq!(check_cpi_forwarder(&cpi_forwarder_path()), Ok(()));
    let missing = repo_root().join("target/deploy/no-such-forwarder.so");
    let message = check_cpi_forwarder(&missing).expect_err("a missing artifact is refused");
    assert!(message.contains("no-such-forwarder.so"), "{message}");
    assert!(
        message.contains("cargo build-sbf --manifest-path tests/cpi-forwarder/Cargo.toml"),
        "{message}"
    );
    assert!(message.contains("scripts/build-programs.sh"), "{message}");
}

/// `ix` reached through the forwarder (stack height 2).
fn forwarded(ix: &Instruction) -> Instruction {
    let mut accounts = vec![AccountMeta::new_readonly(ix.program_id, false)];
    accounts.extend(ix.accounts.iter().cloned());
    Instruction {
        program_id: FORWARDER,
        accounts,
        data: ix.data.clone(),
    }
}

/// The owner moved 11,000 USDC out of the trading account and lost it
/// (1,000 stay there): the account at the limit, nothing in the wallet.
fn lost_the_loan() -> (Desk, MintFixture, Market) {
    let (mut d, tsla, m) = at_limit();
    d.ok(
        "withdraw_from_trade",
        d.withdraw_from_trade_ix(11_000 * USDC),
        SEEDS.user,
    );
    let wallet = d.user_usdc;
    d.world.set_token_amount(&wallet, 0);
    load_forwarder(&mut d);
    (d, tsla, m)
}

fn begin_ix(d: &Desk, tsla: &MintFixture, amount: u64) -> Instruction {
    client::begin_unwind(
        &d.world,
        &d.user,
        &tsla.address,
        &tsla.owner,
        &d.user_token(tsla),
        amount,
    )
}

fn sweep_ix(d: &Desk, held: &[Pubkey]) -> Instruction {
    client::sweep(&d.world, &d.keeper, &d.user, held, None)
}

/// Every share out, then sweep A (revoke), C (cash) and the write-off, then
/// `end_unwind` with no debt: measured on the round-1 tree, this
/// transaction succeeded. Now a top-level `sweep` anywhere in the
/// transaction refuses `begin_unwind`, and through a CPI the write-off
/// refuses itself.
#[test]
fn no_debt_is_written_off_in_a_transaction_that_unwinds() {
    let (mut d, tsla, m) = lost_the_loan();
    let user = d.user;
    let end = client::end_unwind(&d.world, &user, &[]);
    let top = vec![
        compute_unit_limit(BUDGET),
        begin_ix(&d, &tsla, N),
        sweep_ix(&d, &[]),
        sweep_ix(&d, &[]),
        sweep_ix(&d, &[]),
        end.clone(),
    ];
    refuse(
        &mut d,
        &tsla,
        &m,
        "every share out, three top-level sweeps",
        top,
        AT_BEGIN,
        error_code(VigilError::UnwindWithSweep),
    );
    // Anywhere: a sweep after end_unwind refuses begin_unwind too.
    let mut after = unwind_ixs(&d, &m, &tsla, N, 148_500_000, LIMIT, &[]);
    after.push(sweep_ix(&d, &[]));
    refuse(
        &mut d,
        &tsla,
        &m,
        "a top-level sweep after end_unwind",
        after,
        AT_BEGIN,
        error_code(VigilError::UnwindWithSweep),
    );
    // The same sweeps through a CPI: revoke and cash run, the write-off refuses.
    let cpi = vec![
        compute_unit_limit(BUDGET),
        begin_ix(&d, &tsla, N),
        forwarded(&sweep_ix(&d, &[])),
        forwarded(&sweep_ix(&d, &[])),
        forwarded(&sweep_ix(&d, &[])),
        end,
    ];
    refuse(
        &mut d,
        &tsla,
        &m,
        "every share out, three sweeps by CPI",
        cpi,
        4,
        error_code(VigilError::WriteOffNotTopLevel),
    );
    assert_eq!(d.margin_state().recovery, RecoveryState::Active);
    assert_eq!(debt(&d), LIMIT);
    // Positive control: the honest full exit of the same account.
    let got = proceeds(N, 148_500_000);
    let ixs = unwind_ixs(&d, &m, &tsla, N, 148_500_000, got, &[]);
    send(&mut d, "full exit after the refusals", ixs);
    assert_eq!(debt(&d), 0);
    assert_eq!(d.world.token_amount(&d.user_usdc), got - LIMIT);
}

/// The walk-around of the round-1 rule (one raw unit kept): sweep to
/// `Swept`, `liquidate` the last unit as the owner, write off, end with no
/// debt. Measured on the round-1 tree: it succeeded, 10,999.999998 USDC
/// written off onto the lenders, the owner keeping all 100 TSLAx. Now
/// refused both ways.
#[test]
fn the_liquidate_walk_around_is_refused() {
    let (mut d, tsla, m) = lost_the_loan();
    let user = d.user;
    let wallet = d.user_usdc;
    d.world.set_token_amount(&wallet, 10);
    let held = d.held.clone();
    let liq = client::liquidate(
        &d.world,
        &user,
        &wallet,
        &d.user_token(&tsla),
        &user,
        &tsla.address,
        &tsla.owner,
        &held,
        2,
    );
    let end = client::end_unwind(&d.world, &user, &[]);
    let top = vec![
        compute_unit_limit(BUDGET),
        begin_ix(&d, &tsla, N - 1),
        sweep_ix(&d, &held),
        sweep_ix(&d, &held),
        liq.clone(),
        sweep_ix(&d, &[]),
        end.clone(),
    ];
    refuse(
        &mut d,
        &tsla,
        &m,
        "walk-around, top-level sweeps",
        top,
        AT_BEGIN,
        error_code(VigilError::UnwindWithSweep),
    );
    let cpi = vec![
        compute_unit_limit(BUDGET),
        begin_ix(&d, &tsla, N - 1),
        forwarded(&sweep_ix(&d, &held)),
        forwarded(&sweep_ix(&d, &held)),
        liq,
        forwarded(&sweep_ix(&d, &[])),
        end,
    ];
    refuse(
        &mut d,
        &tsla,
        &m,
        "walk-around, sweeps by CPI",
        cpi,
        5,
        error_code(VigilError::WriteOffNotTopLevel),
    );
    assert_eq!(debt(&d), LIMIT);
}

/// An account already `Swept` before the transaction: `begin_unwind` of
/// everything with a forwarded `sweep(None)` fails at the write-off; with a
/// top-level one it is refused at `begin_unwind`; the honest exit passes.
#[test]
fn an_account_swept_before_the_transaction_cannot_be_written_off_inside_it() {
    let (mut d, tsla, m) = lost_the_loan();
    d.set_price("SOL", Some(100_000));
    for _ in 0..2 {
        let ix = sweep_ix(&d, &d.held.clone());
        d.world.send_ok("sweep", vec![ix], SEEDS.keeper);
    }
    assert_eq!(d.margin_state().recovery, RecoveryState::Swept);
    let owed = debt(&d);
    assert_eq!(owed, 11_000 * USDC, "step C took the 1,000 left in trading");
    let user = d.user;
    let end = client::end_unwind(&d.world, &user, &[]);
    let cpi = vec![
        compute_unit_limit(BUDGET),
        begin_ix(&d, &tsla, N),
        forwarded(&sweep_ix(&d, &[])),
        end.clone(),
    ];
    refuse(
        &mut d,
        &tsla,
        &m,
        "swept: everything out, write-off by CPI",
        cpi,
        2,
        error_code(VigilError::WriteOffNotTopLevel),
    );
    let top = vec![
        compute_unit_limit(BUDGET),
        begin_ix(&d, &tsla, N),
        sweep_ix(&d, &[]),
        end,
    ];
    refuse(
        &mut d,
        &tsla,
        &m,
        "swept: everything out, top-level write-off",
        top,
        AT_BEGIN,
        error_code(VigilError::UnwindWithSweep),
    );
    // Underwater at $99 (9,900 for 11,000 owed): the owner adds 1,100 USDC
    // and exits in full.
    d.fund_user(1_100 * USDC);
    let ixs = unwind_ixs(&d, &m, &tsla, N, 99 * USDC, owed, &[]);
    send(&mut d, "swept: full exit with a top-up", ixs);
    assert_eq!(debt(&d), 0);
    assert_eq!(d.world.token_amount(&d.user_usdc), 0);
}

/// A keeper's write-off of an account with nothing left works at the top
/// level and is refused through a CPI (the change to `sweep` this slice makes).
#[test]
fn a_write_off_runs_only_at_the_top_level() {
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    d.deposit(&tsla, N);
    d.ok("borrow", d.borrow_ix(11_500 * USDC), SEEDS.user);
    d.ok(
        "withdraw_from_trade",
        d.withdraw_from_trade_ix(11_500 * USDC),
        SEEDS.user,
    );
    load_forwarder(&mut d);
    d.set_price("SOL", Some(50_000));
    for _ in 0..2 {
        let ix = d.sweep_ix(None);
        d.world.send_ok("sweep", vec![ix], SEEDS.keeper);
    }
    let whole = (N as u128 * 5_000).div_ceil(10_150) as u64;
    let keeper_usdc = d.keeper_usdc;
    d.world.mint_usdc(keeper_usdc, 20_000 * USDC);
    let ix = d.liquidate_ix(&tsla, whole);
    d.world
        .send_ok("liquidate the whole position", vec![ix], SEEDS.keeper);
    d.held.clear();
    let owed = debt(&d);
    assert!(owed > 0);
    let keys = [d.pool.pool, d.keys.margin_account];
    let before = d.snapshot(&keys);
    let failed = d.world.send_err(
        "write-off by CPI",
        vec![compute_unit_limit(BUDGET), forwarded(&d.sweep_ix(None))],
        SEEDS.keeper,
    );
    assert_custom_error(
        "write-off by CPI",
        &failed,
        1,
        error_code(VigilError::WriteOffNotTopLevel),
    );
    assert_eq!(before, d.snapshot(&keys), "nothing moved");
    let ix = d.sweep_ix(None);
    d.world
        .send_ok("write-off at the top level", vec![ix], SEEDS.keeper);
    assert_eq!(debt(&d), 0);
    println!("UNWIND | write-off at the top level | debt written off {owed}");
}

/// The owner liquidates himself between `begin_unwind` and `end_unwind`
/// (`OPEN`, the account unhealthy once the shares left): `liquidate` runs on
/// its own rules, and `end_unwind` judges the final state.
#[test]
fn a_liquidation_inside_an_unwind_is_judged_by_the_end_check() {
    let (mut d, tsla, m) = at_limit();
    d.set_price("SOL", Some(145_000));
    let market = 143_550_000;
    let user = d.user;
    let wallet = d.user_usdc;
    d.fund_user(100 * USDC);
    let sell = 50 * TSLA;
    let held = d.held.clone();
    let liq = client::liquidate(
        &d.world,
        &user,
        &wallet,
        &d.user_token(&tsla),
        &user,
        &tsla.address,
        &tsla.owner,
        &held,
        100 * USDC,
    );
    // Without the sale's repayment the end check fails...
    let ixs = vec![
        compute_unit_limit(BUDGET),
        begin_ix(&d, &tsla, sell),
        liq.clone(),
        client::end_unwind(&d.world, &user, &held),
    ];
    refuse(
        &mut d,
        &tsla,
        &m,
        "liquidation inside an unwind, no repayment",
        ixs,
        3,
        error_code(VigilError::InitialHealthViolated),
    );
    // ...with it, it passes: the liquidation repaid 100 USDC and the owner
    // received his own shares with the bonus.
    let mut ixs = sale(&d, &m, &tsla, sell, market);
    ixs.insert(2, liq);
    let meta = send(&mut d, "sale with a self-liquidation inside", ixs);
    let l: vigil::events::Liquidated = meta
        .logs
        .iter()
        .filter_map(|line| line.strip_prefix("Program data: "))
        .map(base64_decode)
        .find(|b| b.starts_with(vigil::events::Liquidated::DISCRIMINATOR))
        .map(|b| vigil::events::Liquidated::deserialize(&mut &b[8..]).expect("event"))
        .expect("a Liquidated event");
    let v = d.health();
    show("after a self-liquidation inside an unwind", &v);
    println!(
        "UNWIND | self-liquidation | repaid {} | seized {} | position after {}",
        l.repay, l.seized, l.position_after
    );
    assert!(v.initial_ok);
    assert_eq!(l.repay, 100 * USDC);
    assert_eq!(v.positions[0].amount, N - sell - l.seized);
    assert_eq!(v.debt, LIMIT - proceeds(sell, market) - 100 * USDC);
    assert_eq!(d.world.token_amount(&d.user_token(&tsla)), l.seized);
}

// ---------------------------------------------------------------------------
// Hedge-account cash
// ---------------------------------------------------------------------------

/// What existed before `withdraw_from_hedge`, measured: on a flat hedge
/// account with no debt `rebalance_hedge` refuses (6096) and the cash
/// stays; with a debt it returns the cash to the debt. So the owner could
/// get it out only by borrowing against `E`, taking the loan out, and
/// letting a release repay it, which needs the pool to lend that much.
#[test]
fn before_withdraw_from_hedge_the_cash_came_out_only_by_borrowing_against_it() {
    let (mut d, tsla, m, _) = hedged();
    let market = 148_500_000;
    let ixs = unwind_ixs(&d, &m, &tsla, N, market, proceeds(N, market), &[]);
    send(&mut d, "one-shot", ixs);
    d.held.clear();
    keeper_rebalance(&mut d, &tsla);
    let (debt0, short0, cash0, _, usdc0) = leaves(&d, &tsla, "flat, no debt");
    assert_eq!((debt0, short0, usdc0), (0, 0, 0));
    assert!(cash0 > 0);
    let ix = d.rebalance_ix(&tsla.address);
    let failed = d
        .world
        .send_err("release with no debt", vec![ix], SEEDS.keeper);
    assert_custom_error(
        "release with no debt",
        &failed,
        0,
        error_code(VigilError::NothingToRebalance),
    );
    let e = d.health().equity as u64;
    assert_eq!(e, cash0 as u64);
    d.ok("borrow E", d.borrow_ix(e), SEEDS.user);
    d.ok(
        "withdraw_from_trade E",
        d.withdraw_from_trade_ix(e),
        SEEDS.user,
    );
    let r = keeper_rebalance(&mut d, &tsla);
    assert_eq!(r.margin_returned, e);
    let (debt1, _, cash1, _, usdc1) = leaves(&d, &tsla, "after borrow, withdraw, release");
    assert_eq!((debt1, cash1, usdc1), (0, 0, e));
}

/// `withdraw_from_hedge`: refused on a hedge account that holds a short,
/// and to anyone but the owner; with a debt, the debt first and the rest to
/// the owner; with Phoenix's mainnet withdrawal fee, what stays.
#[test]
fn withdraw_from_hedge_pays_the_debt_first_and_the_rest_to_the_owner() {
    let (mut d, tsla, m, _) = hedged();
    let user = d.user;
    let (keeper, keeper_usdc) = (d.keeper, d.keeper_usdc);
    let wallet = d.user_usdc;
    let ix = client::withdraw_from_hedge(&d.world, &user, &wallet, &tsla.address);
    refuse(
        &mut d,
        &tsla,
        &m,
        "withdraw_from_hedge with the short open",
        vec![compute_unit_limit(BUDGET), ix],
        1,
        error_code(VigilError::HedgeAccountNotFlat),
    );
    let market = 148_500_000;
    let ixs = unwind_ixs(&d, &m, &tsla, N, market, proceeds(N, market), &[]);
    send(&mut d, "one-shot", ixs);
    d.held.clear();
    keeper_rebalance(&mut d, &tsla);
    let (_, _, cash, _, _) = leaves(&d, &tsla, "flat, no debt");
    let cash = cash as u64;
    // Someone else as caller, naming his own USDC account: refused.
    let mut ix = client::withdraw_from_hedge(&d.world, &user, &wallet, &tsla.address);
    assert_eq!(
        (ix.accounts[0].pubkey, ix.accounts[10].pubkey),
        (user, wallet)
    );
    ix.accounts[0].pubkey = keeper;
    ix.accounts[10].pubkey = keeper_usdc;
    let failed = d.world.send_err(
        "withdraw_from_hedge by the keeper",
        vec![compute_unit_limit(BUDGET), ix],
        SEEDS.keeper,
    );
    assert_custom_error(
        "withdraw_from_hedge by the keeper",
        &failed,
        1,
        error_code(VigilError::NotMarginOwner),
    );
    // A debt of 1,000 (borrowed against E and taken out): repaid first.
    let loan = 1_000 * USDC;
    d.ok("borrow", d.borrow_ix(loan), SEEDS.user);
    d.ok(
        "withdraw_from_trade",
        d.withdraw_from_trade_ix(loan),
        SEEDS.user,
    );
    let usdc_before = d.world.token_amount(&wallet);
    let ix = client::withdraw_from_hedge(&d.world, &user, &wallet, &tsla.address);
    let accounts = unique_accounts(&[compute_unit_limit(BUDGET), ix.clone()], &user);
    let meta = send(
        &mut d,
        "withdraw_from_hedge with a debt",
        vec![compute_unit_limit(BUDGET), ix],
    );
    let w: vigil::events::HedgeCashWithdrawn = meta
        .logs
        .iter()
        .filter_map(|line| line.strip_prefix("Program data: "))
        .map(base64_decode)
        .find(|b| b.starts_with(vigil::events::HedgeCashWithdrawn::DISCRIMINATOR))
        .map(|b| vigil::events::HedgeCashWithdrawn::deserialize(&mut &b[8..]).expect("event"))
        .expect("a HedgeCashWithdrawn event");
    println!(
        "UNWIND | withdraw_from_hedge | withdrawn {} | repaid {} | to owner {} | debt after {} | tx compute {} | {accounts} distinct accounts",
        w.withdrawn, w.repaid, w.to_owner, w.debt_after, meta.compute_units_consumed
    );
    assert_eq!(
        (w.withdrawn, w.repaid, w.to_owner, w.debt_after),
        (cash, loan, cash - loan, 0)
    );
    assert_eq!(d.world.token_amount(&wallet) - usdc_before, cash - loan);
    let (debt1, short1, cash1, _, _) = leaves(&d, &tsla, "after withdraw_from_hedge");
    assert_eq!((debt1, short1, cash1), (0, 0, 0));
    // Nothing left: refused.
    let ix = client::withdraw_from_hedge(&d.world, &user, &wallet, &tsla.address);
    refuse(
        &mut d,
        &tsla,
        &m,
        "withdraw_from_hedge of an empty hedge account",
        vec![compute_unit_limit(BUDGET), ix],
        1,
        error_code(VigilError::NothingWithdrawn),
    );
}

/// With Phoenix's mainnet withdrawal fee (500,000 quote lots, 0.50 USDC):
/// what comes out and what stays in the hedge account.
#[test]
fn withdraw_from_hedge_under_the_mainnet_withdrawal_fee() {
    let (mut d, tsla, m, _) = hedged();
    let market = 148_500_000;
    let ixs = unwind_ixs(&d, &m, &tsla, N, market, proceeds(N, market), &[]);
    send(&mut d, "one-shot", ixs);
    d.held.clear();
    keeper_rebalance(&mut d, &tsla);
    let (_, _, cash, _, _) = leaves(&d, &tsla, "fee: flat, no debt");
    d.set_withdrawal_fee(500_000);
    let (user, wallet) = (d.user, d.user_usdc);
    let ix = client::withdraw_from_hedge(&d.world, &user, &wallet, &tsla.address);
    send(
        &mut d,
        "withdraw_from_hedge, mainnet fee",
        vec![compute_unit_limit(BUDGET), ix],
    );
    let (_, _, left, _, usdc) = leaves(&d, &tsla, "fee: after withdraw_from_hedge");
    println!(
        "UNWIND | withdrawal fee 0.50 | hedge cash {cash} | owner received {usdc} | left in the hedge account {left} | unaccounted {}",
        cash - left - usdc as i64
    );
    assert!(left >= 0 && usdc > 0);
}

/// The hedged account's complete exit, both ways, ending with debt 0, no
/// position anywhere, the hedge account empty and the owner's USDC counted.
#[test]
fn a_hedged_account_exits_completely_both_ways() {
    let market = 148_500_000;
    // Equity at the start: 100 TSLAx at $150 less the 12,000 loan.
    let equity0 = 15_000 * USDC - LIMIT;
    let slippage = N * 150 * USDC / TSLA - proceeds(N, market);

    // Path 1: one sale of everything, the release, the hedge cash out.
    let (mut d, tsla, m, lots) = hedged();
    let v = d.health();
    show("keeper's hedge on", &v);
    let debt_hedged = v.debt;
    let got = proceeds(N, market);
    let ixs = unwind_ixs(&d, &m, &tsla, N, market, got, &[]);
    let accounts1 = unique_accounts(&ixs, &d.user);
    let meta = send(&mut d, "hedged: one sale of everything", ixs);
    println!(
        "UNWIND | one position, keeper's hedge | tx compute {} | Vigil begin/repay/end {:?} | {accounts1} distinct accounts",
        meta.compute_units_consumed,
        vigil_units(&meta)
    );
    let (debt1, short1, _, escrow1, usdc1) = leaves(&d, &tsla, "path 1: after the sale");
    assert_eq!((short1, escrow1, usdc1), (lots, 0, 0));
    assert_eq!(debt1, debt_hedged - got);
    d.held.clear();
    let rel = d.rebalance_ix(&tsla.address);
    let accounts2 = unique_accounts(&[compute_unit_limit(BUDGET), rel], &d.keeper);
    let e = keeper_rebalance(&mut d, &tsla);
    assert_eq!((e.lots_after, e.margin_returned), (0, debt1));
    let (user, wallet) = (d.user, d.user_usdc);
    let ix = client::withdraw_from_hedge(&d.world, &user, &wallet, &tsla.address);
    let accounts3 = unique_accounts(&[compute_unit_limit(BUDGET), ix.clone()], &user);
    send(
        &mut d,
        "path 1: withdraw_from_hedge",
        vec![compute_unit_limit(BUDGET), ix],
    );
    let (debt, short, cash, escrow, usdc) = leaves(&d, &tsla, "path 1: end");
    assert_eq!((debt, short, cash, escrow), (0, 0, 0, 0));
    println!(
        "UNWIND | path 1 | owner USDC {usdc} | equity at start {equity0} | market slippage {slippage} | hedge round trip and the rest {} | accounts per transaction: unwind {accounts1}, release {accounts2}, withdraw_from_hedge {accounts3}",
        equity0 - slippage - usdc
    );
    let path1 = usdc;

    // One transaction: the sale, the release and the cash out together.
    let (mut d, tsla, m, _) = hedged();
    let mut ixs = unwind_ixs(&d, &m, &tsla, N, market, got, &[]);
    let (user, wallet) = (d.user, d.user_usdc);
    let release = client::rebalance_hedge(&d.world, &user, &wallet, &user, &tsla.address, &[]);
    let cash_out = client::withdraw_from_hedge(&d.world, &user, &wallet, &tsla.address);
    ixs.insert(AT_END as usize, cash_out);
    ixs.insert(AT_END as usize, release);
    let accounts = unique_accounts(&ixs, &user);
    match d.world.send(ixs, SEEDS.user) {
        Ok(meta) => {
            let (debt, short, cash, _, usdc) = leaves(&d, &tsla, "single transaction: end");
            println!(
                "UNWIND | hedged exit in ONE transaction | passes | tx compute {} | {accounts} distinct accounts",
                meta.compute_units_consumed
            );
            assert_eq!((debt, short, cash, usdc), (0, 0, 0, path1));
        }
        Err(failed) => println!(
            "UNWIND | hedged exit in ONE transaction | fails {:?} | {accounts} distinct accounts",
            failed.err
        ),
    }

    // Path 2: the smallest partial sale, the release, the final sale, the
    // orphan closed, the hedge cash out.
    let (mut d, tsla, m, _) = hedged();
    let v = d.health();
    let s = smallest_sale(N, 150 * USDC, W_EVENT, v.equity, v.debt, market);
    println!(
        "UNWIND | hedge | smallest partial sale {s} raw units ({}.{:08} TSLAx)",
        s / TSLA,
        s % TSLA
    );
    let less = sale(&d, &m, &tsla, s - 1, market);
    refuse(
        &mut d,
        &tsla,
        &m,
        "hedged: one unit less than the smallest partial sale",
        less,
        AT_END,
        error_code(VigilError::InitialHealthViolated),
    );
    let ixs = sale(&d, &m, &tsla, s, market);
    send(&mut d, "hedged: smallest partial sale", ixs);
    let v = d.health();
    show("after the partial sale", &v);
    assert!(v.initial_ok);
    let (debt1, short1, _, escrow1, _) = leaves(&d, &tsla, "path 2: after the partial sale");
    assert_eq!((short1, escrow1), (lots, N - s));
    let e = keeper_rebalance(&mut d, &tsla);
    assert!(e.lots_after < lots && e.margin_returned > 0);
    let (debt2, short2, cash2, _, _) = leaves(&d, &tsla, "path 2: after rebalance_hedge");
    assert_eq!(debt2 + e.margin_returned, debt1);
    show("after rebalance_hedge", &d.health());
    let rest = N - s;
    let got2 = proceeds(rest, market);
    let ixs = unwind_ixs(&d, &m, &tsla, rest, market, got2, &[]);
    send(&mut d, "hedged: final sale", ixs);
    let (debt3, short3, cash3, escrow3, usdc3) = leaves(&d, &tsla, "path 2: after the final sale");
    assert_eq!((debt3, short3, cash3, escrow3), (0, short2, cash2, 0));
    assert_eq!(usdc3, got2 - debt2);
    d.held.clear();
    let e = keeper_rebalance(&mut d, &tsla);
    assert_eq!((e.lots_after, e.margin_returned), (0, 0));
    let (user, wallet) = (d.user, d.user_usdc);
    let ix = client::withdraw_from_hedge(&d.world, &user, &wallet, &tsla.address);
    send(
        &mut d,
        "path 2: withdraw_from_hedge",
        vec![compute_unit_limit(BUDGET), ix],
    );
    let (debt, short, cash, escrow, usdc) = leaves(&d, &tsla, "path 2: end");
    assert_eq!((debt, short, cash, escrow), (0, 0, 0, 0));
    let slippage2 = s * 150 / 100 - proceeds(s, market) + rest * 150 / 100 - got2;
    println!(
        "UNWIND | path 2 | owner USDC {usdc} | equity at start {equity0} | market slippage {slippage2} | hedge round trips and the rest {} | path 1 minus path 2 {}",
        equity0 - slippage2 - usdc,
        path1 as i64 - usdc as i64
    );
}
