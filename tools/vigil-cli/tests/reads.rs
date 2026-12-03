//! The read commands on LiteSVM: `status`, `clock` (view_health under each
//! session override, by simulation), `markets` (the program's price rules
//! on the map), `check-config` and `program-check`. None of them sends.

mod support;

use solana_signer::Signer;
use support::{config_for, funded_key, install_vigil_table, temp_dir, LiteSvmCluster};
use vigil_cli::commands::read;
use vigil_cli::pipeline::Env;
use vigil_tests::desk::{Desk, SEEDS};

const USDC: u64 = 1_000_000;

#[test]
fn status_clock_markets_and_checks_read_without_sending() {
    let mut d = Desk::new(100_000 * USDC);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * 100_000_000);
    d.ok("borrow", d.borrow_ix(2_000 * USDC), SEEDS.user);
    let reference = d.health();
    let reader = funded_key(&mut d.world, 1_000_000_000);
    let admin = d.admin;
    d.world.set_vigil_upgrade_authority(Some(admin));
    let dir = temp_dir("reads");
    let config = config_for(&d.world, &reader.pubkey(), USDC, &dir);
    let owner = d.user;
    let mut out = Vec::new();
    let (status, clock, markets, check, program) = {
        let mut cluster = LiteSvmCluster::new(&mut d.world, d.prices.clone());
        let mut env = Env::connect(&config, &mut cluster, &mut out).expect("connect");
        let status = read::status(&mut env, Some(owner)).expect("status");
        let clock = read::clock(&mut env, Some(owner)).expect("clock");
        let markets = read::markets(&mut env).expect("markets");
        let check = read::check_config(&mut env);
        let program = read::program_check(&mut env).expect("program-check");
        drop(env);
        assert_eq!(cluster.sent, 0, "reads send nothing");
        (status, clock, markets, check, program)
    };
    let text = String::from_utf8_lossy(&out);

    // status: the same health view the desk reads by transaction.
    assert_eq!(status["health"]["debt"], reference.debt.to_string());
    assert_eq!(
        status["health"]["initialExcess"],
        reference.initial_excess.to_string()
    );
    assert_eq!(
        status["margin"]["positions"][0]["mint"],
        tsla.address.to_string()
    );
    assert!(text.contains("=== status ==="));

    // clock: now (OPEN at T0) and the five overrides; the now row equals the view.
    let rows = clock.as_array().expect("rows");
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[0]["session"], "now (OPEN)");
    assert_eq!(rows[0]["buyingPower"], reference.initial_excess.to_string());
    assert_eq!(
        rows[1]["buyingPower"],
        reference.initial_excess.to_string(),
        "OPEN override = now at T0"
    );
    let weekend: i64 = rows[4]["buyingPower"]
        .as_str()
        .expect("s")
        .parse()
        .expect("i64");
    assert!(
        weekend < reference.initial_excess,
        "less buying power under the weekend row"
    );

    // markets: TSLAx listed on chain on the fixture's SOL perp, fresh and external.
    let rows = markets.as_array().expect("rows");
    let tsla_row = rows.iter().find(|r| r["token"] == "TSLAx").expect("TSLAx");
    assert_eq!(tsla_row["perp"], "SOL");
    assert_eq!(tsla_row["listedOnChain"], true);
    assert_eq!(tsla_row["regime"], "external");
    assert_eq!(tsla_row["freshOracles"], 5);
    assert_eq!(tsla_row["flags"], "none");
    // The fixture exchange has no AAPL perp.
    let aapl = rows.iter().find(|r| r["token"] == "AAPLx").expect("AAPLx");
    assert_eq!(aapl["found"], false);

    // check-config: the fixture's fake USDC is a 6-decimal SPL mint; the pool exists.
    match check {
        Ok(v) => {
            assert_eq!(v["pool"], true);
            assert!(
                v["lookupTable"]
                    .as_str()
                    .is_some_and(|t| t.starts_with("not configured")),
                "{v}"
            );
        }
        Err(e) => panic!("check-config on the fixture: {e}"),
    }
    // With Vigil's table configured, check-config reads it.
    let (table, _) = install_vigil_table(&mut d.world, &owner, &[tsla.address]);
    let mut with_table = config.clone();
    with_table.lookup_table = Some(table);
    let line = {
        let mut cluster = LiteSvmCluster::new(&mut d.world, d.prices.clone());
        let mut table_out = Vec::new();
        let mut env = Env::connect(&with_table, &mut cluster, &mut table_out).expect("connect");
        read::check_config(&mut env).expect("check-config")["lookupTable"].clone()
    };
    assert_eq!(
        line.as_str(),
        Some(
            format!("{table}: active, 37 addresses, authority {owner}, 9521280 lamports").as_str()
        ),
        "(56 + 37 x 32 + 128) x 6,960 lamports at LiteSVM's rate"
    );
    assert_eq!(program["upgradeAuthority"], admin.to_string());
    assert_eq!(
        program["sha256"],
        vigil_cli::config::encode_hex(&support::vigil_hash())
    );
    let _ = std::fs::remove_dir_all(&dir);
}
