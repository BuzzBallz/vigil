//! The guarded launch at the smallest amounts the owner fixed: a pool capped
//! at 25 USDC by the program, 25 USDC lent, about $25 of TSLAx deposited,
//! 10 USDC borrowed, a hedge of a few dollars by a 25% carry floor (grown,
//! topped up after a +2.67% move, held through the move back, released), and
//! the whole wind-down. Every step goes through the tool's own command
//! functions on LiteSVM (mainnet Phoenix binaries, fixture exchange: TSLAx is
//! valued and hedged on the fixture's SOL perp at $150, one lot 0.01 SOL).
//!
//! Small amounts are where rounding and thresholds bite, so the test checks
//! each one at the atom: the caps refuse one atom more (lending, escrow, debt)
//! and accept the boundary (dry runs), the hedge's size in lots and its margin
//! are the program's own formulas, the 1 USDC band keeps a sub-dollar excess
//! in the hedge account while the hedge lives, the release returns all of it,
//! and at the end the wallet's USDC and lamports reconcile to the atom with
//! what stays behind (reserve and rounding in the vault, Phoenix's trading
//! frictions, the rent of the accounts no instruction closes).
//!
//! `rebalance_hedge` is 1,243 bytes as a legacy transaction, above Solana's
//! 1,232-byte packet limit, which the harness enforces as an endpoint does:
//! Vigil's lookup table (the addresses `scripts/g0-mainnet`'s `lut` puts in
//! it, for this owner and TSLAx) is put in the world after the deposit, as
//! the runbook creates it, and the tool is configured with it. Every
//! transaction is then at most 1,232 bytes: the hedge's three go as v0
//! through the table, every other stays the legacy transaction it was.

mod support;

use std::collections::BTreeMap;

use solana_keypair::Keypair;
use solana_pubkey::Pubkey;
use solana_signer::Signer;
use support::{
    config_for, funded_key, install_vigil_table, receipt_size, run, setup, temp_dir, tokens_for,
    usdc_for, Size,
};
use vigil::state::{LenderPosition, MarginAccount, Pool};
use vigil_cli::commands::{admin, borrower, keeper, lender, plan, trade};
use vigil_cli::config::Config;
use vigil_cli::error::{CliError, CliResult};
use vigil_cli::pipeline::{Action, Env, Outcome};
use vigil_ix::MarginKeys;
use vigil_tests::client;
use vigil_tests::desk::{freshen_oracles, set_deposit_cooldown, T0};
use vigil_tests::harness::World;
use vigil_tests::mints::load_mint;

const USDC: u64 = 1_000_000;
const WAD: u128 = 1_000_000_000_000_000_000;
const DAY: i64 = 86_400;

/// What the wallet holds before the launch (beyond SOL).
const WALLET_USDC: u64 = 28 * USDC;
/// `VIGIL_MAX_USDC_PER_COMMAND`: just above the largest single amount (25).
const CEILING: u64 = 26 * USDC;
/// The pool's lending cap and the lend.
const LEND: u64 = plan::LAUNCH_LEND_USDC * USDC;
/// Both debt caps: the borrow, the hedge margin and its top-up, with room.
const DEBT_CAP: u64 = plan::LAUNCH_DEBT_CAP_USDC * USDC;
const BORROW: u64 = plan::LAUNCH_BORROW_USDC * USDC;
/// $25.0000005 of TSLAx at the fixture's $150 (8 decimals): 0.16666667 TSLAx.
const DEPOSIT: &str = "0.16666667";
const DEPOSIT_RAW: u64 = 16_666_667;
/// The escrow cap, just above the deposit: 0.167 TSLAx.
const CAP: &str = "0.167";
const CAP_RAW: u64 = 16_700_000;
/// The carry floor: 25% of $25, a $6.25 hedge (rounded up to whole lots).
const FLOOR_BPS: u16 = plan::LAUNCH_FLOOR_BPS;
/// The fixture's SOL perp: ticks of $0.001, one lot 0.01 SOL, so one lot's
/// notional is `ticks · 10` micro-USD.
const SOL_150: u64 = 150_000;
const SOL_154: u64 = 154_000;
const LOT_NOTIONAL_PER_TICK: u64 = 10;
const EMBER_VAULT: Pubkey = phoenix_cpi::ids::EMBER_VAULT;

struct Bench {
    world: World,
    prices: BTreeMap<u32, u64>,
    wallet: Keypair,
    config: Config,
    sent: Vec<String>,
    /// `(command, (version, wire bytes, legacy bytes, static, looked up))` per sent transaction.
    sizes: Vec<(String, Size)>,
}

impl Bench {
    /// Send one command through the tool and require success with a receipt.
    fn send(
        &mut self,
        label: &str,
        build: impl FnOnce(&mut Env<'_>) -> CliResult<Action>,
    ) -> Outcome {
        let (result, out) = run(
            &mut self.world,
            &self.prices,
            &self.config,
            &self.wallet,
            true,
            build,
        );
        let outcome = result.unwrap_or_else(|e| panic!("{label}: {e}\n{out}"));
        if std::env::var_os("VIGIL_CLI_PRINT").is_some() {
            println!("{out}");
        }
        assert!(outcome.sent, "{label}: sent");
        let receipt = outcome.receipt.clone().expect("a receipt");
        assert_eq!(receipt["outcome"], "success", "{label}");
        let command = receipt["command"].as_str().expect("command").to_string();
        self.sizes.push((command.clone(), receipt_size(&receipt)));
        self.sent.push(command);
        outcome
    }

    /// A dry run that must pass every check and the simulation (nothing sent).
    fn dry_ok(&mut self, label: &str, build: impl FnOnce(&mut Env<'_>) -> CliResult<Action>) {
        let before = self.world.slot();
        let (result, out) = run(
            &mut self.world,
            &self.prices,
            &self.config,
            &self.wallet,
            false,
            build,
        );
        let outcome = result.unwrap_or_else(|e| panic!("{label} (dry run): {e}\n{out}"));
        assert!(
            !outcome.sent && outcome.receipt.is_none(),
            "{label}: nothing sent"
        );
        assert_eq!(self.world.slot(), before);
    }

    /// A dry run the program refuses in simulation; returns the error text.
    fn refused(
        &mut self,
        label: &str,
        build: impl FnOnce(&mut Env<'_>) -> CliResult<Action>,
    ) -> String {
        let (result, _) = run(
            &mut self.world,
            &self.prices,
            &self.config,
            &self.wallet,
            false,
            build,
        );
        match result {
            Err(CliError::SimulationFailed { error, .. }) => error,
            other => panic!(
                "{label}: expected a refusal in simulation, got {:?}",
                other.map(|o| o.sent)
            ),
        }
    }

    fn pool(&self) -> Pool {
        client::read_account(&self.world, &pool_key(&self.world))
    }

    fn keys(&self) -> MarginKeys {
        MarginKeys::derive(&pool_key(&self.world), &self.wallet.pubkey())
    }

    fn margin(&self) -> MarginAccount {
        client::read_account(&self.world, &self.keys().margin_account)
    }

    /// The account's debt in atoms, rounded up, at the books' index.
    fn debt(&self) -> u64 {
        let index = self.pool().ledger.borrow_index;
        u64::try_from((self.margin().debt_shares * index).div_ceil(WAD)).expect("debt")
    }

    fn vault(&self) -> u64 {
        self.world
            .token_amount(&client::PoolKeys::derive(&self.world.usdc_mint).usdc_vault)
    }

    fn wallet_usdc(&self) -> u64 {
        self.world.token_amount(&vigil_ix::associated_token_address(
            &self.wallet.pubkey(),
            &self.world.usdc_mint,
        ))
    }

    fn short(&self, asset_id: u32) -> i64 {
        phoenix_cpi::trader_base_lots(
            &self.world.account_data(&self.keys().hedge_trader),
            asset_id,
        )
        .expect("hedge map")
    }

    fn hedge_cash(&self) -> i64 {
        self.world
            .trader(&self.keys().hedge_trader)
            .quote_lot_collateral
    }

    fn trade_cash(&self) -> i64 {
        self.world
            .trader(&self.keys().trade_trader)
            .quote_lot_collateral
    }

    /// Move the SOL market to `ticks`: Phoenix's oracle state, the forged
    /// oracle writes, and the fixture's maker levels placed again around the
    /// new price (as `vigil_tests::desk::Desk::move_price`), so that the book
    /// follows the price as it does on mainnet.
    fn move_sol(&mut self, sol_index: u32, ticks: u64) {
        let usd = ticks as f64 / 1_000.0;
        self.world.ctx.update_oracle_prices(&[
            phoenix_rise_litesvm_test::FixtureOraclePriceUpdate::mark_and_spot_usd("SOL", usd),
        ]);
        self.prices.insert(sol_index, ticks);
        freshen_oracles(&mut self.world, &self.prices);
        let maker = self.world.ctx.actor_pubkey("orderbookTrader");
        let trader = self.world.ctx.actor_trader("orderbookTrader");
        let m = self.world.market("SOL");
        let mut ixs = vec![phoenix_cpi::ix::cancel_all(
            &maker,
            &trader,
            &self.world.perp_asset_map,
            self.world.trader_index.index(),
            &m.orderbook,
            &m.spline_collection,
        )];
        for (offset, lots) in [(500u64, 4_000u64), (1_000, 5_000)] {
            for (bid, price) in [(true, ticks - offset), (false, ticks + offset)] {
                ixs.push(maker_level(&self.world, &maker, &trader, bid, price, lots));
            }
        }
        self.world
            .send_ok("maker levels moved", ixs, "orderbook-trader");
        freshen_oracles(&mut self.world, &self.prices);
    }
}

/// A resting limit order of the fixture's maker on SOL.
fn maker_level(
    world: &World,
    signer: &Pubkey,
    trader: &Pubkey,
    bid: bool,
    ticks: u64,
    lots: u64,
) -> solana_instruction::Instruction {
    use phoenix_rise_ix::limit_order::{create_place_limit_order_ix, LimitOrderParams};
    use phoenix_rise_ix::types::Side;
    let m = world.market("SOL");
    let params = LimitOrderParams::builder()
        .trader(*signer)
        .trader_account(*trader)
        .perp_asset_map(world.perp_asset_map)
        .orderbook(m.orderbook)
        .spline_collection(m.spline_collection)
        .global_trader_index(world.trader_index.global_trader_index.clone())
        .active_trader_buffer(world.trader_index.active_trader_buffer.clone())
        .side(if bid { Side::Bid } else { Side::Ask })
        .price_in_ticks(ticks)
        .num_base_lots(lots)
        .symbol("SOL")
        .build()
        .expect("limit order params");
    create_place_limit_order_ix(params)
        .expect("limit order")
        .into()
}

fn pool_key(world: &World) -> Pubkey {
    client::PoolKeys::derive(&world.usdc_mint).pool
}

fn set_time(world: &mut World, unix_timestamp: i64) {
    let mut clock: solana_clock::Clock = world.ctx.svm.get_sysvar();
    clock.unix_timestamp = unix_timestamp;
    world.ctx.svm.set_sysvar(&clock);
}

fn sol_entry(world: &World) -> (u32, u32) {
    let map = world.account_data(&world.perp_asset_map);
    let used = phoenix_cpi::perp_asset_map_slots_used(&map).expect("map");
    (0..used)
        .find_map(|i| {
            let e = phoenix_cpi::decode_perp_entry(&map, i).ok()?;
            (e.symbol_str() == b"SOL").then_some((i, e.asset_id))
        })
        .expect("SOL")
}

fn register_traders(world: &mut World, payer: &Keypair, owner: &Pubkey) {
    let keys = MarginKeys::derive(&pool_key(world), owner);
    for (authority, trader) in [
        (keys.trade_authority, keys.trade_trader),
        (keys.hedge_authority, keys.hedge_trader),
    ] {
        let ix =
            phoenix_cpi::ix::register_trader(&payer.pubkey(), &authority, &trader, 128, 0, 0, 0);
        setup(world, payer, &[ix]);
    }
}

/// A USDC amount in atoms, written as the tool reads it.
fn usdc_text(atoms: u64) -> String {
    vigil_cli::units::format_decimal(u128::from(atoms), 6)
}

fn expect_error(error: &str, name: &str) {
    assert!(error.contains(name), "expected {name}, got: {error}");
}

/// Rent of an account of `len` data bytes at `per_byte` lamports per byte.
fn rent_at(len: usize, per_byte: u64) -> u64 {
    (len as u64 + 128) * per_byte
}

#[test]
fn the_launch_at_25_usdc_and_25_dollars_runs_end_to_end_and_reconciles_to_the_atom() {
    let tsla = load_mint("TSLAx");
    let rp = vigil_cli::inputs::load_risk_params(
        &vigil_cli::config::repo_root().join("risk/out/risk-params.json"),
    )
    .expect("calibration");
    let t = rp.token("TSLAx").expect("TSLAx");
    let hedge_open = t.hedge_margin[0];

    // A world at T0 (Wednesday 2 Dec 2026, 10:00 ET, OPEN), Phoenix's deposit
    // cooldown at mainnet's 0, fresh oracles, the TSLAx mint.
    let mut world = World::with_vigil_at(T0);
    set_deposit_cooldown(&mut world, 0);
    freshen_oracles(&mut world, &BTreeMap::new());
    world.install_mint(&tsla);
    let wallet = funded_key(&mut world, 10_000_000_000);
    world.set_vigil_upgrade_authority(Some(wallet.pubkey()));
    usdc_for(&mut world, &wallet, WALLET_USDC);
    // The deposit, plus what lets a dry run try one raw unit above the cap.
    let tokens_start = CAP_RAW + 1;
    tokens_for(&mut world, &wallet, &tsla, tokens_start);
    let receipts_dir = temp_dir("minimal");
    let config = config_for(&world, &wallet.pubkey(), CEILING, &receipts_dir);
    let w = wallet.pubkey();
    let mut b = Bench {
        world,
        prices: BTreeMap::new(),
        wallet,
        config,
        sent: Vec::new(),
        sizes: Vec::new(),
    };
    let (sol_index, sol_asset_id) = sol_entry(&b.world);
    let lamports_start = b.world.account(&w).expect("wallet").lamports;
    let ember_start = b.world.token_amount(&EMBER_VAULT);
    assert_eq!(b.wallet_usdc(), WALLET_USDC);

    // ------------------------------------------------ 1. pool and caps
    b.send("init-pool", admin::init_pool);
    assert_eq!(
        b.pool().lending.max_total_lent,
        200 * USDC,
        "init_pool's launch cap"
    );
    b.send("set-lending", |env| {
        admin::set_lending(
            env,
            &admin::LendingArgs {
                max_total_lent: Some(LEND),
                max_total_debt: Some(DEBT_CAP),
                max_debt_per_account: Some(DEBT_CAP),
                ..Default::default()
            },
        )
    });
    let lending = b.pool().lending;
    assert_eq!(
        (
            lending.max_total_lent,
            lending.max_total_debt,
            lending.max_debt_per_account,
            lending.max_utilisation_bps
        ),
        (LEND, DEBT_CAP, DEBT_CAP, 5_000),
        "25 USDC lent at most, 11 USDC of debt, the 50% ceiling as it is"
    );

    // ------------------------------------- 2. calendar, asset, allowlist
    b.send("init-calendar", admin::init_calendar);
    b.send("list-asset", |env| {
        admin::list_asset(env, "TSLAx", Some("SOL"), CAP)
    });
    b.send("set-weights", |env| {
        admin::set_weights(env, "TSLAx", 100, 0)
    });
    b.send("allow", |env| admin::allow(env, &w));
    let asset: vigil::state::Asset = client::read_account(
        &b.world,
        &client::asset_address(&pool_key(&b.world), &tsla.address),
    );
    assert_eq!(asset.cap_raw, CAP_RAW);
    assert_eq!(asset.weights, t.table.expect("table"));
    assert_eq!(asset.hedge.margin_bps, t.hedge_margin);
    assert_eq!(asset.hedge.liq_bonus_bps, t.liq_bonus_bps);

    // -------------------------------------------------------- 3. lend 25
    expect_error(
        &b.refused("lend one atom above the cap", |env| {
            lender::lend(env, &usdc_text(LEND + 1))
        }),
        "LendCapExceeded",
    );
    b.send("lend", |env| {
        lender::lend(env, &plan::LAUNCH_LEND_USDC.to_string())
    });
    assert_eq!(b.pool().ledger.cash, LEND);
    // floor(25,000,000 · (0 + 1000) / (0 + 1)) shares.
    let shares: LenderPosition = client::read_account(
        &b.world,
        &client::lender_position_address(&pool_key(&b.world), &w),
    );
    assert_eq!(shares.shares, 25_000_000_000);
    expect_error(
        &b.refused("lend one atom more", |env| lender::lend(env, "0.000001")),
        "LendCapExceeded",
    );

    // ---------------------------- 4. account, link, deposit about $25
    b.send("open-account", borrower::open_account);
    register_traders(&mut b.world, &b.wallet.insecure_clone(), &w);
    b.send("link-phoenix", borrower::link_phoenix);
    b.send("deposit", |env| borrower::deposit(env, "TSLAx", DEPOSIT));
    assert_eq!(b.margin().positions[0].amount, DEPOSIT_RAW);
    // The escrow cap: the boundary passes, one raw unit more is refused.
    let room = CAP_RAW - DEPOSIT_RAW;
    let at_cap = vigil_cli::units::format_decimal(u128::from(room), 8);
    let above_cap = vigil_cli::units::format_decimal(u128::from(room + 1), 8);
    b.dry_ok("deposit up to the cap", |env| {
        borrower::deposit(env, "TSLAx", &at_cap)
    });
    expect_error(
        &b.refused("deposit one raw unit above the cap", |env| {
            borrower::deposit(env, "TSLAx", &above_cap)
        }),
        "CapExceeded",
    );

    // Vigil's lookup table, created after the deposit (GUARDED-LAUNCH.md
    // 5.4): what `pnpm run lut` would hold for this owner and TSLAx. Without
    // it the hedge is refused before simulating, with its size.
    let refused = run(
        &mut b.world,
        &b.prices,
        &b.config,
        &b.wallet,
        false,
        |env| keeper::rebalance_hedge(env, &w, "TSLAx"),
    )
    .0;
    match refused {
        Err(e @ CliError::TooLarge { .. }) => {
            let text = e.to_string();
            assert!(
                text.contains("1243 bytes") && text.contains("(34 accounts)"),
                "{text}"
            );
            assert!(text.contains("VIGIL_LOOKUP_TABLE"), "{text}");
        }
        other => panic!("expected the size refusal, got {:?}", other.map(|o| o.sent)),
    }
    let (table, table_addresses) = install_vigil_table(&mut b.world, &w, &[tsla.address]);
    assert_eq!(
        table_addresses.len(),
        37,
        "the TypeScript tool's 37 for one position"
    );
    b.config.lookup_table = Some(table);

    // -------------------------------------------- 5. borrow 10, trade
    b.send("borrow", |env| {
        borrower::borrow(env, &plan::LAUNCH_BORROW_USDC.to_string())
    });
    assert_eq!(b.debt(), BORROW);
    assert_eq!(b.trade_cash(), BORROW as i64);
    // The debt cap: up to 11 passes, one atom more is refused.
    b.dry_ok("borrow up to the cap", |env| {
        borrower::borrow(env, &usdc_text(DEBT_CAP - BORROW))
    });
    expect_error(
        &b.refused("borrow one atom above the cap", |env| {
            borrower::borrow(env, &usdc_text(DEBT_CAP - BORROW + 1))
        }),
        "AccountDebtCapExceeded",
    );
    b.send("trade buy", |env| {
        trade::trade(env, "SOL", true, 2, trade::Limit::Usd("152".into()), false)
    });
    let keys = b.keys();
    assert_eq!(
        b.world.open_positions(&keys.trade_trader),
        vec![(u64::from(sol_asset_id), 2)]
    );
    assert_eq!(b.world.trader(&keys.trade_trader).position_authority, w);

    // -------------------------------- 6. a hedge of a few dollars
    b.send("floor 25%", |env| {
        borrower::set_hedge_floor(env, "TSLAx", FLOOR_BPS)
    });
    let (debt0, vault0) = (b.debt(), b.vault());
    b.send("rebalance (grow)", |env| {
        keeper::rebalance_hedge(env, &w, "TSLAx")
    });
    // V = $25.000000 at P_init $150, q = $1.50 a lot: ceil(6.25 / 1.5) = 5 lots ($7.50).
    let lots = vigil::hedge::floor_lots(25_000_000, FLOOR_BPS, SOL_150 * LOT_NOTIONAL_PER_TICK);
    assert_eq!(lots, 5);
    assert_eq!(b.short(sol_asset_id), -(lots as i64));
    // Margin at TSLAx's OPEN initial hedge margin: ceil(5 · 1.5 · 9.82%) = 0.7365.
    let margin =
        vigil::hedge::required_margin(lots, SOL_150 * LOT_NOTIONAL_PER_TICK, hedge_open.initial);
    assert_eq!(margin, 736_500);
    assert_eq!(b.debt() - debt0, margin, "the margin is booked as debt");
    assert_eq!(vault0 - b.vault(), margin, "and left the pool");
    expect_error(
        &b.refused("nothing to do", |env| {
            keeper::rebalance_hedge(env, &w, "TSLAx")
        }),
        "NothingToRebalance",
    );

    // SOL +2.67%: the short's loss takes the margin below maintenance
    // (6.94%): a top-up to the initial margin, no size change.
    b.move_sol(sol_index, SOL_154);
    let (debt1, vault1) = (b.debt(), b.vault());
    b.send("rebalance (top-up)", |env| {
        keeper::rebalance_hedge(env, &w, "TSLAx")
    });
    let top_up = vault1 - b.vault();
    assert!(top_up > 0, "a top-up");
    assert_eq!(b.debt() - debt1, top_up);
    assert_eq!(
        b.short(sol_asset_id),
        -(lots as i64),
        "the floor's lots do not move with the price"
    );
    assert!(b.debt() < DEBT_CAP, "within the debt cap");

    // Back to $150: the margin is above the initial by less than the 1 USDC
    // band, so nothing is returned while the hedge lives.
    b.move_sol(sol_index, SOL_150);
    expect_error(
        &b.refused("excess under the 1 USDC band", |env| {
            keeper::rebalance_hedge(env, &w, "TSLAx")
        }),
        "NothingToRebalance",
    );
    let hedge_cash_held = b.hedge_cash();

    // Release: everything Phoenix lets go comes back, the debt falls by it.
    b.send("floor 0", |env| borrower::set_hedge_floor(env, "TSLAx", 0));
    let (debt2, vault2) = (b.debt(), b.vault());
    b.send("rebalance (release)", |env| {
        keeper::rebalance_hedge(env, &w, "TSLAx")
    });
    let arrived = b.vault() - vault2;
    assert!(arrived > 0);
    assert_eq!(debt2 - b.debt(), arrived, "the debt fell by what arrived");
    assert_eq!(b.short(sol_asset_id), 0);
    assert_eq!(b.hedge_cash(), 0, "no margin left in the hedge account");
    let hedge_cost = margin + top_up - arrived;

    // ------------------------------------------------- 7. wind-down
    set_time(&mut b.world, T0 + DAY);
    freshen_oracles(&mut b.world, &b.prices);
    b.send("accrue", keeper::accrue);
    let debt_day = b.debt();
    b.send("trade close", |env| {
        trade::trade(env, "SOL", false, 2, trade::Limit::Usd("148".into()), true)
    });
    assert!(b.world.open_positions(&keys.trade_trader).is_empty());
    let trade_cash_closed = b.trade_cash();
    b.send("repay 9 from trade", |env| {
        borrower::repay(env, &plan::LAUNCH_REPAY_FROM_TRADE_USDC.to_string(), true)
    });
    let wallet_before_repay = b.wallet_usdc();
    b.send("repay all", |env| borrower::repay(env, "all", false));
    let repaid_from_wallet = wallet_before_repay - b.wallet_usdc();
    assert_eq!(b.debt(), 0);
    b.send("withdraw-cash all", |env| {
        borrower::withdraw_cash(env, "all")
    });
    assert_eq!(b.trade_cash(), 0);
    b.send("withdraw all", |env| {
        borrower::withdraw(env, "TSLAx", "all")
    });
    b.send("redeem all", |env| lender::redeem(env, "all"));
    b.send("revoke", |env| admin::revoke(env, &w));

    // ------------------------------------------- 8. reconciliation
    let pool = b.pool();
    let margin_account = b.margin();
    assert_eq!(margin_account.debt_shares, 0);
    assert!(margin_account.positions.iter().all(|p| p.amount == 0));
    let tsla_ata = vigil_ix::associated_token_address_for(&w, &tsla.address, &tsla.owner);
    assert_eq!(
        b.world.token_amount(&tsla_ata),
        tokens_start,
        "every token back"
    );
    let lender_end: LenderPosition = client::read_account(
        &b.world,
        &client::lender_position_address(&pool_key(&b.world), &w),
    );
    assert_eq!(lender_end.shares, 0);
    assert_eq!(
        (b.trade_cash(), b.hedge_cash(), b.short(sol_asset_id)),
        (0, 0, 0)
    );
    let pool_keys = client::PoolKeys::derive(&b.world.usdc_mint);
    let escrow = vigil_ix::escrow_address(&keys.margin_account, &tsla.address);
    let hedge_phusd = vigil_ix::hedge_phusd_address(&keys.margin_account);
    for (name, account) in [
        ("PhUSD transit", pool_keys.phusd_transit),
        ("trade PhUSD", keys.trade_phusd),
        ("hedge PhUSD", hedge_phusd),
        ("escrow", escrow),
    ] {
        assert_eq!(b.world.token_amount(&account), 0, "{name} empty");
    }
    // What the vault keeps: the insurance reserve and the shares' rounding.
    let vault_end = b.vault();
    let reserve = u64::try_from(pool.ledger.reserve_scaled / WAD).expect("reserve");
    assert!(vault_end >= reserve);
    let rounding = vault_end - reserve;
    assert!(rounding <= 2, "rounding dust: {rounding} atoms");
    assert_eq!(
        pool.ledger.cash, vault_end,
        "the books hold exactly the vault"
    );
    // The USDC the wallet does not get back = the vault's remainder plus what
    // stayed on Phoenix (trading frictions: Ember holds the USDC behind it).
    let ember_net = b.world.token_amount(&EMBER_VAULT) - ember_start;
    let wallet_end = b.wallet_usdc();
    assert_eq!(
        WALLET_USDC - wallet_end,
        vault_end + ember_net,
        "the wallet's USDC reconciles to the atom"
    );
    // The lamports: one 5,000-lamport fee per transaction (every one of them
    // the wallet's: the tool's commands and the two registrations) plus the
    // rent of the accounts no instruction closes (the allowlist entry's came
    // back with the revoke).
    let mut locked = Vec::new();
    for (name, key) in [
        ("pool", pool_keys.pool),
        ("USDC vault", pool_keys.usdc_vault),
        ("PhUSD transit", pool_keys.phusd_transit),
        ("calendar", vigil_ix::calendar_address(&pool_keys.pool)),
        (
            "asset",
            vigil_ix::asset_address(&pool_keys.pool, &tsla.address),
        ),
        (
            "lender position",
            vigil_ix::lender_position_address(&pool_keys.pool, &w),
        ),
        ("margin account", keys.margin_account),
        ("trade PhUSD", keys.trade_phusd),
        ("escrow", escrow),
        ("hedge PhUSD", hedge_phusd),
        ("Phoenix trading account", keys.trade_trader),
        ("Phoenix hedge account", keys.hedge_trader),
    ] {
        let account = b.world.account(&key).unwrap_or_else(|| panic!("{name}"));
        locked.push((name, account.data.len(), account.lamports));
    }
    assert!(b
        .world
        .account(&vigil_ix::allowed_address(&pool_keys.pool, &w))
        .is_none());
    let transactions = b.sent.len() as u64 + 2;
    let rent_locked: u64 = locked.iter().map(|(_, _, l)| l).sum();
    let lamports_end = b.world.account(&w).expect("wallet").lamports;
    assert_eq!(
        lamports_start - lamports_end,
        transactions * 5_000 + rent_locked,
        "the wallet's lamports reconcile to the lamport"
    );
    for (name, len, lamports) in &locked {
        assert_eq!(
            *lamports,
            rent_at(*len, 6_960),
            "{name}: LiteSVM's rent rate"
        );
    }
    let vigil_rent_mainnet: u64 = locked
        .iter()
        .filter(|(n, _, _)| !n.starts_with("Phoenix"))
        .map(|(_, len, _)| rent_at(*len, 5_080))
        .sum();
    let sizes: Vec<String> = locked
        .iter()
        .map(|(n, len, _)| format!("{n} {len}"))
        .collect();
    println!(
        "MINIMAL | lots {lots} | margin {margin} | top-up {top_up} | hedge cash held at $150 {hedge_cash_held} | \
         returned {arrived} | hedge cost {hedge_cost} | debt after a day {debt_day} | trade cash after close {trade_cash_closed} | \
         repaid from wallet {repaid_from_wallet} | vault left {vault_end} (reserve {reserve} + rounding {rounding}) | \
         Phoenix frictions {ember_net} | wallet USDC {wallet_end} of {WALLET_USDC} | transactions {transactions} | \
         Vigil rent locked at 5,080 {vigil_rent_mainnet} lamports | sizes {}",
        sizes.join(", ")
    );
    assert_eq!(
        b.sent,
        [
            "init-pool",
            "set-lending",
            "init-calendar",
            "list-asset",
            "set-weights",
            "allow",
            "lend",
            "open-account",
            "link-phoenix",
            "deposit",
            "borrow",
            "trade",
            "set-hedge-floor",
            "rebalance-hedge",
            "rebalance-hedge",
            "set-hedge-floor",
            "rebalance-hedge",
            "accrue",
            "trade",
            "repay",
            "repay",
            "withdraw-cash",
            "withdraw",
            "redeem",
            "revoke"
        ]
    );
    // Every transaction within the packet limit; only the hedge needs the table.
    for (command, (version, wire, legacy, statics, looked_up)) in &b.sizes {
        assert!(*wire <= 1_232, "{command}: {wire} bytes");
        if command == "rebalance-hedge" {
            assert_eq!(version, "v0", "{command}");
            assert_eq!(*legacy, 1_243, "{command} as legacy");
            // The wallet (fee payer and caller), Vigil and the compute budget.
            assert_eq!((*statics, *looked_up), (3, 31), "{command}");
        } else {
            assert_eq!(
                version, "legacy",
                "{command}: a transaction that fits stays legacy"
            );
            assert_eq!(wire, legacy);
        }
        println!("SIZE | {command} | {version} | {wire} | legacy {legacy} | static {statics} | table {looked_up}");
    }
    let _ = std::fs::remove_dir_all(&receipts_dir);
}

/// The same rounding on mainnet's TSLA perp (one lot 0.001 share, tick
/// $0.01), with the program's own functions, at the 2026-12-02 mark: the
/// deposit's raw amount, the hedge's lots and its margin; and for NVDAx and
/// SPYx at their marks of the same run (`docs/operator.md`), assuming the
/// same 0.001-share lot. The 25% floor puts TSLAx's and NVDAx's margin above
/// Phoenix's 0.50 USDC withdrawal fee (whether it applies is unproven); SPYx's
/// stays below it at 25%.
#[test]
fn the_mainnet_hedge_at_25_dollars_is_fifteen_lots_and_sixty_cents_of_margin() {
    let rp = vigil_cli::inputs::load_risk_params(
        &vigil_cli::config::repo_root().join("risk/out/risk-params.json"),
    )
    .expect("calibration");
    const PHOENIX_WITHDRAWAL_FEE: u64 = 500_000;
    // (token, mark in micro-USD, expected raw deposit, lots, margin atoms, above the fee)
    for (token, mark, raw, lots, margin, above_fee) in [
        (
            "TSLAx",
            423_010_000u64,
            5_910_026u64,
            15u64,
            623_094u64,
            true,
        ),
        ("NVDAx", 150_360_000, 16_626_763, 42, 875_276, true),
        ("SPYx", 738_310_000, 3_386_112, 9, 336_227, false),
    ] {
        let t = rp.token(token).expect("token");
        // raw = ceil($25 · 10^decimals / mark) (multiplier 1).
        let deposit =
            (25 * USDC as u128 * 10u128.pow(u32::from(t.decimals))).div_ceil(u128::from(mark));
        assert_eq!(deposit, u128::from(raw), "{token} raw");
        let value =
            u64::try_from(u128::from(raw) * u128::from(mark) / 10u128.pow(u32::from(t.decimals)))
                .expect("value");
        assert!(value >= 25 * USDC, "{token}: at least $25");
        let lot = mark / 1_000;
        let l = vigil::hedge::floor_lots(value, FLOOR_BPS, lot);
        assert_eq!(l, lots, "{token} lots");
        let m = vigil::hedge::required_margin(l, lot, t.hedge_margin[0].initial);
        assert_eq!(m, margin, "{token} margin");
        assert_eq!(
            m > PHOENIX_WITHDRAWAL_FEE,
            above_fee,
            "{token}: margin against the fee"
        );
        // Each is under 1 USDC: only the release to zero can return it (a
        // partial return needs 1 USDC above the band).
        assert!(m < USDC);
    }
}
