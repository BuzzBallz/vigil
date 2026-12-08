//! The decisions taken after the first local run (`tests/g0_local.rs`, 2 Dec;
//! `docs/g0-predeploy.md`), tested on
//! LiteSVM against the mainnet Phoenix binaries:
//!
//! - `init_pool` is reserved to the program's upgrade authority, read from
//!   the ProgramData account of a program loaded by the upgradeable loader;
//! - hedge margin comes back to the pool by the hedge account's own Phoenix
//!   withdrawal (`rebalance_hedge`, since the hedging slice; the admin-only
//!   `move_from_hedge` it replaces went through the trading account),
//!   repaying debt on the way, and no wallet can move it;
//! - Phoenix's global trader index (GTI) and active trader buffer (ATB) lists
//!   are taken as remaining accounts, validated, and passed through in order,
//!   including with overflow arenas registered after their headers.
//!
//! Every rejection sits next to a positive control on the same state.

use litesvm::types::FailedTransactionMetadata;
use phoenix_cpi::PHOENIX_PROGRAM_ID;
use solana_account::Account;
use solana_instruction::error::InstructionError;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use vigil::error::VigilError;
use vigil::state::Pool;
use vigil::RepaySource;
use vigil_tests::client::{self, error_code, MarginKeys, PoolKeys};
use vigil_tests::desk::{self, Desk, T0};
use vigil_tests::harness::{
    assert_custom_error, assert_instruction_error, instruction_error, program_compute_units,
    program_data_address, TraderIndexKeys, World, BPF_LOADER_UPGRADEABLE_ID,
};

const ADMIN: &str = desk::SEEDS.admin;
const USER: &str = desk::SEEDS.user;
const OUTSIDER: &str = "vigil-outsider";
const REGISTRAR: &str = desk::SEEDS.registrar;

const USDC: u64 = 1_000_000;
const POOL_DEPOSIT: u64 = 10_000 * USDC;
const FUND_AMOUNT: u64 = 5_000 * USDC;
/// The carry floor that makes `rebalance_hedge` open a short: 10% of the
/// $15,000 of TSLAx, 1,000 lots of the SOL perp.
const FLOOR_BPS: u16 = 1_000;

/// Every Vigil instruction that hands Phoenix's GTI and ATB lists to Phoenix
/// (or Hawkeye). `link_phoenix` and `revoke_delegate` CPI into
/// `DelegateTrader`, which takes neither list; `withdraw_collateral` and
/// `view_health` read them only for Hawkeye's view, read-only (`tests/health.rs`).
/// Since the hedging slice `rebalance_hedge` replaces `move_to_hedge`,
/// `hedge_order` and `move_from_hedge`: it opens the hedge (direct deposit
/// and order) and releases it (order and margin return).
const PHOENIX_INSTRUCTIONS: [&str; 5] = [
    "borrow",
    "rebalance_hedge",
    "withdraw_from_trade",
    "repay",
    "rebalance_hedge (release)",
];

/// Require a failure inside instruction 0 that Phoenix (or its view
/// program, Hawkeye) raised, not Vigil.
fn assert_refused_by_phoenix(label: &str, failed: &FailedTransactionMetadata) {
    assert!(
        matches!(instruction_error(failed), Some((0, _))),
        "{label}: expected a failure in instruction 0, got {:?}",
        failed.err
    );
    assert!(
        vigil_tests::harness::logs_contain(
            &failed.meta.logs,
            &format!("Program {PHOENIX_PROGRAM_ID} failed")
        ) || vigil_tests::harness::logs_contain(
            &failed.meta.logs,
            &format!("Program {} failed", phoenix_cpi::HAWKEYE_PROGRAM_ID)
        ),
        "{label}: the failure should come from Phoenix\n{}",
        failed.meta.logs.join("\n")
    );
    assert!(
        !vigil_tests::harness::logs_contain(&failed.meta.logs, "AnchorError"),
        "{label}: Vigil should not have raised its own error\n{}",
        failed.meta.logs.join("\n")
    );
}

struct Actors {
    admin: Pubkey,
    user: Pubkey,
    #[allow(dead_code)]
    registrar: Pubkey,
    outsider: Pubkey,
}

fn actors(world: &mut World) -> Actors {
    Actors {
        admin: world.add_signer(ADMIN, 10_000_000_000),
        user: world.add_signer(USER, 10_000_000_000),
        registrar: world.add_signer(REGISTRAR, 10_000_000_000),
        outsider: world.add_signer(OUTSIDER, 10_000_000_000),
    }
}

/// Pool created by the upgrade authority with `POOL_DEPOSIT` lent, the
/// calendar loaded, the margin account opened with 100 TSLAx of collateral,
/// both Phoenix accounts registered and linked; Phoenix's deposit cooldown
/// at mainnet's 0 slots (the release returns margin in the slot after the
/// deposit, which the fixture's 150 slots would refuse; tests/hedge.rs runs
/// it on the fixture's value). Nothing borrowed; the owner's carry floor at
/// `FLOOR_BPS`.
struct Linked {
    world: World,
    actors: Actors,
    pool: PoolKeys,
    keys: MarginKeys,
    tsla: Pubkey,
    user_usdc: Pubkey,
    keeper: Pubkey,
    keeper_usdc: Pubkey,
}

impl Linked {
    fn new() -> Self {
        let mut d = Desk::new_at(T0, POOL_DEPOSIT);
        let tsla = d.list_tslax();
        d.deposit(&tsla, 100 * 100_000_000);
        d.set_deposit_cooldown(0);
        d.ok(
            "set_hedge_floor",
            d.floor_ix(&tsla.address, FLOOR_BPS),
            desk::SEEDS.user,
        );
        let Desk {
            mut world,
            admin,
            user,
            registrar,
            pool,
            keys,
            user_usdc,
            keeper,
            keeper_usdc,
            ..
        } = d;
        let outsider = world.add_signer(OUTSIDER, 10_000_000_000);
        Self {
            world,
            actors: Actors {
                admin,
                user,
                registrar,
                outsider,
            },
            pool,
            keys,
            tsla: tsla.address,
            user_usdc,
            keeper,
            keeper_usdc,
        }
    }

    fn collateral(&self, trader: &Pubkey) -> i64 {
        self.world.trader(trader).quote_lot_collateral
    }

    fn rebalance(&self) -> Instruction {
        client::rebalance_hedge(
            &self.world,
            &self.keeper,
            &self.keeper_usdc,
            &self.actors.user,
            &self.tsla,
            &[self.tsla],
        )
    }

    /// One of the Vigil instructions that hand the GTI and ATB to Phoenix,
    /// built from the world's current lists, with arguments that succeed when
    /// [`PHOENIX_INSTRUCTIONS`] are sent in order on a fresh `Linked` (see
    /// [`Linked::run_phoenix_round_trip`]).
    fn phoenix_instruction(&self, label: &str) -> Instruction {
        let user = self.actors.user;
        match label {
            // Half the ceiling's room, so that a little hedge debt taken
            // beforehand (see `every_phoenix_instruction_...`) leaves it free.
            "borrow" => client::borrow(&self.world, &user, &[self.tsla], FUND_AMOUNT / 2),
            "rebalance_hedge" | "rebalance_hedge (release)" => self.rebalance(),
            "withdraw_from_trade" => {
                client::withdraw_from_trade(&self.world, &user, &self.user_usdc, &[self.tsla], USDC)
            }
            "repay" => client::repay(
                &self.world,
                &user,
                &self.user_usdc,
                USDC,
                RepaySource::TradeAccount,
            ),
            other => panic!("unknown instruction {other}"),
        }
    }

    /// Who signs each of [`PHOENIX_INSTRUCTIONS`]: the keeper sends the
    /// rebalances (anyone may), the owner the rest.
    fn signer(label: &str) -> &'static str {
        if label.starts_with("rebalance_hedge") {
            desk::SEEDS.keeper
        } else {
            USER
        }
    }

    /// Send the five instructions in order, each alone (the owner lowers its
    /// floor to 0 before the release). Returns the compute units of each.
    fn run_phoenix_round_trip(&mut self) -> Vec<(&'static str, u64)> {
        let mut units = Vec::new();
        for label in PHOENIX_INSTRUCTIONS {
            if label == "rebalance_hedge (release)" {
                assert_eq!(self.world.open_positions(&self.keys.hedge_trader).len(), 1);
                let floor = client::set_hedge_floor(&self.world, &self.actors.user, &self.tsla, 0);
                self.world.send_ok("floor to 0", vec![floor], USER);
            }
            let instruction = self.phoenix_instruction(label);
            let meta = self
                .world
                .send_ok(label, vec![instruction], Self::signer(label));
            units.push((label, program_compute_units(&meta.logs, &vigil::ID)));
        }
        units
    }
}

// ---------------------------------------------------------------------------
// init_pool: the upgrade authority only
// ---------------------------------------------------------------------------

#[test]
fn init_pool_is_reserved_to_the_upgrade_authority() {
    // Loaded as mainnet loads it: the program account and its ProgramData
    // belong to the upgradeable loader; no authority yet (an immutable program).
    let mut world = World::with_vigil();
    let a = actors(&mut world);
    let pool = PoolKeys::derive(&world.usdc_mint);
    let program_account = world.account(&vigil::ID).expect("program account");
    assert_eq!(program_account.owner, BPF_LOADER_UPGRADEABLE_ID);
    assert!(program_account.executable);
    let program_data_key = program_data_address(&vigil::ID);
    let program_data = world.account(&program_data_key).expect("ProgramData");
    assert_eq!(program_data.owner, BPF_LOADER_UPGRADEABLE_ID);
    assert_eq!(world.vigil_upgrade_authority(), None);

    let expect_refused = |world: &mut World, label: &str, ix: Instruction, signer: &str, code| {
        let failed = world.send_err(label, vec![ix], signer);
        assert_custom_error(label, &failed, 0, code);
        assert!(
            world.account(&pool.pool).is_none(),
            "{label}: no pool may exist"
        );
    };

    // 1. An immutable program (upgrade authority None) refuses everyone.
    for (label, signer, key) in [
        ("immutable program, admin", ADMIN, a.admin),
        ("immutable program, outsider", OUTSIDER, a.outsider),
    ] {
        let ix = client::init_pool(&world, &key);
        expect_refused(
            &mut world,
            label,
            ix,
            signer,
            error_code(VigilError::NotUpgradeAuthority),
        );
    }

    world.set_vigil_upgrade_authority(Some(a.admin));

    // 2. Anyone but the upgrade authority is refused.
    for (label, signer, key) in [("outsider", OUTSIDER, a.outsider), ("user", USER, a.user)] {
        let ix = client::init_pool(&world, &key);
        expect_refused(
            &mut world,
            label,
            ix,
            signer,
            error_code(VigilError::NotUpgradeAuthority),
        );
    }

    // 3. A ProgramData account other than the one the program names.
    let position = |ix: &Instruction, key: &Pubkey| {
        ix.accounts
            .iter()
            .position(|meta| meta.pubkey == *key)
            .expect("account present in init_pool")
    };
    // 3a. A forged copy, owned by the loader, naming the outsider as authority.
    let mut forged = program_data.clone();
    forged.data[12] = 1;
    forged.data[13..45].copy_from_slice(a.outsider.as_ref());
    let forged_key = Pubkey::new_from_array([0x42; 32]);
    world.set_account(forged_key, forged.clone());
    // 3b. The same bytes owned by the system program at another address.
    let forged_by_system = Pubkey::new_from_array([0x43; 32]);
    world.set_account(
        forged_by_system,
        Account {
            owner: phoenix_cpi::SYSTEM_PROGRAM_ID,
            ..forged.clone()
        },
    );
    // 3c. A genuine ProgramData: Phoenix's, whose authority is set to the outsider here.
    let phoenix_program_data = program_data_address(&PHOENIX_PROGRAM_ID);
    let mut phoenix_data = world
        .account(&phoenix_program_data)
        .expect("Phoenix is loaded by the upgradeable loader too");
    phoenix_data.data[12] = 1;
    phoenix_data.data[13..45].copy_from_slice(a.outsider.as_ref());
    world.set_account(phoenix_program_data, phoenix_data);
    for (label, substitute) in [
        ("forged ProgramData owned by the loader", forged_key),
        (
            "forged ProgramData owned by the system program",
            forged_by_system,
        ),
        (
            "another program's genuine ProgramData",
            phoenix_program_data,
        ),
    ] {
        let mut ix = client::init_pool(&world, &a.outsider);
        let at = position(&ix, &program_data_key);
        ix.accounts[at].pubkey = substitute;
        expect_refused(
            &mut world,
            label,
            ix,
            OUTSIDER,
            error_code(VigilError::ProgramDataMismatch),
        );
    }
    // 3d. The same substitutions signed by the real authority are refused too:
    // the account must be the one the program names, whoever signs.
    let mut ix = client::init_pool(&world, &a.admin);
    let at = position(&ix, &program_data_key);
    ix.accounts[at].pubkey = forged_key;
    expect_refused(
        &mut world,
        "forged ProgramData, admin signing",
        ix,
        ADMIN,
        error_code(VigilError::ProgramDataMismatch),
    );

    // 4. Another program in the program slot, with its own ProgramData.
    let mut ix = client::init_pool(&world, &a.outsider);
    let at_program = position(&ix, &vigil::ID);
    let at_data = position(&ix, &program_data_key);
    ix.accounts[at_program].pubkey = PHOENIX_PROGRAM_ID;
    ix.accounts[at_data].pubkey = phoenix_program_data;
    expect_refused(
        &mut world,
        "Phoenix as the program",
        ix,
        OUTSIDER,
        error_code(VigilError::ProgramDataMismatch),
    );

    // Positive control: the upgrade authority creates the pool and becomes its admin.
    let meta = world.send_ok(
        "init_pool",
        vec![client::init_pool(&world, &a.admin)],
        ADMIN,
    );
    let state: Pool = client::read_account(&world, &pool.pool);
    assert_eq!(state.admin, a.admin);
    println!(
        "PREDEPLOY | init_pool by the upgrade authority | CU {}",
        program_compute_units(&meta.logs, &vigil::ID)
    );

    // Handing the authority over takes effect at once: the old authority is
    // refused on a second mint, the new one is accepted.
    let other_mint = Pubkey::new_from_array([0x44; 32]);
    let mut mint = world.account(&world.usdc_mint).expect("USDC mint");
    mint.data[4..36].copy_from_slice(Pubkey::new_from_array([0x45; 32]).as_ref());
    world.set_account(other_mint, mint);
    let for_mint = |world: &World, signer: &Pubkey| {
        let mut ix = client::init_pool(world, signer);
        let other = PoolKeys::derive(&other_mint);
        for meta in &mut ix.accounts {
            if meta.pubkey == world.usdc_mint {
                meta.pubkey = other_mint;
            } else if meta.pubkey == pool.pool {
                meta.pubkey = other.pool;
            } else if meta.pubkey == pool.usdc_vault {
                meta.pubkey = other.usdc_vault;
            } else if meta.pubkey == pool.phusd_transit {
                meta.pubkey = other.phusd_transit;
            }
        }
        (ix, other.pool)
    };
    world.set_vigil_upgrade_authority(Some(a.outsider));
    let (ix, other_pool) = for_mint(&world, &a.admin);
    let failed = world.send_err("former authority", vec![ix], ADMIN);
    assert_custom_error(
        "former authority",
        &failed,
        0,
        error_code(VigilError::NotUpgradeAuthority),
    );
    let (ix, _) = for_mint(&world, &a.outsider);
    world.send_ok("new authority", vec![ix], OUTSIDER);
    let state: Pool = client::read_account(&world, &other_pool);
    assert_eq!(state.admin, a.outsider);
}

// ---------------------------------------------------------------------------
// Hedge margin back to the pool (`rebalance_hedge` replaces `move_from_hedge`)
// ---------------------------------------------------------------------------

/// Migrated from `move_from_hedge_returns_hedge_collateral_and_only_the_admin_can_send_it`:
/// the hedge margin comes back by the hedge account's own withdrawal and
/// repays debt; no wallet can move it out of the hedge account; nothing is
/// returned beyond the debt.
#[test]
fn hedge_margin_returns_to_the_pool_and_no_wallet_can_move_it() {
    let mut s = Linked::new();
    let (user, outsider) = (s.actors.user, s.actors.outsider);
    let keys = s.keys;
    let debt = |s: &Linked| -> u64 {
        let pool: Pool = client::read_account(&s.world, &s.pool.pool);
        let margin: vigil::state::MarginAccount =
            client::read_account(&s.world, &keys.margin_account);
        u64::try_from(pool.ledger.debt_of(margin.debt_shares).unwrap()).unwrap()
    };

    // Before anything is hedged or funded, with the floor at 0: nothing to do.
    let floor0 = client::set_hedge_floor(&s.world, &user, &s.tsla, 0);
    s.world.send_ok("floor 0", vec![floor0], USER);
    let failed = s.world.send_err(
        "rebalance an empty hedge",
        vec![s.rebalance()],
        desk::SEEDS.keeper,
    );
    assert_custom_error(
        "empty hedge",
        &failed,
        0,
        error_code(VigilError::NothingToRebalance),
    );

    s.world.send_ok(
        "borrow",
        vec![client::borrow(&s.world, &user, &[s.tsla], FUND_AMOUNT)],
        USER,
    );
    let floor = client::set_hedge_floor(&s.world, &user, &s.tsla, FLOOR_BPS);
    s.world.send_ok("floor 10%", vec![floor], USER);
    s.world
        .send_ok("open the hedge", vec![s.rebalance()], desk::SEEDS.keeper);
    let margin = u64::try_from(s.collateral(&keys.hedge_trader)).expect("positive");
    assert!(margin > 0);
    assert_eq!(s.collateral(&keys.trade_trader), FUND_AMOUNT as i64);
    let debt_open = debt(&s);
    assert!(debt_open > FUND_AMOUNT);

    // No wallet can pull hedge collateral by sending Phoenix's instructions.
    let direct_transfer = phoenix_cpi::ix::transfer_collateral(
        &user,
        &keys.hedge_trader,
        &keys.trade_trader,
        &s.world.perp_asset_map,
        s.world.trader_index.index(),
        None,
        USDC,
    );
    let hedge_phusd = client::hedge_phusd_address(&keys.margin_account);
    let direct_withdraw = phoenix_cpi::ix::withdraw_funds(
        &outsider,
        &keys.hedge_trader,
        &s.world.perp_asset_map,
        &s.world.phusd_global_vault,
        &hedge_phusd,
        s.world.trader_index.index(),
        &s.world.withdraw_queue,
        USDC,
    );
    for (label, ix, signer) in [
        (
            "owner transfers out of the hedge account",
            direct_transfer,
            USER,
        ),
        (
            "outsider withdraws from the hedge account",
            direct_withdraw,
            OUTSIDER,
        ),
    ] {
        let failed = s.world.send_err(label, vec![ix], signer);
        assert_instruction_error(label, &failed, 0, InstructionError::IncorrectAuthority);
    }
    // The trade account in the hedge slot: refused on Vigil's side.
    let mut swapped = s.rebalance();
    let hedge_at = swapped
        .accounts
        .iter()
        .position(|m| m.pubkey == keys.hedge_trader)
        .expect("hedge account present");
    swapped.accounts[hedge_at].pubkey = keys.trade_trader;
    let failed = s.world.send_err(
        "trade account as hedge account",
        vec![swapped],
        desk::SEEDS.keeper,
    );
    assert_custom_error(
        "swapped",
        &failed,
        0,
        error_code(VigilError::MarginAccountMismatch),
    );

    // Positive control: the owner lowers the floor, a keeper releases the
    // hedge, the margin goes back to the pool and repays that much.
    let floor0 = client::set_hedge_floor(&s.world, &user, &s.tsla, 0);
    s.world.send_ok("floor 0", vec![floor0], USER);
    let vault = s.world.token_amount(&s.pool.usdc_vault);
    s.world
        .send_ok("release", vec![s.rebalance()], desk::SEEDS.keeper);
    let returned = s.world.token_amount(&s.pool.usdc_vault) - vault;
    assert!(returned > 0 && returned <= margin);
    assert_eq!(debt(&s), debt_open - returned);
    assert!(s.world.open_positions(&keys.hedge_trader).is_empty());
    assert_eq!(
        s.collateral(&keys.trade_trader),
        FUND_AMOUNT as i64,
        "the trading account is not touched"
    );
    assert_eq!(
        s.world.token_amount(&hedge_phusd),
        0,
        "the PhUSD account is a transit"
    );
}

/// Migrated from `move_from_hedge_before_the_link_is_refused`.
#[test]
fn rebalance_hedge_before_the_link_is_refused() {
    let mut d = Desk::build(T0, POOL_DEPOSIT, false);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * 100_000_000);
    assert!(!d.margin_state().linked);
    // The recorded hedge account is still the default key.
    let ix = d.rebalance_ix(&tsla.address);
    let failed = d
        .world
        .send_err("rebalance_hedge before link", vec![ix], desk::SEEDS.keeper);
    assert_custom_error(
        "before link",
        &failed,
        0,
        error_code(VigilError::MarginAccountMismatch),
    );
}

// ---------------------------------------------------------------------------
// GTI and ATB as remaining accounts
// ---------------------------------------------------------------------------

/// Replace the remaining accounts (everything after the fixed accounts) of a Vigil instruction.
fn with_remaining(mut ix: Instruction, fixed: usize, remaining: Vec<AccountMeta>) -> Instruction {
    ix.accounts.truncate(fixed);
    ix.accounts.extend(remaining);
    ix
}

#[test]
fn every_phoenix_instruction_validates_its_trader_index_accounts() {
    let mut s = Linked::new();
    let headers = TraderIndexKeys::headers_only();
    assert_eq!(s.world.trader_index, headers);
    let gti = phoenix_cpi::GLOBAL_TRADER_INDEX_HEADER;
    let atb = phoenix_cpi::ACTIVE_TRADER_BUFFER_HEADER;
    let w = |key: Pubkey| AccountMeta::new(key, false);

    let cases: Vec<(&str, Vec<AccountMeta>, u32)> = vec![
        (
            "no remaining accounts",
            vec![],
            error_code(VigilError::GlobalTraderIndexMissing),
        ),
        (
            "ATB before GTI",
            vec![w(atb), w(gti)],
            error_code(VigilError::GlobalTraderIndexMissing),
        ),
        (
            "an arena before the GTI header",
            vec![w(s.world.perp_asset_map), w(gti), w(atb)],
            error_code(VigilError::GlobalTraderIndexMissing),
        ),
        (
            "GTI only",
            vec![w(gti)],
            error_code(VigilError::ActiveTraderBufferMissing),
        ),
        (
            "ATB read-only",
            vec![w(gti), AccountMeta::new_readonly(atb, false)],
            error_code(VigilError::TraderIndexNotWritable),
        ),
        (
            "GTI read-only",
            vec![AccountMeta::new_readonly(gti, false), w(atb)],
            error_code(VigilError::TraderIndexNotWritable),
        ),
        (
            "an account not owned by Phoenix in the ATB list",
            vec![w(gti), w(atb), w(s.world.usdc_mint)],
            error_code(VigilError::TraderIndexNotOwnedByPhoenix),
        ),
        (
            "an account not owned by Phoenix in the GTI list",
            vec![w(gti), w(s.world.usdc_mint), w(atb)],
            error_code(VigilError::TraderIndexNotOwnedByPhoenix),
        ),
    ];

    // `repay` refuses an account that owes nothing before it reaches Phoenix:
    // a little debt makes its Phoenix-side case reach Phoenix.
    let user = s.actors.user;
    let owe = client::borrow(&s.world, &user, &[s.tsla], USDC);
    s.world.send_ok("borrow (some debt)", vec![owe], USER);
    for name in PHOENIX_INSTRUCTIONS {
        let template = s.phoenix_instruction(name);
        let fixed = template.accounts.len() - 2;
        assert_eq!(
            template.accounts[fixed..],
            headers.remaining_metas()[..],
            "{name}: the client appends GTI then ATB"
        );
        for (label, remaining, code) in &cases {
            let ix = with_remaining(template.clone(), fixed, remaining.clone());
            let label = format!("{name}: {label}");
            let failed = s.world.send_err(&label, vec![ix], Linked::signer(name));
            assert_custom_error(&label, &failed, 0, *code);
        }
        // Phoenix-owned but not an arena its header registers: Vigil passes it
        // through in order and Phoenix refuses it (not a Vigil error code).
        let ix = with_remaining(
            template.clone(),
            fixed,
            vec![w(gti), w(s.world.perp_asset_map), w(atb)],
        );
        let label = format!("{name}: a Phoenix account that is not a GTI arena");
        let failed = s.world.send_err(&label, vec![ix], Linked::signer(name));
        assert_refused_by_phoenix(&label, &failed);
    }

    // Positive control: the same five instructions with the right lists.
    let units = s.run_phoenix_round_trip();
    assert_eq!(units.len(), 5);
    for (label, cu) in &units {
        println!("PREDEPLOY | arenas | headers only (mainnet today) | {label} | CU {cu}");
    }
    assert!(s.world.open_positions(&s.keys.hedge_trader).is_empty());
}

#[test]
fn overflow_arenas_are_passed_through_to_phoenix() {
    let mut s = Linked::new();
    let fund_headers_only = s.phoenix_instruction("borrow");

    // One empty overflow arena registered after each header.
    s.world.add_empty_overflow_arenas(1);
    assert_eq!(s.world.trader_index.global_trader_index.len(), 2);
    assert_eq!(s.world.trader_index.active_trader_buffer.len(), 2);

    // Negative control: with the arenas registered, the headers alone are
    // refused by Phoenix. Vigil's own check accepts them (it cannot know the
    // count), so the error must come from Phoenix.
    let label = "borrow with the headers only, arenas registered";
    let failed = s.world.send_err(label, vec![fund_headers_only], USER);
    assert_refused_by_phoenix(label, &failed);
    println!(
        "PREDEPLOY | arenas | headers only with 1 arena registered | refused by Phoenix: {:?}",
        failed.err
    );

    // Positive: the five instructions with the arenas.
    let units = s.run_phoenix_round_trip();
    for (label, cu) in &units {
        println!("PREDEPLOY | arenas | 1 overflow arena per list | {label} | CU {cu}");
    }
    assert!(s.world.open_positions(&s.keys.hedge_trader).is_empty());
}

#[test]
fn two_overflow_arenas_per_list_are_passed_through_in_order() {
    let mut s = Linked::new();
    s.world.add_empty_overflow_arenas(2);
    assert_eq!(s.world.trader_index.global_trader_index.len(), 3);
    assert_eq!(s.world.trader_index.active_trader_buffer.len(), 3);

    // Negative control: arenas 1 and 2 swapped inside the GTI list. Vigil
    // preserves the order it is given, so Phoenix sees them out of order.
    let mut reordered = s.world.trader_index.clone();
    reordered.global_trader_index.swap(1, 2);
    let template = client::borrow(&s.world, &s.actors.user, &[s.tsla], FUND_AMOUNT);
    let fixed = template.accounts.len() - 6;
    let ix = with_remaining(template.clone(), fixed, reordered.remaining_metas());
    let label = "borrow with GTI arenas out of order";
    let failed = s.world.send_err(label, vec![ix], USER);
    assert_refused_by_phoenix(label, &failed);
    // Missing the last arena.
    let mut short = s.world.trader_index.clone();
    short.active_trader_buffer.pop();
    let ix = with_remaining(template, fixed, short.remaining_metas());
    let label = "borrow with an ATB arena missing";
    let failed = s.world.send_err(label, vec![ix], USER);
    assert_refused_by_phoenix(label, &failed);
    assert_eq!(s.collateral(&s.keys.trade_trader), 0);

    // Positive control.
    let units = s.run_phoenix_round_trip();
    for (label, cu) in &units {
        println!("PREDEPLOY | arenas | 2 overflow arenas per list | {label} | CU {cu}");
    }
    assert!(s.world.open_positions(&s.keys.hedge_trader).is_empty());
}
