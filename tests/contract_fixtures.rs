//! Byte-exact fixtures of the program's accounts and calls, for clients
//! written in another language (the TypeScript client and the keeper).
//!
//! Two flows run on LiteSVM against the mainnet Phoenix binaries, on the
//! desk of `vigil_tests::desk` (TSLAx listed on the fixture's SOL perp at
//! $150; Phoenix's deposit cooldown at mainnet's 0):
//!
//! 1. **Borrower and weekend hedge**: 100 TSLAx deposited, `view_collateral`,
//!    `borrow`, `view_health`, `repay` from the wallet and from the trading
//!    account, `withdraw_from_trade`; then Friday 19:50 ET (the `PRE`
//!    window before the weekend), where the account fails maintenance and a
//!    keeper's `rebalance_hedge` places the short.
//! 2. **Recovery**: the same deposit and loan, the owner long SOL on its
//!    trading account, then SOL gaps to $100: `sweep` step A (revoke),
//!    step B on SOL (close the long), step C (cash to the debt), then
//!    `liquidate` in `OPEN`.
//! 3. **Unwind**: TSLAx falls to $145; one transaction sells 20
//!    TSLAx to a market stand-in and repays: `begin_unwind`, two token
//!    transfers, `repay`, `end_unwind`.
//! 4. **Hedge cash**: a keeper's hedge, a one-shot unwind, the orphaned
//!    short released, then the owner's `withdraw_from_hedge`.
//!
//! Every call is recorded as sent: program id, instruction data, and each
//! account meta with its signer and writable flags and a name. Names of the
//! declared accounts come from the committed IDL (nested groups flattened as
//! `cash.usdc_vault`); remaining accounts are named by what they are
//! (position pairs, Phoenix's trader index lists). Account bytes are taken
//! at named steps, with return data of the views and the events.
//!
//! Addresses: program ids and Phoenix's or Ember's fixed accounts are the
//! mainnet ones; PDAs derive from the fixture's USDC mint and the desk's
//! actors, so they differ from mainnet's while the layout is the same.
//!
//! The test compares with the committed files and fails on any difference
//! (a layout or account-list change is then visible in review). Regenerate:
//!
//! ```text
//! VIGIL_UPDATE_FIXTURES=1 cargo test -p vigil-tests --test contract_fixtures
//! ```

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use litesvm::types::TransactionMetadata;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use vigil::events::sweep_step;
use vigil_tests::client;
use vigil_tests::desk::{utc, Desk, SEEDS, USDC};
use vigil_tests::harness::{compute_unit_limit, program_compute_units, repo_root, vigil_so_path};
use vigil_tests::mints::MintFixture;

/// One TSLAx (8 decimals).
const TSLA: u64 = 100_000_000;
const UPDATE_ENV: &str = "VIGIL_UPDATE_FIXTURES";

fn fixtures_dir() -> PathBuf {
    repo_root().join("docs/contracts/fixtures")
}

// ---------------------------------------------------------------------------
// Encoding
// ---------------------------------------------------------------------------

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

// ---------------------------------------------------------------------------
// Names of account metas
// ---------------------------------------------------------------------------

/// One declared account of an instruction in the IDL, nested groups flattened.
struct IdlAccount {
    name: String,
    address: Option<String>,
}

fn flatten(items: &[Value], prefix: &str, out: &mut Vec<IdlAccount>) {
    for item in items {
        let name = item["name"].as_str().expect("IDL account name");
        let full = if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}.{name}")
        };
        match item.get("accounts").and_then(Value::as_array) {
            Some(nested) => flatten(nested, &full, out),
            None => out.push(IdlAccount {
                name: full,
                address: item
                    .get("address")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            }),
        }
    }
}

/// Declared accounts per instruction name, from `docs/contracts/vigil.idl.json`.
fn idl_accounts() -> BTreeMap<String, Vec<IdlAccount>> {
    let text = std::fs::read_to_string(repo_root().join("docs/contracts/vigil.idl.json"))
        .expect("committed IDL");
    let idl: Value = serde_json::from_str(&text).expect("IDL JSON");
    idl["instructions"]
        .as_array()
        .expect("IDL instructions")
        .iter()
        .map(|ix| {
            let mut accounts = Vec::new();
            flatten(
                ix["accounts"].as_array().expect("IDL accounts"),
                "",
                &mut accounts,
            );
            (ix["name"].as_str().expect("IDL name").to_string(), accounts)
        })
        .collect()
}

/// Names of the remaining accounts a call may carry, by address.
fn remaining_names(d: &Desk, held: &[(Pubkey, &str)]) -> BTreeMap<Pubkey, String> {
    let mut names = BTreeMap::new();
    for (i, (mint, token)) in held.iter().enumerate() {
        names.insert(
            client::asset_address(&d.pool.pool, mint),
            format!("position[{i}].asset ({token})"),
        );
        names.insert(*mint, format!("position[{i}].mint ({token})"));
    }
    for (k, key) in d.world.trader_index.global_trader_index.iter().enumerate() {
        names.insert(*key, format!("global_trader_index[{k}]"));
    }
    for (k, key) in d.world.trader_index.active_trader_buffer.iter().enumerate() {
        names.insert(*key, format!("active_trader_buffer[{k}]"));
    }
    names
}

// ---------------------------------------------------------------------------
// Recording
// ---------------------------------------------------------------------------

struct Recorder {
    idl: BTreeMap<String, Vec<IdlAccount>>,
    calls: Vec<Value>,
    snapshots: Vec<Value>,
}

impl Recorder {
    fn new() -> Self {
        Self {
            idl: idl_accounts(),
            calls: Vec::new(),
            snapshots: Vec::new(),
        }
    }

    /// One instruction as sent. `vigil_name` is the IDL name for Vigil
    /// instructions; other programs' instructions are recorded unnamed.
    fn instruction(
        &self,
        ix: &Instruction,
        vigil_name: Option<&str>,
        remaining: &BTreeMap<Pubkey, String>,
    ) -> Value {
        let declared: &[IdlAccount] = match vigil_name {
            Some(name) => self
                .idl
                .get(name)
                .unwrap_or_else(|| panic!("{name} is not in the IDL")),
            None => &[],
        };
        assert!(
            ix.accounts.len() >= declared.len(),
            "{vigil_name:?}: {} metas for {} declared accounts",
            ix.accounts.len(),
            declared.len()
        );
        let accounts: Vec<Value> =
            ix.accounts
                .iter()
                .enumerate()
                .map(|(i, meta)| {
                    let (name, kind) = match declared.get(i) {
                        Some(acc) => {
                            if let Some(address) = &acc.address {
                                assert_eq!(
                                    &meta.pubkey.to_string(),
                                    address,
                                    "{vigil_name:?} account {i} ({}) is not where the IDL puts it",
                                    acc.name
                                );
                            }
                            (acc.name.clone(), "declared")
                        }
                        None if vigil_name.is_some() => (
                            remaining.get(&meta.pubkey).cloned().unwrap_or_else(|| {
                                panic!("unnamed remaining account {}", meta.pubkey)
                            }),
                            "remaining",
                        ),
                        None => (String::new(), "external"),
                    };
                    json!({
                        "index": i,
                        "name": name,
                        "kind": kind,
                        "pubkey": meta.pubkey.to_string(),
                        "signer": meta.is_signer,
                        "writable": meta.is_writable,
                    })
                })
                .collect();
        json!({
            "program_id": ix.program_id.to_string(),
            "instruction": vigil_name.unwrap_or(""),
            "data_hex": hex(&ix.data),
            "accounts": accounts,
            "declared_count": declared.len(),
        })
    }

    /// Record a transaction: its instructions, signer, Vigil compute units,
    /// return data and Vigil events (base64, discriminator included).
    #[allow(clippy::too_many_arguments)]
    fn call(
        &mut self,
        flow: &str,
        step: &str,
        signer: &str,
        args: Value,
        instructions: &[(Instruction, Option<&str>)],
        remaining: &BTreeMap<Pubkey, String>,
        meta: &TransactionMetadata,
    ) {
        let events: Vec<String> = meta
            .logs
            .iter()
            .filter_map(|line| line.strip_prefix("Program data: "))
            .map(str::to_string)
            .collect();
        let return_data = (meta.return_data.program_id == vigil::ID
            && !meta.return_data.data.is_empty())
        .then(|| base64(&meta.return_data.data));
        self.calls.push(json!({
            "flow": flow,
            "step": step,
            "fee_payer_and_signer": signer,
            "args": args,
            "instructions": instructions
                .iter()
                .map(|(ix, name)| self.instruction(ix, *name, remaining))
                .collect::<Vec<_>>(),
            "vigil_compute_units": program_compute_units(&meta.logs, &vigil::ID),
            "return_data_base64": return_data,
            "events_base64": events,
        }));
    }

    /// Bytes of named accounts at a named step.
    fn snapshot(&mut self, flow: &str, step: &str, d: &Desk, accounts: &[(&str, Pubkey)]) {
        let entries: Vec<Value> = accounts
            .iter()
            .map(|(name, address)| {
                let account = d
                    .world
                    .account(address)
                    .unwrap_or_else(|| panic!("{name} {address} does not exist"));
                json!({
                    "name": name,
                    "address": address.to_string(),
                    "owner": account.owner.to_string(),
                    "lamports": account.lamports,
                    "data_len": account.data.len(),
                    "data_base64": base64(&account.data),
                })
            })
            .collect();
        self.snapshots.push(json!({
            "flow": flow,
            "step": step,
            "unix_timestamp": d.now(),
            "accounts": entries,
        }));
    }
}

/// Send one Vigil instruction (or a budget then a view) and record it.
#[allow(clippy::too_many_arguments)]
fn send(
    rec: &mut Recorder,
    d: &mut Desk,
    flow: &str,
    step: &str,
    signer: &str,
    args: Value,
    instructions: Vec<(Instruction, Option<&str>)>,
    remaining: &BTreeMap<Pubkey, String>,
) -> TransactionMetadata {
    let ixs: Vec<Instruction> = instructions.iter().map(|(ix, _)| ix.clone()).collect();
    let meta = d.world.send_ok(step, ixs, signer);
    rec.call(flow, step, signer, args, &instructions, remaining, &meta);
    meta
}

fn core_accounts<'a>(d: &Desk, mint: &MintFixture) -> Vec<(&'a str, Pubkey)> {
    vec![
        ("pool", d.pool.pool),
        ("margin_account", d.keys.margin_account),
        (
            "asset (TSLAx)",
            client::asset_address(&d.pool.pool, &mint.address),
        ),
        (
            "lender_position (desk lender)",
            client::lender_position_address(&d.pool.pool, &d.lender),
        ),
    ]
}

/// The sweep step of a `SweepProgress` event (first field after the discriminator).
fn sweep_step_of(meta: &TransactionMetadata) -> u8 {
    use anchor_lang::{AnchorDeserialize, Discriminator};
    use vigil::events::SweepProgress;
    meta.logs
        .iter()
        .filter_map(|line| line.strip_prefix("Program data: "))
        .map(vigil_tests::mints::base64_decode)
        .find(|bytes| bytes.starts_with(SweepProgress::DISCRIMINATOR))
        .map(|bytes| {
            SweepProgress::deserialize(&mut &bytes[8..])
                .expect("event layout")
                .step
        })
        .expect("a SweepProgress event")
}

// ---------------------------------------------------------------------------
// The flows
// ---------------------------------------------------------------------------

fn borrower_and_hedge(rec: &mut Recorder) {
    let flow = "borrower_and_weekend_hedge";
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * TSLA);
    let held = [(tsla.address, "TSLAx")];
    let names = remaining_names(&d, &held);
    let user = d.user;
    let keeper = d.keeper;
    rec.snapshot(flow, "after deposit", &d, &core_accounts(&d, &tsla));

    let view = client::view_collateral(&d.world, &user, &d.held);
    send(
        rec,
        &mut d,
        flow,
        "view_collateral (budget first, view last)",
        SEEDS.user,
        json!({}),
        vec![
            (compute_unit_limit(400_000), None),
            (view, Some("view_collateral")),
        ],
        &names,
    );

    let ix = d.borrow_ix(11_500 * USDC);
    send(
        rec,
        &mut d,
        flow,
        "borrow",
        SEEDS.user,
        json!({"amount": 11_500 * USDC}),
        vec![(ix, Some("borrow"))],
        &names,
    );
    rec.snapshot(flow, "after borrow", &d, &core_accounts(&d, &tsla));

    let ix = d.view_ix(None);
    send(
        rec,
        &mut d,
        flow,
        "view_health (budget first, view last)",
        SEEDS.user,
        json!({"session_override": null}),
        vec![
            (compute_unit_limit(1_400_000), None),
            (ix, Some("view_health")),
        ],
        &names,
    );

    d.fund_user(200 * USDC);
    let ix = d.repay_ix(100 * USDC, vigil::RepaySource::Wallet);
    send(
        rec,
        &mut d,
        flow,
        "repay from the wallet",
        SEEDS.user,
        json!({"amount": 100 * USDC, "source": "Wallet"}),
        vec![(ix, Some("repay"))],
        &names,
    );
    let ix = d.repay_ix(50 * USDC, vigil::RepaySource::TradeAccount);
    send(
        rec,
        &mut d,
        flow,
        "repay from the trading account",
        SEEDS.user,
        json!({"amount": 50 * USDC, "source": "TradeAccount"}),
        vec![(ix, Some("repay"))],
        &names,
    );
    let ix = d.withdraw_from_trade_ix(100 * USDC);
    send(
        rec,
        &mut d,
        flow,
        "withdraw_from_trade",
        SEEDS.user,
        json!({"amount": 100 * USDC}),
        vec![(ix, Some("withdraw_from_trade"))],
        &names,
    );

    // Friday 4 Dec 2026, 19:50 ET: the PRE window, the weekend row applies.
    d.set_time(utc(2026, 12, 5, 0, 50));
    d.warp_by(10);
    let v = d.health();
    assert!(
        !v.healthy,
        "the account must fail maintenance before the weekend"
    );
    let ix = d.rebalance_ix(&tsla.address);
    let meta = send(
        rec,
        &mut d,
        flow,
        "rebalance_hedge by a keeper (PRE window, Friday 19:50 ET)",
        SEEDS.keeper,
        json!({"caller": keeper.to_string()}),
        vec![
            (compute_unit_limit(600_000), None),
            (ix, Some("rebalance_hedge")),
        ],
        &names,
    );
    assert!(program_compute_units(&meta.logs, &vigil::ID) > 0);
    // The hedge restores maintenance (and the restoring measure, its
    // target); rule of 3 Dec: a keeper's hedge gives no borrowing power, so
    // the borrowing measure view_health reports stays below the debt.
    let v = d.health();
    assert!(
        v.healthy && !v.initial_ok && v.relief_capped,
        "the hedge restores maintenance, not the borrowing measure: {v:?}"
    );
    let mut accounts = core_accounts(&d, &tsla);
    accounts.push(("hedge trader account (Phoenix)", d.keys.hedge_trader));
    rec.snapshot(flow, "after rebalance_hedge", &d, &accounts);

    let view = client::view_collateral(&d.world, &user, &d.held);
    send(
        rec,
        &mut d,
        flow,
        "view_collateral after the hedge",
        SEEDS.user,
        json!({}),
        vec![
            (compute_unit_limit(400_000), None),
            (view, Some("view_collateral")),
        ],
        &names,
    );
}

fn recovery(rec: &mut Recorder) {
    let flow = "recovery";
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * TSLA);
    let held = [(tsla.address, "TSLAx")];
    let names = remaining_names(&d, &held);
    d.ok("borrow", d.borrow_ix(11_500 * USDC), SEEDS.user);
    // The owner buys 5 SOL on its trading account (an IOC at most $152).
    let order = phoenix_cpi::IocOrder::market(phoenix_cpi::Side::Bid, 500, Some(152_000));
    let buy = d
        .world
        .direct_market_order(&d.user, &d.keys.trade_trader, "SOL", &order);
    d.world.send_ok("owner buys 5 SOL", vec![buy], SEEDS.user);
    // Most of the loan goes to the owner's wallet, so the sweep cannot cure
    // the account and a liquidation follows (as in tests/recovery.rs).
    d.ok(
        "withdraw_from_trade",
        d.withdraw_from_trade_ix(10_000 * USDC),
        SEEDS.user,
    );

    // SOL gaps to $100: unhealthy even fully hedged.
    d.move_price("SOL", 100_000);
    let v = d.health();
    assert!(!v.healthy);

    let ix = d.sweep_ix(None);
    let meta = send(
        &mut *rec,
        &mut d,
        flow,
        "sweep step A: revoke the delegate",
        SEEDS.keeper,
        json!({"market": null}),
        vec![(ix, Some("sweep"))],
        &names,
    );
    assert_eq!(sweep_step_of(&meta), sweep_step::REVOKED);
    rec.snapshot(flow, "after sweep step A", &d, &core_accounts(&d, &tsla));

    let ix = d.sweep_ix(Some("SOL"));
    let mut market_names = names.clone();
    let m = d.world.market("SOL");
    let sol_entry = d.entry_index("SOL");
    market_names.insert(m.orderbook, "market.orderbook (SOL)".to_string());
    market_names.insert(
        m.spline_collection,
        "market.spline_collection (SOL)".to_string(),
    );
    let meta = send(
        &mut *rec,
        &mut d,
        flow,
        "sweep step B on SOL: close the long reduce-only",
        SEEDS.keeper,
        json!({"market": sol_entry}),
        vec![(ix, Some("sweep"))],
        &market_names,
    );
    assert_eq!(sweep_step_of(&meta), sweep_step::MARKET);
    d.freshen_oracles();

    let ix = d.sweep_ix(None);
    let meta = send(
        &mut *rec,
        &mut d,
        flow,
        "sweep step C: the trading account's cash to the debt",
        SEEDS.keeper,
        json!({"market": null}),
        vec![(ix, Some("sweep"))],
        &names,
    );
    assert_eq!(sweep_step_of(&meta), sweep_step::SWEPT);
    rec.snapshot(flow, "after sweep step C", &d, &core_accounts(&d, &tsla));
    let v = d.health();
    assert!(!v.healthy && v.session == 0, "still unhealthy, in OPEN");

    let keeper_usdc = d.keeper_usdc;
    d.world.mint_usdc(keeper_usdc, 2_000 * USDC);
    let collateral = d.keeper_token(&tsla);
    let ix = d.liquidate_ix(&tsla, 1_000 * USDC);
    let mut liq_names = names.clone();
    liq_names.insert(collateral, "liquidator_collateral".to_string());
    send(
        &mut *rec,
        &mut d,
        flow,
        "liquidate (OPEN), 1,000 USDC repaid",
        SEEDS.keeper,
        json!({"repay_amount": 1_000 * USDC}),
        vec![(ix, Some("liquidate"))],
        &liq_names,
    );
    rec.snapshot(flow, "after liquidate", &d, &core_accounts(&d, &tsla));
}

/// 3. **Unwind**: at the limit, TSLAx falls to $145 (below initial,
///    above maintenance); one transaction sells 20 TSLAx to a market
///    stand-in (two plain token transfers) and repays the proceeds:
///    budget, `begin_unwind`, the transfers, `repay`, `end_unwind`.
fn unwind(rec: &mut Recorder) {
    let flow = "unwind";
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * TSLA);
    let held = [(tsla.address, "TSLAx")];
    let mut names = remaining_names(&d, &held);
    names.insert(
        client::INSTRUCTIONS_SYSVAR_ID,
        "instructions_sysvar".to_string(),
    );
    d.ok("borrow", d.borrow_ix(12_000 * USDC), SEEDS.user);
    d.set_price("SOL", Some(145_000));
    let v = d.health();
    assert!(
        v.healthy && !v.initial_ok,
        "below initial, above maintenance"
    );

    let sell = 20 * TSLA;
    let paid = 2_871 * USDC; // 20 TSLAx at $143.55
    let swap = stand_in_swap(&mut d, &tsla, sell, paid);
    let plan = client::UnwindPlan {
        owner: d.user,
        mint: tsla.address,
        token_program: tsla.owner,
        destination: d.user_token(&tsla),
        amount: sell,
        owner_usdc: d.user_usdc,
        repay: paid,
        held_after: &d.held,
        compute_unit_limit: Some(1_400_000),
    };
    let ixs = client::unwind(&d.world, &plan, swap);
    let named: Vec<(Instruction, Option<&str>)> = ixs
        .into_iter()
        .zip([
            None,
            Some("begin_unwind"),
            None,
            None,
            Some("repay"),
            Some("end_unwind"),
        ])
        .collect();
    send(
        rec,
        &mut d,
        flow,
        "unwind: budget, begin_unwind, swap (two transfers), repay, end_unwind",
        SEEDS.user,
        json!({"begin_unwind.amount": sell, "repay.amount": paid, "repay.source": "Wallet"}),
        named,
        &names,
    );
    rec.snapshot(flow, "after the unwind", &d, &core_accounts(&d, &tsla));
    let v = d.health();
    assert!(v.initial_ok, "the unwind restores the initial condition");
}

/// The market stand-in of the unwind flows: a signer with a TSLAx account
/// and USDC; the swap is two plain transfers (shares out, `paid` USDC in).
fn stand_in_swap(d: &mut Desk, tsla: &MintFixture, sell: u64, paid: u64) -> Vec<Instruction> {
    let market = d.world.add_signer("fixture-market", 10_000_000_000);
    let market_tsla = d
        .world
        .forge_token_balance("fixture-market", &market, &market, tsla, 0);
    let usdc_mint = d.world.usdc_mint;
    d.world.send_ok(
        "market USDC account",
        vec![vigil_tests::harness::create_ata_idempotent(
            &market, &market, &usdc_mint,
        )],
        "fixture-market",
    );
    let market_usdc = vigil_tests::harness::associated_token_address(&market, &usdc_mint);
    d.world.mint_usdc(market_usdc, 100_000 * USDC);
    let mut give = vec![12u8];
    give.extend_from_slice(&sell.to_le_bytes());
    give.push(8);
    let mut pay = vec![3u8];
    pay.extend_from_slice(&paid.to_le_bytes());
    vec![
        Instruction {
            program_id: tsla.owner,
            accounts: vec![
                solana_instruction::AccountMeta::new(d.user_token(tsla), false),
                solana_instruction::AccountMeta::new_readonly(tsla.address, false),
                solana_instruction::AccountMeta::new(market_tsla, false),
                solana_instruction::AccountMeta::new_readonly(d.user, true),
            ],
            data: give,
        },
        Instruction {
            program_id: phoenix_cpi::SPL_TOKEN_PROGRAM_ID,
            accounts: vec![
                solana_instruction::AccountMeta::new(market_usdc, false),
                solana_instruction::AccountMeta::new(d.user_usdc, false),
                solana_instruction::AccountMeta::new_readonly(market, true),
            ],
            data: pay,
        },
    ]
}

/// 4. **Hedge cash** (3 Dec): a keeper's hedge during an earnings window,
///    every share sold and the proceeds repaid in one unwind, the orphaned
///    short released by a keeper; then the owner's `withdraw_from_hedge`
///    takes the hedge account's cash (no debt left: all to the wallet).
fn hedge_cash(rec: &mut Recorder) {
    let flow = "hedge_cash";
    let mut d = Desk::new(100_000 * USDC);
    d.set_deposit_cooldown(0);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * TSLA);
    let names = remaining_names(&d, &[]);
    d.ok("borrow", d.borrow_ix(12_000 * USDC), SEEDS.user);
    let start = d.now();
    let admin = d.admin;
    d.ok(
        "set_event_windows",
        client::set_event_windows(
            &d.world,
            &admin,
            &tsla.address,
            vec![vigil::state::TimeWindow {
                start,
                end: start + 3_600,
            }],
        ),
        SEEDS.admin,
    );
    let ix = d.rebalance_ix(&tsla.address);
    d.world.send_ok("keeper's hedge", vec![ix], SEEDS.keeper);
    d.freshen_oracles();
    let sell = 100 * TSLA;
    let paid = 14_850 * USDC; // 100 TSLAx at $148.50
    let swap = stand_in_swap(&mut d, &tsla, sell, paid);
    let plan = client::UnwindPlan {
        owner: d.user,
        mint: tsla.address,
        token_program: tsla.owner,
        destination: d.user_token(&tsla),
        amount: sell,
        owner_usdc: d.user_usdc,
        repay: paid,
        held_after: &[],
        compute_unit_limit: Some(1_400_000),
    };
    let ixs = client::unwind(&d.world, &plan, swap);
    d.world.send_ok("one-shot unwind", ixs, SEEDS.user);
    d.held.clear();
    let ix = d.rebalance_ix(&tsla.address);
    d.world
        .send_ok("keeper releases the orphan", vec![ix], SEEDS.keeper);
    d.freshen_oracles();
    let mut accounts = core_accounts(&d, &tsla);
    accounts.push(("hedge trader account (Phoenix)", d.keys.hedge_trader));
    rec.snapshot(flow, "before withdraw_from_hedge", &d, &accounts);
    let (user, wallet) = (d.user, d.user_usdc);
    let ix = client::withdraw_from_hedge(&d.world, &user, &wallet, &tsla.address);
    send(
        rec,
        &mut d,
        flow,
        "withdraw_from_hedge (budget first)",
        SEEDS.user,
        json!({}),
        vec![
            (compute_unit_limit(1_400_000), None),
            (ix, Some("withdraw_from_hedge")),
        ],
        &names,
    );
    rec.snapshot(flow, "after withdraw_from_hedge", &d, &accounts);
}

// ---------------------------------------------------------------------------
// Rendering and comparison
// ---------------------------------------------------------------------------

fn render_json(rec: &Recorder) -> String {
    let doc = json!({
        "about": "Generated by tests/contract_fixtures.rs. Do not edit. Regenerate with: VIGIL_UPDATE_FIXTURES=1 cargo test -p vigil-tests --test contract_fixtures",
        "program_id": vigil::ID.to_string(),
        "vigil_binary_sha256": vigil_binary_sha256(),
        "addresses": "Program ids and Phoenix's and Ember's fixed accounts are mainnet's. PDAs derive from the LiteSVM fixture's USDC mint and the desk's actors: same layout as mainnet, other addresses.",
        "encoding": "Instruction data in hex (Anchor discriminator first). Account data, return data and events in base64; events are Anchor's `Program data:` payloads (discriminator first).",
        "calls": rec.calls,
        "snapshots": rec.snapshots,
    });
    let mut text = serde_json::to_string_pretty(&doc).expect("JSON");
    text.push('\n');
    text
}

/// SHA-256 (hex) of the Vigil binary the harness loads: the build whose
/// compute units the fixtures record.
fn vigil_binary_sha256() -> String {
    let bytes = std::fs::read(vigil_so_path()).expect("the Vigil binary");
    Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A fixture text without the figures that depend on the build machine: the
/// compute units of each call and the hash of the binary that gave them.
/// Everything else on the line is kept.
fn without_build_figures(text: &str) -> String {
    const MARKERS: [&str; 3] = [
        "\"vigil_compute_units\": ",
        "\"vigil_binary_sha256\": ",
        "Vigil compute units: ",
    ];
    let blank = |line: &str| -> String {
        for marker in MARKERS {
            if let Some(at) = line.find(marker) {
                let rest = &line[at + marker.len()..];
                let end = rest
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '"'))
                    .unwrap_or(rest.len());
                return format!("{}{marker}#{}", &line[..at], &rest[end..]);
            }
        }
        line.to_string()
    };
    text.lines().map(blank).collect::<Vec<_>>().join("\n")
}

fn short(key: &str) -> String {
    if key.len() > 12 {
        format!("{}…{}", &key[..4], &key[key.len() - 4..])
    } else {
        key.to_string()
    }
}

fn render_markdown(rec: &Recorder) -> String {
    let mut md = String::new();
    md.push_str("# Account lists of the program's calls, as sent on LiteSVM\n\n");
    md.push_str(
        "Generated by `tests/contract_fixtures.rs` with `litesvm-flow.json` (same run). Do not edit.\n\
         Regenerate: `VIGIL_UPDATE_FIXTURES=1 cargo test -p vigil-tests --test contract_fixtures`.\n\n\
         Each table is one instruction exactly as a successful transaction carried it. `declared`\n\
         accounts are the IDL's, in its order (nested groups flattened: `cash.*`, `health.*`);\n\
         `remaining` accounts follow and are not in the IDL. Addresses are the fixture's (see the\n\
         JSON's `addresses`); full keys, data and bytes are in `litesvm-flow.json`.\n\n\
         Rules the tables show:\n\n\
         - A view's return data is the transaction's only if the view is the **last** instruction:\n  \
           put the compute-budget instruction first.\n\
         - `borrow`, `withdraw_from_trade`, `rebalance_hedge`, `sweep` and `liquidate`: one\n  \
           `(asset, mint)` pair per non-empty position of the margin account, in slot order, then\n  \
           Phoenix's global trader index list then active trader buffer list: each header first, then the\n  \
           arenas its header counts (one header each on mainnet and the fixture today). Writable, except\n  \
           in `liquidate`, which takes them read-only.\n\
         - `repay` from the wallet takes no remaining account; from the trading account, only the two\n  \
           trader index lists.\n\
         - `borrow` does not read `owner_usdc`: any account fits there (the builders pass the owner).\n\
         - `view_collateral` takes the pairs only; `view_health` the pairs then both lists, read-only.\n\
         - `begin_unwind` takes `withdraw_collateral`'s accounts then, as remaining account 0, the\n  \
           instructions sysvar; `end_unwind` takes `view_health`'s accounts, pairs and lists, and must\n  \
           come later in the same transaction, for the same margin account (its account 1); no\n  \
           top-level `sweep` may sit anywhere in that transaction.\n\
         - `withdraw_from_hedge` takes `rebalance_hedge`'s accounts (the owner as `caller`, the owner's\n  \
           USDC account as `caller_usdc`, any listed asset), then only the two lists.\n\
         - Compute units below are LiteSVM's on the fixture. `rebalance_hedge` needs more than the\n  \
           default 200,000 per instruction: set a budget first. On mainnet each health read also pays\n  \
           Phoenix's margin view (7.5k units with no position in the hedge account, up to 110k with six;\n  \
           `program-interface.md`, \"Compute units\"), up to three times in `rebalance_hedge`.\n\n",
    );
    for call in &rec.calls {
        let _ = writeln!(
            md,
            "## {} — {}\n\nSigner and fee payer: `{}`. Vigil compute units: {}. Args: `{}`.\n",
            call["flow"].as_str().unwrap_or_default(),
            call["step"].as_str().unwrap_or_default(),
            call["fee_payer_and_signer"].as_str().unwrap_or_default(),
            call["vigil_compute_units"],
            call["args"],
        );
        for ix in call["instructions"].as_array().into_iter().flatten() {
            let name = ix["instruction"].as_str().unwrap_or_default();
            if name.is_empty() {
                let _ = writeln!(
                    md,
                    "Instruction to `{}` (not Vigil), data `{}`.\n",
                    ix["program_id"].as_str().unwrap_or_default(),
                    ix["data_hex"].as_str().unwrap_or_default()
                );
                continue;
            }
            let _ = writeln!(
                md,
                "`{name}`, data `{}`\n\n| # | account | kind | signer | writable | address |\n|---|---|---|---|---|---|",
                ix["data_hex"].as_str().unwrap_or_default()
            );
            for acc in ix["accounts"].as_array().into_iter().flatten() {
                let _ = writeln!(
                    md,
                    "| {} | `{}` | {} | {} | {} | `{}` |",
                    acc["index"],
                    acc["name"].as_str().unwrap_or_default(),
                    acc["kind"].as_str().unwrap_or_default(),
                    if acc["signer"].as_bool() == Some(true) {
                        "yes"
                    } else {
                        ""
                    },
                    if acc["writable"].as_bool() == Some(true) {
                        "yes"
                    } else {
                        ""
                    },
                    short(acc["pubkey"].as_str().unwrap_or_default()),
                );
            }
            md.push('\n');
        }
    }
    md
}

/// The first lines on which a committed fixture and the fresh one differ, for
/// the failure message: the line number, then each side cut around the first
/// differing character (a line of account bytes is too long to print whole).
fn first_differences(committed: &str, fresh: &str) -> String {
    const SHOWN: usize = 5;
    const WINDOW: usize = 120;
    let cut = |line: &str, at: usize| -> String {
        let chars: Vec<char> = line.chars().collect();
        let start = at.saturating_sub(WINDOW / 2).min(chars.len());
        let end = (start + WINDOW).min(chars.len());
        chars[start..end].iter().collect()
    };
    let old: Vec<&str> = committed.lines().collect();
    let new: Vec<&str> = fresh.lines().collect();
    let mut out = format!("committed: {} lines, now: {} lines\n", old.len(), new.len());
    let differing = old
        .iter()
        .zip(new.iter())
        .enumerate()
        .filter(|(_, (a, b))| a != b);
    for (index, (a, b)) in differing.take(SHOWN) {
        let at = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
        out.push_str(&format!(
            "line {} (from character {at}):\n  committed: {}\n  now:       {}\n",
            index + 1,
            cut(a, at),
            cut(b, at)
        ));
    }
    out
}

#[test]
fn contract_fixtures_match_the_program() {
    let mut rec = Recorder::new();
    borrower_and_hedge(&mut rec);
    recovery(&mut rec);
    unwind(&mut rec);
    hedge_cash(&mut rec);
    let files = [
        ("litesvm-flow.json", render_json(&rec)),
        ("account-lists.md", render_markdown(&rec)),
    ];
    let dir = fixtures_dir();
    if std::env::var_os(UPDATE_ENV).is_some() {
        std::fs::create_dir_all(&dir).expect("fixtures directory");
        for (name, text) in &files {
            std::fs::write(dir.join(name), text).expect("write fixture");
        }
        return;
    }
    // The build of another machine is not byte-identical to the one that wrote
    // the fixtures (the ELF embeds a path of the build machine), and its calls
    // cost a few compute units more or less. With the same binary every byte
    // is compared; with another one, everything but those figures.
    let read = |name: &str| -> String {
        let path = dir.join(name);
        std::fs::read_to_string(&path).unwrap_or_else(|_| {
            panic!(
                "{} is missing: run {UPDATE_ENV}=1 cargo test -p vigil-tests --test contract_fixtures",
                path.display()
            )
        })
    };
    let recorded: Value = serde_json::from_str(&read("litesvm-flow.json")).expect("fixture JSON");
    let same_binary = recorded["vigil_binary_sha256"]
        .as_str()
        .is_none_or(|hash| hash == vigil_binary_sha256());
    for (name, text) in &files {
        let committed = read(name);
        let (old, new) = if same_binary {
            (committed, text.clone())
        } else {
            (
                without_build_figures(&committed),
                without_build_figures(text),
            )
        };
        assert!(
            old == new,
            "{} differs from what the program gives now (a layout or account-list change?). \
             Review the change, then regenerate with {UPDATE_ENV}=1.\n{}",
            dir.join(name).display(),
            first_differences(&old, &new)
        );
    }
}

#[test]
fn only_the_build_figures_are_left_out_for_another_binary() {
    let committed = "  \"vigil_compute_units\": 50479,\n  \"vigil_binary_sha256\": \"82aa7a9d\"\n\
                     Signer and fee payer: `desk-user`. Vigil compute units: 50479. Args: `{}`.\n\
                     \"data_len\": 50479";
    let other = "  \"vigil_compute_units\": 50475,\n  \"vigil_binary_sha256\": \"0b1c\"\n\
                 Signer and fee payer: `desk-user`. Vigil compute units: 50475. Args: `{}`.\n\
                 \"data_len\": 50479";
    assert_ne!(committed, other);
    assert_eq!(
        without_build_figures(committed),
        without_build_figures(other)
    );
    assert_eq!(
        without_build_figures(committed),
        "  \"vigil_compute_units\": #,\n  \"vigil_binary_sha256\": #\n\
         Signer and fee payer: `desk-user`. Vigil compute units: #. Args: `{}`.\n\
         \"data_len\": 50479"
    );
    // A change anywhere else still shows.
    let moved = other.replace("\"data_len\": 50479", "\"data_len\": 50480");
    assert_ne!(
        without_build_figures(committed),
        without_build_figures(&moved)
    );
}
