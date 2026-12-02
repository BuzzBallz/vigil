//! The decisions taken after gate G0 local (spec 8.1, 2 Dec), tested on
//! LiteSVM against the mainnet Phoenix binaries:
//!
//! - `init_pool` is reserved to the program's upgrade authority, read from
//!   the ProgramData account of a program loaded by the upgradeable loader;
//! - `move_from_hedge` brings hedge collateral back through the trading
//!   account (since the health slice, repaying debt on the way), admin-only
//!   like the other hedge scaffolding;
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
use vigil::{OrderSide, RepaySource};
use vigil_tests::client::{self, error_code, HedgeOrderArgs, MarginKeys, PoolKeys};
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
const HEDGE_AMOUNT: u64 = 1_000 * USDC;
const HEDGE_LOTS: u64 = 50;
/// Phoenix `MarginInsufficientCollateral`.
const PHOENIX_INSUFFICIENT_COLLATERAL: u32 = 20_484;

/// Every Vigil instruction that hands Phoenix's GTI and ATB lists to Phoenix
/// (or Hawkeye). `link_phoenix` and `revoke_delegate` CPI into
/// `DelegateTrader`, which takes neither list; `withdraw_collateral` and
/// `view_health` read them only for Hawkeye's view, read-only (`tests/health.rs`).
const PHOENIX_INSTRUCTIONS: [&str; 6] = [
    "borrow",
    "move_to_hedge",
    "hedge_order",
    "move_from_hedge",
    "withdraw_from_trade",
    "repay",
];

/// Require a failure inside instruction 0 that Phoenix raised, not Vigil.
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
/// at mainnet's 0 slots (`move_to_hedge` deposits and transfers in one
/// instruction, which the fixture's 150 slots would always refuse). Nothing
/// borrowed.
struct Linked {
    world: World,
    actors: Actors,
    pool: PoolKeys,
    keys: MarginKeys,
    tsla: Pubkey,
    user_usdc: Pubkey,
}

impl Linked {
    fn new() -> Self {
        let mut d = Desk::new_at(T0, POOL_DEPOSIT);
        let tsla = d.list_tslax();
        d.deposit(&tsla, 100 * 100_000_000);
        d.set_deposit_cooldown(0);
        let Desk {
            mut world,
            admin,
            user,
            registrar,
            pool,
            keys,
            user_usdc,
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
        }
    }

    fn collateral(&self, trader: &Pubkey) -> i64 {
        self.world.trader(trader).quote_lot_collateral
    }

    fn hedge_args(&self, side: OrderSide, limit_usd: f64, reduce_only: bool) -> HedgeOrderArgs {
        HedgeOrderArgs {
            side,
            base_lots: HEDGE_LOTS,
            limit_price_ticks: self.world.price_ticks("BTC", limit_usd),
            min_base_lots_to_fill: HEDGE_LOTS,
            reduce_only,
        }
    }

    /// One of the five Vigil instructions that hand the GTI and ATB to
    /// Phoenix, built from the world's current lists, with arguments that
    /// succeed when [`PHOENIX_INSTRUCTIONS`] are sent in order on a fresh
    /// `Linked` (see [`Linked::run_phoenix_round_trip`]).
    fn phoenix_instruction(&self, label: &str) -> Instruction {
        let (admin, user) = (self.actors.admin, self.actors.user);
        match label {
            // Half the ceiling's room, so that a little hedge debt taken
            // beforehand (see `every_phoenix_instruction_...`) leaves it free.
            "borrow" => client::borrow(&self.world, &user, &[self.tsla], FUND_AMOUNT / 2),
            "move_to_hedge" => client::move_to_hedge(&self.world, &admin, &user, HEDGE_AMOUNT),
            "hedge_order" => client::hedge_order(
                &self.world,
                &admin,
                &user,
                self.world.market("BTC"),
                self.hedge_args(OrderSide::Ask, 99_000.0, false),
            ),
            "move_from_hedge" => client::move_from_hedge(&self.world, &admin, &user, USDC),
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

    /// Who signs each of [`PHOENIX_INSTRUCTIONS`].
    fn signer(label: &str) -> &'static str {
        if matches!(label, "move_to_hedge" | "hedge_order" | "move_from_hedge") {
            ADMIN
        } else {
            USER
        }
    }

    /// Send the six instructions in order, each alone. Returns the compute
    /// units of each.
    fn run_phoenix_round_trip(&mut self) -> Vec<(&'static str, u64)> {
        let mut units = Vec::new();
        for label in PHOENIX_INSTRUCTIONS {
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
// move_from_hedge
// ---------------------------------------------------------------------------

#[test]
fn move_from_hedge_returns_hedge_collateral_and_only_the_admin_can_send_it() {
    let mut s = Linked::new();
    let (admin, user, outsider) = (s.actors.admin, s.actors.user, s.actors.outsider);
    let keys = s.keys;
    let debt = |s: &Linked| -> u64 {
        let pool: Pool = client::read_account(&s.world, &s.pool.pool);
        let margin: vigil::state::MarginAccount =
            client::read_account(&s.world, &keys.margin_account);
        u64::try_from(pool.ledger.debt_of(margin.debt_shares).unwrap()).unwrap()
    };

    // Before anything is funded: nothing to move, Phoenix refuses.
    let empty = client::move_from_hedge(&s.world, &admin, &user, 1);
    let failed = s
        .world
        .send_err("move from an empty hedge", vec![empty], ADMIN);
    assert_custom_error("empty hedge", &failed, 0, PHOENIX_INSUFFICIENT_COLLATERAL);

    s.world.send_ok(
        "borrow",
        vec![client::borrow(&s.world, &user, &[s.tsla], FUND_AMOUNT)],
        USER,
    );
    s.world.send_ok(
        "move_to_hedge",
        vec![client::move_to_hedge(&s.world, &admin, &user, HEDGE_AMOUNT)],
        ADMIN,
    );
    assert_eq!(s.collateral(&keys.hedge_trader), HEDGE_AMOUNT as i64);
    assert_eq!(s.collateral(&keys.trade_trader), FUND_AMOUNT as i64);
    assert_eq!(debt(&s), FUND_AMOUNT + HEDGE_AMOUNT);

    // A TransferCollateral is not a deposit for Phoenix's cooldown: the
    // destination's `last_deposit_slot` is left alone, and the hedge PDA can
    // send collateral back in the same slot it arrived. Through the trading
    // account it repays debt: the trading account ends where it started.
    assert_eq!(s.world.trader(&keys.hedge_trader).last_deposit_slot, 0);
    let vault = s.world.token_amount(&s.pool.usdc_vault);
    let immediate = client::move_from_hedge(&s.world, &admin, &user, USDC);
    s.world.send_ok(
        "move_from_hedge in the slot of the move_to_hedge",
        vec![immediate],
        ADMIN,
    );
    assert_eq!(
        s.collateral(&keys.hedge_trader),
        (HEDGE_AMOUNT - USDC) as i64
    );
    assert_eq!(s.collateral(&keys.trade_trader), FUND_AMOUNT as i64);
    assert_eq!(s.world.token_amount(&s.pool.usdc_vault), vault + USDC);
    assert_eq!(debt(&s), FUND_AMOUNT + HEDGE_AMOUNT - USDC);
    assert_eq!(s.world.trader(&keys.hedge_trader).last_deposit_slot, 0);
    let hedge_now = u64::try_from(s.collateral(&keys.hedge_trader)).expect("non-negative");

    // Not the admin: refused on Vigil's side, whoever signs.
    for (label, signer, key) in [
        ("owner as admin", USER, user),
        ("outsider as admin", OUTSIDER, outsider),
    ] {
        let ix = client::move_from_hedge(&s.world, &key, &user, USDC);
        let failed = s.world.send_err(label, vec![ix], signer);
        assert_custom_error(label, &failed, 0, error_code(VigilError::NotPoolAdmin));
    }
    // The owner cannot pull hedge collateral by sending Phoenix's instruction itself.
    let direct = phoenix_cpi::ix::transfer_collateral(
        &user,
        &keys.hedge_trader,
        &keys.trade_trader,
        &s.world.perp_asset_map,
        s.world.trader_index.index(),
        None,
        USDC,
    );
    let failed = s.world.send_err(
        "owner transfers out of the hedge account",
        vec![direct],
        USER,
    );
    assert_instruction_error("direct", &failed, 0, InstructionError::IncorrectAuthority);
    // Zero, and more than the hedge holds.
    let zero = client::move_from_hedge(&s.world, &admin, &user, 0);
    let failed = s.world.send_err("zero", vec![zero], ADMIN);
    assert_custom_error("zero", &failed, 0, error_code(VigilError::ZeroAmount));
    let too_much = client::move_from_hedge(&s.world, &admin, &user, hedge_now + 1);
    let failed = s
        .world
        .send_err("more than the hedge holds", vec![too_much], ADMIN);
    assert_custom_error("too much", &failed, 0, PHOENIX_INSUFFICIENT_COLLATERAL);
    // The trade account in the hedge slot (source and destination swapped).
    let mut swapped = client::move_from_hedge(&s.world, &admin, &user, USDC);
    let hedge_at = swapped
        .accounts
        .iter()
        .position(|m| m.pubkey == keys.hedge_trader)
        .expect("hedge account present");
    let trade_at = swapped
        .accounts
        .iter()
        .position(|m| m.pubkey == keys.trade_trader)
        .expect("trade account present");
    swapped.accounts.swap(hedge_at, trade_at);
    let failed = s
        .world
        .send_err("source and destination swapped", vec![swapped], ADMIN);
    assert_custom_error(
        "swapped",
        &failed,
        0,
        error_code(VigilError::MarginAccountMismatch),
    );
    assert_eq!(s.collateral(&keys.hedge_trader), hedge_now as i64);

    // Positive control: the admin moves everything back; it repays that much.
    let back = client::move_from_hedge(&s.world, &admin, &user, hedge_now);
    s.world.send_ok("move_from_hedge (all)", vec![back], ADMIN);
    assert_eq!(s.collateral(&keys.hedge_trader), 0);
    assert_eq!(
        s.collateral(&keys.trade_trader),
        FUND_AMOUNT as i64,
        "no fee on a transfer between two accounts, the rest went to the pool"
    );
    assert_eq!(debt(&s), FUND_AMOUNT);
    // And the borrowed cash leaves Phoenix through the trading account.
    s.world.send_ok(
        "repay (all, trading account)",
        vec![client::repay(
            &s.world,
            &user,
            &s.user_usdc,
            FUND_AMOUNT,
            RepaySource::TradeAccount,
        )],
        USER,
    );
    assert_eq!(s.collateral(&keys.trade_trader), 0);
    assert_eq!(debt(&s), 0);
    assert_eq!(s.world.token_amount(&s.pool.usdc_vault), POOL_DEPOSIT);

    // With no debt, move_from_hedge is a plain transfer: the cash stays in
    // the trading account (the owner's, never counted).
    s.world.send_ok(
        "move_to_hedge again",
        vec![client::move_to_hedge(&s.world, &admin, &user, HEDGE_AMOUNT)],
        ADMIN,
    );
    s.world.mint_usdc(s.user_usdc, HEDGE_AMOUNT);
    let repay = client::repay(
        &s.world,
        &user,
        &s.user_usdc,
        HEDGE_AMOUNT,
        RepaySource::Wallet,
    );
    s.world
        .send_ok("repay the hedge debt from the wallet", vec![repay], USER);
    assert_eq!(debt(&s), 0);
    let vault = s.world.token_amount(&s.pool.usdc_vault);
    s.world.send_ok(
        "move_from_hedge with no debt",
        vec![client::move_from_hedge(
            &s.world,
            &admin,
            &user,
            HEDGE_AMOUNT,
        )],
        ADMIN,
    );
    assert_eq!(s.collateral(&keys.trade_trader), HEDGE_AMOUNT as i64);
    assert_eq!(s.world.token_amount(&s.pool.usdc_vault), vault);
}

#[test]
fn move_from_hedge_before_the_link_is_refused() {
    let mut world = World::with_vigil();
    let a = actors(&mut world);
    world.set_vigil_upgrade_authority(Some(a.admin));
    world.send_ok(
        "init_pool",
        vec![client::init_pool(&world, &a.admin)],
        ADMIN,
    );
    world.send_ok(
        "allow_owner",
        vec![client::allow_owner(&world, &a.admin, &a.user)],
        ADMIN,
    );
    world.send_ok(
        "open_margin_account",
        vec![client::open_margin_account(&world, &a.user)],
        USER,
    );
    // The recorded trader addresses are still the default key.
    let ix = client::move_from_hedge(&world, &a.admin, &a.user, USDC);
    let failed = world.send_err("move_from_hedge before link", vec![ix], ADMIN);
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
    // a little hedge debt makes its Phoenix-side case reach Phoenix.
    let (admin, user) = (s.actors.admin, s.actors.user);
    let owe = client::move_to_hedge(&s.world, &admin, &user, USDC);
    s.world
        .send_ok("move_to_hedge (some debt)", vec![owe], ADMIN);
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

    // Positive control: the same six instructions with the right lists.
    let units = s.run_phoenix_round_trip();
    assert_eq!(units.len(), 6);
    for (label, cu) in &units {
        println!("PREDEPLOY | arenas | headers only (mainnet today) | {label} | CU {cu}");
    }
    assert_eq!(s.world.open_positions(&s.keys.hedge_trader).len(), 1);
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

    // Positive: the six instructions with the arenas.
    let units = s.run_phoenix_round_trip();
    for (label, cu) in &units {
        println!("PREDEPLOY | arenas | 1 overflow arena per list | {label} | CU {cu}");
    }
    assert_eq!(s.world.open_positions(&s.keys.hedge_trader).len(), 1);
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
    assert_eq!(s.world.open_positions(&s.keys.hedge_trader).len(), 1);
}
