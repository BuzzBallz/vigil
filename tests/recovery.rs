//! `sweep`, `restore_delegate` and `liquidate` (P09, P11) on LiteSVM against
//! the mainnet Phoenix binaries, on the fixture exchange of
//! `vigil_tests::desk`: TSLAx (Token-2022, multiplier 1.0, 8 decimals)
//! listed on the fixture's SOL perp (a lot is 0.01 SOL; one tick of 10 quote
//! lots is $0.001), the desk's weight table (`OPEN` 80% / 85%, hedged
//! 95% / 98%) and hedge parameters (`hedge_margin` 15% / 10% on weekdays;
//! slippage cap 1%; fee 0; liquidation bonus 1.5%). Phoenix's deposit
//! cooldown is set to mainnet's 0 unless a test says otherwise.
//!
//! A forged price moves the oracle writes **and** the fixture makers' spline
//! (`Desk::move_price`): the book follows the price, as it does on mainnet
//! (a forged oracle alone leaves the makers at $150, so no order could
//! fill near the forged price).
//!
//! The narrated scenario comes first, then the edges, the compute units.
//! Every refusal sits next to a positive control.

use anchor_lang::{AnchorDeserialize, Discriminator};
use litesvm::types::TransactionMetadata;
use solana_instruction::error::InstructionError;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use vigil::error::VigilError;
use vigil::events::{DebtWrittenOff, HedgeRebalanced, Liquidated, SweepProgress};
use vigil::lending::WAD;
use vigil::state::{MarginAccount, RecoveryState};
use vigil_tests::client::{self, error_code};
use vigil_tests::desk::{Desk, SEEDS, USDC};
use vigil_tests::harness::{assert_custom_error, assert_instruction_error, program_compute_units};
use vigil_tests::mints::{base64_decode, MintFixture};

/// One TSLAx (8 decimals).
const TSLA: u64 = 100_000_000;

/// Every event of type `T` in a transaction's logs.
fn events<T: AnchorDeserialize + Discriminator>(meta: &TransactionMetadata) -> Vec<T> {
    meta.logs
        .iter()
        .filter_map(|line| line.strip_prefix("Program data: "))
        .map(base64_decode)
        .filter(|bytes| bytes.starts_with(T::DISCRIMINATOR))
        .map(|bytes| T::deserialize(&mut &bytes[8..]).expect("event layout"))
        .collect()
}

fn one<T: AnchorDeserialize + Discriminator>(meta: &TransactionMetadata) -> T {
    let mut all = events::<T>(meta);
    assert_eq!(all.len(), 1, "exactly one event");
    all.remove(0)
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

/// The keeper sends `sweep`; the event and the CU.
fn sweep(d: &mut Desk, market: Option<&str>) -> (SweepProgress, u64) {
    let ix = d.sweep_ix(market);
    let meta = d.world.send_ok("sweep", vec![ix], SEEDS.keeper);
    (one(&meta), program_compute_units(&meta.logs, &vigil::ID))
}

/// A resting limit order of the owner on the trading account (the SDK's builder).
fn rest(d: &Desk, symbol: &str, bid: bool, ticks: u64, lots: u64) -> Instruction {
    use phoenix_rise_ix::limit_order::{create_place_limit_order_ix, LimitOrderParams};
    use phoenix_rise_ix::types::Side;
    let m = d.world.market(symbol);
    let params = LimitOrderParams::builder()
        .trader(d.user)
        .trader_account(d.keys.trade_trader)
        .perp_asset_map(d.world.perp_asset_map)
        .orderbook(m.orderbook)
        .spline_collection(m.spline_collection)
        .global_trader_index(d.world.trader_index.global_trader_index.clone())
        .active_trader_buffer(d.world.trader_index.active_trader_buffer.clone())
        .side(if bid { Side::Bid } else { Side::Ask })
        .price_in_ticks(ticks)
        .num_base_lots(lots)
        .symbol(symbol)
        .build()
        .expect("limit order params");
    create_place_limit_order_ix(params)
        .expect("limit order")
        .into()
}

/// An IOC of the owner on the trading account.
fn trade(d: &Desk, symbol: &str, buy: bool, lots: u64, limit: u64) -> Instruction {
    let side = if buy {
        phoenix_cpi::Side::Bid
    } else {
        phoenix_cpi::Side::Ask
    };
    let order = phoenix_cpi::IocOrder::market(side, lots, Some(limit));
    d.world
        .direct_market_order(&d.user, &d.keys.trade_trader, symbol, &order)
}

fn vault(d: &Desk) -> u64 {
    d.world.token_amount(&d.pool.usdc_vault)
}

fn margin(d: &Desk) -> MarginAccount {
    d.margin_state()
}

/// Trading account: perp entries, HOT flag.
fn trade_activity(d: &Desk) -> ((u32, u32), bool) {
    let data = d.world.account_data(&d.keys.trade_trader);
    let header = d.world.trader(&d.keys.trade_trader);
    (
        phoenix_cpi::trader_perp_activity(&data).expect("trader map"),
        header.capability_flags & phoenix_cpi::CAPABILITY_HOT != 0,
    )
}

/// The account of the scenario, at $150 (`OPEN`, Wednesday 2 Dec 10:00 ET):
/// 100 TSLAx, 11,500 USDC borrowed of which `withdrawn` went to the owner's
/// wallet, a 10% carry floor hedged (1,000 lots short), the owner long
/// 1,000 lots of SOL and resting a bid of 10 lots at $90.
fn scenario_account(withdrawn: u64, floor_bps: u16) -> (Desk, MintFixture) {
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * TSLA);
    d.ok("borrow", d.borrow_ix(11_500 * USDC), SEEDS.user);
    d.ok(
        "withdraw_from_trade",
        d.withdraw_from_trade_ix(withdrawn),
        SEEDS.user,
    );
    d.ok("floor", d.floor_ix(&tsla.address, floor_bps), SEEDS.user);
    let ix = d.rebalance_ix(&tsla.address);
    d.world.send_ok("rebalance (floor)", vec![ix], SEEDS.keeper);
    d.world.send_ok(
        "owner buys 5 SOL",
        vec![trade(&d, "SOL", true, 500, 152_000)],
        SEEDS.user,
    );
    d.world.send_ok(
        "owner rests a bid",
        vec![rest(&d, "SOL", true, 90_000, 10)],
        SEEDS.user,
    );
    (d, tsla)
}

/// The owner's USDC sent to its wallet in the scenario: tuned so that the
/// trading account's cash brings the debt to where the liquidation must eat
/// into the hedged slice (and the hedge must be trimmed after it).
const WITHDRAWN: u64 = 10_775_700_000;
/// The scenario's carry floor: 25% of the position, 2,500 lots at $150.
const FLOOR_BPS: u16 = 2_500;
/// $1 of SOL per lot at $100, micro-USD.
const LOT_AT_100: u64 = 1_000_000;

/// Liquidation of the scenario's position at $100, written out for the
/// desk's table (`OPEN`, tier 0: 80% initial, hedged 95%), bonus 1.5% and
/// trim cost 110 bps, independently of `vigil::recovery`.
struct Written {
    amount: u64,
    short_lots: u64,
    equity: i128,
    shares: u128,
    index: u128,
}

impl Written {
    /// Raw TSLAx a repayment of `r` atoms buys: `r · 1.015` worth at $100
    /// (one raw unit, 10^-8 share, is worth exactly one micro-USD there).
    fn seized(&self, r: u64) -> u64 {
        ((u128::from(r) * 10_150 / 10_000) as u64).min(self.amount)
    }
    fn debt_after(&self, r: u64) -> u128 {
        let owed = (self.shares * self.index).div_ceil(WAD);
        if u128::from(r) >= owed {
            return 0;
        }
        let burned = u128::from(r) * WAD / self.index;
        ((self.shares - burned) * self.index).div_ceil(WAD)
    }
    /// `C_init + E − D` after the repayment and the trim, micro-USD.
    fn excess(&self, r: u64) -> i128 {
        let value = self.amount - self.seized(r);
        let lots = self.short_lots.min(value / LOT_AT_100);
        let hedged = lots * LOT_AT_100;
        let credit = hedged * 9_500 / 10_000 + (value - hedged) * 8_000 / 10_000;
        let cost = ((self.short_lots - lots) * LOT_AT_100 * 110).div_ceil(10_000);
        self.equity + i128::from(credit) - i128::from(cost) - self.debt_after(r) as i128
    }
}

#[test]
fn scenario_sweep_then_liquidate_and_trim_then_restore_reconcile_to_the_atom() {
    let (mut d, tsla) = scenario_account(WITHDRAWN, FLOOR_BPS);
    let sol = d.entry_index("SOL");
    let vault0 = vault(&d);
    let ember0 = d.world.token_amount(&phoenix_cpi::EMBER_VAULT);
    let pool0 = d.pool_state();
    let keeper_usdc0 = 20_000 * USDC;
    let keeper_usdc = d.keeper_usdc;
    d.world.mint_usdc(keeper_usdc, keeper_usdc0);

    // 0. The account: 100 TSLAx ($15,000), 11,500 USDC borrowed (all but
    //    474.5 sent to the wallet), 2,500 lots short in the hedge account
    //    (25% of the value; 562.50 of margin drawn), the owner long 500 lots
    //    and resting a bid. Healthy: a sweep is refused.
    let v = d.health();
    assert!(v.healthy && v.initial_ok);
    let floor_margin = 562_500_000;
    assert_eq!(v.debt, 11_500 * USDC + floor_margin);
    assert_eq!(d.short_lots(sol), 2_500);
    assert_eq!(
        trade_activity(&d),
        ((1, 1), true),
        "a position and a resting order"
    );
    assert_eq!(margin(&d).recovery, RecoveryState::Active);
    d.refuse(
        "sweep, healthy",
        d.sweep_ix(None),
        SEEDS.keeper,
        VigilError::SweepNotAllowed,
    );

    // 1. $115: unhealthy, but a full hedge would restore maintenance, so
    //    the sweep is refused (rebalance_hedge is the defence here).
    d.move_price("SOL", 115_000);
    let v = d.health();
    assert!(!v.healthy);
    let full = i128::from(v.positions[0].value) * 9_800 / 10_000;
    assert!(full + i128::from(v.equity) >= i128::from(v.debt));
    d.refuse(
        "sweep, a hedge would suffice",
        d.sweep_ix(None),
        SEEDS.keeper,
        VigilError::SweepNotAllowed,
    );

    // 2. The stock gaps to $100: unhealthy even fully hedged. A third party
    //    opens the sweep: the delegate is revoked first.
    d.move_price("SOL", 100_000);
    let v = d.health();
    let debt_a = v.debt;
    let fully_hedged = 9_800 * USDC as i128 + i128::from(v.equity) - i128::from(debt_a);
    assert!(fully_hedged < 0, "{fully_hedged}");
    let (a, cu_a) = sweep(&mut d, None);
    assert_eq!(a.step, vigil::events::sweep_step::REVOKED);
    assert_eq!(a.caller, d.keeper);
    assert_eq!(i128::from(a.maint_margin_fully_hedged), fully_hedged);
    assert_eq!(
        i128::from(a.maint_margin),
        i128::from(v.credit_maint) + i128::from(v.equity) - i128::from(debt_a)
    );
    assert_eq!((a.debt_before, a.debt_after), (debt_a, debt_a));
    assert_eq!(
        d.world.trader(&d.keys.trade_trader).position_authority,
        d.keys.trade_authority
    );
    assert_eq!(margin(&d).recovery, RecoveryState::Sweeping);
    // The owner's next order fails: Phoenix no longer knows it.
    let failed = d.world.send_err(
        "owner order after the revoke",
        vec![trade(&d, "SOL", false, 10, 90_000)],
        SEEDS.user,
    );
    assert_instruction_error("owner", &failed, 0, InstructionError::IncorrectAuthority);
    // Not flat yet; nothing handed back while sweeping.
    d.refuse(
        "step C too early",
        d.sweep_ix(None),
        SEEDS.keeper,
        VigilError::TradeAccountNotFlat,
    );
    d.refuse(
        "borrow while sweeping",
        d.borrow_ix(USDC),
        SEEDS.user,
        VigilError::AccountInRecovery,
    );
    d.refuse(
        "withdraw_from_trade while sweeping",
        d.withdraw_from_trade_ix(USDC),
        SEEDS.user,
        VigilError::AccountInRecovery,
    );
    d.refuse(
        "restore below the initial level",
        d.restore_ix(),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );

    // 3. Step B on SOL: the resting bid cancelled, the long sold reduce-only
    //    at no less than $100 moved 1% down.
    let (b, cu_b) = sweep(&mut d, Some("SOL"));
    d.freshen_oracles();
    assert_eq!(b.step, vigil::events::sweep_step::MARKET);
    assert_eq!((b.asset_id, b.base_before, b.base_after), (sol, 500, 0));
    assert_eq!(b.limit_ticks, 99_000);
    assert_eq!(
        trade_activity(&d),
        ((0, 0), false),
        "flat, no resting order"
    );
    d.refuse(
        "step B again",
        d.sweep_ix(Some("SOL")),
        SEEDS.keeper,
        VigilError::NothingToSweepOnMarket,
    );

    // 4. Step C: what Phoenix releases comes back against the debt.
    let trade_cash = d.collateral(&d.keys.trade_trader);
    let vault_c = vault(&d);
    let (c, cu_c) = sweep(&mut d, None);
    assert_eq!(c.step, vigil::events::sweep_step::SWEPT);
    assert_eq!(c.withdrawable, trade_cash as u64);
    assert!(c.withdrawable < c.debt_before);
    assert_eq!((c.requested, c.received), (c.withdrawable, c.withdrawable));
    assert_eq!(vault(&d) - vault_c, c.received);
    assert_eq!(c.debt_after, c.debt_before - c.received);
    assert_eq!(d.collateral(&d.keys.trade_trader), 0);
    assert_eq!(margin(&d).recovery, RecoveryState::Swept);
    let v = d.health();
    assert!(
        !v.healthy,
        "still unhealthy after the trading account's cash"
    );
    assert_eq!(v.debt, c.debt_after);

    // 5. In OPEN, a liquidator repays up to the cap. The cap, written out:
    //    the smallest repayment that restores the initial condition after
    //    the trim (binary search on the written-out excess).
    assert_eq!(v.session, 0, "OPEN");
    let m = margin(&d);
    let pool = d.pool_state();
    let w = Written {
        amount: 100 * TSLA,
        short_lots: 2_500,
        equity: i128::from(v.equity),
        shares: m.debt_shares,
        index: pool.ledger.borrow_index,
    };
    assert!(w.excess(0) < 0);
    let max_pos = (100 * TSLA as u128 * 10_000).div_ceil(10_150) as u64;
    assert!(w.seized(max_pos) == 100 * TSLA && w.seized(max_pos - 1) < 100 * TSLA);
    let hi = (v.debt).min(max_pos);
    assert!(w.excess(hi) >= 0, "restorable");
    let (mut lo, mut up) = (0u64, hi);
    while up - lo > 1 {
        let mid = lo + (up - lo) / 2;
        if w.excess(mid) >= 0 {
            up = mid;
        } else {
            lo = mid;
        }
    }
    let cap = up;
    assert!(w.excess(cap) >= 0 && w.excess(cap - 1) < 0);
    // The liquidation eats into the hedged slice: the short is now larger
    // than the position left, so it must be trimmed.
    let left = 100 * TSLA - w.seized(cap);
    assert!(left / LOT_AT_100 < 2_500, "position left below the short");
    let ix = d.liquidate_ix(&tsla, cap + 1);
    d.refuse(
        "one atom above the cap",
        ix,
        SEEDS.keeper,
        VigilError::LiquidationAboveCap,
    );

    // In one transaction: the liquidation, then rebalance_hedge trims the
    // short to the position left and returns the margin it frees.
    let keeper_tsla = d.keeper_token(&tsla);
    let escrow = client::escrow_address(&d.keys.margin_account, &tsla.address);
    let vault_l = vault(&d);
    let ember_l = d.world.token_amount(&phoenix_cpi::EMBER_VAULT);
    let liquidate = d.liquidate_ix(&tsla, cap);
    let rebalance = d.rebalance_ix(&tsla.address);
    let meta = d.world.send_ok(
        "liquidate + rebalance_hedge",
        vec![liquidate, rebalance],
        SEEDS.keeper,
    );
    d.freshen_oracles();
    let l: Liquidated = one(&meta);
    let r: HedgeRebalanced = one(&meta);
    assert_eq!((l.repay, l.received, l.cap), (cap, cap, cap));
    assert!(l.restores_initial);
    assert_eq!(l.seized, w.seized(cap));
    assert_eq!(l.position_after, left);
    assert_eq!(
        (l.price_maint, l.multiplier),
        (100 * USDC, 1_000_000_000_000)
    );
    assert_eq!(l.debt_after as u128, w.debt_after(cap));
    assert!(l.maint_margin_after >= l.maint_margin_before);
    assert_eq!(i128::from(l.initial_excess_after), w.excess(cap));
    assert_eq!(
        d.world.token_amount(&keeper_tsla),
        l.seized,
        "collateral with the bonus"
    );
    assert_eq!(d.world.token_amount(&escrow), left);
    assert_eq!(d.world.token_amount(&keeper_usdc), keeper_usdc0 - cap);
    // The trim: the short cut to at most the position left, margin back.
    assert_eq!(r.lots_before, 2_500);
    assert!(r.lots_after <= left / LOT_AT_100 && r.lots_after < 2_500);
    assert_eq!(r.filled_lots, 2_500 - r.lots_after);
    assert!(r.margin_returned > 0);
    assert_eq!(vault(&d) - vault_l, cap + r.margin_returned);
    assert_eq!(
        ember_l - d.world.token_amount(&phoenix_cpi::EMBER_VAULT),
        r.margin_returned
    );
    assert_eq!(d.short_lots(sol), r.lots_after);
    // The account meets the initial condition on the restoring measure (the
    // liquidation's, `l.initial_excess_after` = the written-out excess, at
    // least 0 above). Rule of 3 Dec: the short left (about the whole
    // position) is beyond the owner's 25% floor, so the borrowing measure
    // view_health reports gives the part above the floor no relief and
    // stays below the debt (was: initial ok, excess +7.207167 USDC).
    let v = d.health();
    assert!(
        v.healthy && !v.initial_ok && v.relief_capped,
        "restoring measure met, borrowing measure not: {v:?}"
    );
    assert!(v.positions[0].hedged_init > v.positions[0].value_init / 4);
    assert_eq!(v.debt, r.debt_after);
    let ix = d.liquidate_ix(&tsla, USDC);
    d.refuse(
        "liquidate a healthy account",
        ix,
        SEEDS.keeper,
        VigilError::LiquidationAccountHealthy,
    );

    // 6. The delegation is control, judged on the borrowing measure: refused
    //    until the owner repays the shortfall (repayment is never blocked);
    //    then the owner takes the delegation back and can trade again.
    d.refuse(
        "restore_delegate below the borrowing measure",
        d.restore_ix(),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
    assert_eq!(margin(&d).recovery, RecoveryState::Swept);
    let shortfall = u64::try_from(-v.initial_excess).expect("below the borrowing measure");
    let repaid = shortfall + 2 * USDC;
    d.fund_user(repaid);
    d.ok(
        "repay the shortfall from the wallet",
        d.repay_ix(repaid, vigil::RepaySource::Wallet),
        SEEDS.user,
    );
    let cu_restore = d.ok("restore_delegate", d.restore_ix(), SEEDS.user);
    assert_eq!(
        d.world.trader(&d.keys.trade_trader).position_authority,
        d.user
    );
    assert_eq!(margin(&d).recovery, RecoveryState::Active);
    d.refuse(
        "restore twice",
        d.restore_ix(),
        SEEDS.user,
        VigilError::RestoreNotAllowed,
    );
    let headroom = d.health().initial_excess;
    assert!(headroom > USDC as i64, "{headroom}");
    d.ok("borrow 1 USDC", d.borrow_ix(USDC), SEEDS.user);
    d.world.send_ok(
        "the owner trades again",
        vec![trade(&d, "SOL", true, 1, 101_000)],
        SEEDS.user,
    );

    // 7. Balances reconcile to the atom, from the account as set up (its
    //    11,500 borrowed and 562.50 of floor margin already out).
    let pool = d.pool_state();
    let drawn = USDC;
    let back = c.received + cap + r.margin_returned + repaid;
    assert_eq!(vault(&d), vault0 - drawn + back);
    assert_eq!(pool.ledger.cash, pool0.ledger.cash - drawn + back);
    assert_eq!(
        d.world.token_amount(&phoenix_cpi::EMBER_VAULT),
        ember0 + drawn - c.received - r.margin_returned
    );
    assert_eq!(
        (pool.usdc_funded, pool.usdc_defunded),
        (
            pool0.usdc_funded + drawn,
            pool0.usdc_defunded + c.received + r.margin_returned
        )
    );
    assert_eq!(
        (pool0.usdc_funded, pool0.usdc_defunded),
        (11_500 * USDC + floor_margin, 0)
    );
    let asset: vigil::state::Asset = client::read_account(
        &d.world,
        &client::asset_address(&d.pool.pool, &tsla.address),
    );
    assert_eq!(asset.total_escrowed_raw, left);
    assert_eq!(margin(&d).positions[0].amount, left);
    // No interest: the Clock did not move. The debt is what was drawn less
    // what came back (each repayment burns shares rounded down: at most one
    // atom more per step; four steps with the wallet repayment).
    let debt = d.health().debt;
    let principal = 11_500 * USDC + floor_margin + drawn - back;
    assert!(
        debt >= principal && debt <= principal + 4,
        "{debt} {principal}"
    );

    println!(
        "SCENARIO | debt at the gap {debt_a} | full-hedge margin {fully_hedged} | trade cash back {} | \
         debt after C {} | E {} | cap {cap} | seized {} raw | left {left} | short {} -> {} | margin back {} | \
         excess after {} | CU sweep A {cu_a} B {cu_b} C {cu_c} restore {cu_restore} liquidate+rebalance {}",
        c.received,
        c.debt_after,
        w.equity,
        l.seized,
        r.lots_before,
        r.lots_after,
        r.margin_returned,
        headroom,
        program_compute_units(&meta.logs, &vigil::ID)
    );
}

// ---------------------------------------------------------------------------
// Edges
// ---------------------------------------------------------------------------

/// 100 TSLAx, 11,500 borrowed, `withdrawn` sent to the wallet, the owner long
/// 500 lots of SOL, no hedge; SOL gaps to $100; swept through A, B and C.
fn swept_account(withdrawn: u64) -> (Desk, MintFixture) {
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * TSLA);
    d.ok("borrow", d.borrow_ix(11_500 * USDC), SEEDS.user);
    if withdrawn > 0 {
        d.ok(
            "withdraw_from_trade",
            d.withdraw_from_trade_ix(withdrawn),
            SEEDS.user,
        );
    }
    d.world.send_ok(
        "owner buys 5 SOL",
        vec![trade(&d, "SOL", true, 500, 152_000)],
        SEEDS.user,
    );
    d.move_price("SOL", 100_000);
    sweep(&mut d, None);
    sweep(&mut d, Some("SOL"));
    d.freshen_oracles();
    sweep(&mut d, None);
    assert_eq!(margin(&d).recovery, RecoveryState::Swept);
    assert!(!d.health().healthy);
    (d, tsla)
}

/// Every account a liquidation touches, for before/after comparisons.
fn liquidation_accounts(d: &mut Desk, mint: &MintFixture) -> Vec<Pubkey> {
    let keeper_token = d.keeper_token(mint);
    vec![
        d.pool.pool,
        d.pool.usdc_vault,
        d.keys.margin_account,
        client::asset_address(&d.pool.pool, &mint.address),
        client::escrow_address(&d.keys.margin_account, &mint.address),
        d.keeper_usdc,
        keeper_token,
    ]
}

#[test]
fn two_markets_are_swept_one_by_one_and_market_accounts_are_checked() {
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * TSLA);
    d.ok("borrow", d.borrow_ix(11_500 * USDC), SEEDS.user);
    d.ok(
        "withdraw_from_trade",
        d.withdraw_from_trade_ix(9_500 * USDC),
        SEEDS.user,
    );
    let btc_limit = d.world.price_ticks("BTC", 101_000.0);
    d.world.send_ok(
        "owner long SOL and BTC",
        vec![
            trade(&d, "SOL", true, 500, 152_000),
            trade(&d, "BTC", true, 10, btc_limit),
        ],
        SEEDS.user,
    );
    let (sol, btc) = (d.entry_index("SOL"), d.entry_index("BTC"));
    assert_eq!(trade_activity(&d).0, (2, 2), "two markets");
    d.move_price("SOL", 100_000);
    sweep(&mut d, None);
    // The market accounts must be the entry's: SOL's index with BTC's
    // orderbook, an index past the map, and no accounts at all are refused.
    let mut wrong = d.sweep_ix(Some("SOL"));
    let btc_book = d.world.market("BTC");
    let at = wrong
        .accounts
        .iter()
        .position(|m| m.pubkey == d.world.market("SOL").orderbook)
        .expect("orderbook");
    wrong.accounts[at].pubkey = btc_book.orderbook;
    wrong.accounts[at + 1].pubkey = btc_book.spline_collection;
    d.refuse(
        "SOL index, BTC book",
        wrong,
        SEEDS.keeper,
        VigilError::SweepMarketMismatch,
    );
    let mut past = d.sweep_ix(Some("SOL"));
    past.data = anchor_lang::InstructionData::data(&vigil::instruction::Sweep {
        market: Some(1_000),
    });
    d.refuse(
        "index past the map",
        past,
        SEEDS.keeper,
        VigilError::SweepMarketMismatch,
    );
    let mut no_accounts = d.sweep_ix(None);
    no_accounts.data =
        anchor_lang::InstructionData::data(&vigil::instruction::Sweep { market: Some(sol) });
    d.refuse(
        "no market accounts",
        no_accounts,
        SEEDS.keeper,
        VigilError::SweepMarketMismatch,
    );

    let (b, _) = sweep(&mut d, Some("SOL"));
    d.freshen_oracles();
    assert_eq!((b.asset_id, b.base_before, b.base_after), (sol, 500, 0));
    d.refuse(
        "BTC still open",
        d.sweep_ix(None),
        SEEDS.keeper,
        VigilError::TradeAccountNotFlat,
    );
    let (b, _) = sweep(&mut d, Some("BTC"));
    d.freshen_oracles();
    assert_eq!((b.asset_id, b.base_before, b.base_after), (btc, 10, 0));
    assert_eq!(trade_activity(&d), ((0, 0), false));
    let (c, _) = sweep(&mut d, None);
    assert_eq!(c.step, vigil::events::sweep_step::SWEPT);
    assert!(c.received > 0);
    d.refuse(
        "a market once swept",
        d.sweep_ix(Some("SOL")),
        SEEDS.keeper,
        VigilError::NothingToSweep,
    );
}

#[test]
fn a_swept_account_refuses_cash_and_control_while_repay_deposits_and_the_hedge_work() {
    let (mut d, tsla) = swept_account(9_500 * USDC);
    let user = d.user;
    d.refuse(
        "borrow",
        d.borrow_ix(USDC),
        SEEDS.user,
        VigilError::AccountInRecovery,
    );
    d.refuse(
        "withdraw_from_trade",
        d.withdraw_from_trade_ix(USDC),
        SEEDS.user,
        VigilError::AccountInRecovery,
    );
    let token = d.user_token(&tsla);
    let ix = client::withdraw_collateral_with_health(
        &d.world,
        &user,
        &tsla.address,
        &tsla.owner,
        &token,
        TSLA,
        &d.held,
    );
    d.refuse(
        "withdraw_collateral with debt",
        ix,
        SEEDS.user,
        VigilError::AccountInRecovery,
    );
    // Repayment, deposits and the hedge keep working.
    d.fund_user(20_000 * USDC);
    let debt = d.health().debt;
    d.ok(
        "repay 100",
        d.repay_ix(100 * USDC, vigil::RepaySource::Wallet),
        SEEDS.user,
    );
    assert_eq!(d.health().debt, debt - 100 * USDC);
    d.deposit(&tsla, TSLA);
    // Back above the initial level (the fixture book is too thin for the
    // full hedge an account this deep would ask): the owner's carry floor,
    // then the hedge, both work while swept.
    d.ok(
        "repay 2,000",
        d.repay_ix(2_000 * USDC, vigil::RepaySource::Wallet),
        SEEDS.user,
    );
    assert!(d.health().initial_ok);
    d.ok("floor 5%", d.floor_ix(&tsla.address, 500), SEEDS.user);
    let ix = d.rebalance_ix(&tsla.address);
    let meta = d
        .world
        .send_ok("rebalance_hedge while swept", vec![ix], SEEDS.keeper);
    let e: HedgeRebalanced = one(&meta);
    assert!(
        e.lots_after > 0 && e.margin_added > 0,
        "the hedge still grows"
    );
    d.ok("floor 0", d.floor_ix(&tsla.address, 0), SEEDS.user);
    let ix = d.rebalance_ix(&tsla.address);
    d.world.send_ok("release", vec![ix], SEEDS.keeper);
    d.freshen_oracles();
    // With no debt, collateral leaves (it is no longer the pool's), and the
    // owner takes the delegation back.
    let debt = d.health().debt;
    d.ok(
        "repay all",
        d.repay_ix(debt + USDC, vigil::RepaySource::Wallet),
        SEEDS.user,
    );
    let debt = d.health().debt;
    assert!(debt <= 1, "{debt}");
    if debt == 1 {
        d.ok(
            "repay dust",
            d.repay_ix(1, vigil::RepaySource::Wallet),
            SEEDS.user,
        );
    }
    assert_eq!(margin(&d).recovery, RecoveryState::Swept);
    d.ok(
        "withdraw_collateral with no debt",
        client::withdraw_collateral(&d.world, &user, &tsla.address, &tsla.owner, &token, TSLA),
        SEEDS.user,
    );
    d.ok("restore_delegate", d.restore_ix(), SEEDS.user);
    assert_eq!(margin(&d).recovery, RecoveryState::Active);
}

#[test]
fn liquidation_needs_open_a_fresh_price_and_no_corporate_action() {
    let (mut d, tsla) = swept_account(9_500 * USDC);
    d.world.mint_usdc(d.keeper_usdc, 10_000 * USDC);
    let t0 = d.now();
    // 16:00 ET (EXTENDED): refused.
    d.set_time(vigil_tests::desk::utc(2026, 12, 2, 21, 0));
    let ix = d.liquidate_ix(&tsla, USDC);
    d.refuse(
        "EXTENDED",
        ix,
        SEEDS.keeper,
        VigilError::LiquidationOutsideOpen,
    );
    // 20:30 ET (NIGHT): refused.
    d.set_time(vigil_tests::desk::utc(2026, 12, 3, 1, 30));
    let ix = d.liquidate_ix(&tsla, USDC);
    d.refuse(
        "NIGHT",
        ix,
        SEEDS.keeper,
        VigilError::LiquidationOutsideOpen,
    );
    // Internal regime on the perp while the calendar says OPEN: refused.
    d.set_time(t0);
    d.forge_entry("SOL", |e| e[1472] |= phoenix_cpi::ASSET_FLAG_AFTER_HOURS);
    let ix = d.liquidate_ix(&tsla, USDC);
    d.refuse(
        "internal regime",
        ix,
        SEEDS.keeper,
        VigilError::LiquidationOutsideOpen,
    );
    d.forge_entry("SOL", |e| e[1472] &= !phoenix_cpi::ASSET_FLAG_AFTER_HOURS);
    // Stale price: refused.
    let slot = d.world.slot();
    d.forge_entry("SOL", |e| {
        for k in 0..5 {
            let at = 48 + 16 * k;
            e[at..at + 8].copy_from_slice(&(slot - 100).to_le_bytes());
        }
    });
    let ix = d.liquidate_ix(&tsla, USDC);
    d.refuse(
        "stale",
        ix,
        SEEDS.keeper,
        VigilError::LiquidationPriceUnreliable,
    );
    d.freshen_oracles();
    // A corporate-action window of the asset: refused.
    let admin = d.admin;
    let window = vigil::TimeWindow {
        start: t0 - 60,
        end: t0 + 3_600,
    };
    let ix = client::set_corporate_action_window(&d.world, &admin, &tsla.address, window);
    d.ok("corporate action", ix, SEEDS.admin);
    let ix = d.liquidate_ix(&tsla, USDC);
    d.refuse(
        "corporate action",
        ix,
        SEEDS.keeper,
        VigilError::LiquidationCorporateAction,
    );
    let ix = client::set_corporate_action_window(
        &d.world,
        &admin,
        &tsla.address,
        vigil::TimeWindow::default(),
    );
    d.ok("window cleared", ix, SEEDS.admin);
    // 15:50 ET: the last 15 minutes of OPEN (the clock's PRE overlay) are
    // OPEN: allowed (positive control of every refusal above).
    d.set_time(vigil_tests::desk::utc(2026, 12, 2, 20, 50));
    let ix = d.liquidate_ix(&tsla, USDC);
    let meta = d
        .world
        .send_ok("liquidate in OPEN's PRE window", vec![ix], SEEDS.keeper);
    let l: Liquidated = one(&meta);
    assert_eq!((l.repay, l.received), (USDC, USDC));
    assert_eq!(l.seized, 1_015_000, "1 USDC buys $1.015 of TSLAx at $100");
    let v = d.health();
    assert_ne!(v.flags & vigil::valuation::flag::PRE, 0);
}

#[test]
fn token_2022_and_legacy_collateral_are_both_seized_with_their_own_program() {
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    let legacy = vigil_tests::desk::synthetic_mint("LEGACY", 0x51, 6);
    d.list(&legacy, "SOL");
    d.deposit(&tsla, 100 * TSLA);
    d.deposit(&legacy, 50_000_000);
    // $22,500 of collateral at $150: 18,000 of initial credit.
    d.ok("borrow", d.borrow_ix(17_500 * USDC), SEEDS.user);
    d.ok(
        "withdraw_from_trade",
        d.withdraw_from_trade_ix(15_500 * USDC),
        SEEDS.user,
    );
    d.move_price("SOL", 100_000);
    sweep(&mut d, None);
    sweep(&mut d, None);
    assert_eq!(margin(&d).recovery, RecoveryState::Swept);
    d.world.mint_usdc(d.keeper_usdc, 10_000 * USDC);
    for (mint, raw_per_usdc, program) in [
        (
            &tsla,
            1_015_000u64,
            vigil_tests::mints::TOKEN_2022_PROGRAM_ID,
        ),
        (&legacy, 10_150, phoenix_cpi::SPL_TOKEN_PROGRAM_ID),
    ] {
        assert_eq!(mint.owner, program);
        let keeper_token = d.keeper_token(mint);
        let escrow = client::escrow_address(&d.keys.margin_account, &mint.address);
        let escrow0 = d.world.token_amount(&escrow);
        let ix = d.liquidate_ix(mint, 100 * USDC);
        let meta = d
            .world
            .send_ok(&format!("liquidate {}", mint.name), vec![ix], SEEDS.keeper);
        let l: Liquidated = one(&meta);
        assert_eq!(l.seized, 100 * raw_per_usdc, "{}", mint.name);
        assert_eq!(d.world.token_amount(&keeper_token), l.seized);
        assert_eq!(d.world.token_amount(&escrow), escrow0 - l.seized);
        assert_eq!(d.world.account(&keeper_token).unwrap().owner, program);
    }
}

#[test]
fn a_paused_mint_or_a_frozen_escrow_blocks_the_seizure_and_nothing_changes() {
    let (mut d, tsla) = swept_account(9_500 * USDC);
    d.world.mint_usdc(d.keeper_usdc, 10_000 * USDC);
    let keys = liquidation_accounts(&mut d, &tsla);
    let pause =
        vigil_tests::mints::mint_extension_offset(&tsla.data, 26).expect("TSLAx is pausable");
    let set_paused = |d: &mut Desk, on: u8| {
        let mut account = d.world.account(&tsla.address).unwrap();
        account.data[pause + 32] = on;
        d.world.set_account(tsla.address, account);
    };
    let before = d.snapshot(&keys);
    set_paused(&mut d, 1);
    let ix = d.liquidate_ix(&tsla, USDC);
    d.refuse("paused mint", ix, SEEDS.keeper, VigilError::MintPaused);
    assert_eq!(d.snapshot(&keys), before, "nothing moved");
    set_paused(&mut d, 0);
    let escrow = client::escrow_address(&d.keys.margin_account, &tsla.address);
    d.world.set_token_state(&escrow, 2);
    let before = d.snapshot(&keys);
    let ix = d.liquidate_ix(&tsla, USDC);
    d.refuse("frozen escrow", ix, SEEDS.keeper, VigilError::EscrowFrozen);
    assert_eq!(d.snapshot(&keys), before, "nothing moved");
    d.world.set_token_state(&escrow, 1);
    let ix = d.liquidate_ix(&tsla, USDC);
    d.world
        .send_ok("thawed and unpaused", vec![ix], SEEDS.keeper);
}

#[test]
fn a_bonus_above_the_haircut_is_refused_because_it_lowers_health() {
    let (mut d, tsla) = swept_account(9_500 * USDC);
    d.world.mint_usdc(d.keeper_usdc, 10_000 * USDC);
    let admin = d.admin;
    let set_bonus = |d: &mut Desk, bonus: u16| {
        let mut p = vigil_tests::desk::hedge_params();
        p.liq_bonus_bps = bonus;
        let ix = client::set_weight_table(
            &d.world,
            &admin,
            &tsla.address,
            vigil_tests::desk::weight_table(),
            1,
            [3; 32],
            p,
        );
        d.ok("set_weight_table (bonus)", ix, SEEDS.admin);
    };
    // 20% bonus on an 85% maintenance weight: each dollar repaid takes
    // $1.02 of maintenance credit.
    set_bonus(&mut d, 2_000);
    let keys = liquidation_accounts(&mut d, &tsla);
    let before = d.snapshot(&keys);
    let ix = d.liquidate_ix(&tsla, 100 * USDC);
    d.refuse(
        "bonus above the haircut",
        ix,
        SEEDS.keeper,
        VigilError::LiquidationLowersHealth,
    );
    assert_eq!(d.snapshot(&keys), before);
    set_bonus(&mut d, 150);
    let ix = d.liquidate_ix(&tsla, 100 * USDC);
    let meta = d
        .world
        .send_ok("the calibrated bonus", vec![ix], SEEDS.keeper);
    let l: Liquidated = one(&meta);
    assert!(l.maint_margin_after > l.maint_margin_before);
}

#[test]
fn a_position_too_small_is_seized_whole_then_the_debt_is_written_off_reserve_first() {
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * TSLA);
    d.ok("borrow", d.borrow_ix(11_500 * USDC), SEEDS.user);
    d.ok(
        "withdraw_from_trade",
        d.withdraw_from_trade_ix(11_500 * USDC),
        SEEDS.user,
    );
    // Two days of interest (Friday 4 Dec, 10:00 ET): the reserve fills a little.
    d.set_time(vigil_tests::desk::utc(2026, 12, 4, 15, 0));
    d.set_price("SOL", Some(50_000));
    sweep(&mut d, None);
    let (c, _) = sweep(&mut d, None);
    assert_eq!((c.withdrawable, c.requested, c.received), (0, 0, 0));
    assert_eq!(margin(&d).recovery, RecoveryState::Swept);
    // Collateral left: no write-off.
    d.refuse(
        "write-off with collateral",
        d.sweep_ix(None),
        SEEDS.keeper,
        VigilError::WriteOffNotAllowed,
    );
    // $5,000 of collateral against 11,500 of debt: the cap is the whole
    // position, and it does not restore the initial condition.
    let debt = d.health().debt;
    // At $50 one raw unit (10^-8 share) is worth half a micro-USD.
    let whole = (100 * TSLA as u128 * 5_000).div_ceil(10_150) as u64;
    d.world.mint_usdc(d.keeper_usdc, 20_000 * USDC);
    let ix = d.liquidate_ix(&tsla, whole + 1);
    d.refuse(
        "above the position",
        ix,
        SEEDS.keeper,
        VigilError::LiquidationAboveCap,
    );
    let ix = d.liquidate_ix(&tsla, whole);
    let meta = d
        .world
        .send_ok("liquidate the whole position", vec![ix], SEEDS.keeper);
    let l: Liquidated = one(&meta);
    assert!(!l.restores_initial);
    assert_eq!((l.cap, l.seized, l.position_after), (whole, 100 * TSLA, 0));
    assert_eq!(
        margin(&d).positions[0],
        vigil::state::CollateralPosition::default()
    );
    d.held.clear();
    // The write-off: reserve first, then the lenders.
    let pool0 = d.pool_state();
    let lender: vigil::state::LenderPosition = client::read_account(
        &d.world,
        &client::lender_position_address(&d.pool.pool, &d.lender),
    );
    let value0 = vigil::lending::share_value(&pool0.ledger, lender.shares).unwrap();
    let reserve0 = pool0.ledger.reserve_scaled;
    assert!(reserve0 > 0, "two days of interest fed the reserve");
    let remaining = debt - whole;
    let ix = d.sweep_ix(None);
    let meta = d.world.send_ok("write-off", vec![ix], SEEDS.keeper);
    let w: DebtWrittenOff = one(&meta);
    let pool1 = d.pool_state();
    assert_eq!(pool1.ledger.reserve_scaled, 0, "the reserve absorbed first");
    assert_eq!(w.absorbed_by_reserve as u128, reserve0 / WAD);
    assert!(
        w.debt >= remaining && w.debt <= remaining + 1,
        "{} {remaining}",
        w.debt
    );
    assert!(w.borne_by_lenders + w.absorbed_by_reserve >= w.debt);
    assert!(w.borne_by_lenders + w.absorbed_by_reserve <= w.debt + 1);
    assert_eq!(pool1.ledger.total_debt_shares, 0);
    assert_eq!(margin(&d).debt_shares, 0);
    // The lenders' assets fell by exactly the debt less the reserve.
    let lost = pool0.ledger.assets_scaled().unwrap() - pool1.ledger.assets_scaled().unwrap();
    assert_eq!(lost, pool0.ledger.debt_scaled().unwrap() - reserve0);
    let value1 = vigil::lending::share_value(&pool1.ledger, lender.shares).unwrap();
    let fall = value0 - value1;
    assert!(
        fall + 2 >= u128::from(w.borne_by_lenders) && fall <= u128::from(w.borne_by_lenders) + 2,
        "share value fell by {fall}, lenders bore {}",
        w.borne_by_lenders
    );
    d.refuse(
        "nothing left",
        d.sweep_ix(None),
        SEEDS.keeper,
        VigilError::NothingToSweep,
    );
    println!(
        "WRITE-OFF | debt {} | reserve absorbed {} | lenders bore {} | lender share value {value0} -> {value1} | CU {}",
        w.debt,
        w.absorbed_by_reserve,
        w.borne_by_lenders,
        program_compute_units(&meta.logs, &vigil::ID)
    );
}

#[test]
fn a_version_4_margin_account_is_migrated_to_version_5_active() {
    let mut d = Desk::new(100_000 * USDC);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * TSLA);
    d.ok("borrow", d.borrow_ix(1_000 * USDC), SEEDS.user);
    let address = d.keys.margin_account;
    let current = d.world.account(&address).unwrap();
    assert_eq!(current.data.len(), 543);
    let mut v4 = current.clone();
    v4.data.truncate(vigil::constants::MARGIN_ACCOUNT_V4_LEN);
    v4.data[vigil::constants::MARGIN_ACCOUNT_V1_LEN] = 4;
    v4.lamports = d.world.ctx.svm.minimum_balance_for_rent_exemption(542);
    d.world.set_account(address, v4.clone());
    let failed = d
        .world
        .send_err("sweep on v4", vec![d.sweep_ix(None)], SEEDS.keeper);
    assert!(vigil_tests::harness::instruction_error(&failed).is_some());
    let (keeper, user) = (d.keeper, d.user);
    d.ok(
        "migrate v4 -> v5",
        client::migrate_margin_account(&d.world, &keeper, &user),
        SEEDS.keeper,
    );
    let migrated = d.world.account(&address).unwrap();
    assert_eq!(migrated.data.len(), 543);
    assert_eq!(
        &migrated.data[vigil::constants::MARGIN_ACCOUNT_V1_LEN + 1..542],
        &v4.data[vigil::constants::MARGIN_ACCOUNT_V1_LEN + 1..]
    );
    let m = margin(&d);
    assert_eq!((m.layout_version, m.recovery), (5, RecoveryState::Active));
    assert!(m.debt_shares > 0);
    d.refuse(
        "then a sweep reads it",
        d.sweep_ix(None),
        SEEDS.keeper,
        VigilError::SweepNotAllowed,
    );
}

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
            let mint = vigil_tests::desk::synthetic_mint(&format!("SYN-{i}"), 0x70 + i as u8, 6);
            d.list(&mint, symbols[i % 3]);
            d.deposit(&mint, 1_000);
        }
        assert_eq!(d.held.len(), n);
        let ix = d.borrow_ix(11_500 * USDC);
        d.world.send_ok(
            "borrow",
            vec![vigil_tests::harness::compute_unit_limit(1_400_000), ix],
            SEEDS.user,
        );
        let ix = d.withdraw_from_trade_ix(9_500 * USDC);
        d.world.send_ok(
            "withdraw_from_trade",
            vec![vigil_tests::harness::compute_unit_limit(1_400_000), ix],
            SEEDS.user,
        );
        d.world.send_ok(
            "owner buys 5 SOL",
            vec![trade(&d, "SOL", true, 500, 152_000)],
            SEEDS.user,
        );
        d.move_price("SOL", 100_000);
        let (_, a) = sweep(&mut d, None);
        let (_, b) = sweep(&mut d, Some("SOL"));
        d.freshen_oracles();
        let (_, c) = sweep(&mut d, None);
        d.world.mint_usdc(d.keeper_usdc, 10_000 * USDC);
        let ix = d.liquidate_ix(&tsla, 1_000 * USDC);
        let meta = d.world.send_ok("liquidate", vec![ix], SEEDS.keeper);
        let liq = program_compute_units(&meta.logs, &vigil::ID);
        let cap = one::<Liquidated>(&meta).cap;
        d.fund_user(20_000 * USDC);
        let debt = d.health().debt;
        d.ok(
            "repay half",
            d.repay_ix(debt / 2, vigil::RepaySource::Wallet),
            SEEDS.user,
        );
        let restore = d.ok("restore_delegate", d.restore_ix(), SEEDS.user);
        table.push((n, a, b, c, liq, restore, cap));
    }
    for (n, a, b, c, liq, restore, cap) in &table {
        println!(
            "CU | {n} positions | sweep A {a} | sweep B {b} | sweep C {c} | liquidate {liq} \
             (cap then {cap}) | restore_delegate {restore}"
        );
        assert!(*a < 1_400_000 && *b < 1_400_000 && *c < 1_400_000 && *liq < 1_400_000);
    }
}

#[test]
fn step_c_takes_only_the_debt_and_the_excess_stays_for_the_owner() {
    // The owner keeps the 11,500 borrowed in the trading account and is
    // short 30 SOL: the gap that sinks the collateral pays the short.
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * TSLA);
    d.ok("borrow", d.borrow_ix(11_500 * USDC), SEEDS.user);
    d.world.send_ok(
        "owner sells 30 SOL",
        vec![trade(&d, "SOL", false, 3_000, 148_000)],
        SEEDS.user,
    );
    d.move_price("SOL", 100_000);
    sweep(&mut d, None);
    let (b, _) = sweep(&mut d, Some("SOL"));
    d.freshen_oracles();
    assert_eq!((b.base_before, b.base_after), (-3_000, 0));
    assert_eq!(b.limit_ticks, 101_000, "a buy's limit: $100 moved 1% up");
    let cash = d.collateral(&d.keys.trade_trader) as u64;
    let debt = d.health().debt;
    assert!(cash > debt, "{cash} {debt}");
    let (c, _) = sweep(&mut d, None);
    assert_eq!(
        (c.withdrawable, c.requested, c.received),
        (cash, debt, debt)
    );
    assert_eq!(c.debt_after, 0);
    assert_eq!(
        d.collateral(&d.keys.trade_trader) as u64,
        cash - debt,
        "the excess stays in the trading account"
    );
    // Swept with nothing owed: nothing to write off, the owner takes the
    // delegation back and withdraws the excess.
    d.refuse(
        "nothing owed",
        d.sweep_ix(None),
        SEEDS.keeper,
        VigilError::NothingToSweep,
    );
    d.ok("restore_delegate", d.restore_ix(), SEEDS.user);
    let wallet = d.world.token_amount(&d.user_usdc);
    d.ok(
        "withdraw the excess",
        d.withdraw_from_trade_ix(cash - debt),
        SEEDS.user,
    );
    assert_eq!(d.world.token_amount(&d.user_usdc), wallet + cash - debt);
}

// ---------------------------------------------------------------------------
// Liquidation without a sweep (decision of 2 Dec)
// ---------------------------------------------------------------------------

/// The written-out cap of [`Written`]: the binary search's answer and the
/// largest repayment (the debt or the whole position at $100).
fn written_cap(w: &Written, debt: u64) -> u64 {
    let max_pos = (u128::from(w.amount) * 10_000).div_ceil(10_150) as u64;
    let hi = debt.min(max_pos);
    assert!(w.excess(0) < 0 && w.excess(hi) >= 0, "restorable");
    let (mut lo, mut up) = (0u64, hi);
    while up - lo > 1 {
        let mid = lo + (up - lo) / 2;
        if w.excess(mid) >= 0 {
            up = mid;
        } else {
            lo = mid;
        }
    }
    assert!(w.excess(up) >= 0 && w.excess(up - 1) < 0);
    up
}

#[test]
fn an_unswept_delegated_account_is_liquidated_its_hedge_trimmed_its_owner_and_cash_untouched() {
    // 100 TSLAx, 11,018 borrowed and 9,018 sent to the wallet (2,000 left in
    // the trading account), a 25% floor hedged at $150; the stock gaps to
    // $100. A full hedge would restore maintenance on paper, so `sweep` is
    // refused; in OPEN, `liquidate` is not.
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * TSLA);
    d.ok("borrow", d.borrow_ix(11_018 * USDC), SEEDS.user);
    d.ok(
        "withdraw_from_trade",
        d.withdraw_from_trade_ix(9_018 * USDC),
        SEEDS.user,
    );
    d.ok("floor", d.floor_ix(&tsla.address, FLOOR_BPS), SEEDS.user);
    let ix = d.rebalance_ix(&tsla.address);
    d.world.send_ok("rebalance (floor)", vec![ix], SEEDS.keeper);
    let sol = d.entry_index("SOL");
    assert_eq!(d.short_lots(sol), 2_500);
    d.move_price("SOL", 100_000);
    let v = d.health();
    assert!(!v.healthy && v.session == 0);
    let fully_hedged = 9_800 * USDC as i128 + i128::from(v.equity) - i128::from(v.debt);
    assert!(
        fully_hedged >= 0,
        "a full hedge would suffice: {fully_hedged}"
    );
    d.refuse(
        "sweep",
        d.sweep_ix(None),
        SEEDS.keeper,
        VigilError::SweepNotAllowed,
    );
    assert_eq!(margin(&d).recovery, RecoveryState::Active);
    let trade_cash = d.collateral(&d.keys.trade_trader);
    assert_eq!(trade_cash, 2_000 * USDC as i64);

    let m = margin(&d);
    let w = Written {
        amount: 100 * TSLA,
        short_lots: 2_500,
        equity: i128::from(v.equity),
        shares: m.debt_shares,
        index: d.pool_state().ledger.borrow_index,
    };
    let cap = written_cap(&w, v.debt);
    let left = 100 * TSLA - w.seized(cap);
    assert!(
        left / LOT_AT_100 < 2_500,
        "the short outgrows the position left"
    );
    d.world.mint_usdc(d.keeper_usdc, 20_000 * USDC);
    let ix = d.liquidate_ix(&tsla, cap + 1);
    d.refuse(
        "one atom above the cap",
        ix,
        SEEDS.keeper,
        VigilError::LiquidationAboveCap,
    );
    let liquidate = d.liquidate_ix(&tsla, cap);
    let rebalance = d.rebalance_ix(&tsla.address);
    let meta = d.world.send_ok(
        "liquidate + rebalance_hedge",
        vec![liquidate, rebalance],
        SEEDS.keeper,
    );
    d.freshen_oracles();
    let l: Liquidated = one(&meta);
    let r: HedgeRebalanced = one(&meta);
    assert_eq!((l.repay, l.cap, l.seized), (cap, cap, w.seized(cap)));
    assert!(l.restores_initial);
    assert_eq!(i128::from(l.initial_excess_after), w.excess(cap));
    assert!(l.maint_margin_after >= l.maint_margin_before);
    assert!(
        r.lots_after <= left / LOT_AT_100 && r.margin_returned > 0,
        "trimmed"
    );
    // The owner keeps the delegation and the trading account's cash.
    assert_eq!(
        d.world.trader(&d.keys.trade_trader).position_authority,
        d.user
    );
    assert_eq!(d.collateral(&d.keys.trade_trader), trade_cash);
    assert_eq!(margin(&d).recovery, RecoveryState::Active);
    // The restoring measure is met (`l.initial_excess_after`, above). Rule
    // of 3 Dec: the trimmed short (about the whole position left) is beyond
    // the 25% floor, so on the borrowing measure the account stays below
    // its debt (was: initial ok) and the owner can add no risk: the
    // trading account's cash stays until the shortfall is repaid.
    let v = d.health();
    assert!(v.healthy && !v.initial_ok && v.relief_capped, "{v:?}");
    d.refuse(
        "borrow one atom",
        d.borrow_ix(1),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
    d.refuse(
        "withdraw_from_trade one atom",
        d.withdraw_from_trade_ix(1),
        SEEDS.user,
        VigilError::InitialHealthViolated,
    );
    println!(
        "UNSWEPT | full-hedge margin {fully_hedged} | cap {cap} | seized {} | short 2500 -> {} | margin back {}",
        l.seized, r.lots_after, r.margin_returned
    );
}

#[test]
fn the_deadlock_a_hedge_that_cannot_be_funded_is_resolved_by_liquidation_in_open() {
    // A full hedge would cure the account on paper, but its margin cannot be
    // funded (the account's debt cap is reached): `rebalance_hedge` and
    // `sweep` are both refused, and the price keeps falling. In OPEN,
    // `liquidate` is accepted.
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * TSLA);
    d.ok("borrow", d.borrow_ix(9_000 * USDC), SEEDS.user);
    d.ok(
        "withdraw_from_trade",
        d.withdraw_from_trade_ix(7_000 * USDC),
        SEEDS.user,
    );
    let params = vigil::LendingParams {
        max_debt_per_account: 9_000 * USDC,
        ..d.pool_state().lending
    };
    let admin = d.admin;
    d.ok(
        "account debt cap reached",
        client::set_lending_params(&d.world, &admin, params),
        SEEDS.admin,
    );
    d.move_price("SOL", 100_000);
    let v = d.health();
    assert!(!v.healthy);
    assert!(
        9_800 * USDC + v.equity as u64 >= v.debt,
        "a full hedge would suffice"
    );
    d.refuse(
        "the hedge cannot be funded",
        d.rebalance_ix(&tsla.address),
        SEEDS.keeper,
        VigilError::InsufficientPoolCash,
    );
    d.refuse(
        "sweep",
        d.sweep_ix(None),
        SEEDS.keeper,
        VigilError::SweepNotAllowed,
    );
    let m = margin(&d);
    let w = Written {
        amount: 100 * TSLA,
        short_lots: 0,
        equity: i128::from(v.equity),
        shares: m.debt_shares,
        index: d.pool_state().ledger.borrow_index,
    };
    let cap = written_cap(&w, v.debt);
    d.world.mint_usdc(d.keeper_usdc, 20_000 * USDC);
    let ix = d.liquidate_ix(&tsla, cap + 1);
    d.refuse(
        "one atom above the cap",
        ix,
        SEEDS.keeper,
        VigilError::LiquidationAboveCap,
    );
    let ix = d.liquidate_ix(&tsla, cap);
    let meta = d.world.send_ok("liquidate", vec![ix], SEEDS.keeper);
    let l: Liquidated = one(&meta);
    assert_eq!((l.cap, l.seized), (cap, w.seized(cap)));
    assert!(l.restores_initial);
    assert!(d.health().initial_ok);
    assert_eq!(
        d.world.trader(&d.keys.trade_trader).position_authority,
        d.user
    );
    assert_eq!(d.collateral(&d.keys.trade_trader), 2_000 * USDC as i64);
}
