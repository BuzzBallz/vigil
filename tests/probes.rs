//! Facts about the mainnet Ember and Phoenix binaries that Vigil's token
//! routing is built on. No Vigil program is loaded here: every instruction is
//! a top-level one signed by an ordinary keypair.
//!
//! They answer one design question: which token accounts must belong to
//! which signer? The answer shapes `fund_trade` and `defund` (three CPIs
//! each, with a pool-owned PhUSD transit account and a PhUSD account owned by
//! the trade authority).

use phoenix_cpi::ix::{self, TraderIndex};
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use vigil_tests::harness::{assert_custom_error, World, PAYER};

/// Ember: "Input token account owner mismatch".
const EMBER_INPUT_OWNER_MISMATCH: u32 = 6024;
/// Ember: "Output token account owner mismatch".
const EMBER_OUTPUT_OWNER_MISMATCH: u32 = 6025;
/// Phoenix: `AccountTokenOwnerMismatch`.
const PHOENIX_TOKEN_OWNER_MISMATCH: u32 = 269;
/// Byte offset of the deposit cooldown (u64, slots) in Phoenix's global configuration.
const GLOBAL_CONFIG_DEPOSIT_COOLDOWN_OFFSET: usize = 512;

const USDC: u64 = 1_000_000;

/// A plain SPL token account at a keypair address: deliberately NOT an
/// associated token account, like the seed-derived accounts Vigil uses.
fn create_token_account(world: &mut World, seed: &str, mint: &Pubkey, owner: &Pubkey) -> Pubkey {
    let payer = world.ctx.signer_pubkey(PAYER);
    let account = world.add_signer(seed, 0);
    let rent = world.ctx.svm.minimum_balance_for_rent_exemption(165);

    let mut create_data = 0u32.to_le_bytes().to_vec(); // SystemInstruction::CreateAccount
    create_data.extend_from_slice(&rent.to_le_bytes());
    create_data.extend_from_slice(&165u64.to_le_bytes());
    create_data.extend_from_slice(phoenix_cpi::SPL_TOKEN_PROGRAM_ID.as_ref());
    let create = Instruction {
        program_id: phoenix_cpi::SYSTEM_PROGRAM_ID,
        accounts: vec![
            AccountMeta::new(payer, true),
            AccountMeta::new(account, true),
        ],
        data: create_data,
    };

    let mut init_data = vec![18u8]; // TokenInstruction::InitializeAccount3
    init_data.extend_from_slice(owner.as_ref());
    let init = Instruction {
        program_id: phoenix_cpi::SPL_TOKEN_PROGRAM_ID,
        accounts: vec![
            AccountMeta::new(account, false),
            AccountMeta::new_readonly(*mint, false),
        ],
        data: init_data,
    };
    world.send_ok("create token account", vec![create, init], PAYER);
    assert_eq!(world.token_owner(&account), *owner);
    account
}

struct Party {
    seed: &'static str,
    key: Pubkey,
    usdc: Pubkey,
    phusd: Pubkey,
}

fn party(world: &mut World, seed: &'static str) -> Party {
    let key = world.add_signer(seed, 10_000_000_000);
    let (usdc_mint, phusd_mint) = (world.usdc_mint, world.phusd_mint);
    let usdc = create_token_account(world, &format!("{seed}-usdc"), &usdc_mint, &key);
    let phusd = create_token_account(world, &format!("{seed}-phusd"), &phusd_mint, &key);
    Party {
        seed,
        key,
        usdc,
        phusd,
    }
}

#[test]
fn ember_requires_its_signer_to_own_both_token_accounts() {
    let mut world = World::phoenix_only();
    let (usdc, phusd) = (world.usdc_mint, world.phusd_mint);
    let s = party(&mut world, "probe-s");
    let t = party(&mut world, "probe-t");
    world.mint_usdc(s.usdc, 1_000 * USDC);

    // Deposit: USDC owned by the signer, PhUSD account owned by someone else.
    let cross = ix::ember_deposit(&s.key, &usdc, &phusd, &s.usdc, &t.phusd, 100 * USDC);
    let failed = world.send_err(
        "ember deposit to a foreign PhUSD account",
        vec![cross],
        s.seed,
    );
    assert_custom_error("deposit", &failed, 0, EMBER_OUTPUT_OWNER_MISMATCH);
    assert_eq!(world.token_amount(&s.usdc), 1_000 * USDC);
    assert_eq!(world.token_amount(&t.phusd), 0);

    // Positive control: both accounts owned by the signer, neither an ATA.
    let own = ix::ember_deposit(&s.key, &usdc, &phusd, &s.usdc, &s.phusd, 100 * USDC);
    world.send_ok("ember deposit with own accounts", vec![own], s.seed);
    assert_eq!(world.token_amount(&s.usdc), 900 * USDC);
    assert_eq!(
        world.token_amount(&s.phusd),
        100 * USDC,
        "Ember converts one to one"
    );

    // Withdraw: PhUSD owned by the signer, USDC account owned by someone else.
    let cross = ix::ember_withdraw(&s.key, &usdc, &phusd, &t.usdc, &s.phusd, Some(40 * USDC));
    let failed = world.send_err(
        "ember withdraw to a foreign USDC account",
        vec![cross],
        s.seed,
    );
    assert_custom_error("withdraw", &failed, 0, EMBER_INPUT_OWNER_MISMATCH);
    assert_eq!(world.token_amount(&t.usdc), 0);
    assert_eq!(world.token_amount(&s.phusd), 100 * USDC);

    // Positive control, with an explicit amount and with `None` (everything).
    let some = ix::ember_withdraw(&s.key, &usdc, &phusd, &s.usdc, &s.phusd, Some(40 * USDC));
    world.send_ok("ember withdraw Some", vec![some], s.seed);
    assert_eq!(world.token_amount(&s.usdc), 940 * USDC);
    assert_eq!(world.token_amount(&s.phusd), 60 * USDC);
    let all = ix::ember_withdraw(&s.key, &usdc, &phusd, &s.usdc, &s.phusd, None);
    world.send_ok("ember withdraw None", vec![all], s.seed);
    assert_eq!(world.token_amount(&s.usdc), 1_000 * USDC);
    assert_eq!(world.token_amount(&s.phusd), 0);
}

#[test]
fn phoenix_requires_the_authority_to_own_the_phusd_token_account() {
    let mut world = World::phoenix_only();
    let (usdc, phusd) = (world.usdc_mint, world.phusd_mint);
    let s = party(&mut world, "probe-s");
    let t = party(&mut world, "probe-t");
    let payer = world.ctx.signer_pubkey(PAYER);
    let index = TraderIndex::HEADERS_ONLY;

    // The fixture's deposit cooldown, which the scenario tests step over.
    let global_config = world.account_data(&phoenix_cpi::PHOENIX_GLOBAL_CONFIG);
    let cooldown = u64::from_le_bytes(
        global_config
            [GLOBAL_CONFIG_DEPOSIT_COOLDOWN_OFFSET..GLOBAL_CONFIG_DEPOSIT_COOLDOWN_OFFSET + 8]
            .try_into()
            .expect("8 bytes"),
    );
    assert_eq!(
        cooldown, 150,
        "fixture deposit cooldown in slots (mainnet: 0)"
    );

    // Both parties hold PhUSD; only T has a trader account.
    for p in [&s, &t] {
        world.mint_usdc(p.usdc, 200 * USDC);
        let wrap = ix::ember_deposit(&p.key, &usdc, &phusd, &p.usdc, &p.phusd, 200 * USDC);
        world.send_ok("wrap", vec![wrap], p.seed);
    }
    let t_trader = phoenix_cpi::find_trader_account(&t.key, 0, 0).0;
    let register = ix::register_trader(&payer, &t.key, &t_trader, 128, 0, 0, 0);
    world.send_ok("register", vec![register], PAYER);

    // Deposit signed by T from a PhUSD account owned by S.
    let foreign = ix::deposit_funds(
        &t.key,
        &s.phusd,
        &t_trader,
        &world.phusd_global_vault,
        index,
        None,
        50 * USDC,
    );
    let failed = world.send_err(
        "deposit from a foreign PhUSD account",
        vec![foreign],
        t.seed,
    );
    assert_custom_error("deposit", &failed, 0, PHOENIX_TOKEN_OWNER_MISMATCH);
    assert_eq!(world.trader(&t_trader).quote_lot_collateral, 0);

    // Positive control: T's own (non-associated) PhUSD account.
    let own = ix::deposit_funds(
        &t.key,
        &t.phusd,
        &t_trader,
        &world.phusd_global_vault,
        index,
        None,
        50 * USDC,
    );
    world.send_ok("deposit from own PhUSD account", vec![own], t.seed);
    assert_eq!(
        world.trader(&t_trader).quote_lot_collateral,
        50 * USDC as i64
    );
    assert_eq!(world.token_amount(&t.phusd), 150 * USDC);

    world.warp_by(cooldown + 1);

    // Withdraw signed by T to a PhUSD account owned by S.
    let withdraw_to = |world: &World, destination: &Pubkey| {
        ix::withdraw_funds(
            &t.key,
            &t_trader,
            &world.perp_asset_map,
            &world.phusd_global_vault,
            destination,
            index,
            &world.withdraw_queue,
            20 * USDC,
        )
    };
    let foreign = withdraw_to(&world, &s.phusd);
    let failed = world.send_err("withdraw to a foreign PhUSD account", vec![foreign], t.seed);
    assert_custom_error("withdraw", &failed, 0, PHOENIX_TOKEN_OWNER_MISMATCH);
    assert_eq!(world.token_amount(&s.phusd), 200 * USDC);
    assert_eq!(
        world.trader(&t_trader).quote_lot_collateral,
        50 * USDC as i64
    );

    // Positive control. On the fixture the withdrawal is paid in full (no fee).
    let own = withdraw_to(&world, &t.phusd);
    world.send_ok("withdraw to own PhUSD account", vec![own], t.seed);
    assert_eq!(
        world.trader(&t_trader).quote_lot_collateral,
        30 * USDC as i64
    );
    assert_eq!(world.token_amount(&t.phusd), 170 * USDC);
}
