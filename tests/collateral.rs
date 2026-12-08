//! The collateral side on LiteSVM: registry, calendar, escrow and allowlist,
//! with the real mainnet mint accounts (`tests/fixtures/mints`) under the
//! real token programs LiteSVM ships (SPL Token and Token-2022 11.0).
//!
//! Every refusal sits next to a positive control on the same state. Token
//! balances are forged into accounts the token program itself created.

use anchor_lang::{AccountDeserialize, AccountSerialize};
use solana_account::Account;
use solana_clock::Clock;
use solana_instruction::error::InstructionError;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use vigil::constants::{MARGIN_ACCOUNT_V1_LEN, MARGIN_LAYOUT_VERSION, MAX_COLLATERAL_POSITIONS};
use vigil::error::VigilError;
use vigil::state::{
    Allowed, Asset, AssetClass, AssetStatus, Calendar, HedgeParams, MarginAccount, PerpLink, Pool,
    TimeWindow, ValuationKind, WeightPair, WeightRow, WeightTable,
};
use vigil::ListAssetParams;
use vigil_tests::calendar_data::nyse_calendar;
use vigil_tests::client::{self, error_code, MarginKeys, PoolKeys};
use vigil_tests::harness::{assert_custom_error, instruction_error, program_compute_units, World};
use vigil_tests::mints::{load_mint, mint_extension_offset, MintFixture, TOKEN_2022_PROGRAM_ID};

const ADMIN: &str = "collateral-admin";
const USER: &str = "collateral-user";
const OTHER: &str = "collateral-other";

/// Anchor `AccountDidNotDeserialize`.
const ANCHOR_ACCOUNT_DID_NOT_DESERIALIZE: u32 = 3003;
/// Anchor `ConstraintSeeds`.
const ANCHOR_CONSTRAINT_SEEDS: u32 = 2006;

/// Token-2022 extension types touched by the negative cases.
const EXT_TRANSFER_HOOK: u16 = 14;
const EXT_PAUSABLE: u16 = 26;

const SPL_TOKEN: Pubkey = phoenix_cpi::SPL_TOKEN_PROGRAM_ID;

struct Actors {
    admin: Pubkey,
    user: Pubkey,
    other: Pubkey,
}

/// Pool created, the user allowlisted with a margin account, nothing listed.
struct Desk {
    world: World,
    a: Actors,
    pool: PoolKeys,
    user_keys: MarginKeys,
    cu: Vec<(String, u64)>,
}

fn status(deposits_paused: bool, borrowing_frozen: bool, delisted: bool) -> AssetStatus {
    AssetStatus {
        deposits_paused,
        borrowing_frozen,
        delisted,
    }
}

fn params(perp_asset_index: u32, cap_raw: u64) -> ListAssetParams {
    ListAssetParams {
        class: AssetClass::Etf,
        issuer_id: 1,
        valuation: ValuationKind::PhoenixIndex { perp_asset_index },
        perp: PerpLink {
            perp_asset_index,
            orderbook: Pubkey::new_from_array([7; 32]),
            spline_collection: Pubkey::new_from_array([8; 32]),
        },
        cap_raw,
    }
}

/// A table that satisfies every invariant.
fn weight_table() -> WeightTable {
    let mut rows = [WeightRow::default(); 5];
    for (r, row) in rows.iter_mut().enumerate() {
        for (t, cell) in row.tiers.iter_mut().enumerate() {
            let initial = 8000 - 1000 * r as u16 - 500 * t as u16;
            *cell = WeightPair {
                initial,
                maintenance: initial + 500,
            };
        }
        row.hedged = WeightPair {
            initial: 9500,
            maintenance: 9800,
        };
    }
    WeightTable {
        size_thresholds_usd: [100_000_000_000, 1_000_000_000_000],
        rows,
    }
}

impl Desk {
    fn new() -> Self {
        let mut world = World::with_vigil();
        let a = Actors {
            admin: world.add_signer(ADMIN, 100_000_000_000),
            user: world.add_signer(USER, 100_000_000_000),
            other: world.add_signer(OTHER, 100_000_000_000),
        };
        world.set_vigil_upgrade_authority(Some(a.admin));
        let pool = PoolKeys::derive(&world.usdc_mint);
        let user_keys = MarginKeys::derive(&pool.pool, &a.user);
        let mut desk = Self {
            world,
            a,
            pool,
            user_keys,
            cu: Vec::new(),
        };
        let init = client::init_pool(&desk.world, &desk.a.admin);
        desk.ok("init_pool", init, ADMIN);
        let allow = client::allow_owner(&desk.world, &desk.a.admin, &desk.a.user);
        desk.ok("allow_owner", allow, ADMIN);
        let open = client::open_margin_account(&desk.world, &desk.a.user);
        desk.ok("open_margin_account (allowlisted)", open, USER);
        desk
    }

    fn ok(&mut self, label: &str, ix: Instruction, signer: &str) -> u64 {
        let meta = self.world.send_ok(label, vec![ix], signer);
        let cu = program_compute_units(&meta.logs, &vigil::ID);
        self.cu.push((label.to_string(), cu));
        cu
    }

    fn err(&mut self, label: &str, ix: Instruction, signer: &str, code: VigilError) {
        let failed = self.world.send_err(label, vec![ix], signer);
        assert_custom_error(label, &failed, 0, error_code(code));
    }

    fn install(&mut self, name: &str) -> MintFixture {
        let mint = load_mint(name);
        self.world.install_mint(&mint);
        mint
    }

    fn list(&mut self, mint: &MintFixture, cap_raw: u64) {
        let ix = client::list_asset(
            &self.world,
            &self.a.admin,
            &mint.address,
            params(78, cap_raw),
        );
        self.ok(&format!("list_asset {}", mint.name), ix, ADMIN);
    }

    fn fund_user(&mut self, mint: &MintFixture, amount: u64) -> Pubkey {
        let user = self.a.user;
        self.world
            .forge_token_balance(USER, &user, &user, mint, amount)
    }

    fn deposit_ix(
        &self,
        owner: &Pubkey,
        mint: &MintFixture,
        source: &Pubkey,
        amount: u64,
    ) -> Instruction {
        client::deposit_collateral(
            &self.world,
            owner,
            &mint.address,
            &mint.owner,
            source,
            amount,
        )
    }

    fn withdraw_ix(
        &self,
        owner: &Pubkey,
        mint: &MintFixture,
        dest: &Pubkey,
        amount: u64,
    ) -> Instruction {
        client::withdraw_collateral(&self.world, owner, &mint.address, &mint.owner, dest, amount)
    }

    fn margin(&self, owner: &Pubkey) -> MarginAccount {
        let keys = MarginKeys::derive(&self.pool.pool, owner);
        client::read_account(&self.world, &keys.margin_account)
    }

    fn position(&self, owner: &Pubkey, mint: &Pubkey) -> u64 {
        self.margin(owner)
            .positions
            .iter()
            .find(|p| p.mint == *mint)
            .map_or(0, |p| p.amount)
    }

    fn asset(&self, mint: &Pubkey) -> Asset {
        client::read_account(&self.world, &client::asset_address(&self.pool.pool, mint))
    }

    fn pool_state(&self) -> Pool {
        client::read_account(&self.world, &self.pool.pool)
    }

    fn escrow(&self, owner: &Pubkey, mint: &Pubkey) -> Pubkey {
        let keys = MarginKeys::derive(&self.pool.pool, owner);
        client::escrow_address(&keys.margin_account, mint)
    }

    /// Rewrite a Vigil account through its Anchor type.
    fn rewrite<T: AccountDeserialize + AccountSerialize>(
        &mut self,
        address: &Pubkey,
        edit: impl FnOnce(&mut T),
    ) {
        let mut account = self.world.account(address).expect("account exists");
        let mut value = T::try_deserialize(&mut account.data.as_slice()).expect("deserialize");
        edit(&mut value);
        let mut data = Vec::new();
        value.try_serialize(&mut data).expect("serialize");
        account.data[..data.len()].copy_from_slice(&data);
        self.world.set_account(*address, account);
    }

    /// Patch the bytes of an installed mint.
    fn patch_mint(&mut self, mint: &Pubkey, edit: impl FnOnce(&mut Vec<u8>)) {
        let mut account = self.world.account(mint).expect("mint exists");
        edit(&mut account.data);
        self.world.set_account(*mint, account);
    }

    fn set_clock(&mut self, unix_timestamp: i64) {
        let mut clock: Clock = self.world.ctx.svm.get_sysvar();
        clock.unix_timestamp = unix_timestamp;
        self.world.ctx.svm.set_sysvar(&clock);
    }

    fn print_cu(&self) {
        for (label, cu) in &self.cu {
            println!("CU | {label} | {cu}");
        }
    }
}

// ---------------------------------------------------------------------------
// Escrow on both token programs
// ---------------------------------------------------------------------------

#[test]
fn deposit_and_withdraw_on_both_token_programs_with_real_mints() {
    let mut d = Desk::new();
    let spyx = d.install("SPYx");
    let jito = d.install("JitoSOL");
    assert_eq!(spyx.owner, TOKEN_2022_PROGRAM_ID);
    assert_eq!(jito.owner, SPL_TOKEN);
    d.list(&spyx, 1_000_000_000_000);
    d.list(&jito, 1_000_000_000_000);
    let asset = d.asset(&spyx.address);
    assert_eq!(
        (
            asset.token_program,
            asset.decimals,
            asset.total_escrowed_raw
        ),
        (TOKEN_2022_PROGRAM_ID, 8, 0)
    );
    assert_eq!(d.asset(&jito.address).token_program, SPL_TOKEN);
    assert_eq!(d.asset(&jito.address).decimals, 9);

    let user = d.a.user;
    for (mint, units) in [(&spyx, 100_000_000u64), (&jito, 1_000_000_000u64)] {
        let source = d.fund_user(mint, 10 * units);
        let escrow = d.escrow(&user, &mint.address);
        assert!(
            d.world.account(&escrow).is_none(),
            "no escrow before the first deposit"
        );

        let first = d.deposit_ix(&user, mint, &source, 3 * units);
        d.ok(
            &format!("deposit_collateral {} (creates escrow)", mint.name),
            first,
            USER,
        );
        let escrow_account = d.world.account(&escrow).expect("escrow created");
        assert_eq!(escrow_account.owner, mint.owner);
        assert_eq!(d.world.token_owner(&escrow), d.user_keys.margin_account);
        assert_eq!(d.world.token_amount(&escrow), 3 * units);
        println!(
            "ESCROW | {} | {} bytes | {} lamports",
            mint.name,
            escrow_account.data.len(),
            escrow_account.lamports
        );
        if mint.owner == TOKEN_2022_PROGRAM_ID {
            // Account type byte, then the account extensions the mint requires.
            assert!(escrow_account.data.len() > 165);
            assert_eq!(escrow_account.data[165], 2);
        } else {
            assert_eq!(escrow_account.data.len(), 165);
        }

        let second = d.deposit_ix(&user, mint, &source, 2 * units);
        d.ok(
            &format!("deposit_collateral {} (escrow exists)", mint.name),
            second,
            USER,
        );
        assert_eq!(d.position(&user, &mint.address), 5 * units);
        assert_eq!(d.asset(&mint.address).total_escrowed_raw, 5 * units);
        assert_eq!(d.world.token_amount(&source), 5 * units);

        let back = d.withdraw_ix(&user, mint, &source, units);
        d.ok(&format!("withdraw_collateral {}", mint.name), back, USER);
        assert_eq!(d.position(&user, &mint.address), 4 * units);
        assert_eq!(d.world.token_amount(&escrow), 4 * units);
        assert_eq!(d.world.token_amount(&source), 6 * units);
        assert_eq!(d.asset(&mint.address).total_escrowed_raw, 4 * units);

        let rest = d.withdraw_ix(&user, mint, &source, 4 * units);
        d.ok(
            &format!("withdraw_collateral {} (closes the position)", mint.name),
            rest,
            USER,
        );
        assert_eq!(d.position(&user, &mint.address), 0);
        assert_eq!(d.world.token_amount(&source), 10 * units);
        assert_eq!(d.asset(&mint.address).total_escrowed_raw, 0);
        assert!(
            d.margin(&user)
                .positions
                .iter()
                .all(|p| p.mint != mint.address),
            "the slot is freed"
        );
    }
    d.print_cu();
}

#[test]
fn every_t22_fixture_and_the_legacy_one_can_be_escrowed() {
    let mut d = Desk::new();
    let user = d.a.user;
    for name in [
        "SPYx", "QQQx", "NVDAx", "TSLAx", "NVDAon", "NVDA_BP", "JitoSOL",
    ] {
        let mint = d.install(name);
        d.list(&mint, u64::MAX);
        let source = d.fund_user(&mint, 1_000);
        let ix = d.deposit_ix(&user, &mint, &source, 1_000);
        d.ok(&format!("deposit {name}"), ix, USER);
        assert_eq!(d.position(&user, &mint.address), 1_000, "{name}");
        let ix = d.withdraw_ix(&user, &mint, &source, 400);
        d.ok(&format!("withdraw {name}"), ix, USER);
        assert_eq!(d.world.token_amount(&source), 400, "{name}");
    }
    assert_eq!(
        d.margin(&user)
            .positions
            .iter()
            .filter(|p| p.amount > 0)
            .count(),
        7
    );
    d.print_cu();
}

// ---------------------------------------------------------------------------
// Deposit refusals, one error each
// ---------------------------------------------------------------------------

#[test]
fn deposit_refuses_an_unlisted_paused_or_delisted_asset() {
    let mut d = Desk::new();
    let user = d.a.user;
    let qqqx = d.install("QQQx");
    let source = d.fund_user(&qqqx, 1_000);
    d.err(
        "not listed",
        d.deposit_ix(&user, &qqqx, &source, 10),
        USER,
        VigilError::AssetNotListed,
    );
    d.list(&qqqx, 1_000);
    d.ok(
        "listed (control)",
        d.deposit_ix(&user, &qqqx, &source, 10),
        USER,
    );

    let admin = d.a.admin;
    let pause = client::set_asset_config(
        &d.world,
        &admin,
        &qqqx.address,
        status(true, false, false),
        1_000,
    );
    d.ok("set_asset_config", pause, ADMIN);
    d.err(
        "asset paused",
        d.deposit_ix(&user, &qqqx, &source, 10),
        USER,
        VigilError::AssetDepositsPaused,
    );
    // Withdrawals are not affected by the asset's switches.
    d.ok(
        "withdraw while paused",
        d.withdraw_ix(&user, &qqqx, &source, 1),
        USER,
    );

    let delist = client::set_asset_config(
        &d.world,
        &admin,
        &qqqx.address,
        status(false, true, true),
        1_000,
    );
    d.ok("delist", delist, ADMIN);
    d.err(
        "delisted",
        d.deposit_ix(&user, &qqqx, &source, 10),
        USER,
        VigilError::AssetDelisted,
    );
    d.ok(
        "withdraw while delisted",
        d.withdraw_ix(&user, &qqqx, &source, 1),
        USER,
    );
    let asset = d.asset(&qqqx.address);
    assert_eq!(asset.status, status(false, true, true));
    assert_eq!(asset.cap_raw, 1_000);

    let reopen = client::set_asset_config(
        &d.world,
        &admin,
        &qqqx.address,
        status(false, false, false),
        1_000,
    );
    d.ok("relist", reopen, ADMIN);
    d.ok(
        "deposit after relist",
        d.deposit_ix(&user, &qqqx, &source, 10),
        USER,
    );
    d.print_cu();
}

#[test]
fn deposit_refuses_a_mint_or_program_that_does_not_match_the_asset() {
    let mut d = Desk::new();
    let user = d.a.user;
    let nvdax = d.install("NVDAx");
    d.list(&nvdax, u64::MAX);
    let source = d.fund_user(&nvdax, 1_000);
    d.ok("control", d.deposit_ix(&user, &nvdax, &source, 10), USER);

    // The legacy token program in place of the asset's Token-2022.
    let wrong_program =
        client::deposit_collateral(&d.world, &user, &nvdax.address, &SPL_TOKEN, &source, 10);
    d.err(
        "token program",
        wrong_program,
        USER,
        VigilError::TokenProgramMismatch,
    );

    // The mint account handed over to another owner (no instruction can do
    // this; it stands for an asset recorded with the wrong program).
    let mut account = d.world.account(&nvdax.address).unwrap();
    account.owner = SPL_TOKEN;
    d.world.set_account(nvdax.address, account.clone());
    d.err(
        "mint owner",
        d.deposit_ix(&user, &nvdax, &source, 10),
        USER,
        VigilError::MintNotOwnedByTokenProgram,
    );
    account.owner = TOKEN_2022_PROGRAM_ID;
    d.world.set_account(nvdax.address, account);
    d.ok(
        "control after restore",
        d.deposit_ix(&user, &nvdax, &source, 10),
        USER,
    );
}

#[test]
fn deposit_refuses_a_mint_with_a_transfer_hook_or_paused() {
    let mut d = Desk::new();
    let user = d.a.user;
    let spyx = d.install("SPYx");
    d.list(&spyx, u64::MAX);
    let source = d.fund_user(&spyx, 1_000);
    d.ok("control", d.deposit_ix(&user, &spyx, &source, 10), USER);

    let hook =
        mint_extension_offset(&spyx.data, EXT_TRANSFER_HOOK).expect("SPYx has the hook extension");
    let pause = mint_extension_offset(&spyx.data, EXT_PAUSABLE).expect("SPYx is pausable");
    // The fixture's state: hook program unset, not paused.
    assert_eq!(&spyx.data[hook + 32..hook + 64], &[0u8; 32]);
    assert_eq!(spyx.data[pause + 32], 0);

    // The issuer installs a hook program.
    d.patch_mint(&spyx.address, |data| {
        data[hook + 32..hook + 64].copy_from_slice(&[9u8; 32])
    });
    d.err(
        "hook set",
        d.deposit_ix(&user, &spyx, &source, 10),
        USER,
        VigilError::TransferHookSet,
    );
    // A mint with a hook cannot be listed either.
    let other = Pubkey::new_unique();
    let mut hooked = d.world.account(&spyx.address).unwrap();
    hooked.data[hook + 32..hook + 64].copy_from_slice(&[9u8; 32]);
    d.world.set_account(other, hooked);
    let list = client::list_asset(&d.world, &d.a.admin, &other, params(78, 1));
    d.err("list hooked mint", list, ADMIN, VigilError::TransferHookSet);
    d.patch_mint(&spyx.address, |data| {
        data[hook + 32..hook + 64].copy_from_slice(&[0u8; 32])
    });
    d.ok(
        "hook removed",
        d.deposit_ix(&user, &spyx, &source, 10),
        USER,
    );

    // The issuer pauses the mint.
    d.patch_mint(&spyx.address, |data| data[pause + 32] = 1);
    d.err(
        "paused",
        d.deposit_ix(&user, &spyx, &source, 10),
        USER,
        VigilError::MintPaused,
    );
    d.patch_mint(&spyx.address, |data| data[pause + 32] = 0);
    d.ok("unpaused", d.deposit_ix(&user, &spyx, &source, 10), USER);
    assert_eq!(d.position(&user, &spyx.address), 30);
}

#[test]
fn deposit_refuses_a_frozen_escrow_and_withdrawal_cannot_move_it_either() {
    let mut d = Desk::new();
    let user = d.a.user;
    for name in ["TSLAx", "JitoSOL"] {
        let mint = d.install(name);
        d.list(&mint, u64::MAX);
        let source = d.fund_user(&mint, 1_000);
        d.ok(
            "first deposit",
            d.deposit_ix(&user, &mint, &source, 100),
            USER,
        );
        let escrow = d.escrow(&user, &mint.address);
        // The issuer's freeze authority freezes our escrow.
        d.world.set_token_state(&escrow, 2);
        d.err(
            "frozen escrow",
            d.deposit_ix(&user, &mint, &source, 10),
            USER,
            VigilError::EscrowFrozen,
        );
        d.err(
            "withdraw from frozen escrow",
            d.withdraw_ix(&user, &mint, &source, 10),
            USER,
            VigilError::EscrowFrozen,
        );
        d.world.set_token_state(&escrow, 1);
        d.ok("thawed", d.deposit_ix(&user, &mint, &source, 10), USER);
        d.ok(
            "withdraw thawed",
            d.withdraw_ix(&user, &mint, &source, 10),
            USER,
        );
    }
}

#[test]
fn deposit_respects_the_cap_across_users() {
    let mut d = Desk::new();
    let (user, other, admin) = (d.a.user, d.a.other, d.a.admin);
    let tslax = d.install("TSLAx");
    d.list(&tslax, 1_000);
    let source = d.fund_user(&tslax, 5_000);
    d.ok(
        "allow other",
        client::allow_owner(&d.world, &admin, &other),
        ADMIN,
    );
    d.ok(
        "open other",
        client::open_margin_account(&d.world, &other),
        OTHER,
    );
    let other_source = d
        .world
        .forge_token_balance(OTHER, &other, &other, &tslax, 5_000);

    d.ok("user 600", d.deposit_ix(&user, &tslax, &source, 600), USER);
    d.err(
        "other 401",
        d.deposit_ix(&other, &tslax, &other_source, 401),
        OTHER,
        VigilError::CapExceeded,
    );
    d.ok(
        "other 400 reaches the cap exactly",
        d.deposit_ix(&other, &tslax, &other_source, 400),
        OTHER,
    );
    d.err(
        "one more",
        d.deposit_ix(&user, &tslax, &source, 1),
        USER,
        VigilError::CapExceeded,
    );
    assert_eq!(d.asset(&tslax.address).total_escrowed_raw, 1_000);
    // A withdrawal frees room; a cap lowered below the total blocks deposits only.
    d.ok(
        "withdraw 100",
        d.withdraw_ix(&user, &tslax, &source, 100),
        USER,
    );
    d.ok(
        "deposit into the freed room",
        d.deposit_ix(&other, &tslax, &other_source, 100),
        OTHER,
    );
    let lower = client::set_asset_config(
        &d.world,
        &admin,
        &tslax.address,
        status(false, false, false),
        10,
    );
    d.ok("cap 10", lower, ADMIN);
    d.err(
        "above the lowered cap",
        d.deposit_ix(&user, &tslax, &source, 1),
        USER,
        VigilError::CapExceeded,
    );
    d.ok(
        "withdraw under a lowered cap",
        d.withdraw_ix(&user, &tslax, &source, 500),
        USER,
    );
    d.print_cu();
}

#[test]
fn deposit_refuses_zero_and_a_ninth_mint() {
    let mut d = Desk::new();
    let user = d.a.user;
    let base = load_mint("TSLAx");
    let mut sources = Vec::new();
    let mut mints = Vec::new();
    // Nine distinct mints: TSLAx's bytes at nine addresses.
    for i in 0..=MAX_COLLATERAL_POSITIONS {
        let mint = MintFixture {
            name: format!("mint{i}"),
            address: Pubkey::new_unique(),
            ..base.clone()
        };
        d.world.install_mint(&mint);
        d.list(&mint, u64::MAX);
        sources.push(d.fund_user(&mint, 100));
        mints.push(mint);
    }
    d.err(
        "zero",
        d.deposit_ix(&user, &mints[0], &sources[0], 0),
        USER,
        VigilError::ZeroAmount,
    );
    for i in 0..MAX_COLLATERAL_POSITIONS {
        d.ok(
            "fill a slot",
            d.deposit_ix(&user, &mints[i], &sources[i], 1),
            USER,
        );
    }
    let ninth = MAX_COLLATERAL_POSITIONS;
    d.err(
        "ninth mint",
        d.deposit_ix(&user, &mints[ninth], &sources[ninth], 1),
        USER,
        VigilError::TooManyCollateralPositions,
    );
    // A held mint can still be topped up; freeing a slot admits the ninth.
    d.ok(
        "top up",
        d.deposit_ix(&user, &mints[0], &sources[0], 1),
        USER,
    );
    d.ok(
        "free slot 3",
        d.withdraw_ix(&user, &mints[3], &sources[3], 1),
        USER,
    );
    d.ok(
        "ninth mint now",
        d.deposit_ix(&user, &mints[ninth], &sources[ninth], 1),
        USER,
    );
    assert_eq!(d.position(&user, &mints[ninth].address), 1);
}

#[test]
fn lamports_sent_to_the_escrow_address_do_not_block_the_first_deposit() {
    let mut d = Desk::new();
    let user = d.a.user;
    let spyx = d.install("SPYx");
    d.list(&spyx, u64::MAX);
    let source = d.fund_user(&spyx, 1_000);
    let escrow = d.escrow(&user, &spyx.address);
    // Anyone can send lamports to an address; create_account would then fail.
    d.world.set_account(
        escrow,
        Account {
            lamports: 1_000,
            data: Vec::new(),
            owner: phoenix_cpi::SYSTEM_PROGRAM_ID,
            executable: false,
            rent_epoch: 0,
        },
    );
    d.ok(
        "deposit into a pre-funded escrow address",
        d.deposit_ix(&user, &spyx, &source, 10),
        USER,
    );
    let account = d.world.account(&escrow).unwrap();
    assert_eq!(account.owner, TOKEN_2022_PROGRAM_ID);
    assert_eq!(d.world.token_amount(&escrow), 10);
    d.print_cu();
}

// ---------------------------------------------------------------------------
// Withdrawal rules
// ---------------------------------------------------------------------------

/// The interim rule of the collateral slice (no USDC outstanding on Phoenix)
/// is gone since the health slice: the funding counters no longer matter,
/// and with debt owed the health accounts are read (the full rule, at the
/// initial limit, is in `tests/health.rs`).
#[test]
fn withdrawal_reads_health_only_while_debt_is_owed() {
    let mut d = Desk::new();
    let user = d.a.user;
    let jito = d.install("JitoSOL");
    d.list(&jito, u64::MAX);
    let source = d.fund_user(&jito, 1_000);
    d.ok("deposit", d.deposit_ix(&user, &jito, &source, 500), USER);
    let margin = d.user_keys.margin_account;
    let pool = d.pool.pool;

    // USDC advanced and not returned: the counters are informational now.
    d.rewrite::<MarginAccount>(&margin, |m| {
        m.usdc_funded = 1_000_000;
        m.usdc_defunded = 999_999;
    });
    d.ok(
        "counters say funding is outstanding, no debt",
        d.withdraw_ix(&user, &jito, &source, 1),
        USER,
    );
    // Debt owed (forged: no borrowing on this desk, which has no calendar):
    // health is evaluated, and this desk's calendar does not exist.
    d.rewrite::<MarginAccount>(&margin, |m| m.debt_shares = 1_000_000_000_000_000_000);
    d.rewrite::<Pool>(&pool, |p| {
        p.ledger.total_debt_shares = 1_000_000_000_000_000_000
    });
    d.err(
        "debt owed, no calendar",
        d.withdraw_ix(&user, &jito, &source, 1),
        USER,
        VigilError::PoolAccountMismatch,
    );
    // Deposits stay open: more collateral never hurts.
    d.ok(
        "deposit while in debt",
        d.deposit_ix(&user, &jito, &source, 1),
        USER,
    );
    // Positive control: the debt gone, the same withdrawal passes.
    d.rewrite::<MarginAccount>(&margin, |m| m.debt_shares = 0);
    d.rewrite::<Pool>(&pool, |p| p.ledger.total_debt_shares = 0);
    d.ok("no debt", d.withdraw_ix(&user, &jito, &source, 1), USER);
}

#[test]
fn withdrawal_goes_only_to_the_owner_and_only_what_is_recorded() {
    let mut d = Desk::new();
    let (user, other, admin) = (d.a.user, d.a.other, d.a.admin);
    let qqqx = d.install("QQQx");
    d.list(&qqqx, u64::MAX);
    let source = d.fund_user(&qqqx, 1_000);
    d.ok("deposit", d.deposit_ix(&user, &qqqx, &source, 500), USER);
    let other_account = d.world.forge_token_balance(OTHER, &other, &other, &qqqx, 0);

    d.err(
        "to someone else's account",
        d.withdraw_ix(&user, &qqqx, &other_account, 1),
        USER,
        VigilError::TokenAccountMismatch,
    );
    d.err(
        "more than recorded",
        d.withdraw_ix(&user, &qqqx, &source, 501),
        USER,
        VigilError::InsufficientCollateral,
    );
    d.err(
        "zero",
        d.withdraw_ix(&user, &qqqx, &source, 0),
        USER,
        VigilError::ZeroAmount,
    );
    // Another wallet signing for the user's margin account fails its seeds.
    let mut stolen = d.withdraw_ix(&user, &qqqx, &other_account, 1);
    stolen.accounts[0].pubkey = other;
    let failed = d.world.send_err("other signer", vec![stolen], OTHER);
    assert_custom_error("other signer", &failed, 0, ANCHOR_CONSTRAINT_SEEDS);
    // Another wallet with its own (empty) margin account has nothing to take.
    d.ok(
        "allow other",
        client::allow_owner(&d.world, &admin, &other),
        ADMIN,
    );
    d.ok(
        "open other",
        client::open_margin_account(&d.world, &other),
        OTHER,
    );
    d.err(
        "other's empty account",
        d.withdraw_ix(&other, &qqqx, &other_account, 1),
        OTHER,
        VigilError::InsufficientCollateral,
    );
    d.ok("control", d.withdraw_ix(&user, &qqqx, &source, 500), USER);
}

// ---------------------------------------------------------------------------
// Allowlist and pool switches
// ---------------------------------------------------------------------------

#[test]
fn the_guarded_pool_admits_only_allowlisted_owners_and_revocation_never_blocks_withdrawals() {
    let mut d = Desk::new();
    let (user, other, admin) = (d.a.user, d.a.other, d.a.admin);
    assert!(d.pool_state().guarded, "guarded at init");
    let nvdax = d.install("NVDAx");
    d.list(&nvdax, u64::MAX);

    d.err(
        "open, not allowlisted",
        client::open_margin_account(&d.world, &other),
        OTHER,
        VigilError::NotAllowlisted,
    );
    let failed = d.world.send_err(
        "allow by non-admin",
        vec![client::allow_owner(&d.world, &other, &other)],
        OTHER,
    );
    assert_custom_error(
        "allow by non-admin",
        &failed,
        0,
        error_code(VigilError::NotPoolAdmin),
    );
    d.ok(
        "allow other",
        client::allow_owner(&d.world, &admin, &other),
        ADMIN,
    );
    let allowed: Allowed =
        client::read_account(&d.world, &client::allowed_address(&d.pool.pool, &other));
    assert_eq!((allowed.pool, allowed.owner), (d.pool.pool, other));
    d.ok(
        "open other",
        client::open_margin_account(&d.world, &other),
        OTHER,
    );
    let other_source = d
        .world
        .forge_token_balance(OTHER, &other, &other, &nvdax, 1_000);
    d.ok(
        "deposit allowlisted",
        d.deposit_ix(&other, &nvdax, &other_source, 300),
        OTHER,
    );

    let failed = d.world.send_err(
        "revoke by non-admin",
        vec![client::revoke_owner(&d.world, &user, &other)],
        USER,
    );
    assert_custom_error(
        "revoke by non-admin",
        &failed,
        0,
        error_code(VigilError::NotPoolAdmin),
    );
    d.ok(
        "revoke other",
        client::revoke_owner(&d.world, &admin, &other),
        ADMIN,
    );
    assert!(
        d.world
            .account(&client::allowed_address(&d.pool.pool, &other))
            .is_none(),
        "closed"
    );
    d.err(
        "deposit after revocation",
        d.deposit_ix(&other, &nvdax, &other_source, 1),
        OTHER,
        VigilError::NotAllowlisted,
    );
    d.ok(
        "withdraw after revocation",
        d.withdraw_ix(&other, &nvdax, &other_source, 300),
        OTHER,
    );

    // Turning the guard off opens deposits to everyone with a margin account.
    d.ok(
        "unguard",
        client::set_pool_switches(&d.world, &admin, false, false, false),
        ADMIN,
    );
    d.ok(
        "deposit, unguarded",
        d.deposit_ix(&other, &nvdax, &other_source, 1),
        OTHER,
    );
    d.ok(
        "guard again",
        client::set_pool_switches(&d.world, &admin, true, false, false),
        ADMIN,
    );
    d.err(
        "deposit, guarded again",
        d.deposit_ix(&other, &nvdax, &other_source, 1),
        OTHER,
        VigilError::NotAllowlisted,
    );
    d.print_cu();
}

#[test]
fn pool_switches_pause_deposits_store_borrowing_and_never_pause_withdrawals() {
    let mut d = Desk::new();
    let (user, admin) = (d.a.user, d.a.admin);
    let tslax = d.install("TSLAx");
    d.list(&tslax, u64::MAX);
    let source = d.fund_user(&tslax, 1_000);
    d.ok("deposit", d.deposit_ix(&user, &tslax, &source, 500), USER);

    let failed = d.world.send_err(
        "switches by non-admin",
        vec![client::set_pool_switches(&d.world, &user, true, true, true)],
        USER,
    );
    assert_custom_error(
        "switches by non-admin",
        &failed,
        0,
        error_code(VigilError::NotPoolAdmin),
    );

    d.ok(
        "pause deposits",
        client::set_pool_switches(&d.world, &admin, true, true, false),
        ADMIN,
    );
    assert!(d.pool_state().deposits_paused && !d.pool_state().borrowing_paused);
    d.err(
        "deposit while paused",
        d.deposit_ix(&user, &tslax, &source, 1),
        USER,
        VigilError::PoolDepositsPaused,
    );
    d.ok(
        "withdraw while deposits paused",
        d.withdraw_ix(&user, &tslax, &source, 100),
        USER,
    );

    d.ok(
        "pause borrowing only",
        client::set_pool_switches(&d.world, &admin, true, false, true),
        ADMIN,
    );
    let pool = d.pool_state();
    assert!(pool.guarded && !pool.deposits_paused && pool.borrowing_paused);
    d.ok(
        "deposit while borrowing paused",
        d.deposit_ix(&user, &tslax, &source, 1),
        USER,
    );

    d.ok(
        "pause both",
        client::set_pool_switches(&d.world, &admin, true, true, true),
        ADMIN,
    );
    d.ok(
        "withdraw with everything paused",
        d.withdraw_ix(&user, &tslax, &source, 401),
        USER,
    );
    assert_eq!(d.position(&user, &tslax.address), 0);
    d.print_cu();
}

// ---------------------------------------------------------------------------
// Margin account layout migration
// ---------------------------------------------------------------------------

#[test]
fn a_version_1_margin_account_is_migrated_and_keeps_its_fields() {
    let mut d = Desk::new();
    let (user, other, admin) = (d.a.user, d.a.other, d.a.admin);
    let jito = d.install("JitoSOL");
    d.list(&jito, u64::MAX);
    d.ok(
        "allow other",
        client::allow_owner(&d.world, &admin, &other),
        ADMIN,
    );
    d.ok(
        "open other",
        client::open_margin_account(&d.world, &other),
        OTHER,
    );
    let keys = MarginKeys::derive(&d.pool.pool, &other);

    // Cut the account back to the first layout (`g0_local.rs`), with counters
    // set, as the first program would have left it.
    d.rewrite::<MarginAccount>(&keys.margin_account, |m| {
        m.usdc_funded = 7;
        m.usdc_defunded = 7;
    });
    let mut account = d.world.account(&keys.margin_account).unwrap();
    let v2 = account.data.clone();
    account.data.truncate(MARGIN_ACCOUNT_V1_LEN);
    let rent_v1 = d
        .world
        .ctx
        .svm
        .minimum_balance_for_rent_exemption(MARGIN_ACCOUNT_V1_LEN);
    account.lamports = rent_v1;
    d.world.set_account(keys.margin_account, account);

    let source = d
        .world
        .forge_token_balance(OTHER, &other, &other, &jito, 100);
    let failed = d.world.send_err(
        "deposit into v1",
        vec![d.deposit_ix(&other, &jito, &source, 1)],
        OTHER,
    );
    assert_custom_error(
        "deposit into v1",
        &failed,
        0,
        ANCHOR_ACCOUNT_DID_NOT_DESERIALIZE,
    );

    // Anyone may pay for the migration.
    let cu = d.ok(
        "migrate_margin_account",
        client::migrate_margin_account(&d.world, &user, &other),
        USER,
    );
    let migrated = d.world.account(&keys.margin_account).unwrap();
    assert_eq!(migrated.data.len(), v2.len());
    assert_eq!(
        &migrated.data[..MARGIN_ACCOUNT_V1_LEN],
        &v2[..MARGIN_ACCOUNT_V1_LEN]
    );
    assert_eq!(
        migrated.lamports,
        d.world.ctx.svm.minimum_balance_for_rent_exemption(v2.len())
    );
    let m = d.margin(&other);
    assert_eq!(m.layout_version, MARGIN_LAYOUT_VERSION);
    assert_eq!(
        (m.owner, m.pool, m.usdc_funded, m.usdc_defunded),
        (other, d.pool.pool, 7, 7)
    );
    assert!(m
        .positions
        .iter()
        .all(|p| p.amount == 0 && p.mint == Pubkey::default()));
    println!("CU | migrate_margin_account | {cu}");

    d.ok(
        "deposit after migration",
        d.deposit_ix(&other, &jito, &source, 1),
        OTHER,
    );
    d.err(
        "migrate twice",
        client::migrate_margin_account(&d.world, &user, &other),
        USER,
        VigilError::MarginAlreadyMigrated,
    );
    // Something else at the address (a forged account of the right size) is refused.
    let mut forged = d.world.account(&keys.margin_account).unwrap();
    forged.data.truncate(MARGIN_ACCOUNT_V1_LEN);
    forged.data[40..72].copy_from_slice(user.as_ref());
    d.world.set_account(keys.margin_account, forged);
    d.err(
        "v1 naming another owner",
        client::migrate_margin_account(&d.world, &user, &other),
        USER,
        VigilError::MarginAccountInvalid,
    );
}

// ---------------------------------------------------------------------------
// Registry administration
// ---------------------------------------------------------------------------

#[test]
fn listing_is_admin_only_and_records_the_mint() {
    let mut d = Desk::new();
    let (user, admin) = (d.a.user, d.a.admin);
    let spyx = d.install("SPYx");
    let failed = d.world.send_err(
        "list by non-admin",
        vec![client::list_asset(
            &d.world,
            &user,
            &spyx.address,
            params(78, 1),
        )],
        USER,
    );
    assert_custom_error(
        "list by non-admin",
        &failed,
        0,
        error_code(VigilError::NotPoolAdmin),
    );

    let mut rate = params(78, 1);
    rate.valuation = ValuationKind::RateTimesIndex {
        perp_asset_index: 0,
        rate_account: Pubkey::new_unique(),
    };
    d.err(
        "RateTimesIndex",
        client::list_asset(&d.world, &admin, &spyx.address, rate),
        ADMIN,
        VigilError::ValuationNotSupported,
    );

    // A mint owned by neither token program.
    let fake = Pubkey::new_unique();
    let mut account = d.world.account(&spyx.address).unwrap();
    account.owner = vigil::ID;
    d.world.set_account(fake, account);
    d.err(
        "not a token mint",
        client::list_asset(&d.world, &admin, &fake, params(78, 1)),
        ADMIN,
        VigilError::MintNotOwnedByTokenProgram,
    );
    // An account of a token program that is not a mint (a token account).
    let jito = d.install("JitoSOL");
    let token_account = d.fund_user(&jito, 1);
    d.err(
        "token account as mint",
        client::list_asset(&d.world, &admin, &token_account, params(78, 1)),
        ADMIN,
        VigilError::MintDataInvalid,
    );

    d.list(&spyx, 42);
    let asset = d.asset(&spyx.address);
    assert_eq!(asset.mint, spyx.address);
    assert_eq!(asset.pool, d.pool.pool);
    assert_eq!(asset.class, AssetClass::Etf);
    assert_eq!(
        asset.valuation,
        ValuationKind::PhoenixIndex {
            perp_asset_index: 78
        }
    );
    assert_eq!(asset.perp.perp_asset_index, 78);
    assert_eq!(
        (asset.cap_raw, asset.params_version, asset.status),
        (42, 0, AssetStatus::default())
    );
    // Listed once per pool and mint.
    let again = client::list_asset(&d.world, &admin, &spyx.address, params(78, 1));
    let failed = d.world.send_err("list twice", vec![again], ADMIN);
    assert!(
        matches!(
            instruction_error(&failed),
            Some((0, InstructionError::Custom(0)))
        ),
        "system program: account already in use, got {:?}",
        failed.err
    );
    let failed = d.world.send_err(
        "config by non-admin",
        vec![client::set_asset_config(
            &d.world,
            &user,
            &spyx.address,
            status(true, true, true),
            0,
        )],
        USER,
    );
    assert_custom_error(
        "config by non-admin",
        &failed,
        0,
        error_code(VigilError::NotPoolAdmin),
    );
    d.print_cu();
}

#[test]
fn weight_tables_are_validated_on_write_and_carry_the_risk_params_hash() {
    let mut d = Desk::new();
    let (user, admin) = (d.a.user, d.a.admin);
    let spyx = d.install("SPYx");
    let qqqx = d.install("QQQx");
    d.list(&spyx, 1);
    d.list(&qqqx, 1);
    let hash_v1 = [0x11; 32];
    let hash_v2 = [0x22; 32];
    let set = |d: &Desk, mint: &Pubkey, table: WeightTable, v: u32, h: [u8; 32]| {
        client::set_weight_table(&d.world, &admin, mint, table, v, h, HedgeParams::default())
    };

    // One on-chain refusal per invariant (the pure function is unit-tested in full).
    let mut t = weight_table();
    t.rows[0].tiers[0].maintenance = 10_001;
    d.err(
        "weight above one",
        set(&d, &spyx.address, t, 1, hash_v1),
        ADMIN,
        VigilError::WeightAboveOne,
    );
    let mut t = weight_table();
    t.rows[3].tiers[1] = WeightPair {
        initial: 5000,
        maintenance: 4999,
    };
    d.err(
        "initial above maintenance",
        set(&d, &spyx.address, t, 1, hash_v1),
        ADMIN,
        VigilError::InitialAboveMaintenance,
    );
    let mut t = weight_table();
    t.rows[2].tiers[2] = WeightPair {
        initial: 5600,
        maintenance: 6000,
    }; // tier 1 is (5500, 6000)
    d.err(
        "increasing with size",
        set(&d, &spyx.address, t, 1, hash_v1),
        ADMIN,
        VigilError::WeightIncreasesWithSize,
    );
    let mut t = weight_table();
    t.rows[4].hedged.initial = 3999;
    d.err(
        "hedged below unhedged",
        set(&d, &spyx.address, t, 1, hash_v1),
        ADMIN,
        VigilError::HedgedBelowUnhedged,
    );
    let mut t = weight_table();
    t.size_thresholds_usd = [5, 5];
    d.err(
        "thresholds",
        set(&d, &spyx.address, t, 1, hash_v1),
        ADMIN,
        VigilError::InvalidSizeThresholds,
    );
    d.err(
        "version 0",
        set(&d, &spyx.address, weight_table(), 0, hash_v1),
        ADMIN,
        VigilError::RiskParamsVersionRegressed,
    );
    let failed = d.world.send_err(
        "non-admin",
        vec![client::set_weight_table(
            &d.world,
            &user,
            &spyx.address,
            weight_table(),
            1,
            hash_v1,
            HedgeParams::default(),
        )],
        USER,
    );
    assert_custom_error(
        "non-admin",
        &failed,
        0,
        error_code(VigilError::NotPoolAdmin),
    );

    d.ok(
        "set_weight_table v1",
        set(&d, &spyx.address, weight_table(), 1, hash_v1),
        ADMIN,
    );
    let pool = d.pool_state();
    assert_eq!(
        (pool.risk_params_version, pool.risk_params_hash),
        (1, hash_v1)
    );
    let asset = d.asset(&spyx.address);
    assert_eq!((asset.weights, asset.params_version), (weight_table(), 1));
    // Same version: same hash required.
    d.err(
        "v1 other hash",
        set(&d, &qqqx.address, weight_table(), 1, hash_v2),
        ADMIN,
        VigilError::RiskParamsHashMismatch,
    );
    d.ok(
        "v1 second asset",
        set(&d, &qqqx.address, weight_table(), 1, hash_v1),
        ADMIN,
    );
    // A new version moves the pool's hash; an older one is refused.
    d.ok(
        "v2",
        set(&d, &qqqx.address, weight_table(), 2, hash_v2),
        ADMIN,
    );
    assert_eq!(d.pool_state().risk_params_hash, hash_v2);
    assert_eq!(d.asset(&qqqx.address).params_version, 2);
    assert_eq!(
        d.asset(&spyx.address).params_version,
        1,
        "assets keep the version they were written under"
    );
    d.err(
        "back to v1",
        set(&d, &spyx.address, weight_table(), 1, hash_v1),
        ADMIN,
        VigilError::RiskParamsVersionRegressed,
    );
    d.print_cu();
}

#[test]
fn event_windows_are_admin_set_sorted_and_prunable_by_anyone() {
    let mut d = Desk::new();
    let (user, admin) = (d.a.user, d.a.admin);
    let nvdax = d.install("NVDAx");
    d.list(&nvdax, 1);
    let w = |start, end| TimeWindow { start, end };
    let windows = vec![w(100, 200), w(150, 400), w(300, 350), w(1_000, 2_000)];

    d.err(
        "unsorted",
        client::set_event_windows(
            &d.world,
            &admin,
            &nvdax.address,
            vec![w(300, 350), w(100, 200)],
        ),
        ADMIN,
        VigilError::EventWindowsNotSorted,
    );
    d.err(
        "empty window",
        client::set_event_windows(&d.world, &admin, &nvdax.address, vec![w(5, 5)]),
        ADMIN,
        VigilError::InvalidTimeWindow,
    );
    let nine: Vec<_> = (0..9).map(|i| w(i * 10, i * 10 + 5)).collect();
    d.err(
        "nine",
        client::set_event_windows(&d.world, &admin, &nvdax.address, nine),
        ADMIN,
        VigilError::TooManyEventWindows,
    );
    let failed = d.world.send_err(
        "non-admin",
        vec![client::set_event_windows(
            &d.world,
            &user,
            &nvdax.address,
            windows.clone(),
        )],
        USER,
    );
    assert_custom_error(
        "non-admin",
        &failed,
        0,
        error_code(VigilError::NotPoolAdmin),
    );

    d.ok(
        "set_event_windows",
        client::set_event_windows(&d.world, &admin, &nvdax.address, windows.clone()),
        ADMIN,
    );
    let asset = d.asset(&nvdax.address);
    assert_eq!(asset.event_window_count, 4);
    assert_eq!(&asset.event_windows[..4], windows.as_slice());
    assert!(asset.event_active(160) && asset.event_active(399) && !asset.event_active(400));

    // Anyone prunes the windows that have ended.
    d.set_clock(350);
    d.ok(
        "prune_event_windows",
        client::prune_event_windows(&d.world, &nvdax.address),
        USER,
    );
    let asset = d.asset(&nvdax.address);
    assert_eq!(asset.event_window_count, 2);
    assert_eq!(&asset.event_windows[..2], &[w(150, 400), w(1_000, 2_000)]);
    assert_eq!(asset.event_windows[2], TimeWindow::default());

    d.ok(
        "corporate action",
        client::set_corporate_action_window(&d.world, &admin, &nvdax.address, w(10, 20)),
        ADMIN,
    );
    assert!(d.asset(&nvdax.address).corporate_action_active(15));
    d.err(
        "bad corporate action",
        client::set_corporate_action_window(&d.world, &admin, &nvdax.address, w(20, 10)),
        ADMIN,
        VigilError::InvalidTimeWindow,
    );
    d.ok(
        "clear corporate action",
        client::set_corporate_action_window(&d.world, &admin, &nvdax.address, w(0, 0)),
        ADMIN,
    );
    assert!(!d.asset(&nvdax.address).corporate_action_active(15));
    d.print_cu();
}

// ---------------------------------------------------------------------------
// Calendar account
// ---------------------------------------------------------------------------

#[test]
fn the_calendar_account_holds_the_nyse_dates_and_drives_the_exit_clock() {
    let mut d = Desk::new();
    let (user, admin) = (d.a.user, d.a.admin);
    let full = nyse_calendar();
    let calendar = client::calendar_address(&d.pool.pool);

    // Weekend date refused (positive control below).
    let mut bad = full.clone();
    bad.closures.insert(1, bad.closures[0] + 3); // 2025-12-28, a Sunday
    d.err(
        "weekend date",
        client::init_calendar(&d.world, &admin, &bad),
        ADMIN,
        VigilError::CalendarWeekendDate,
    );
    let failed = d.world.send_err(
        "non-admin",
        vec![client::init_calendar(&d.world, &user, &full)],
        USER,
    );
    assert_custom_error(
        "non-admin",
        &failed,
        0,
        error_code(VigilError::NotPoolAdmin),
    );

    // First load: coverage up to 2026-11-30, then an append for the rest.
    let cut = vigil_tests::calendar_data::day_number("2026-11-30");
    let head = client::CalendarArgs {
        first_day: full.first_day,
        last_day: cut,
        closures: full
            .closures
            .iter()
            .copied()
            .filter(|x| *x <= cut)
            .collect(),
        early_closes: full
            .early_closes
            .iter()
            .copied()
            .filter(|x| *x <= cut)
            .collect(),
    };
    d.ok(
        "init_calendar",
        client::init_calendar(&d.world, &admin, &head),
        ADMIN,
    );
    let tail_closures: Vec<u32> = full.closures.iter().copied().filter(|x| *x > cut).collect();
    let tail_early: Vec<u32> = full
        .early_closes
        .iter()
        .copied()
        .filter(|x| *x > cut)
        .collect();
    d.err(
        "append inside the old coverage",
        client::append_calendar(&d.world, &admin, full.last_day, vec![cut - 1], vec![]),
        ADMIN,
        VigilError::CalendarDateOutsideCoverage,
    );
    d.ok(
        "append_calendar",
        client::append_calendar(&d.world, &admin, full.last_day, tail_closures, tail_early),
        ADMIN,
    );
    let stored: Calendar = client::read_account(&d.world, &calendar);
    assert_eq!(
        (stored.first_day, stored.last_day, stored.revision),
        (full.first_day, full.last_day, 2)
    );
    assert_eq!(stored.closures(), full.closures.as_slice());
    assert_eq!(stored.early_closes(), full.early_closes.as_slice());

    // The account's view and the fixture's view give the same exit clock.
    let start = vigil::sessions::days_from_civil(2026, 1, 1) * 86_400;
    let mut ts = start;
    while ts < start + 2 * 365 * 86_400 {
        assert_eq!(
            vigil::sessions::session_state(&stored.view(), ts),
            vigil::sessions::session_state(&full.view(), ts)
        );
        ts += 3_607;
    }

    // Replace: e.g. an unscheduled closure (a national day of mourning).
    let mut mourning = full.clone();
    let day = vigil_tests::calendar_data::day_number("2027-03-03");
    let at = mourning.closures.partition_point(|x| *x < day);
    mourning.closures.insert(at, day);
    d.ok(
        "replace_calendar",
        client::replace_calendar(&d.world, &admin, &mourning),
        ADMIN,
    );
    let stored: Calendar = client::read_account(&d.world, &calendar);
    assert!(stored.closures().contains(&day));
    assert_eq!(stored.revision, 3);
    let failed = d.world.send_err(
        "replace by non-admin",
        vec![client::replace_calendar(&d.world, &user, &mourning)],
        USER,
    );
    assert_custom_error(
        "replace by non-admin",
        &failed,
        0,
        error_code(VigilError::NotPoolAdmin),
    );
    d.print_cu();
}

#[test]
fn account_sizes_are_the_ones_the_interface_documents() {
    let mut d = Desk::new();
    let (user, admin) = (d.a.user, d.a.admin);
    let spyx = d.install("SPYx");
    d.list(&spyx, 1);
    let calendar = nyse_calendar();
    d.ok(
        "init_calendar",
        client::init_calendar(&d.world, &admin, &calendar),
        ADMIN,
    );
    let len = |d: &Desk, address: &Pubkey| d.world.account_data(address).len();
    let sizes = [
        ("Pool", len(&d, &d.pool.pool)),
        ("MarginAccount", len(&d, &d.user_keys.margin_account)),
        (
            "Asset",
            len(&d, &client::asset_address(&d.pool.pool, &spyx.address)),
        ),
        ("Calendar", len(&d, &client::calendar_address(&d.pool.pool))),
        (
            "Allowed",
            len(&d, &client::allowed_address(&d.pool.pool, &user)),
        ),
    ];
    println!("SIZES | {sizes:?}");
    assert_eq!(
        sizes,
        [
            // 322 and 510 before the lender pool: `Pool` gained
            // `pending_admin`, `lending` and `ledger`; `MarginAccount` gained
            // `debt_shares` (layout version 3). tests/pool.rs pins the rest.
            // 468 before the health slice: `LendingParams` gained
            // `max_utilisation_bps` (u16), the borrowing ceiling.
            // 526 and 508 before the hedging slice: `MarginAccount` gained
            // `hedge_floor_bps` (layout version 4), `Asset` gained `hedge`
            // (`HedgeParams`, 26 bytes; a 508-byte asset still loads, see
            // tests/hedge.rs).
            // 470 and 542 before the recovery slice: `LendingParams` gained
            // `sweep_slippage_bps` (u16), `MarginAccount` gained `recovery`
            // (one byte, layout version 5).
            ("Pool", 472),
            ("MarginAccount", 543),
            ("Asset", 534),
            ("Calendar", 311),
            ("Allowed", 73),
        ]
    );
    assert_eq!(MARGIN_ACCOUNT_V1_LEN, 189);
}
