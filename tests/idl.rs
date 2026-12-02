//! The program's IDL, built with cargo alone and checked against the code.
//!
//! The Anchor CLI is not installed. What `anchor idl build` does internally
//! is a library call: `anchor_lang_idl::build::IdlBuilder` runs
//! `cargo test __anchor_private_print_idl --features idl-build` in the program
//! crate, collects the JSON fragments the `idl-build` feature prints, and
//! assembles, sorts and verifies them. This test makes that call, compares
//! the result with the committed `docs/contracts/vigil.idl.json`, and checks
//! the IDL against the program's own types: discriminators, error codes,
//! account order and flags as the Anchor-generated client builders emit them.
//!
//! Regenerate the committed file after a change to the program's interface:
//!
//! ```text
//! VIGIL_UPDATE_IDL=1 cargo test -p vigil-tests --test idl
//! ```
//!
//! The nested cargo build uses its own target directory, `target/idl-build`,
//! so it never waits on the lock of the outer build.

use std::path::PathBuf;

use anchor_lang::Discriminator;
use anchor_lang_idl::types::{Idl, IdlInstructionAccountItem};
use solana_instruction::Instruction;
use vigil::error::VigilError;
use vigil::OrderSide;
use vigil_tests::client::{self, error_code, HedgeOrderArgs};
use vigil_tests::harness::{repo_root, World};

const UPDATE_ENV: &str = "VIGIL_UPDATE_IDL";

fn idl_path() -> PathBuf {
    repo_root().join("docs/contracts/vigil.idl.json")
}

fn build_idl() -> Idl {
    // rustup's cargo proxy exports RUSTUP_TOOLCHAIN to this process. When it
    // is set, anchor-lang-idl 0.1.4 runs `cargo <toolchain>` (no `+`), takes
    // the failure for a missing toolchain, calls `rustup toolchain install`,
    // then passes the literal argument `+{toolchain}` to cargo. Removing it
    // lets the nested cargo resolve the same default toolchain as this run
    // and keeps rustup from installing anything. This binary has one test,
    // so no other thread reads the environment meanwhile.
    std::env::remove_var("RUSTUP_TOOLCHAIN");
    let root = repo_root();
    anchor_lang_idl::build::IdlBuilder::new()
        .program_path(root.join("programs/vigil"))
        .cargo_args(vec![
            "--target-dir".to_string(),
            root.join("target/idl-build").display().to_string(),
        ])
        .build()
        .unwrap_or_else(|error| panic!("IDL build failed: {error:#}"))
}

fn rendered(idl: &Idl) -> String {
    let mut json = serde_json::to_string_pretty(idl).expect("IDL serializes");
    json.push('\n');
    json
}

/// Flatten nested account groups into `(name, writable, signer)` in wire order.
fn flat_accounts(items: &[IdlInstructionAccountItem], out: &mut Vec<(String, bool, bool)>) {
    for item in items {
        match item {
            IdlInstructionAccountItem::Single(account) => {
                out.push((account.name.clone(), account.writable, account.signer))
            }
            IdlInstructionAccountItem::Composite(group) => flat_accounts(&group.accounts, out),
        }
    }
}

#[test]
fn committed_idl_matches_the_program() {
    let idl = build_idl();
    let json = rendered(&idl);
    let path = idl_path();
    if std::env::var_os(UPDATE_ENV).is_some() {
        std::fs::create_dir_all(path.parent().expect("docs/contracts")).expect("mkdir");
        std::fs::write(&path, &json).expect("write IDL");
        println!("IDL | wrote {}", path.display());
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "{} not readable ({error}); generate it with {UPDATE_ENV}=1 cargo test -p vigil-tests --test idl",
            path.display()
        )
    });
    assert!(
        committed == json,
        "{} is stale: regenerate it with {UPDATE_ENV}=1 cargo test -p vigil-tests --test idl",
        path.display()
    );

    // -- the IDL against the code -------------------------------------------
    assert_eq!(idl.address, vigil::ID.to_string());
    assert_eq!(idl.metadata.name, "vigil");

    let mut world = World::with_vigil();
    let admin = world.add_signer("idl-admin", 1_000_000_000);
    let user = world.add_signer("idl-user", 1_000_000_000);
    let btc = world.market("BTC");
    let order = HedgeOrderArgs {
        side: OrderSide::Ask,
        base_lots: 1,
        limit_price_ticks: 1,
        min_base_lots_to_fill: 0,
        reduce_only: false,
    };
    // (IDL name, discriminator from the program crate, client instruction,
    //  number of trailing remaining accounts the client appends)
    let expected: Vec<(&str, &[u8], Instruction, usize)> = vec![
        (
            "init_pool",
            vigil::instruction::InitPool::DISCRIMINATOR,
            client::init_pool(&world, &admin),
            0,
        ),
        (
            "open_margin_account",
            vigil::instruction::OpenMarginAccount::DISCRIMINATOR,
            client::open_margin_account(&world, &user),
            0,
        ),
        (
            "link_phoenix",
            vigil::instruction::LinkPhoenix::DISCRIMINATOR,
            client::link_phoenix(&world, &user),
            0,
        ),
        (
            "fund_trade",
            vigil::instruction::FundTrade::DISCRIMINATOR,
            client::fund_trade(&world, &admin, &user, 1),
            2,
        ),
        (
            "move_to_hedge",
            vigil::instruction::MoveToHedge::DISCRIMINATOR,
            client::move_to_hedge(&world, &admin, &user, 1),
            2,
        ),
        (
            "move_from_hedge",
            vigil::instruction::MoveFromHedge::DISCRIMINATOR,
            client::move_from_hedge(&world, &admin, &user, 1),
            2,
        ),
        (
            "hedge_order",
            vigil::instruction::HedgeOrder::DISCRIMINATOR,
            client::hedge_order(&world, &admin, &user, btc, order),
            2,
        ),
        (
            "revoke_delegate",
            vigil::instruction::RevokeDelegate::DISCRIMINATOR,
            client::revoke_delegate(&world, &admin, &user),
            0,
        ),
        (
            "defund",
            vigil::instruction::Defund::DISCRIMINATOR,
            client::defund(&world, &admin, &user, 1),
            2,
        ),
    ];
    let mut idl_names: Vec<&str> = idl.instructions.iter().map(|ix| ix.name.as_str()).collect();
    let mut code_names: Vec<&str> = expected.iter().map(|(name, ..)| *name).collect();
    idl_names.sort_unstable();
    code_names.sort_unstable();
    assert_eq!(idl_names, code_names, "instruction set");

    for (name, discriminator, built, remaining) in &expected {
        let ix = idl
            .instructions
            .iter()
            .find(|ix| ix.name == *name)
            .unwrap_or_else(|| panic!("{name} missing from the IDL"));
        assert_eq!(
            ix.discriminator,
            discriminator.to_vec(),
            "{name}: discriminator"
        );
        assert_eq!(
            &built.data[..8],
            *discriminator,
            "{name}: client data starts with the discriminator"
        );
        let mut accounts = Vec::new();
        flat_accounts(&ix.accounts, &mut accounts);
        let fixed = &built.accounts[..built.accounts.len() - remaining];
        assert_eq!(
            accounts.len(),
            fixed.len(),
            "{name}: number of named accounts"
        );
        for (i, ((account, writable, signer), meta)) in accounts.iter().zip(fixed).enumerate() {
            assert_eq!(
                (*writable, *signer),
                (meta.is_writable, meta.is_signer),
                "{name}: account {i} ({account}) writable/signer flags"
            );
        }
        println!(
            "IDL | {name} | {} named accounts | {remaining} remaining | args {}",
            accounts.len(),
            ix.args
                .iter()
                .map(|arg| arg.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    // Errors: codes in declaration order from 6000, checked on both ends.
    let first = idl.errors.first().expect("errors");
    let last = idl.errors.last().expect("errors");
    assert_eq!(
        (first.name.as_str(), first.code),
        ("ZeroAmount", error_code(VigilError::ZeroAmount))
    );
    assert_eq!(
        (last.name.as_str(), last.code),
        (
            "TraderIndexNotWritable",
            error_code(VigilError::TraderIndexNotWritable)
        )
    );
    for (i, error) in idl.errors.iter().enumerate() {
        assert_eq!(error.code, 6000 + i as u32, "{}: code", error.name);
    }
    for (name, code) in [
        ("NotPoolAdmin", error_code(VigilError::NotPoolAdmin)),
        (
            "NotUpgradeAuthority",
            error_code(VigilError::NotUpgradeAuthority),
        ),
        (
            "ProgramDataMismatch",
            error_code(VigilError::ProgramDataMismatch),
        ),
        (
            "GlobalTraderIndexMissing",
            error_code(VigilError::GlobalTraderIndexMissing),
        ),
    ] {
        let error = idl
            .errors
            .iter()
            .find(|error| error.name == name)
            .unwrap_or_else(|| panic!("{name} missing from the IDL errors"));
        assert_eq!(error.code, code, "{name}");
    }

    // Events and accounts.
    let mut events: Vec<&str> = idl.events.iter().map(|e| e.name.as_str()).collect();
    events.sort_unstable();
    assert_eq!(
        events,
        [
            "DelegateRevoked",
            "HedgeOrderPlaced",
            "MarginAccountOpened",
            "MovedFromHedge",
            "MovedToHedge",
            "PhoenixLinked",
            "PoolInitialized",
            "TradeDefunded",
            "TradeFunded",
        ]
    );
    let mut accounts: Vec<&str> = idl.accounts.iter().map(|a| a.name.as_str()).collect();
    accounts.sort_unstable();
    assert_eq!(accounts, ["MarginAccount", "Pool"]);
    println!(
        "IDL | {} instructions | {} errors | {} events | {} account types | {} bytes of JSON",
        idl.instructions.len(),
        idl.errors.len(),
        idl.events.len(),
        idl.accounts.len(),
        json.len()
    );
}
