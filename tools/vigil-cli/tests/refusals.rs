//! Every refusal of the pipeline, each with its positive control: wrong
//! program id, wrong program binary, wrong cluster, an amount above the
//! ceiling (declared, and moved in simulation), a failed simulation, a
//! keypair that is not the configured signer (in memory and from a file), a
//! missing configuration key (through the binary), and a dry run that never
//! signs (a signer that panics if used).

mod support;

use std::collections::BTreeMap;
use std::panic::AssertUnwindSafe;
use std::process::Command;

use solana_keypair::Keypair;
use solana_signer::Signer;
use support::{config_for, funded_key, install_vigil_table, run, temp_dir, usdc_for, PanicSigner};
use vigil_cli::commands::{keeper, lender};
use vigil_cli::config::{self, ClusterId, Requirement};
use vigil_cli::error::CliError;
use vigil_cli::pipeline;
use vigil_cli::signer::SignerSource;
use vigil_tests::client;
use vigil_tests::desk::{Desk, SEEDS};

const USDC: u64 = 1_000_000;

/// A desk (pool, calendar, caps, a linked borrower) and an allowlisted
/// lender key generated here, holding 1,000 USDC.
fn desk_and_lender() -> (Desk, Keypair) {
    let mut d = Desk::new(0);
    let lender = funded_key(&mut d.world, 10_000_000_000);
    usdc_for(&mut d.world, &lender, 1_000 * USDC);
    let admin = d.admin;
    d.ok(
        "allow",
        client::allow_owner(&d.world, &admin, &lender.pubkey()),
        SEEDS.admin,
    );
    (d, lender)
}

fn lent(d: &Desk, lender: &Keypair) -> bool {
    d.world
        .account(&client::lender_position_address(
            &d.pool.pool,
            &lender.pubkey(),
        ))
        .is_some()
}

#[test]
fn wrong_cluster_and_wrong_binary_are_refused_before_simulating() {
    let (mut d, lender) = desk_and_lender();
    let dir = temp_dir("refuse-cluster");
    let good = config_for(&d.world, &lender.pubkey(), 100 * USDC, &dir);

    let mut wrong_cluster = good.clone();
    wrong_cluster.cluster = Some(ClusterId::MainnetBeta);
    let (r, out) = run(
        &mut d.world,
        &d.prices,
        &wrong_cluster,
        &lender,
        true,
        |e| lender::lend(e, "10"),
    );
    assert!(matches!(r, Err(CliError::WrongCluster { .. })), "{r:?}");
    assert!(
        !out.contains("simulation"),
        "refused before simulating:\n{out}"
    );

    let mut wrong_binary = good.clone();
    wrong_binary.program_sha256 = Some([0u8; 32]);
    let (r, _) = run(&mut d.world, &d.prices, &wrong_binary, &lender, true, |e| {
        lender::lend(e, "10")
    });
    assert!(matches!(r, Err(CliError::ProgramMismatch(_))), "{r:?}");
    assert!(!lent(&d, &lender), "nothing was sent");

    // Positive control: the right cluster and binary go through.
    let (r, out) = run(&mut d.world, &d.prices, &good, &lender, true, |e| {
        lender::lend(e, "10")
    });
    r.unwrap_or_else(|e| panic!("{e}\n{out}"));
    assert!(lent(&d, &lender));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_program_id_other_than_declare_id_is_refused_by_the_configuration() {
    let mut source: BTreeMap<String, String> = [
        ("SOLANA_RPC_URL", "https://api.mainnet-beta.solana.com"),
        ("SOLANA_CLUSTER", "mainnet-beta"),
        ("VIGIL_PROGRAM_ID", "11111111111111111111111111111111"),
        (
            "VIGIL_USDC_MINT",
            "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v",
        ),
        ("APP_LOG_LEVEL", "info"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    match config::validate(&source, Requirement::Read, None) {
        Err(CliError::Config(p)) => assert!(p[0].contains(&vigil::ID.to_string()), "{p:?}"),
        other => panic!("{other:?}"),
    }
    source.insert("VIGIL_PROGRAM_ID".into(), vigil::ID.to_string());
    assert!(config::validate(&source, Requirement::Read, None).is_ok());
}

#[test]
fn amounts_above_the_ceiling_are_refused_declared_or_simulated() {
    let (mut d, lender) = desk_and_lender();
    let dir = temp_dir("refuse-ceiling");
    let config = config_for(&d.world, &lender.pubkey(), 50 * USDC, &dir);
    let (r, _) = run(&mut d.world, &d.prices, &config, &lender, true, |e| {
        lender::lend(e, "50.000001")
    });
    assert!(matches!(r, Err(CliError::AboveCeiling { .. })), "{r:?}");
    assert!(!lent(&d, &lender));
    let (r, out) = run(&mut d.world, &d.prices, &config, &lender, true, |e| {
        lender::lend(e, "50")
    });
    r.unwrap_or_else(|e| panic!("at the ceiling: {e}\n{out}"));

    // A keeper's rebalance declares no amount, but its simulation moves the
    // hedge margin out of the pool's vault: checked on the simulated change.
    let mut d = Desk::new(100_000 * USDC);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * 100_000_000);
    d.ok("floor 10%", d.floor_ix(&tsla.address, 1_000), SEEDS.user);
    let keeper = funded_key(&mut d.world, 10_000_000_000);
    usdc_for(&mut d.world, &keeper, 0);
    let owner = d.user;
    // The rebalance is above the packet limit as legacy: Vigil's table for
    // the owner and TSLAx (a keeper's own USDC account stays static).
    let (table, _) = install_vigil_table(&mut d.world, &owner, &[tsla.address]);
    let mut tight = config_for(&d.world, &keeper.pubkey(), USDC, &dir);
    tight.lookup_table = Some(table);
    let (r, out) = run(&mut d.world, &d.prices, &tight, &keeper, true, |e| {
        keeper::rebalance_hedge(e, &owner, &tsla.address.to_string())
    });
    match r {
        Err(CliError::AboveCeiling { what, .. }) => {
            assert!(what.contains("pool USDC vault"), "{what}")
        }
        other => panic!("{:?}\n{out}", other.map(|o| o.sent)),
    }
    assert_eq!(d.short_lots(d.entry_index("SOL")), 0, "nothing sent");
    let mut wide = config_for(&d.world, &keeper.pubkey(), 10_000 * USDC, &dir);
    wide.lookup_table = Some(table);
    let (r, out) = run(&mut d.world, &d.prices, &wide, &keeper, true, |e| {
        keeper::rebalance_hedge(e, &owner, &tsla.address.to_string())
    });
    r.unwrap_or_else(|e| panic!("{e}\n{out}"));
    assert_eq!(d.short_lots(d.entry_index("SOL")), 1_000);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_simulation_is_refused_with_the_programs_error_and_its_logs() {
    let (mut d, lender) = desk_and_lender();
    let dir = temp_dir("refuse-sim");
    let config = config_for(&d.world, &lender.pubkey(), 100 * USDC, &dir);
    let admin = d.admin;
    d.ok(
        "pause",
        client::set_pool_switches(&d.world, &admin, true, true, false),
        SEEDS.admin,
    );
    let (r, out) = run(&mut d.world, &d.prices, &config, &lender, true, |e| {
        lender::lend(e, "10")
    });
    match r {
        Err(CliError::SimulationFailed { error, logs }) => {
            assert!(error.contains("6077 LendingPaused"), "{error}");
            assert!(!logs.is_empty());
        }
        other => panic!("{:?}", other.map(|o| o.sent)),
    }
    assert!(out.contains("FAILED") && out.contains("logs:"), "{out}");
    assert!(!lent(&d, &lender));
    d.ok(
        "unpause",
        client::set_pool_switches(&d.world, &admin, true, false, false),
        SEEDS.admin,
    );
    let (r, out) = run(&mut d.world, &d.prices, &config, &lender, true, |e| {
        lender::lend(e, "10")
    });
    r.unwrap_or_else(|e| panic!("{e}\n{out}"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_keypair_that_is_not_the_configured_signer_is_refused_in_memory_and_from_a_file() {
    let (mut d, lender) = desk_and_lender();
    let dir = temp_dir("refuse-key");
    let config = config_for(&d.world, &lender.pubkey(), 100 * USDC, &dir);
    let stranger = Keypair::new();
    let (r, _) = run(&mut d.world, &d.prices, &config, &stranger, true, |e| {
        lender::lend(e, "10")
    });
    assert!(matches!(r, Err(CliError::KeypairMismatch { .. })), "{r:?}");
    assert!(!lent(&d, &lender), "nothing sent");

    // From files: throwaway keys generated by this test.
    let write = |name: &str, key: &Keypair| {
        let path = dir.join(name);
        std::fs::write(
            &path,
            serde_json::to_string(&key.to_bytes().to_vec()).expect("json"),
        )
        .expect("write");
        path
    };
    let wrong_file = write("stranger-keypair.json", &stranger);
    let right_file = write("lender-keypair.json", &lender);
    let send_with = |d: &mut Desk, source: SignerSource| {
        let mut out = Vec::new();
        let mut cluster = support::LiteSvmCluster::new(&mut d.world, d.prices.clone());
        let mut env = pipeline::Env::connect(&config, &mut cluster, &mut out).expect("connect");
        let action = lender::lend(&mut env, "10").expect("builds");
        pipeline::run(&mut env, action, true, source)
    };
    match send_with(&mut d, SignerSource::KeypairFile(wrong_file)) {
        Err(CliError::KeypairMismatch { expected, actual }) => {
            assert_eq!(
                (expected, actual),
                (lender.pubkey().to_string(), stranger.pubkey().to_string())
            )
        }
        other => panic!("{:?}", other.map(|o| o.sent)),
    }
    assert!(!lent(&d, &lender));
    let outcome =
        send_with(&mut d, SignerSource::KeypairFile(right_file)).expect("the right file signs");
    assert!(outcome.sent && lent(&d, &lender));
    // No signer configured at all: refused at the send, after the checks.
    let r = send_with(&mut d, SignerSource::Unavailable);
    assert!(
        matches!(r, Err(CliError::Config(_))),
        "{:?}",
        r.map(|o| o.sent)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_send_nothing_is_signed_even_with_a_signer_that_panics() {
    let (mut d, lender) = desk_and_lender();
    let dir = temp_dir("dry");
    let config = config_for(&d.world, &lender.pubkey(), 100 * USDC, &dir);
    let vault_before = d.world.token_amount(&d.pool.usdc_vault);
    let run_with = |d: &mut Desk, send: bool| {
        let mut out = Vec::new();
        let mut cluster = support::LiteSvmCluster::new(&mut d.world, d.prices.clone());
        let mut env = pipeline::Env::connect(&config, &mut cluster, &mut out).expect("connect");
        let action = lender::lend(&mut env, "10").expect("builds");
        let signer = SignerSource::Provided(Box::new(PanicSigner(lender.pubkey())));
        let outcome = pipeline::run(&mut env, action, send, signer);
        drop(env);
        (
            outcome,
            cluster.sent,
            String::from_utf8_lossy(&out).into_owned(),
        )
    };
    let (outcome, sent, out) = run_with(&mut d, false);
    let outcome = outcome.expect("the dry run passes every check");
    assert!(!outcome.sent && outcome.receipt.is_none() && sent == 0);
    assert!(
        outcome.simulation.units_consumed.unwrap_or(0) > 0,
        "it did simulate"
    );
    assert!(out.contains("DRY RUN"), "{out}");
    assert_eq!(d.world.token_amount(&d.pool.usdc_vault), vault_before);
    assert!(!lent(&d, &lender));
    assert_eq!(
        std::fs::read_dir(&dir).expect("dir").count(),
        0,
        "no receipt"
    );
    // Positive control: with --send, the same signer is used, and panics.
    let panicked = std::panic::catch_unwind(AssertUnwindSafe(|| run_with(&mut d, true)));
    assert!(
        panicked.is_err(),
        "the panicking signer was reached only with send"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_binary_lists_missing_configuration_and_runs_offline_commands() {
    let dir = temp_dir("binary");
    let file = dir.join("vigil.env");
    std::fs::write(&file, "APP_LOG_LEVEL=info\nSOLANA_CLUSTER=mainnet-beta\n").expect("write");
    let vigil = env!("CARGO_BIN_EXE_vigil");
    let run_bin = |args: &[&str]| {
        Command::new(vigil)
            .env_clear()
            .args(["--config", file.to_str().expect("utf-8")])
            .args(args)
            .output()
            .expect("the binary runs")
    };
    // A state-changing command without its keys: exit 2, every missing key listed.
    let out = run_bin(&["lend", "1"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    for key in [
        "SOLANA_RPC_URL",
        "VIGIL_PROGRAM_ID",
        "VIGIL_PROGRAM_SHA256",
        "VIGIL_USDC_MINT",
        "VIGIL_SIGNER_PUBKEY",
        "VIGIL_MAX_USDC_PER_COMMAND",
    ] {
        assert!(stderr.contains(key), "{key} not listed:\n{stderr}");
    }
    assert!(
        !stderr.contains("VIGIL_KEYPAIR_PATH"),
        "a dry run does not need the keypair path"
    );
    // With --send, the keypair path is required too.
    let out = run_bin(&["lend", "1", "--send"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("VIGIL_KEYPAIR_PATH"));
    // Positive controls: offline commands need nothing.
    let out = run_bin(&["plan", "bootstrap"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("vigil init-pool --send"));
    let so = vigil_tests::harness::vigil_so_path();
    let out = run_bin(&["program-hash", so.to_str().expect("utf-8")]);
    assert_eq!(out.status.code(), Some(0));
    let printed = String::from_utf8_lossy(&out.stdout);
    assert!(
        printed.starts_with(&config::encode_hex(&support::vigil_hash())),
        "{printed}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
