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
use vigil_tests::client::{self, error_code};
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
    let mint = solana_pubkey::Pubkey::new_from_array([9; 32]);
    let list_params = vigil::ListAssetParams {
        class: vigil::state::AssetClass::Stock,
        issuer_id: 0,
        valuation: vigil::state::ValuationKind::PhoenixIndex {
            perp_asset_index: 0,
        },
        perp: vigil::state::PerpLink {
            perp_asset_index: 0,
            orderbook: mint,
            spline_collection: mint,
        },
        cap_raw: 0,
    };
    let calendar = client::CalendarArgs {
        first_day: 0,
        last_day: 1,
        closures: Vec::new(),
        early_closes: Vec::new(),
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
        // Collateral side (2026-12-02).
        (
            "set_pool_switches",
            vigil::instruction::SetPoolSwitches::DISCRIMINATOR,
            client::set_pool_switches(&world, &admin, true, false, false),
            0,
        ),
        (
            "allow_owner",
            vigil::instruction::AllowOwner::DISCRIMINATOR,
            client::allow_owner(&world, &admin, &user),
            0,
        ),
        (
            "revoke_owner",
            vigil::instruction::RevokeOwner::DISCRIMINATOR,
            client::revoke_owner(&world, &admin, &user),
            0,
        ),
        (
            "list_asset",
            vigil::instruction::ListAsset::DISCRIMINATOR,
            client::list_asset(&world, &admin, &mint, list_params),
            0,
        ),
        (
            "set_asset_config",
            vigil::instruction::SetAssetConfig::DISCRIMINATOR,
            client::set_asset_config(&world, &admin, &mint, vigil::AssetStatus::default(), 1),
            0,
        ),
        (
            "set_weight_table",
            vigil::instruction::SetWeightTable::DISCRIMINATOR,
            client::set_weight_table(
                &world,
                &admin,
                &mint,
                vigil::WeightTable::default(),
                1,
                [0; 32],
                vigil::HedgeParams::default(),
            ),
            0,
        ),
        (
            "set_event_windows",
            vigil::instruction::SetEventWindows::DISCRIMINATOR,
            client::set_event_windows(&world, &admin, &mint, Vec::new()),
            0,
        ),
        (
            "set_corporate_action_window",
            vigil::instruction::SetCorporateActionWindow::DISCRIMINATOR,
            client::set_corporate_action_window(
                &world,
                &admin,
                &mint,
                vigil::TimeWindow::default(),
            ),
            0,
        ),
        (
            "prune_event_windows",
            vigil::instruction::PruneEventWindows::DISCRIMINATOR,
            client::prune_event_windows(&world, &mint),
            0,
        ),
        (
            "init_calendar",
            vigil::instruction::InitCalendar::DISCRIMINATOR,
            client::init_calendar(&world, &admin, &calendar),
            0,
        ),
        (
            "replace_calendar",
            vigil::instruction::ReplaceCalendar::DISCRIMINATOR,
            client::replace_calendar(&world, &admin, &calendar),
            0,
        ),
        (
            "append_calendar",
            vigil::instruction::AppendCalendar::DISCRIMINATOR,
            client::append_calendar(&world, &admin, 1, Vec::new(), Vec::new()),
            0,
        ),
        (
            "deposit_collateral",
            vigil::instruction::DepositCollateral::DISCRIMINATOR,
            client::deposit_collateral(&world, &user, &mint, &mint, &mint, 1),
            0,
        ),
        (
            "withdraw_collateral",
            vigil::instruction::WithdrawCollateral::DISCRIMINATOR,
            client::withdraw_collateral_with_health(&world, &user, &mint, &mint, &mint, 1, &[mint]),
            4,
        ),
        (
            "migrate_margin_account",
            vigil::instruction::MigrateMarginAccount::DISCRIMINATOR,
            client::migrate_margin_account(&world, &admin, &user),
            0,
        ),
        (
            "set_valuation_guards",
            vigil::instruction::SetValuationGuards::DISCRIMINATOR,
            client::set_valuation_guards(&world, &admin, &mint, 100, 50, 100),
            0,
        ),
        (
            "refresh_asset",
            vigil::instruction::RefreshAsset::DISCRIMINATOR,
            client::refresh_asset(&world, &mint),
            0,
        ),
        (
            "view_collateral",
            vigil::instruction::ViewCollateral::DISCRIMINATOR,
            client::view_collateral(&world, &user, &[mint]),
            2,
        ),
        // Lender pool (P01).
        (
            "lend",
            vigil::instruction::Lend::DISCRIMINATOR,
            client::lend(&world, &user, &mint, 1),
            0,
        ),
        (
            "redeem",
            vigil::instruction::Redeem::DISCRIMINATOR,
            client::redeem(&world, &user, &mint, 1),
            0,
        ),
        (
            "accrue",
            vigil::instruction::Accrue::DISCRIMINATOR,
            client::accrue(&world, &user),
            0,
        ),
        (
            "propose_admin",
            vigil::instruction::ProposeAdmin::DISCRIMINATOR,
            client::propose_admin(&world, &admin, &user),
            0,
        ),
        (
            "accept_admin",
            vigil::instruction::AcceptAdmin::DISCRIMINATOR,
            client::accept_admin(&world, &user),
            0,
        ),
        (
            "set_lending_params",
            vigil::instruction::SetLendingParams::DISCRIMINATOR,
            client::set_lending_params(&world, &admin, vigil::LendingParams::launch()),
            0,
        ),
        // Health and borrowing (P07, P08). Remaining: one (asset, mint) pair
        // per position, then the GTI and ATB lists.
        (
            "borrow",
            vigil::instruction::Borrow::DISCRIMINATOR,
            client::borrow(&world, &user, &[mint], 1),
            4,
        ),
        (
            "repay",
            vigil::instruction::Repay::DISCRIMINATOR,
            client::repay(&world, &user, &mint, 1, vigil::RepaySource::TradeAccount),
            2,
        ),
        (
            "withdraw_from_trade",
            vigil::instruction::WithdrawFromTrade::DISCRIMINATOR,
            client::withdraw_from_trade(&world, &user, &mint, &[mint], 1),
            4,
        ),
        (
            "view_health",
            vigil::instruction::ViewHealth::DISCRIMINATOR,
            client::view_health(&world, &user, &[mint], Some(3)),
            4,
        ),
        // Hedging (P10, P12). Remaining as `borrow`.
        (
            "rebalance_hedge",
            vigil::instruction::RebalanceHedge::DISCRIMINATOR,
            client::rebalance_hedge_with(
                &world,
                &admin,
                &mint,
                &user,
                &mint,
                &vigil::state::PerpLink {
                    perp_asset_index: 0,
                    orderbook: mint,
                    spline_collection: mint,
                },
                &[mint],
            ),
            4,
        ),
        (
            "set_hedge_floor",
            vigil::instruction::SetHedgeFloor::DISCRIMINATOR,
            client::set_hedge_floor(&world, &user, &mint, 1),
            0,
        ),
        // Recovery (P09, P11), replacing `revoke_delegate`. Remaining as
        // `borrow`; `sweep` with its two optional market accounts given.
        (
            "sweep",
            vigil::instruction::Sweep::DISCRIMINATOR,
            client::sweep(
                &world,
                &admin,
                &user,
                &[mint],
                Some((
                    0,
                    vigil_tests::harness::MarketKeys {
                        orderbook: mint,
                        spline_collection: mint,
                    },
                )),
            ),
            4,
        ),
        (
            "restore_delegate",
            vigil::instruction::RestoreDelegate::DISCRIMINATOR,
            client::restore_delegate(&world, &user, &[mint]),
            4,
        ),
        // Atomic unwind (2026-12-03): begin_unwind takes withdraw_collateral's
        // accounts and the instructions sysvar as remaining account 0.
        (
            "begin_unwind",
            vigil::instruction::BeginUnwind::DISCRIMINATOR,
            client::begin_unwind(&world, &user, &mint, &mint, &mint, 1),
            1,
        ),
        (
            "end_unwind",
            vigil::instruction::EndUnwind::DISCRIMINATOR,
            client::end_unwind(&world, &user, &[mint]),
            4,
        ),
        // Hedge cash (2026-12-03): rebalance_hedge's accounts, the owner as
        // caller, the two lists only.
        (
            "withdraw_from_hedge",
            vigil::instruction::WithdrawFromHedge::DISCRIMINATOR,
            vigil_ix::withdraw_from_hedge(
                &world.network(),
                &user,
                &mint,
                &mint,
                &vigil::state::PerpLink {
                    perp_asset_index: 0,
                    orderbook: mint,
                    spline_collection: mint,
                },
            ),
            2,
        ),
        (
            "liquidate",
            vigil::instruction::Liquidate::DISCRIMINATOR,
            client::liquidate(
                &world,
                &admin,
                &mint,
                &mint,
                &user,
                &mint,
                &mint,
                &[mint],
                1,
            ),
            4,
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
        ("NotMarginOwner", error_code(VigilError::NotMarginOwner))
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
        (
            "TraderIndexNotWritable",
            error_code(VigilError::TraderIndexNotWritable),
        ),
        ("AssetNotListed", error_code(VigilError::AssetNotListed)),
        (
            "CalendarNotCovered",
            error_code(VigilError::CalendarNotCovered),
        ),
        (
            "InvalidMultiplier",
            error_code(VigilError::InvalidMultiplier),
        ),
        (
            "PerpAssetMapInvalid",
            error_code(VigilError::PerpAssetMapInvalid),
        ),
        (
            "InvalidValuationGuard",
            error_code(VigilError::InvalidValuationGuard),
        ),
        ("InvalidRateCurve", error_code(VigilError::InvalidRateCurve)),
        (
            "InsufficientPoolCash",
            error_code(VigilError::InsufficientPoolCash),
        ),
        ("NotPendingAdmin", error_code(VigilError::NotPendingAdmin)),
        (
            "UtilisationCeilingExceeded",
            error_code(VigilError::UtilisationCeilingExceeded),
        ),
        (
            "InitialHealthViolated",
            error_code(VigilError::InitialHealthViolated),
        ),
        (
            "HedgeEquityUnavailable",
            error_code(VigilError::HedgeEquityUnavailable),
        ),
        ("NoDebt", error_code(VigilError::NoDebt)),
        (
            "NothingToRebalance",
            error_code(VigilError::NothingToRebalance),
        ),
        (
            "HedgePriceUnreliable",
            error_code(VigilError::HedgePriceUnreliable),
        ),
        (
            "InvalidHedgeFloor",
            error_code(VigilError::InvalidHedgeFloor),
        ),
        (
            "InvalidSweepSlippage",
            error_code(VigilError::InvalidSweepSlippage),
        ),
        ("SweepNotAllowed", error_code(VigilError::SweepNotAllowed)),
        (
            "AccountInRecovery",
            error_code(VigilError::AccountInRecovery),
        ),
        (
            "LiquidationAboveCap",
            error_code(VigilError::LiquidationAboveCap),
        ),
        (
            "LiquidationLowersHealth",
            error_code(VigilError::LiquidationLowersHealth),
        ),
        (
            "UnwindNotTopLevel",
            error_code(VigilError::UnwindNotTopLevel),
        ),
        ("UnwindEndMissing", error_code(VigilError::UnwindEndMissing)),
        ("UnwindWithSweep", error_code(VigilError::UnwindWithSweep)),
        (
            "WriteOffNotTopLevel",
            error_code(VigilError::WriteOffNotTopLevel),
        ),
        (
            "HedgeAccountNotFlat",
            error_code(VigilError::HedgeAccountNotFlat),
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
            "AdminProposed",
            "AdminTransferred",
            "AssetConfigSet",
            "AssetListed",
            "Borrowed",
            "CalendarUpdated",
            "CollateralDeposited",
            "CollateralWithdrawn",
            "CorporateActionWindowSet",
            "DebtWrittenOff",
            "DelegateRestored",
            "EventWindowsPruned",
            "EventWindowsSet",
            "HedgeCashWithdrawn",
            "HedgeFloorSet",
            "HedgeRebalanced",
            "LendingParamsSet",
            "Lent",
            "Liquidated",
            "MarginAccountMigrated",
            "MarginAccountOpened",
            "MultiplierRefreshed",
            "OwnerAllowed",
            "OwnerRevoked",
            "PhoenixLinked",
            "PoolAccrued",
            "PoolInitialized",
            "PoolSwitchesSet",
            "Redeemed",
            "Repaid",
            "RiskParamsUpdated",
            "SweepProgress",
            "ValuationGuardsSet",
            "WeightTableSet",
            "WithdrawnFromTrade",
        ]
    );
    let mut accounts: Vec<&str> = idl.accounts.iter().map(|a| a.name.as_str()).collect();
    accounts.sort_unstable();
    // `LenderPosition` is not listed: no account context takes it as
    // `Account<LenderPosition>` (`lend` creates it by hand, to save the
    // 5,752 bytes `init_if_needed` costs). Its layout and discriminator are
    // in docs/contracts/program-interface.md and pinned by tests/pool.rs.
    assert_eq!(
        accounts,
        ["Allowed", "Asset", "Calendar", "MarginAccount", "Pool"]
    );
    println!(
        "IDL | {} instructions | {} errors | {} events | {} account types | {} bytes of JSON",
        idl.instructions.len(),
        idl.errors.len(),
        idl.events.len(),
        idl.accounts.len(),
        json.len()
    );
}
