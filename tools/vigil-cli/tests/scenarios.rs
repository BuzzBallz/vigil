//! The guarded launch, run through the tool's own command functions on
//! LiteSVM (mainnet Phoenix binaries, fixture exchange), signed by keys
//! generated here: bootstrap, onboarding, a carry-floor hedge and its
//! release, and the wind-down. The same scenario is then run on a second
//! world with the tests' own builders (`vigil_tests::client`, the path every
//! existing scenario test uses), and the two final states are compared
//! field by field.

mod support;

use std::collections::BTreeMap;

use serde_json::Value;
use solana_keypair::Keypair;
use solana_pubkey::Pubkey;
use solana_signer::Signer;
use support::{
    config_for, funded_key, install_vigil_table, run, setup, temp_dir, tokens_for, usdc_for,
};
use vigil::state::{Asset, LenderPosition, MarginAccount, Pool};
use vigil_cli::commands::{admin, borrower, keeper, lender, trade};
use vigil_cli::config::Config;
use vigil_cli::error::CliResult;
use vigil_cli::pipeline::Action;
use vigil_cli::pipeline::{Env, Outcome};
use vigil_ix::MarginKeys;
use vigil_tests::client;
use vigil_tests::desk::{freshen_oracles, set_deposit_cooldown, T0};
use vigil_tests::harness::World;
use vigil_tests::mints::load_mint;

const USDC: u64 = 1_000_000;
/// 0.5 TSLAx (8 decimals): $75 at the fixture's $150.
const HALF_TSLA: u64 = 50_000_000;
const DAY: i64 = 86_400;

struct Bench {
    world: World,
    prices: BTreeMap<u32, u64>,
    wallet: Keypair,
    config: Config,
    receipts: Vec<Value>,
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
        // VIGIL_CLI_PRINT=1 shows the tool's human output (the runbook's examples).
        if std::env::var_os("VIGIL_CLI_PRINT").is_some() {
            println!("{out}");
        }
        assert!(outcome.sent, "{label}: sent");
        let receipt = outcome.receipt.clone().expect("a receipt");
        assert_eq!(receipt["outcome"], "success", "{label}");
        let path = outcome.receipt_path.clone().expect("receipt written");
        let on_disk: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("receipt file"))
                .expect("JSON");
        assert_eq!(on_disk, receipt, "{label}: the file is the receipt");
        self.receipts.push(receipt);
        outcome
    }

    fn margin(&self) -> MarginAccount {
        client::read_account(
            &self.world,
            &MarginKeys::derive(
                &client::PoolKeys::derive(&self.world.usdc_mint).pool,
                &self.wallet.pubkey(),
            )
            .margin_account,
        )
    }
}

fn register_traders(world: &mut World, payer: &Keypair, owner: &Pubkey) {
    let pool = client::PoolKeys::derive(&world.usdc_mint).pool;
    let keys = MarginKeys::derive(&pool, owner);
    for (authority, trader) in [
        (keys.trade_authority, keys.trade_trader),
        (keys.hedge_authority, keys.hedge_trader),
    ] {
        let ix =
            phoenix_cpi::ix::register_trader(&payer.pubkey(), &authority, &trader, 128, 0, 0, 0);
        setup(world, payer, &[ix]);
    }
}

/// Every number the scenario leaves, for the comparison of the two paths.
#[derive(Debug, PartialEq, Eq)]
struct Final {
    ledger: (u64, u128, u128, u128, u128, i64),
    lending: vigil::LendingParams,
    funded: (u64, u64),
    risk: (u32, [u8; 32]),
    asset: (u64, vigil::WeightTable, vigil::HedgeParams, u32),
    margin: (Vec<(Pubkey, u64)>, u128, [u16; 8], String, bool),
    lender_shares: u128,
    vault: u64,
    trade_cash: i64,
    hedge_cash: i64,
    hedge_short: i64,
    wallet_usdc: u64,
    wallet_tsla: u64,
}

fn snapshot(
    world: &World,
    owner: &Pubkey,
    tsla: &Pubkey,
    tsla_program: &Pubkey,
    sol_asset_id: u32,
) -> Final {
    let pool_keys = client::PoolKeys::derive(&world.usdc_mint);
    let pool: Pool = client::read_account(world, &pool_keys.pool);
    let asset: Asset = client::read_account(world, &client::asset_address(&pool_keys.pool, tsla));
    let keys = MarginKeys::derive(&pool_keys.pool, owner);
    let margin: MarginAccount = client::read_account(world, &keys.margin_account);
    let lender: LenderPosition = client::read_account(
        world,
        &client::lender_position_address(&pool_keys.pool, owner),
    );
    let l = &pool.ledger;
    let hedge_data = world.account_data(&keys.hedge_trader);
    Final {
        ledger: (
            l.cash,
            l.total_shares,
            l.total_debt_shares,
            l.borrow_index,
            l.reserve_scaled,
            l.last_accrual_ts,
        ),
        lending: pool.lending,
        funded: (pool.usdc_funded, pool.usdc_defunded),
        risk: (pool.risk_params_version, pool.risk_params_hash),
        asset: (
            asset.total_escrowed_raw,
            asset.weights,
            asset.hedge,
            asset.params_version,
        ),
        margin: (
            margin
                .positions
                .iter()
                .map(|p| (p.mint, p.amount))
                .collect(),
            margin.debt_shares,
            margin.hedge_floor_bps,
            format!("{:?}", margin.recovery),
            margin.linked,
        ),
        lender_shares: lender.shares,
        vault: world.token_amount(&pool_keys.usdc_vault),
        trade_cash: world.trader(&keys.trade_trader).quote_lot_collateral,
        hedge_cash: world.trader(&keys.hedge_trader).quote_lot_collateral,
        hedge_short: phoenix_cpi::trader_base_lots(&hedge_data, sol_asset_id).expect("hedge map"),
        wallet_usdc: world
            .token_amount(&vigil_ix::associated_token_address(owner, &world.usdc_mint)),
        wallet_tsla: world.token_amount(&vigil_ix::associated_token_address_for(
            owner,
            tsla,
            tsla_program,
        )),
    }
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

/// A world at T0 (Wednesday 2 Dec 2026, 10:00 ET, OPEN) with Phoenix's
/// deposit cooldown at mainnet's value (0), fresh oracles, the TSLAx mint.
fn fresh_world() -> World {
    let mut world = World::with_vigil_at(T0);
    set_deposit_cooldown(&mut world, 0);
    freshen_oracles(&mut world, &BTreeMap::new());
    world.install_mint(&load_mint("TSLAx"));
    world
}

#[test]
fn the_guarded_launch_runs_through_the_tool_and_ends_where_the_builders_do() {
    let tsla = load_mint("TSLAx");
    let rp = vigil_cli::inputs::load_risk_params(
        &vigil_cli::config::repo_root().join("risk/out/risk-params.json"),
    )
    .expect("calibration");

    // ---------------------------------------------------------------- tool
    let mut world = fresh_world();
    let wallet = funded_key(&mut world, 100_000_000_000);
    world.set_vigil_upgrade_authority(Some(wallet.pubkey()));
    usdc_for(&mut world, &wallet, 120 * USDC);
    tokens_for(&mut world, &wallet, &tsla, HALF_TSLA);
    let receipts_dir = temp_dir("launch");
    let config = config_for(&world, &wallet.pubkey(), 150 * USDC, &receipts_dir);
    let w = wallet.pubkey();
    let mut b = Bench {
        world,
        prices: BTreeMap::new(),
        wallet,
        config,
        receipts: Vec::new(),
    };
    let (sol_index, sol_asset_id) = sol_entry(&b.world);

    // Bootstrap.
    b.send("init-pool", admin::init_pool);
    b.send("init-calendar", admin::init_calendar);
    b.send("set-lending", |env| {
        admin::set_lending(
            env,
            &admin::LendingArgs {
                max_total_debt: Some(50 * USDC),
                max_debt_per_account: Some(20 * USDC),
                ..Default::default()
            },
        )
    });
    b.send("list-asset", |env| {
        admin::list_asset(env, "TSLAx", Some("SOL"), "1")
    });
    b.send("set-weights", |env| {
        admin::set_weights(env, "TSLAx", 100, 0)
    });
    b.send("allow", |env| admin::allow(env, &w));
    b.send("lend", |env| lender::lend(env, "100"));
    let pool: Pool =
        client::read_account(&b.world, &client::PoolKeys::derive(&b.world.usdc_mint).pool);
    assert_eq!(pool.admin, w);
    assert!(pool.guarded);
    assert_eq!(
        pool.lending.max_total_lent,
        200 * USDC,
        "the launch cap init_pool writes"
    );
    assert_eq!(
        (pool.risk_params_version, pool.risk_params_hash),
        (rp.version, rp.hash)
    );
    assert_eq!(pool.ledger.cash, 100 * USDC);
    let asset: Asset = client::read_account(
        &b.world,
        &client::asset_address(&pool_key(&b.world), &tsla.address),
    );
    assert_eq!(asset.perp.perp_asset_index, sol_index);
    assert_eq!(
        asset.perp.spline_collection,
        b.world.market("SOL").spline_collection,
        "spline PDA = the fixture's"
    );
    assert_eq!(
        asset.weights,
        rp.token("TSLAx").expect("TSLAx").table.expect("table")
    );

    // Onboarding: open, register (Phoenix, outside the tool), link, deposit, borrow, trade natively.
    b.send("open-account", borrower::open_account);
    register_traders(&mut b.world, &b.wallet.insecure_clone(), &w);
    b.send("link-phoenix", borrower::link_phoenix);
    b.send("deposit", |env| borrower::deposit(env, "TSLAx", "0.5"));
    // Vigil's lookup table after the deposit: the hedge is above the packet
    // limit as a legacy transaction.
    let (table, _) = install_vigil_table(&mut b.world, &w, &[tsla.address]);
    b.config.lookup_table = Some(table);
    b.send("borrow", |env| borrower::borrow(env, "5"));
    b.send("trade buy", |env| {
        trade::trade(env, "SOL", true, 1, trade::Limit::Usd("152".into()), false)
    });
    let keys = MarginKeys::derive(&pool_key(&b.world), &w);
    assert_eq!(
        b.world.open_positions(&keys.trade_trader),
        vec![(u64::from(sol_asset_id), 1)]
    );
    assert_eq!(b.world.trader(&keys.trade_trader).position_authority, w);

    // The carry-floor hedge and its release.
    b.send("floor 10%", |env| {
        borrower::set_hedge_floor(env, "TSLAx", 1_000)
    });
    let grow = b.send("rebalance (grow)", |env| {
        keeper::rebalance_hedge(env, &w, "TSLAx")
    });
    assert!(
        grow.receipt.as_ref().expect("receipt")["transaction"]["events"]
            .as_array()
            .expect("events")
            .iter()
            .any(|e| e["name"] == "HedgeRebalanced")
    );
    let short =
        phoenix_cpi::trader_base_lots(&b.world.account_data(&keys.hedge_trader), sol_asset_id)
            .expect("map");
    // 10% of $75 at $1.50 a lot: 5 lots.
    assert_eq!(short, -5);
    assert!(b.margin().debt_shares > 0);
    // Nothing to do: refused by the program in simulation, nothing sent.
    let sent_before = b.receipts.len();
    let (again, _) = run(&mut b.world, &b.prices, &b.config, &b.wallet, true, |env| {
        keeper::rebalance_hedge(env, &w, "TSLAx")
    });
    match again {
        Err(vigil_cli::error::CliError::SimulationFailed { error, .. }) => {
            assert!(error.contains("NothingToRebalance"), "{error}")
        }
        other => panic!("{:?}", other.map(|o| o.sent)),
    }
    assert_eq!(b.receipts.len(), sent_before);
    b.send("floor 0", |env| borrower::set_hedge_floor(env, "TSLAx", 0));
    b.send("rebalance (release)", |env| {
        keeper::rebalance_hedge(env, &w, "TSLAx")
    });
    assert_eq!(
        phoenix_cpi::trader_base_lots(&b.world.account_data(&keys.hedge_trader), sol_asset_id)
            .expect("map"),
        0
    );
    // A release to zero returns everything Phoenix lets go, with no minimum:
    // the 5-lot hedge's margin (0.681249 USDC before the fix of 2 Dec 2026,
    // under the 1 USDC minimum) leaves nothing in the hedge account.
    let stranded = b.world.trader(&keys.hedge_trader).quote_lot_collateral;
    assert_eq!(stranded, 0);

    // A day passes: interest accrues.
    set_time(&mut b.world, T0 + DAY);
    freshen_oracles(&mut b.world, &BTreeMap::new());
    b.send("accrue", keeper::accrue);

    // Wind-down.
    b.send("trade close", |env| {
        trade::trade(env, "SOL", false, 1, trade::Limit::Usd("148".into()), true)
    });
    b.send("repay from trade", |env| borrower::repay(env, "1", true));
    b.send("repay all", |env| borrower::repay(env, "all", false));
    b.send("withdraw-cash all", |env| {
        borrower::withdraw_cash(env, "all")
    });
    b.send("withdraw all", |env| {
        borrower::withdraw(env, "TSLAx", "all")
    });
    b.send("redeem all", |env| lender::redeem(env, "all"));
    b.send("revoke", |env| admin::revoke(env, &w));
    let tool = snapshot(&b.world, &w, &tsla.address, &tsla.owner, sol_asset_id);
    assert_eq!(tool.margin.1, 0, "no debt left");
    assert!(
        tool.margin.0.iter().all(|(_, a)| *a == 0),
        "no collateral left"
    );
    assert_eq!(tool.wallet_tsla, HALF_TSLA, "every token back");
    assert_eq!(tool.lender_shares, 0);
    assert_eq!(tool.trade_cash, 0);
    assert_eq!(tool.hedge_short, 0);
    let reserve = u64::try_from(tool.ledger.4 / 1_000_000_000_000_000_000).expect("reserve");
    println!(
        "LAUNCH | vault left {} atoms (reserve {} atoms + rounding) | wallet USDC {} of 120,000,000 | hedge cash {}",
        tool.vault, reserve, tool.wallet_usdc, tool.hedge_cash
    );
    assert!(
        tool.vault >= reserve,
        "the vault holds at least the reserve"
    );
    assert!(
        b.world
            .account(&client::allowed_address(&pool_key(&b.world), &w))
            .is_none(),
        "allowlist rent back"
    );

    // Receipts: one per sent command, each naming its command, signature
    // and state, none holding a URL or a path.
    let commands: Vec<&str> = b
        .receipts
        .iter()
        .map(|r| r["command"].as_str().expect("command"))
        .collect();
    assert_eq!(
        commands,
        [
            "init-pool",
            "init-calendar",
            "set-lending",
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
    let files = std::fs::read_dir(&receipts_dir).expect("receipts").count();
    assert_eq!(files, b.receipts.len());
    for r in &b.receipts {
        assert_eq!(r["schema"], vigil_cli::receipt::SCHEMA);
        assert_eq!(r["signer"], w.to_string());
        assert!(
            r["transaction"]["computeUnitsConsumed"]
                .as_u64()
                .expect("units")
                > 0
        );
        assert!(
            r["transaction"]["computeUnitLimit"]
                .as_u64()
                .expect("limit")
                >= r["transaction"]["computeUnitsConsumed"]
                    .as_u64()
                    .unwrap_or(0)
        );
        let text = r.to_string();
        assert!(!text.contains("http") && !text.contains(&receipts_dir.display().to_string()));
        assert!(r["state"]["before"].is_object() && r["state"]["after"].is_object());
    }
    let lend = &b.receipts[6];
    assert_eq!(
        lend["state"]["before"]["pool"]["state"]["ledger"]["cash"],
        "0"
    );
    assert_eq!(
        lend["state"]["after"]["pool"]["state"]["ledger"]["cash"],
        "100000000"
    );
    assert_eq!(lend["arguments"]["amountAtoms"], "100000000");

    // ------------------------------------------------------ the builders
    let mut world = fresh_world();
    let rf = world.add_signer("ref-wallet", 100_000_000_000);
    world.set_vigil_upgrade_authority(Some(rf));
    let rf_usdc = vigil_ix::associated_token_address(&rf, &world.usdc_mint);
    let usdc_mint = world.usdc_mint;
    world.send_ok(
        "usdc account",
        vec![vigil_ix::create_ata_idempotent(&rf, &rf, &usdc_mint)],
        "ref-wallet",
    );
    world.mint_usdc(rf_usdc, 120 * USDC);
    let rf_tsla = world.forge_token_balance("ref-wallet", &rf, &rf, &tsla, HALF_TSLA);
    macro_rules! send {
        ($world:ident, $label:expr, $ixs:expr $(,)?) => {{
            let mut ixs: Vec<solana_instruction::Instruction> = $ixs;
            ixs.push(vigil_ix::compute_unit_limit(1_400_000));
            $world.send_ok($label, ixs, "ref-wallet");
            freshen_oracles(&mut $world, &BTreeMap::new());
        }};
    }
    let t = rp.token("TSLAx").expect("TSLAx");
    let market = world.market("SOL");
    let cal = vigil_cli::inputs::load_calendar(&b.config.calendar_path).expect("calendar");
    send!(world, "init_pool", vec![client::init_pool(&world, &rf)]);
    let args = client::CalendarArgs {
        first_day: cal.first_day,
        last_day: cal.last_day,
        closures: cal.closures.clone(),
        early_closes: cal.early_closes.clone(),
    };
    send!(
        world,
        "init_calendar",
        vec![client::init_calendar(&world, &rf, &args)]
    );
    let mut params: vigil::LendingParams =
        client::read_account::<Pool>(&world, &pool_key(&world)).lending;
    params.max_total_debt = 50 * USDC;
    params.max_debt_per_account = 20 * USDC;
    send!(
        world,
        "set_lending_params",
        vec![client::set_lending_params(&world, &rf, params)]
    );
    let list = vigil::ListAssetParams {
        class: t.class(),
        issuer_id: t.issuer_id(),
        valuation: vigil::state::ValuationKind::PhoenixIndex {
            perp_asset_index: sol_index,
        },
        perp: vigil::state::PerpLink {
            perp_asset_index: sol_index,
            orderbook: market.orderbook,
            spline_collection: market.spline_collection,
        },
        cap_raw: 100_000_000,
    };
    send!(
        world,
        "list_asset",
        vec![client::list_asset(&world, &rf, &tsla.address, list)]
    );
    send!(
        world,
        "set_weight_table",
        vec![client::set_weight_table(
            &world,
            &rf,
            &tsla.address,
            t.table.expect("table"),
            rp.version,
            rp.hash,
            t.hedge(100, 0)
        )]
    );
    send!(
        world,
        "allow_owner",
        vec![client::allow_owner(&world, &rf, &rf)]
    );
    send!(
        world,
        "lend",
        vec![client::lend(&world, &rf, &rf_usdc, 100 * USDC)]
    );
    send!(
        world,
        "open_margin_account",
        vec![client::open_margin_account(&world, &rf)]
    );
    let rkeys = MarginKeys::derive(&pool_key(&world), &rf);
    for (authority, trader) in [
        (rkeys.trade_authority, rkeys.trade_trader),
        (rkeys.hedge_authority, rkeys.hedge_trader),
    ] {
        send!(
            world,
            "RegisterTrader",
            vec![phoenix_cpi::ix::register_trader(
                &rf, &authority, &trader, 128, 0, 0, 0
            )]
        );
    }
    send!(
        world,
        "link_phoenix",
        vec![client::link_phoenix(&world, &rf)]
    );
    send!(
        world,
        "deposit",
        vec![client::deposit_collateral(
            &world,
            &rf,
            &tsla.address,
            &tsla.owner,
            &rf_tsla,
            HALF_TSLA
        )]
    );
    let held = [tsla.address];
    send!(
        world,
        "borrow",
        vec![client::borrow(&world, &rf, &held, 5 * USDC)]
    );
    let buy = phoenix_cpi::IocOrder::market(
        phoenix_cpi::Side::Bid,
        1,
        Some(world.price_ticks("SOL", 152.0)),
    );
    send!(
        world,
        "buy",
        vec![world.direct_market_order(&rf, &rkeys.trade_trader, "SOL", &buy)]
    );
    send!(
        world,
        "floor",
        vec![client::set_hedge_floor(&world, &rf, &tsla.address, 1_000)]
    );
    send!(
        world,
        "rebalance",
        vec![client::rebalance_hedge(
            &world,
            &rf,
            &rf_usdc,
            &rf,
            &tsla.address,
            &held
        )]
    );
    send!(
        world,
        "floor 0",
        vec![client::set_hedge_floor(&world, &rf, &tsla.address, 0)]
    );
    send!(
        world,
        "release",
        vec![client::rebalance_hedge(
            &world,
            &rf,
            &rf_usdc,
            &rf,
            &tsla.address,
            &held
        )]
    );
    set_time(&mut world, T0 + DAY);
    freshen_oracles(&mut world, &BTreeMap::new());
    send!(world, "accrue", vec![client::accrue(&world, &rf)]);
    let mut close = phoenix_cpi::IocOrder::market(
        phoenix_cpi::Side::Ask,
        1,
        Some(world.price_ticks("SOL", 148.0)),
    );
    close.reduce_only = true;
    send!(
        world,
        "close",
        vec![world.direct_market_order(&rf, &rkeys.trade_trader, "SOL", &close)]
    );
    send!(
        world,
        "repay trade",
        vec![client::repay(
            &world,
            &rf,
            &rf_usdc,
            USDC,
            vigil::RepaySource::TradeAccount
        )]
    );
    let m: MarginAccount = client::read_account(&world, &rkeys.margin_account);
    let p: Pool = client::read_account(&world, &pool_key(&world));
    let debt =
        u64::try_from((m.debt_shares * p.ledger.borrow_index).div_ceil(1_000_000_000_000_000_000))
            .expect("debt");
    send!(
        world,
        "repay wallet",
        vec![client::repay(
            &world,
            &rf,
            &rf_usdc,
            debt + borrower::REPAY_ALL_SLACK,
            vigil::RepaySource::Wallet
        )]
    );
    let cash = u64::try_from(world.trader(&rkeys.trade_trader).quote_lot_collateral).expect("cash");
    send!(
        world,
        "withdraw_from_trade",
        vec![client::withdraw_from_trade(
            &world, &rf, &rf_usdc, &held, cash
        )]
    );
    send!(
        world,
        "withdraw",
        vec![client::withdraw_collateral(
            &world,
            &rf,
            &tsla.address,
            &tsla.owner,
            &rf_tsla,
            HALF_TSLA
        )]
    );
    let shares = client::read_account::<LenderPosition>(
        &world,
        &client::lender_position_address(&pool_key(&world), &rf),
    )
    .shares;
    send!(
        world,
        "redeem",
        vec![client::redeem(&world, &rf, &rf_usdc, shares)]
    );
    send!(
        world,
        "revoke",
        vec![client::revoke_owner(&world, &rf, &rf)]
    );
    let reference = snapshot(&world, &rf, &tsla.address, &tsla.owner, sol_asset_id);

    // The same final state, field by field (positions keep their mint).
    assert_eq!(tool, reference);
    let _ = std::fs::remove_dir_all(&receipts_dir);
}

fn pool_key(world: &World) -> Pubkey {
    client::PoolKeys::derive(&world.usdc_mint).pool
}

fn set_time(world: &mut World, unix_timestamp: i64) {
    let mut clock: solana_clock::Clock = world.ctx.svm.get_sysvar();
    clock.unix_timestamp = unix_timestamp;
    world.ctx.svm.set_sysvar(&clock);
}
