//! The lender pool on LiteSVM (the pool invariants): `lend`, `redeem`, `accrue`, the
//! caps, the pause and guarded switches, the first-depositor attack, the
//! redemption limit while USDC sits on Phoenix, the two-step admin transfer
//! and the margin-account migration to layout version 3.
//!
//! Since the health slice, `borrow` issues real debt: the redemption-limit
//! test borrows, and interest on real debt over warped time is in
//! `tests/health.rs`. The debt functions are also covered by the unit and
//! property tests of `programs/vigil/src/lending/tests.rs`.

use anchor_lang::{AccountDeserialize, AccountSerialize, Space};
use solana_clock::Clock;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use vigil::constants::{
    CAP_LIMIT, MARGIN_ACCOUNT_V1_LEN, MARGIN_ACCOUNT_V2_LEN, MARGIN_LAYOUT_VERSION,
    SECONDS_PER_YEAR,
};
use vigil::error::VigilError;
use vigil::lending::{self, WAD};
use vigil::state::{CollateralPosition, LenderPosition, LendingParams, MarginAccount, Pool};
use vigil_tests::client::{self, error_code, MarginKeys, PoolKeys};
use vigil_tests::harness::{
    assert_custom_error, associated_token_address, create_ata_idempotent, logs_contain,
    program_compute_units, World,
};

const ADMIN: &str = "pool-admin";
const ALICE: &str = "pool-alice";
const BOB: &str = "pool-bob";
const OUTSIDER: &str = "pool-outsider";

const USDC: u64 = 1_000_000;
/// Anchor `AccountDidNotDeserialize`.
const ANCHOR_ACCOUNT_DID_NOT_DESERIALIZE: u32 = 3003;

struct Bench {
    world: World,
    admin: Pubkey,
    alice: Pubkey,
    bob: Pubkey,
    outsider: Pubkey,
    pool: PoolKeys,
    /// The Clock's timestamp when the pool was created (the fixture's own:
    /// moving it before a fixture price refresh makes Phoenix's oracle update
    /// run out of compute, so the tests that move it never refresh after).
    t0: i64,
    cu: Vec<(String, u64)>,
}

impl Bench {
    /// Pool created by the upgrade authority at `t0`; nobody allowlisted.
    fn new() -> Self {
        let mut world = World::with_vigil();
        let admin = world.add_signer(ADMIN, 100_000_000_000);
        let alice = world.add_signer(ALICE, 100_000_000_000);
        let bob = world.add_signer(BOB, 100_000_000_000);
        let outsider = world.add_signer(OUTSIDER, 100_000_000_000);
        world.set_vigil_upgrade_authority(Some(admin));
        let pool = PoolKeys::derive(&world.usdc_mint);
        let t0 = world.ctx.svm.get_sysvar::<Clock>().unix_timestamp;
        let mut bench = Self {
            world,
            admin,
            alice,
            bob,
            outsider,
            pool,
            t0,
            cu: Vec::new(),
        };
        let init = client::init_pool(&bench.world, &admin);
        bench.ok("init_pool", init, ADMIN);
        bench
    }

    fn ok(&mut self, label: &str, ix: Instruction, signer: &str) -> u64 {
        let meta = self.world.send_ok(label, vec![ix], signer);
        let cu = program_compute_units(&meta.logs, &vigil::ID);
        self.cu.push((label.to_string(), cu));
        cu
    }

    fn err(&mut self, label: &str, ix: Instruction, signer: &str, code: VigilError) -> Vec<String> {
        let failed = self.world.send_err(label, vec![ix], signer);
        assert_custom_error(label, &failed, 0, error_code(code));
        failed.meta.logs
    }

    fn set_clock(&mut self, unix_timestamp: i64) {
        let mut clock: Clock = self.world.ctx.svm.get_sysvar();
        clock.unix_timestamp = unix_timestamp;
        self.world.ctx.svm.set_sysvar(&clock);
    }

    fn pool_state(&self) -> Pool {
        client::read_account(&self.world, &self.pool.pool)
    }

    fn position(&self, owner: &Pubkey) -> LenderPosition {
        client::read_account(
            &self.world,
            &client::lender_position_address(&self.pool.pool, owner),
        )
    }

    /// The owner's USDC associated token account, created and credited.
    fn usdc_account(&mut self, owner: &Pubkey, signer: &str, amount: u64) -> Pubkey {
        let ata = associated_token_address(owner, &self.world.usdc_mint);
        let create = create_ata_idempotent(owner, owner, &self.world.usdc_mint);
        self.world
            .send_ok("create USDC account", vec![create], signer);
        if amount > 0 {
            self.world.mint_usdc(ata, amount);
        }
        ata
    }

    fn allow(&mut self, owner: &Pubkey) {
        let ix = client::allow_owner(&self.world, &self.admin, owner);
        self.world.send_ok("allow_owner", vec![ix], ADMIN);
    }

    fn lend(&mut self, label: &str, owner: &Pubkey, signer: &str, amount: u64) -> u64 {
        let ata = associated_token_address(owner, &self.world.usdc_mint);
        let ix = client::lend(&self.world, owner, &ata, amount);
        self.ok(label, ix, signer)
    }

    fn lend_ix(&self, owner: &Pubkey, amount: u64) -> Instruction {
        let ata = associated_token_address(owner, &self.world.usdc_mint);
        client::lend(&self.world, owner, &ata, amount)
    }

    fn redeem_ix(&self, owner: &Pubkey, shares: u128) -> Instruction {
        let ata = associated_token_address(owner, &self.world.usdc_mint);
        client::redeem(&self.world, owner, &ata, shares)
    }

    fn usdc(&self, owner: &Pubkey) -> u64 {
        self.world
            .token_amount(&associated_token_address(owner, &self.world.usdc_mint))
    }

    fn vault(&self) -> u64 {
        self.world.token_amount(&self.pool.usdc_vault)
    }

    fn params(&self, edit: impl FnOnce(&mut LendingParams)) -> LendingParams {
        let mut params = self.pool_state().lending;
        edit(&mut params);
        params
    }

    fn print_cu(&self) {
        for (label, cu) in &self.cu {
            println!("CU | {label} | {cu}");
        }
    }
}

// ---------------------------------------------------------------------------
// Lend and redeem
// ---------------------------------------------------------------------------

#[test]
fn init_pool_writes_the_launch_parameters_and_empty_books() {
    let b = Bench::new();
    let pool = b.pool_state();
    assert_eq!(pool.lending, LendingParams::launch());
    assert_eq!(
        pool.lending.max_total_lent,
        200 * USDC,
        "launch cap: $100 to $200"
    );
    assert_eq!(
        (
            pool.lending.max_total_debt,
            pool.lending.max_debt_per_account
        ),
        (0, 0),
        "no borrowing until the admin sets the debt caps"
    );
    assert_eq!(
        pool.lending.max_utilisation_bps, 5_000,
        "borrowing ceiling at 50% by default"
    );
    assert_eq!(pool.ledger, vigil::state::Ledger::new(b.t0));
    assert_eq!(pool.ledger.borrow_index, WAD);
    assert_eq!(pool.pending_admin, Pubkey::default());
    assert!(pool.guarded);

    // Account sizes, discriminator included.
    let sizes = [
        ("Pool", b.world.account_data(&b.pool.pool).len()),
        ("LenderPosition", 8 + LenderPosition::INIT_SPACE),
        ("MarginAccount", 8 + MarginAccount::INIT_SPACE),
    ];
    println!("SIZES | {sizes:?}");
    assert_eq!(
        sizes,
        [
            // 468 before the health slice added `max_utilisation_bps`.
            // MarginAccount 526 (version 3) before the hedging slice added
            // `hedge_floor_bps` (version 4). Pool 470 and MarginAccount 542
            // before the recovery slice added `sweep_slippage_bps` and
            // `recovery` (version 5).
            ("Pool", 472),
            ("LenderPosition", 89),
            ("MarginAccount", 543)
        ]
    );
    assert_eq!(MARGIN_ACCOUNT_V2_LEN, 510);

    // `LenderPosition` is absent from the IDL (see tests/idl.rs): its
    // discriminator, `sha256("account:LenderPosition")[..8]`, is pinned here.
    use anchor_lang::Discriminator;
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(b"account:LenderPosition");
    assert_eq!(LenderPosition::DISCRIMINATOR, &digest[..8]);
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    println!("DISCRIMINATOR | LenderPosition | {hex}");
    assert_eq!(hex, LENDER_POSITION_DISCRIMINATOR_HEX);
}

/// Pinned for the TypeScript client (docs/contracts/program-interface.md).
const LENDER_POSITION_DISCRIMINATOR_HEX: &str = "a562f4ccd19e5813";

#[test]
fn lend_and_redeem_move_usdc_against_shares() {
    let mut b = Bench::new();
    let (alice, bob) = (b.alice, b.bob);
    b.usdc_account(&alice, ALICE, 1_000 * USDC);
    b.usdc_account(&bob, BOB, 1_000 * USDC);
    b.allow(&alice);

    // First deposit: creates the position; 1,000 shares per atom.
    let cu_first = b.lend("lend (creates the position)", &alice, ALICE, 100 * USDC);
    assert_eq!(b.position(&alice).shares, 100_000_000_000);
    let position = b.position(&alice);
    assert_eq!((position.pool, position.owner), (b.pool.pool, alice));
    assert_eq!(b.vault(), 100 * USDC);
    assert_eq!(b.usdc(&alice), 900 * USDC);
    let ledger = b.pool_state().ledger;
    assert_eq!(
        (ledger.cash, ledger.total_shares),
        (100 * USDC, 100_000_000_000)
    );

    let cu_again = b.lend("lend (position exists)", &alice, ALICE, 20 * USDC);
    assert_eq!(b.position(&alice).shares, 120_000_000_000);

    // Half the shares, then the rest: exactly what went in (no debt, no interest).
    let cu_redeem = b.ok("redeem", b.redeem_ix(&alice, 60_000_000_000), ALICE);
    assert_eq!(b.usdc(&alice), 940 * USDC);
    b.ok(
        "redeem the rest",
        b.redeem_ix(&alice, 60_000_000_000),
        ALICE,
    );
    assert_eq!(b.usdc(&alice), 1_000 * USDC);
    assert_eq!(b.vault(), 0);
    let ledger = b.pool_state().ledger;
    assert_eq!((ledger.cash, ledger.total_shares), (0, 0));
    // The position stays open at 0 shares and is used again.
    assert_eq!(b.position(&alice).shares, 0);
    b.err(
        "redeem more than held",
        b.redeem_ix(&alice, 1),
        ALICE,
        VigilError::InsufficientShares,
    );
    b.err(
        "lend 0",
        b.lend_ix(&alice, 0),
        ALICE,
        VigilError::ZeroAmount,
    );
    b.lend("lend again", &alice, ALICE, USDC);
    // Fewer shares than one atom's worth: refused, not burned for nothing.
    b.err(
        "redeem dust",
        b.redeem_ix(&alice, 999),
        ALICE,
        VigilError::ZeroShares,
    );
    assert_eq!(b.position(&alice).shares, 1_000_000_000);

    // Someone without a position cannot redeem.
    b.err(
        "redeem without a position",
        b.redeem_ix(&bob, 1),
        BOB,
        VigilError::LenderPositionInvalid,
    );
    // Alice's position under Bob's signature: the PDA does not match.
    let ata = associated_token_address(&bob, &b.world.usdc_mint);
    let mut ix = client::redeem(&b.world, &bob, &ata, 1);
    ix.accounts[2].pubkey = client::lender_position_address(&b.pool.pool, &alice);
    let failed = b.world.send_err("someone else's position", vec![ix], BOB);
    assert_custom_error("someone else's position", &failed, 0, 2006);

    println!("CU | lend first {cu_first} | lend {cu_again} | redeem {cu_redeem}");
    b.print_cu();
}

#[test]
fn a_position_address_funded_in_advance_does_not_block_the_first_deposit() {
    // Rent-exempt for an empty account (the runtime refuses less), below the
    // position's rent: the creation tops it up.
    const GRIEF_LAMPORTS: u64 = 890_880;
    let mut b = Bench::new();
    let alice = b.alice;
    b.usdc_account(&alice, ALICE, 10 * USDC);
    b.allow(&alice);
    // A griefer sends lamports to Alice's future position address.
    let address = client::lender_position_address(&b.pool.pool, &alice);
    let transfer = Instruction {
        program_id: phoenix_cpi::SYSTEM_PROGRAM_ID,
        accounts: vec![
            solana_instruction::AccountMeta::new(b.outsider, true),
            solana_instruction::AccountMeta::new(address, false),
        ],
        data: {
            let mut data = 2u32.to_le_bytes().to_vec();
            data.extend_from_slice(&GRIEF_LAMPORTS.to_le_bytes());
            data
        },
    };
    b.world.send_ok("grief", vec![transfer], OUTSIDER);
    assert_eq!(b.world.account(&address).unwrap().lamports, GRIEF_LAMPORTS);
    b.lend("lend after the grief", &alice, ALICE, 10 * USDC);
    let account = b.world.account(&address).unwrap();
    assert_eq!(account.owner, vigil::ID);
    assert_eq!(
        account.lamports,
        b.world.ctx.svm.minimum_balance_for_rent_exemption(89)
    );
    assert_eq!(b.position(&alice).shares, 10_000_000_000);
}

// ---------------------------------------------------------------------------
// Caps, switches, allowlist
// ---------------------------------------------------------------------------

#[test]
fn the_lending_cap_is_enforced_on_chain_and_never_blocks_redemption() {
    let mut b = Bench::new();
    let (admin, alice, bob) = (b.admin, b.alice, b.bob);
    b.usdc_account(&alice, ALICE, 1_000 * USDC);
    b.usdc_account(&bob, BOB, 1_000 * USDC);
    b.allow(&alice);
    b.allow(&bob);

    // Launch cap: 200 USDC.
    b.lend("alice 150", &alice, ALICE, 150 * USDC);
    b.err(
        "bob 60",
        b.lend_ix(&bob, 60 * USDC),
        BOB,
        VigilError::LendCapExceeded,
    );
    b.lend("bob 50", &bob, BOB, 50 * USDC);
    b.err(
        "bob 1 more",
        b.lend_ix(&bob, 1),
        BOB,
        VigilError::LendCapExceeded,
    );

    // Lowered below the current level: deposits stop, redemptions continue.
    let lower = b.params(|p| p.max_total_lent = 100 * USDC);
    let cu_set = b.ok(
        "set_lending_params",
        client::set_lending_params(&b.world, &admin, lower),
        ADMIN,
    );
    assert_eq!(b.pool_state().lending, lower);
    b.err(
        "bob under the lowered cap",
        b.lend_ix(&bob, 1),
        BOB,
        VigilError::LendCapExceeded,
    );
    let alice_shares = b.position(&alice).shares;
    b.ok(
        "alice redeems a third",
        b.redeem_ix(&alice, alice_shares / 3),
        ALICE,
    );
    b.err(
        "still above",
        b.lend_ix(&bob, 1),
        BOB,
        VigilError::LendCapExceeded,
    );
    let rest = b.position(&alice).shares;
    b.ok("alice redeems the rest", b.redeem_ix(&alice, rest), ALICE);
    assert_eq!(b.usdc(&alice), 1_000 * USDC);
    // 50 USDC left, cap 100: room for 50.
    b.lend("bob 50 under the new cap", &bob, BOB, 50 * USDC);
    b.err(
        "bob at the cap",
        b.lend_ix(&bob, 1),
        BOB,
        VigilError::LendCapExceeded,
    );

    // The setter: admin only, bounds checked on write, nothing written on refusal.
    let before = b.pool_state().lending;
    b.err(
        "outsider sets params",
        client::set_lending_params(&b.world, &b.outsider, before),
        OUTSIDER,
        VigilError::NotPoolAdmin,
    );
    for (label, params, code) in [
        (
            "kink 0",
            b.params(|p| p.curve.kink_utilisation_bps = 0),
            VigilError::InvalidRateCurve,
        ),
        (
            "kink 100%",
            b.params(|p| p.curve.kink_utilisation_bps = 10_000),
            VigilError::InvalidRateCurve,
        ),
        (
            "rate above 100% a year",
            b.params(|p| {
                p.curve.base_rate_bps = 2_000;
                p.curve.slope_below_bps = 4_000;
                p.curve.slope_above_bps = 4_001;
            }),
            VigilError::InvalidRateCurve,
        ),
        (
            "reserve factor above 1",
            b.params(|p| p.reserve_factor_bps = 10_001),
            VigilError::ReserveFactorAboveOne,
        ),
        (
            "lent cap above the limit",
            b.params(|p| p.max_total_lent = CAP_LIMIT + 1),
            VigilError::CapAboveLimit,
        ),
        (
            "debt cap above the limit",
            b.params(|p| p.max_total_debt = CAP_LIMIT + 1),
            VigilError::CapAboveLimit,
        ),
        (
            "account cap above the limit",
            b.params(|p| p.max_debt_per_account = CAP_LIMIT + 1),
            VigilError::CapAboveLimit,
        ),
    ] {
        b.err(
            label,
            client::set_lending_params(&b.world, &admin, params),
            ADMIN,
            code,
        );
    }
    assert_eq!(b.pool_state().lending, before);
    // Positive control at the bounds.
    let at_bounds = b.params(|p| {
        p.curve.base_rate_bps = 2_000;
        p.curve.slope_below_bps = 4_000;
        p.curve.slope_above_bps = 4_000;
        p.curve.kink_utilisation_bps = 9_999;
        p.reserve_factor_bps = 10_000;
        p.max_total_lent = CAP_LIMIT;
        p.max_total_debt = CAP_LIMIT;
        p.max_debt_per_account = CAP_LIMIT;
    });
    b.ok(
        "params at the bounds",
        client::set_lending_params(&b.world, &admin, at_bounds),
        ADMIN,
    );
    assert_eq!(b.pool_state().lending, at_bounds);
    println!("CU | set_lending_params | {cu_set}");
    b.print_cu();
}

#[test]
fn guarded_launch_and_pause_switches_gate_lending_only() {
    let mut b = Bench::new();
    let (admin, alice, bob) = (b.admin, b.alice, b.bob);
    b.usdc_account(&alice, ALICE, 100 * USDC);
    b.usdc_account(&bob, BOB, 100 * USDC);

    // Guarded: an allowlist entry is required to lend.
    b.err(
        "not allowlisted",
        b.lend_ix(&alice, USDC),
        ALICE,
        VigilError::NotAllowlisted,
    );
    b.allow(&alice);
    b.lend("allowlisted", &alice, ALICE, 10 * USDC);
    // Revoked: no more deposits, redemption still works.
    let revoke = client::revoke_owner(&b.world, &admin, &alice);
    b.world.send_ok("revoke", vec![revoke], ADMIN);
    b.err(
        "revoked",
        b.lend_ix(&alice, USDC),
        ALICE,
        VigilError::NotAllowlisted,
    );
    let half = b.position(&alice).shares / 2;
    b.ok("redeem after revocation", b.redeem_ix(&alice, half), ALICE);

    // Not guarded: anyone lends.
    let open = client::set_pool_switches(&b.world, &admin, false, false, false);
    b.world.send_ok("unguard", vec![open], ADMIN);
    b.lend("bob, pool not guarded", &bob, BOB, 10 * USDC);

    // Deposits paused: lending refused, redemption never paused.
    let pause = client::set_pool_switches(&b.world, &admin, false, true, false);
    b.world.send_ok("pause", vec![pause], ADMIN);
    b.err(
        "lend while paused",
        b.lend_ix(&bob, USDC),
        BOB,
        VigilError::LendingPaused,
    );
    let bob_shares = b.position(&bob).shares;
    b.ok("redeem while paused", b.redeem_ix(&bob, bob_shares), BOB);
    let alice_shares = b.position(&alice).shares;
    b.ok(
        "redeem while paused and revoked",
        b.redeem_ix(&alice, alice_shares),
        ALICE,
    );
    assert_eq!((b.usdc(&alice), b.usdc(&bob)), (100 * USDC, 100 * USDC));
    // Borrowing pause alone does not touch lending.
    let borrow_paused = client::set_pool_switches(&b.world, &admin, false, false, true);
    b.world
        .send_ok("borrowing paused", vec![borrow_paused], ADMIN);
    b.lend("lend while borrowing is paused", &bob, BOB, USDC);
}

// ---------------------------------------------------------------------------
// First depositor, donations
// ---------------------------------------------------------------------------

#[test]
fn the_first_depositor_attack_fails_and_donations_are_not_captured() {
    let mut b = Bench::new();
    let (admin, alice, bob) = (b.admin, b.alice, b.bob);
    let open = client::set_pool_switches(&b.world, &admin, false, false, false);
    b.world.send_ok("unguard", vec![open], ADMIN);
    // Raise the cap so that the donation could matter if it were counted.
    let params = b.params(|p| p.max_total_lent = 10_000 * USDC);
    b.ok(
        "raise cap",
        client::set_lending_params(&b.world, &admin, params),
        ADMIN,
    );
    let attacker = bob;
    let victim = alice;
    b.usdc_account(&attacker, BOB, 1_001 * USDC);
    b.usdc_account(&victim, ALICE, 100 * USDC);

    // 1. The attacker lends 1 atom: 1,000 shares.
    b.lend("attacker lends 1 atom", &attacker, BOB, 1);
    assert_eq!(b.position(&attacker).shares, 1_000);
    // 2. The attacker sends 1,000 USDC straight to the pool's USDC account.
    let donation = 1_000 * USDC;
    let ata = associated_token_address(&attacker, &b.world.usdc_mint);
    let transfer = Instruction {
        program_id: phoenix_cpi::SPL_TOKEN_PROGRAM_ID,
        accounts: vec![
            solana_instruction::AccountMeta::new(ata, false),
            solana_instruction::AccountMeta::new(b.pool.usdc_vault, false),
            solana_instruction::AccountMeta::new_readonly(attacker, true),
        ],
        data: {
            let mut data = vec![3u8]; // SPL Token Transfer
            data.extend_from_slice(&donation.to_le_bytes());
            data
        },
    };
    b.world.send_ok("donation", vec![transfer], BOB);
    assert_eq!(b.vault(), donation + 1);
    assert_eq!(
        b.pool_state().ledger.cash,
        1,
        "the books ignore the donation"
    );
    // 3. The victim lends 100 USDC and is priced as if nothing had been donated.
    b.lend("victim lends", &victim, ALICE, 100 * USDC);
    assert_eq!(b.position(&victim).shares, 100_000_000_000);
    // 4. Both redeem: the victim gets its 100 USDC, the attacker its atom.
    let shares = b.position(&victim).shares;
    b.ok("victim redeems", b.redeem_ix(&victim, shares), ALICE);
    assert_eq!(b.usdc(&victim), 100 * USDC);
    b.ok("attacker redeems", b.redeem_ix(&attacker, 1_000), BOB);
    assert_eq!(
        b.usdc(&attacker),
        USDC,
        "1,001 USDC − 1 atom − 1,000 donated + 1 atom back: the donation stays in the account"
    );
    assert_eq!(b.vault(), donation);
    let ledger = b.pool_state().ledger;
    assert_eq!((ledger.cash, ledger.total_shares), (0, 0));
    // A newcomer after the donation gets back what it put in, not more.
    let outsider = b.outsider;
    b.usdc_account(&outsider, OUTSIDER, 50 * USDC);
    b.lend("newcomer", &outsider, OUTSIDER, 50 * USDC);
    let shares = b.position(&outsider).shares;
    b.ok("newcomer redeems", b.redeem_ix(&outsider, shares), OUTSIDER);
    assert_eq!(b.usdc(&outsider), 50 * USDC);
}

// ---------------------------------------------------------------------------
// Redemption limited by the cash on hand
// ---------------------------------------------------------------------------

#[test]
fn redemption_is_limited_by_the_cash_while_usdc_is_on_phoenix() {
    use vigil_tests::desk::{Desk, SEEDS};
    // 150 USDC lent; a borrower with 100 TSLAx of collateral, linked.
    let mut d = Desk::new(150 * USDC);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * 100_000_000);
    d.set_deposit_cooldown(0);
    let (admin, lender) = (d.admin, d.lender);
    let mut params = d.pool_state().lending;
    params.max_utilisation_bps = 8_000;
    d.ok(
        "ceiling 80%",
        client::set_lending_params(&d.world, &admin, params),
        SEEDS.admin,
    );

    // The owner borrows 100 USDC: they leave for the trading account and the
    // books follow (debt, not cash). The account holds 50.
    d.ok("borrow 100", d.borrow_ix(100 * USDC), SEEDS.user);
    let vault = |d: &Desk| d.world.token_amount(&d.pool.usdc_vault);
    assert_eq!(vault(&d), 50 * USDC);
    let pool = d.pool_state();
    assert_eq!(pool.ledger.cash, 50 * USDC);
    assert_eq!(d.margin_state().debt_shares, pool.ledger.total_debt_shares);
    assert!(pool.ledger.total_debt_shares > 0);

    let position = |d: &Desk| -> LenderPosition {
        client::read_account(
            &d.world,
            &client::lender_position_address(&d.pool.pool, &lender),
        )
    };
    let redeem = |d: &Desk, shares: u128| client::redeem(&d.world, &lender, &d.lender_usdc, shares);
    // Redeeming everything is refused, and the logs say how much is available.
    let all = position(&d).shares;
    let failed = d
        .world
        .send_err("redeem all", vec![redeem(&d, all)], SEEDS.lender);
    assert_custom_error(
        "redeem all",
        &failed,
        0,
        error_code(VigilError::InsufficientPoolCash),
    );
    assert!(
        logs_contain(
            &failed.meta.logs,
            "50000000 USDC atoms available for redemption now"
        ),
        "{}",
        failed.meta.logs.join("\n")
    );
    // A partial redemption up to the cash works.
    let a_third = all / 3; // 50 USDC
    d.ok("redeem 50", redeem(&d, a_third), SEEDS.lender);
    assert_eq!(
        (d.world.token_amount(&d.lender_usdc), vault(&d)),
        (50 * USDC, 0)
    );
    let failed = d.world.send_err(
        "redeem with the account empty",
        vec![redeem(&d, 1_000_000)],
        SEEDS.lender,
    );
    assert_custom_error(
        "empty",
        &failed,
        0,
        error_code(VigilError::InsufficientPoolCash),
    );
    assert!(logs_contain(
        &failed.meta.logs,
        "Vigil: 0 USDC atoms available"
    ));

    // The USDC comes back from Phoenix as a repayment (no fee on the
    // fixture): redemption resumes.
    d.ok(
        "repay 100 from the trading account",
        d.repay_ix(100 * USDC, vigil::RepaySource::TradeAccount),
        SEEDS.user,
    );
    assert_eq!(vault(&d), 100 * USDC);
    assert_eq!(d.pool_state().ledger.total_debt_shares, 0);
    let rest = position(&d).shares;
    d.ok("redeem the rest", redeem(&d, rest), SEEDS.lender);
    assert_eq!(
        (d.world.token_amount(&d.lender_usdc), vault(&d)),
        (150 * USDC, 0)
    );
}

// ---------------------------------------------------------------------------
// Accrual
// ---------------------------------------------------------------------------

#[test]
fn accrue_is_permissionless_idempotent_and_charged_at_the_old_rate_before_a_change() {
    let mut b = Bench::new();
    let (admin, alice, outsider) = (b.admin, b.alice, b.outsider);
    b.usdc_account(&alice, ALICE, 100 * USDC);
    b.allow(&alice);
    b.lend("lend", &alice, ALICE, 100 * USDC);
    let t0 = b.t0;

    // One day later, anyone accrues. No debt: utilisation 0, base rate 2%.
    let day = 86_400;
    b.set_clock(t0 + day);
    let before = b.pool_state();
    let cu = b.ok("accrue", client::accrue(&b.world, &outsider), OUTSIDER);
    let after = b.pool_state();
    let mut expected = before.ledger;
    lending::accrue(&mut expected, &before.lending, t0 + day).unwrap();
    assert_eq!(after.ledger, expected, "on chain = the pure function");
    let growth = (WAD * 200 * day as u128).div_ceil(10_000 * u128::from(SECONDS_PER_YEAR));
    assert_eq!(after.ledger.borrow_index, WAD + growth, "closed form");
    assert_eq!(after.ledger.last_accrual_ts, t0 + day);

    // Twice in the same second: the account's bytes do not change.
    let bytes = b.world.account_data(&b.pool.pool);
    // A new slot, same unix timestamp (no fixture price refresh: see `t0`).
    let slot = b.world.slot();
    b.world.ctx.svm.warp_to_slot(slot + 1);
    b.set_clock(t0 + day);
    b.ok(
        "accrue again, same second",
        client::accrue(&b.world, &alice),
        ALICE,
    );
    assert_eq!(b.world.account_data(&b.pool.pool), bytes);
    // A clock going back does not move the books either.
    b.set_clock(t0);
    let bob = b.bob;
    b.ok("accrue, clock back", client::accrue(&b.world, &bob), BOB);
    assert_eq!(b.world.account_data(&b.pool.pool), bytes);

    // Without debt the lenders' value does not move: a year later the deposit
    // comes back exactly.
    b.set_clock(t0 + day + SECONDS_PER_YEAR as i64);
    let shares = b.position(&alice).shares;
    let mut probe = b.pool_state().ledger;
    lending::accrue(
        &mut probe,
        &b.pool_state().lending,
        t0 + day + SECONDS_PER_YEAR as i64,
    )
    .unwrap();
    assert_eq!(
        lending::share_value(&probe, shares).unwrap(),
        u128::from(100 * USDC)
    );

    // A rate change is accrued at the old rate first: a year at 2% (from
    // t0 + day), then the new curve applies from now.
    let index_before = b.pool_state().ledger.borrow_index;
    let new = b.params(|p| p.curve.base_rate_bps = 1_000);
    b.ok(
        "set_lending_params",
        client::set_lending_params(&b.world, &admin, new),
        ADMIN,
    );
    let ledger = b.pool_state().ledger;
    // index · 2%, rounded up (the index always rounds for the pool).
    assert_eq!(
        ledger.borrow_index,
        index_before + index_before.div_ceil(50),
        "2% for one year"
    );
    assert_eq!(ledger.last_accrual_ts, t0 + day + SECONDS_PER_YEAR as i64);

    // `lend` and `redeem` with an accrual inside (a day later each): the
    // compute units of the 256-bit division, and still no value created
    // or lost without debt.
    let later = t0 + 2 * day + SECONDS_PER_YEAR as i64;
    b.set_clock(later);
    b.usdc_account(&alice, ALICE, 10 * USDC);
    let cu_lend = b.lend("lend, accruing one day", &alice, ALICE, 10 * USDC);
    b.set_clock(later + day);
    let all = b.position(&alice).shares;
    let cu_redeem = b.ok("redeem, accruing one day", b.redeem_ix(&alice, all), ALICE);
    assert_eq!(b.usdc(&alice), 110 * USDC);
    assert!(b.pool_state().ledger.borrow_index > ledger.borrow_index);
    println!("CU | lend, accruing | {cu_lend}");
    println!("CU | redeem, accruing | {cu_redeem}");
    println!("CU | accrue | {cu}");
    b.print_cu();
}

// ---------------------------------------------------------------------------
// Admin transfer
// ---------------------------------------------------------------------------

#[test]
fn the_admin_is_transferred_in_two_steps() {
    let mut b = Bench::new();
    let (admin, alice, bob, outsider) = (b.admin, b.alice, b.bob, b.outsider);

    b.err(
        "outsider proposes",
        client::propose_admin(&b.world, &outsider, &outsider),
        OUTSIDER,
        VigilError::NotPoolAdmin,
    );
    b.err(
        "accept with nothing proposed",
        client::accept_admin(&b.world, &alice),
        ALICE,
        VigilError::NotPendingAdmin,
    );
    let cu_propose = b.ok(
        "propose alice",
        client::propose_admin(&b.world, &admin, &alice),
        ADMIN,
    );
    assert_eq!(b.pool_state().pending_admin, alice);
    b.err(
        "bob accepts",
        client::accept_admin(&b.world, &bob),
        BOB,
        VigilError::NotPendingAdmin,
    );
    // Replaced by the current admin.
    b.ok(
        "propose bob instead",
        client::propose_admin(&b.world, &admin, &bob),
        ADMIN,
    );
    b.err(
        "alice accepts a replaced proposal",
        client::accept_admin(&b.world, &alice),
        ALICE,
        VigilError::NotPendingAdmin,
    );
    // Until it is accepted, the old admin is still the admin.
    assert_eq!(b.pool_state().admin, admin);
    let cu_accept = b.ok("bob accepts", client::accept_admin(&b.world, &bob), BOB);
    let pool = b.pool_state();
    assert_eq!((pool.admin, pool.pending_admin), (bob, Pubkey::default()));

    // The old admin has lost every admin instruction; the new one has them.
    b.err(
        "old admin sets switches",
        client::set_pool_switches(&b.world, &admin, true, false, false),
        ADMIN,
        VigilError::NotPoolAdmin,
    );
    b.err(
        "old admin proposes",
        client::propose_admin(&b.world, &admin, &admin),
        ADMIN,
        VigilError::NotPoolAdmin,
    );
    b.ok(
        "new admin sets switches",
        client::set_pool_switches(&b.world, &bob, true, false, false),
        BOB,
    );
    // Cancelled with the default key.
    b.ok(
        "propose outsider",
        client::propose_admin(&b.world, &bob, &outsider),
        BOB,
    );
    b.ok(
        "cancel",
        client::propose_admin(&b.world, &bob, &Pubkey::default()),
        BOB,
    );
    b.err(
        "accept a cancelled proposal",
        client::accept_admin(&b.world, &outsider),
        OUTSIDER,
        VigilError::NotPendingAdmin,
    );
    assert_eq!(b.pool_state().admin, bob);
    println!("CU | propose_admin | {cu_propose}");
    println!("CU | accept_admin | {cu_accept}");
}

// ---------------------------------------------------------------------------
// Margin account layout version 3
// ---------------------------------------------------------------------------

#[test]
fn a_version_2_margin_account_is_migrated_to_version_3_and_keeps_its_positions() {
    let mut b = Bench::new();
    let (alice, bob) = (b.alice, b.bob);
    b.allow(&bob);
    let open = client::open_margin_account(&b.world, &bob);
    b.world.send_ok("open_margin_account", vec![open], BOB);
    let keys = MarginKeys::derive(&b.pool.pool, &bob);
    let fresh: MarginAccount = client::read_account(&b.world, &keys.margin_account);
    assert_eq!(fresh.layout_version, MARGIN_LAYOUT_VERSION);
    assert_eq!(fresh.debt_shares, 0);

    // Forge what the collateral-side program left: version 2, 510 bytes,
    // with positions and counters set.
    let mut account = b.world.account(&keys.margin_account).unwrap();
    let mut margin = MarginAccount::try_deserialize(&mut account.data.as_slice()).unwrap();
    margin.usdc_funded = 9;
    margin.usdc_defunded = 9;
    margin.positions[0] = CollateralPosition {
        mint: Pubkey::new_from_array([3; 32]),
        amount: 1_234,
    };
    margin.positions[5] = CollateralPosition {
        mint: Pubkey::new_from_array([4; 32]),
        amount: 77,
    };
    margin.debt_shares = 0;
    let mut data = Vec::new();
    margin.try_serialize(&mut data).unwrap();
    data.truncate(MARGIN_ACCOUNT_V2_LEN);
    data[MARGIN_ACCOUNT_V1_LEN] = 2;
    let v2 = data.clone();
    account.data = data;
    account.lamports = b
        .world
        .ctx
        .svm
        .minimum_balance_for_rent_exemption(MARGIN_ACCOUNT_V2_LEN);
    b.world.set_account(keys.margin_account, account.clone());

    // Unreadable by any instruction that loads a MarginAccount until migrated.
    let link = client::link_phoenix(&b.world, &bob);
    let failed = b.world.send_err("link a v2 account", vec![link], BOB);
    assert_custom_error(
        "link a v2 account",
        &failed,
        0,
        ANCHOR_ACCOUNT_DID_NOT_DESERIALIZE,
    );

    // A 510-byte account whose layout byte is not 2 is refused.
    let mut wrong = account.clone();
    wrong.data[MARGIN_ACCOUNT_V1_LEN] = 3;
    b.world.set_account(keys.margin_account, wrong);
    b.err(
        "510 bytes, layout byte 3",
        client::migrate_margin_account(&b.world, &alice, &bob),
        ALICE,
        VigilError::MarginAccountInvalid,
    );
    b.world.set_account(keys.margin_account, account);

    // Anyone may pay for the migration.
    let cu = b.ok(
        "migrate v2 -> v3",
        client::migrate_margin_account(&b.world, &alice, &bob),
        ALICE,
    );
    let migrated = b.world.account(&keys.margin_account).unwrap();
    assert_eq!(migrated.data.len(), 8 + MarginAccount::INIT_SPACE);
    assert_eq!(
        migrated.lamports,
        b.world
            .ctx
            .svm
            .minimum_balance_for_rent_exemption(8 + MarginAccount::INIT_SPACE)
    );
    // Every byte kept except the layout byte; the debt is zero.
    assert_eq!(
        &migrated.data[..MARGIN_ACCOUNT_V1_LEN],
        &v2[..MARGIN_ACCOUNT_V1_LEN]
    );
    assert_eq!(
        &migrated.data[MARGIN_ACCOUNT_V1_LEN + 1..MARGIN_ACCOUNT_V2_LEN],
        &v2[MARGIN_ACCOUNT_V1_LEN + 1..]
    );
    let m: MarginAccount = client::read_account(&b.world, &keys.margin_account);
    // Since the recovery slice the migration goes to version 5 in one step
    // (version 3's `debt_shares`, version 4's floors, both zero, and
    // version 5's recovery state, `Active`).
    assert_eq!(m.layout_version, 5);
    assert_eq!(m.debt_shares, 0);
    assert_eq!(m.hedge_floor_bps, [0; 8]);
    assert_eq!(m.recovery, vigil::RecoveryState::Active);
    assert_eq!(m.positions, margin.positions);
    assert_eq!((m.usdc_funded, m.usdc_defunded), (9, 9));
    b.err(
        "migrate twice",
        client::migrate_margin_account(&b.world, &alice, &bob),
        ALICE,
        VigilError::MarginAlreadyMigrated,
    );
    println!("CU | migrate_margin_account (v2 -> v3) | {cu}");
}
