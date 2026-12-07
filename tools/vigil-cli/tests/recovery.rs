//! The keeper's recovery commands through the tool: `sweep` looping A, B,
//! C on the account of `tests/recovery.rs`'s scenario after the gap to
//! $100, then `liquidate` at the program's cap with the hedge trim in the
//! same transaction. A second desk runs the same steps with the tests'
//! builders; the two end in the same state, and the cap matches the figure
//! the existing scenario published (8,645.65 USDC, spec 8.7).
//!
//! `liquidate` with the trim is 1,422 bytes as a legacy transaction, above
//! the 1,232-byte packet limit the harness enforces: the keeper's tool is
//! configured with Vigil's lookup table for the owner and TSLAx, and the
//! transaction goes as v0 through it.

mod support;

use solana_signer::Signer;
use support::{
    config_for, funded_key, install_vigil_table, provided, receipt_size, temp_dir, usdc_for,
    LiteSvmCluster, PanicSigner, Size,
};
use vigil::state::MarginAccount;
use vigil::RecoveryState;
use vigil_cli::commands::keeper;
use vigil_cli::pipeline::{self, Env};
use vigil_cli::signer::SignerSource;
use vigil_tests::desk::{Desk, SEEDS};
use vigil_tests::mints::MintFixture;

const USDC: u64 = 1_000_000;
const TSLA: u64 = 100_000_000;
/// `tests/recovery.rs`: the owner's USDC sent to its wallet, and the floor.
const WITHDRAWN: u64 = 10_775_700_000;
const FLOOR_BPS: u16 = 2_500;

/// The account of `tests/recovery.rs::scenario_account`, built with the desk.
fn scenario_account() -> (Desk, MintFixture) {
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * TSLA);
    d.ok("borrow", d.borrow_ix(11_500 * USDC), SEEDS.user);
    d.ok(
        "withdraw_from_trade",
        d.withdraw_from_trade_ix(WITHDRAWN),
        SEEDS.user,
    );
    d.ok("floor", d.floor_ix(&tsla.address, FLOOR_BPS), SEEDS.user);
    let ix = d.rebalance_ix(&tsla.address);
    d.world.send_ok("rebalance (floor)", vec![ix], SEEDS.keeper);
    let buy = phoenix_cpi::IocOrder::market(phoenix_cpi::Side::Bid, 500, Some(152_000));
    let ix = d
        .world
        .direct_market_order(&d.user, &d.keys.trade_trader, "SOL", &buy);
    d.world.send_ok("owner buys 5 SOL", vec![ix], SEEDS.user);
    d.world
        .send_ok("owner rests a bid", vec![rest(&d, 90_000, 10)], SEEDS.user);
    d.move_price("SOL", 100_000);
    (d, tsla)
}

/// A resting bid of the owner (the SDK's builder, as `tests/recovery.rs`).
fn rest(d: &Desk, ticks: u64, lots: u64) -> solana_instruction::Instruction {
    use phoenix_rise_ix::limit_order::{create_place_limit_order_ix, LimitOrderParams};
    use phoenix_rise_ix::types::Side;
    let m = d.world.market("SOL");
    let params = LimitOrderParams::builder()
        .trader(d.user)
        .trader_account(d.keys.trade_trader)
        .perp_asset_map(d.world.perp_asset_map)
        .orderbook(m.orderbook)
        .spline_collection(m.spline_collection)
        .global_trader_index(d.world.trader_index.global_trader_index.clone())
        .active_trader_buffer(d.world.trader_index.active_trader_buffer.clone())
        .side(Side::Bid)
        .price_in_ticks(ticks)
        .num_base_lots(lots)
        .symbol("SOL")
        .build()
        .expect("limit order params");
    create_place_limit_order_ix(params)
        .expect("limit order")
        .into()
}

fn margin(d: &Desk) -> MarginAccount {
    d.margin_state()
}

#[test]
fn sweep_loops_to_swept_and_liquidate_finds_the_cap_and_trims_like_the_builders() {
    // ------------------------------------------------------------- tool
    let (mut d, tsla) = scenario_account();
    let keeper = funded_key(&mut d.world, 10_000_000_000);
    usdc_for(&mut d.world, &keeper, 20_000 * USDC);
    let receipts = temp_dir("recovery");
    let owner = d.user;
    let (table, _) = install_vigil_table(&mut d.world, &owner, &[tsla.address]);
    let mut config = config_for(&d.world, &keeper.pubkey(), 10_000 * USDC, &receipts);
    config.lookup_table = Some(table);
    let mut out = Vec::new();

    // A dry run of the next step signs nothing (a signer that panics if used).
    {
        let mut cluster = LiteSvmCluster::new(&mut d.world, d.prices.clone());
        let mut env = Env::connect(&config, &mut cluster, &mut out).expect("connect");
        let mut panicking = || SignerSource::Provided(Box::new(PanicSigner(keeper.pubkey())));
        let outcomes = keeper::sweep(&mut env, &owner, false, &mut panicking).expect("dry run");
        assert_eq!(outcomes.len(), 1);
        assert!(!outcomes[0].sent && outcomes[0].receipt.is_none());
        assert_eq!(cluster.sent, 0);
    }
    assert_eq!(
        margin(&d).recovery,
        RecoveryState::Active,
        "the dry run changed nothing"
    );

    // Sent: A (revoke), B on SOL (cancel the bid, close the long), C (repay).
    let outcomes = {
        let mut cluster = LiteSvmCluster::new(&mut d.world, d.prices.clone());
        let mut env = Env::connect(&config, &mut cluster, &mut out).expect("connect");
        let mut signer = || provided(&keeper);
        keeper::sweep(&mut env, &owner, true, &mut signer).expect("sweep")
    };
    let mut sizes: Vec<(String, Size)> = outcomes
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let receipt = o.receipt.as_ref().expect("receipt");
            (
                format!("sweep {}", ["A", "B", "C"][i.min(2)]),
                receipt_size(receipt),
            )
        })
        .collect();
    let steps: Vec<String> = outcomes
        .iter()
        .map(|o| {
            o.receipt.as_ref().expect("receipt")["transaction"]["events"][0]["name"].to_string()
        })
        .collect();
    assert_eq!(steps.len(), 3, "{steps:?}");
    assert!(
        steps.iter().all(|s| s.contains("SweepProgress")),
        "{steps:?}"
    );
    assert_eq!(
        outcomes[1].receipt.as_ref().expect("B")["arguments"]["market"],
        d.entry_index("SOL")
    );
    assert_eq!(margin(&d).recovery, RecoveryState::Swept);
    assert_eq!(
        d.world.trader(&d.keys.trade_trader).position_authority,
        d.keys.trade_authority
    );
    // Swept, collateral still escrowed, under 1 USDC withdrawable: a further
    // sweep is the write-off path, which the program refuses (6110): the
    // tool stops at the simulation and sends nothing.
    {
        let mut cluster = LiteSvmCluster::new(&mut d.world, d.prices.clone());
        let mut env = Env::connect(&config, &mut cluster, &mut out).expect("connect");
        let mut signer = || provided(&keeper);
        let err = keeper::sweep(&mut env, &owner, true, &mut signer).expect_err("nothing to sweep");
        assert!(err.to_string().contains("WriteOffNotAllowed"), "{err}");
        assert_eq!(cluster.sent, 0);
    }

    // `restore-delegate`, signed by the owner once the account is swept: a
    // dry run measures its size (the owner's key is not needed for it).
    {
        let owner_config = {
            let mut c = config_for(&d.world, &owner, 10_000 * USDC, &receipts);
            c.lookup_table = Some(table);
            c
        };
        let mut cluster = LiteSvmCluster::new(&mut d.world, d.prices.clone());
        let mut restore_out = Vec::new();
        let mut env = Env::connect(&owner_config, &mut cluster, &mut restore_out).expect("connect");
        let result = vigil_cli::commands::borrower::restore_delegate(&mut env).and_then(|a| {
            pipeline::run(
                &mut env,
                a,
                false,
                SignerSource::Provided(Box::new(PanicSigner(owner))),
            )
        });
        let text = String::from_utf8_lossy(&restore_out).into_owned();
        let size = *cluster.sizes.last().expect("restore-delegate simulated");
        assert!(size <= 1_232, "{size}");
        assert!(text.contains("legacy"), "{text}");
        println!(
            "RESTORE | dry run {} | {size} bytes",
            match &result {
                Ok(_) => "passes".to_string(),
                Err(e) => format!("refused: {e}"),
            }
        );
        // "N of 1232 bytes, legacy (A accounts)", the plan's line.
        let accounts: u64 = text
            .lines()
            .find(|l| l.starts_with("transaction size"))
            .and_then(|l| l.split(" (").nth(1))
            .and_then(|l| l.split(' ').next())
            .and_then(|n| n.parse().ok())
            .expect("the plan's size line");
        sizes.push((
            "restore-delegate (dry run)".into(),
            ("legacy".into(), size as u64, size as u64, accounts, 0),
        ));
    }

    // Liquidation at the cap the program computes, the trim in the same transaction.
    let outcome = {
        let mut cluster = LiteSvmCluster::new(&mut d.world, d.prices.clone());
        let mut env = Env::connect(&config, &mut cluster, &mut out).expect("connect");
        let action = keeper::liquidate(
            &mut env,
            &owner,
            &tsla.address.to_string(),
            keeper::Repay::Cap,
            true,
            0,
        )
        .expect("liquidate builds");
        assert_eq!(
            action.instructions.len(),
            3,
            "create the collateral account, liquidate, trim"
        );
        pipeline::run(&mut env, action, true, provided(&keeper)).expect("liquidate sent")
    };
    let receipt = outcome.receipt.expect("receipt");
    let liquidate_size = receipt_size(&receipt);
    assert_eq!(liquidate_size.0, "v0");
    assert_eq!(
        liquidate_size.2, 1_422,
        "the legacy size that made the table necessary"
    );
    assert!(liquidate_size.1 <= 1_232, "{liquidate_size:?}");
    // Static: the keeper (fee payer), its USDC and collateral accounts, Vigil,
    // the Associated Token program and the compute budget.
    assert_eq!(
        (liquidate_size.3, liquidate_size.4),
        (6, 32),
        "{liquidate_size:?}"
    );
    sizes.push(("liquidate + trim".into(), liquidate_size));
    for (command, (version, wire, legacy, statics, looked_up)) in &sizes {
        assert!(*wire <= 1_232, "{command}: {wire}");
        println!("SIZE | {command} | {version} | {wire} | legacy {legacy} | static {statics} | table {looked_up}");
    }
    let cap: u64 = receipt["arguments"]["repayAtoms"]
        .as_str()
        .expect("repay")
        .parse()
        .expect("u64");
    let names: Vec<&str> = receipt["transaction"]["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter_map(|e| e["name"].as_str())
        .collect();
    assert!(
        names.contains(&"Liquidated") && names.contains(&"HedgeRebalanced"),
        "{names:?}"
    );
    // The existing scenario's published cap: 8,645.65 USDC (spec 8.7).
    assert!(cap.abs_diff(8_645_650_000) < 10_000, "cap {cap}");
    // Rule of 3 Dec: the restoring measure is met (the cap), but the trimmed
    // short is beyond the 25% floor, so the borrowing measure is not (was:
    // initial ok).
    let v = d.health();
    assert!(v.healthy && !v.initial_ok && v.relief_capped, "{v:?}");
    let tool_state = (
        margin(&d).positions[0].amount,
        margin(&d).debt_shares,
        d.short_lots(d.entry_index("SOL")),
        d.world.token_amount(&d.pool.usdc_vault),
        d.pool_state().ledger.cash,
    );

    // ------------------------------------------------------ the builders
    let (mut r, rtsla) = scenario_account();
    let keeper_usdc = r.keeper_usdc;
    r.world.mint_usdc(keeper_usdc, 20_000 * USDC);
    for market in [None, Some("SOL"), None] {
        let ix = r.sweep_ix(market);
        r.world.send_ok("sweep", vec![ix], SEEDS.keeper);
        r.freshen_oracles();
    }
    assert_eq!(margin(&r).recovery, RecoveryState::Swept);
    let liquidate = r.liquidate_ix(&rtsla, cap);
    let rebalance = r.rebalance_ix(&rtsla.address);
    r.world.send_ok(
        "liquidate + rebalance_hedge",
        vec![liquidate, rebalance],
        SEEDS.keeper,
    );
    r.freshen_oracles();
    let ref_state = (
        margin(&r).positions[0].amount,
        margin(&r).debt_shares,
        r.short_lots(r.entry_index("SOL")),
        r.world.token_amount(&r.pool.usdc_vault),
        r.pool_state().ledger.cash,
    );
    assert_eq!(tool_state, ref_state);
    println!("RECOVERY | cap {cap} | state {tool_state:?}");
    let _ = std::fs::remove_dir_all(&receipts);
}
