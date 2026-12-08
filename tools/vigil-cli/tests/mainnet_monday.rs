//! Monday 7 Dec 2026 (what the launch left for Monday's open), rehearsed on a
//! snapshot of the live launch taken on Sunday 6 Dec at 20:16 UTC
//! (`tests/fixtures/mainnet-state/20261206T201655Z`, session `WEEKEND`):
//! the release of the weekend hedge, a liquidation of the owner's account by
//! the owner's own wallet on deliberately lowered weights, the weights
//! restored, the exit (the Vigil part of a sell-to-repay around a stand-in
//! swap, then the cash), the lender's redemption, the allowlist entry and
//! the lookup table closed. `scripts/mainnet/MONDAY.md` is the runbook this
//! proves, command by command.
//!
//! Everything runs through the operator tool's own command functions, as
//! the owner's address ("signed" without a key: the world does not verify
//! signatures), every transaction held to the 1,232-byte packet limit, the
//! real lookup table of the launch (`Ai4j6…`) resolving the v0 ones.
//!
//! **Harness interventions** (the world is the snapshot's except for these,
//! printed by every test as `INTERVENTION` lines):
//! 1. the clock moved from Sunday 20:16:55 UTC to Monday 14:35:00 UTC
//!    (`OPEN`), the slot by the same time at 400 ms a slot, and by 150
//!    slots and 60 seconds after every transaction sent (a minute at the
//!    keyboard);
//! 2. the TSLA entry of Phoenix's perp asset map put in its cash-session
//!    form, as the 3 Dec snapshot shows it: the after-hours bit cleared
//!    (flags 5 to 1), the band fields (radius, last known index, expiry)
//!    zeroed; its mark and five oracle prices kept (Sunday's $416.39 and
//!    $415.76), their write slots moved with the clock (each keeps its age
//!    at the snapshot, at most 23 slots), as Phoenix's cranks keep them;
//! 3. the SlotHashes sysvar written for the 512 slots before the clock
//!    (LiteSVM does not keep it), which the lookup table program reads to
//!    close a table;
//! 4. the swap leg of `unwind` (a Jupiter route, which cannot run here)
//!    replaced by two plain transfers with a counterparty whose USDC the
//!    harness writes: the shares to it, the quoted USDC back;
//! 5. signatures not verified (as `mainnet_rehearsal.rs`).
//!
//! Nothing here touches the network: the snapshot is committed. Print the
//! per-step table with `-- --nocapture`.

mod support;

use std::path::PathBuf;

use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use solana_transaction::versioned::VersionedTransaction;
use support::mainnet::{clock, run, MainnetWorld, Ran, SnapshotCluster, MONDAY_SNAPSHOT};
use vigil::state::{Asset, MarginAccount, Pool};
use vigil_cli::commands::{admin, borrower, keeper, lender, read};
use vigil_cli::config::{repo_root, Config};
use vigil_cli::error::{CliError, CliResult};
use vigil_cli::pipeline::{Action, Env};
use vigil_cli::transaction::{wire_bytes, ADDRESS_LOOKUP_TABLE_PROGRAM_ID, PACKET_DATA_SIZE};
use vigil_ix::MarginKeys;

const USDC: u64 = 1_000_000;
const WAD: u128 = 1_000_000_000_000_000_000;
const FEE: u64 = 5_000;
/// `VIGIL_MAX_USDC_PER_COMMAND` of the runbook.
const CEILING: u64 = 26 * USDC;
/// Vigil's lookup table of the launch (`docs/receipts/lookup-table-8f4MYFFqRcuddHVi.json`).
const TABLE: Pubkey = solana_pubkey::pubkey!("Ai4j6EfF5EDHQmHhtVahBqhwho2Y67NZjDnmZYRBmQrt");
const SLOT_HASHES: Pubkey = solana_pubkey::pubkey!("SysvarS1otHashes111111111111111111111111111");
/// 2026-12-07T14:35:00Z: five minutes into Monday's cash session.
const MONDAY_UNIX: i64 = 1_796_654_100;
/// A minute at the keyboard between two transactions.
const STEP_SLOTS: u64 = 150;
const STEP_SECONDS: i64 = 60;
/// The raw TSLAx the Monday runbook sells to repay (0.001 TSLAx, about $0.42).
const UNWIND_RAW: u64 = 100_000;
/// The stand-in route pays this far below Vigil's valuation (a real quote's order).
const UNWIND_DISCOUNT_BPS: u64 = 30;

const ENTRY_LEN: usize = 1_584;
const ENTRY_FLAGS: usize = 1_472;
const ENTRY_RADIUS: usize = 1_480;
const ENTRY_LAST_INDEX: usize = 1_488;
const ENTRY_LAST_EXPIRY: usize = 1_496;

pub fn lowered_file() -> PathBuf {
    repo_root().join("scripts/mainnet/monday/risk-params-v3-tslax-lowered.json")
}

pub fn restored_file() -> PathBuf {
    repo_root().join("scripts/mainnet/monday/risk-params-v4-restored.json")
}

/// One step's record: the report's table row.
#[derive(Clone, Debug)]
struct Step {
    section: &'static str,
    label: String,
    accepted: bool,
    sent: bool,
    error: Option<String>,
    log_tail: Vec<String>,
    units: Option<u64>,
    limit: Option<u64>,
    wire: Option<usize>,
    version: Option<&'static str>,
    lamports_delta: i64,
    lamports_after: u64,
    after: String,
}

/// Which comes first on Monday: the hedge's release or the liquidation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    /// 1 then 2: release, then liquidate a flat account (recommended).
    ReleaseFirst,
    /// 2 then 1: liquidate with the hedge still open (`liquidate` and its trim).
    LiquidateFirst,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Exit {
    /// The Vigil part of `unwind` around a stand-in swap, then the cash.
    SellToRepay,
    /// The swap leg failed on the day: the debt from the trading account.
    Fallback,
}

struct Monday {
    w: MainnetWorld,
    config: Config,
    owner: Pubkey,
    steps: Vec<Step>,
    receipts: PathBuf,
    notes: Vec<String>,
    /// The map's slot fields (offset in the account, age at the snapshot)
    /// and unix time fields (offset, age in seconds), kept at those ages as
    /// the clock moves.
    slot_stamps: Vec<(usize, u64)>,
    time_stamps: Vec<(usize, i64)>,
    /// The output of the last dry run (what the owner reads before sending).
    last_out: String,
    /// The same for the TSLA order book, its spline collection and the
    /// withdraw queue: `(account, [(offset, age in slots)])`.
    book_stamps: Vec<(Pubkey, Vec<(usize, u64)>)>,
}

/// Log lines kept per refused step (`VIGIL_LOG_TAIL` raises it).
fn log_tail() -> usize {
    std::env::var("VIGIL_LOG_TAIL")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(6)
}

fn limit_of(out: &str) -> Option<u64> {
    out.lines()
        .find(|l| l.starts_with("compute-unit limit"))
        .and_then(|l| l.split(':').nth(1)?.split_whitespace().next()?.parse().ok())
}

fn le(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(data[at..at + 8].try_into().expect("8 bytes"))
}

impl Monday {
    fn new() -> Self {
        let mut w = MainnetWorld::load_named(MONDAY_SNAPSHOT);
        let owner = w.owner;
        let mut notes = Vec::new();

        // The program this world runs is the one mainnet runs, and it is the
        // binary the tool verifies.
        let program_data = w.account_data(&vigil_ix::program_data_address(&vigil::ID));
        assert_eq!(
            vigil_cli::chain::binary_hash(&program_data[vigil_ix::PROGRAM_DATA_METADATA_LEN..]),
            w.vigil_hash,
            "the world runs mainnet's Vigil"
        );

        // 1. Monday 14:35 UTC; the slot moves with the time.
        let c = clock(&w.svm);
        let seconds = MONDAY_UNIX - c.unix_timestamp;
        let slots = u64::try_from(seconds * 1_000 / 400).expect("forward");
        let map_key = w.network().perp_asset_map;
        let mut map = w.account_data(&map_key);
        notes.push(format!(
            "clock: Sunday unix {} slot {} -> Monday unix {MONDAY_UNIX} (2026-12-07T14:35:00Z, OPEN) slot {} (+{seconds} s, +{slots} slots at 400 ms)",
            c.unix_timestamp,
            c.slot,
            c.slot + slots
        ));
        // 2. Every perp entry of the map in its cash-session form. Phoenix
        // values a spline maker on all its markets when an order meets its
        // quote (`OracleMarkPriceUnavailable ... market 39 ... PlacingOrder`
        // otherwise): every entry's slot and unix-time stamps written in the
        // last 100 slots or the last hour (oracle and mark writes, their
        // copies, the last update time, the funding hour) keep their age at
        // the snapshot as the clock moves; an after-hours entry loses its
        // after-hours and reopen bits and its band fields, as TSLA's on 3 Dec.
        let used = phoenix_cpi::perp_asset_map_slots_used(&map).expect("map");
        let mut slot_stamps = Vec::new();
        let mut time_stamps = Vec::new();
        let mut after_hours = Vec::new();
        let mut tsla = String::new();
        for index in 0..used {
            let Ok(e) = phoenix_cpi::decode_perp_entry(&map, index) else {
                continue;
            };
            let start = 48 + ENTRY_LEN * index as usize;
            for at in (start..start + ENTRY_LEN - 8).step_by(8) {
                let v = le(&map, at);
                if v <= c.slot && c.slot - v <= 100 {
                    slot_stamps.push((at, c.slot - v));
                } else if let Ok(t) = i64::try_from(v) {
                    if t <= c.unix_timestamp && c.unix_timestamp - t <= 3_600 {
                        time_stamps.push((at, c.unix_timestamp - t));
                    }
                }
            }
            if e.is_internal() || e.is_reopen() {
                after_hours.push(String::from_utf8_lossy(e.symbol_str()).into_owned());
                let mut was = Vec::new();
                for (name, at) in [
                    ("radius", ENTRY_RADIUS),
                    ("last known index", ENTRY_LAST_INDEX),
                    ("expiry", ENTRY_LAST_EXPIRY),
                ] {
                    was.push(format!("{name} {} -> 0", le(&map, start + at)));
                    map[start + at..start + at + 8].copy_from_slice(&0u64.to_le_bytes());
                }
                let flags = map[start + ENTRY_FLAGS];
                map[start + ENTRY_FLAGS] =
                    flags & !phoenix_cpi::ASSET_FLAG_AFTER_HOURS & !phoenix_cpi::ASSET_FLAG_REOPEN;
                if index == w.perp_index {
                    tsla = format!(
                        "TSLA (entry {index}): flags {flags} -> {}; {}; mark {} and oracle {:?} ticks kept",
                        map[start + ENTRY_FLAGS],
                        was.join(", "),
                        e.mark.ticks,
                        e.spot.map(|s| s.ticks)
                    );
                }
            }
        }
        notes.push(format!(
            "perp map: {used} entries; {} slot stamps and {} unix stamps kept at their snapshot age; {} after-hours entries put in cash-session form ({}); {tsla}",
            slot_stamps.len(),
            time_stamps.len(),
            after_hours.len(),
            after_hours.join(" ")
        ));
        let mut account = w.account(&map_key).expect("map");
        account.data = map;
        w.set_account(map_key, account);
        // 3. The order book's, the spline collection's and the withdraw
        // queue's slot stamps (every byte offset holding a slot of the last
        // 1,000), kept at their age: a spline maker's quotes are
        // valid for a number of slots after its last update (`HedgeNotFilled`
        // otherwise: the book is empty to the program).
        let mut book_stamps = Vec::new();
        for key in [w.orderbook, w.spline, w.network().withdraw_queue] {
            let data = w.account_data(&key);
            let stamps: Vec<(usize, u64)> = (0..data.len().saturating_sub(7))
                .filter_map(|at| {
                    let v = le(&data, at);
                    (v <= c.slot && c.slot - v <= 1_000).then(|| (at, c.slot - v))
                })
                .collect();
            notes.push(format!(
                "{key}: slot stamps (offset, age) {stamps:?} kept at their age"
            ));
            book_stamps.push((key, stamps));
        }
        notes.push("SlotHashes: the 512 slots before the clock, rewritten at every move".into());
        notes.push("signatures: not verified (the world's setting)".into());

        let receipts = support::temp_dir("monday");
        let mut config = w.config(&owner, CEILING, &receipts);
        config.lookup_table = Some(TABLE);
        let mut m = Self {
            w,
            config,
            owner,
            steps: Vec::new(),
            receipts,
            notes,
            slot_stamps,
            time_stamps,
            book_stamps,
            last_out: String::new(),
        };
        m.advance(slots, seconds);
        m
    }

    /// Move the clock, keep the TSLA oracle writes as fresh as at the
    /// snapshot, and rewrite SlotHashes.
    fn advance(&mut self, slots: u64, seconds: i64) {
        self.w.advance(slots, seconds);
        let now = self.w.slot();
        let map_key = self.w.network().perp_asset_map;
        let mut account = self.w.account(&map_key).expect("map");
        let unix = clock(&self.w.svm).unix_timestamp;
        for &(at, age) in &self.slot_stamps {
            account.data[at..at + 8].copy_from_slice(&(now - age).to_le_bytes());
        }
        for &(at, age) in &self.time_stamps {
            account.data[at..at + 8].copy_from_slice(&(unix - age).to_le_bytes());
        }
        self.w.set_account(map_key, account);
        for (key, stamps) in self.book_stamps.clone() {
            let mut account = self.w.account(&key).expect("book account");
            for (at, age) in stamps {
                account.data[at..at + 8].copy_from_slice(&(now - age).to_le_bytes());
            }
            self.w.set_account(key, account);
        }
        let mut hashes = vec![0u8; 8 + 512 * 40];
        hashes[..8].copy_from_slice(&512u64.to_le_bytes());
        for i in 0..512u64 {
            let at = 8 + 40 * i as usize;
            let slot = now - 1 - i;
            hashes[at..at + 8].copy_from_slice(&slot.to_le_bytes());
            hashes[at + 8..at + 40].copy_from_slice(&[(slot % 251) as u8; 32]);
        }
        let mut sysvar = self
            .w
            .account(&SLOT_HASHES)
            .unwrap_or(solana_account::Account {
                lamports: 1_000_000_000,
                data: Vec::new(),
                owner: solana_pubkey::pubkey!("Sysvar1111111111111111111111111111111111111"),
                executable: false,
                rent_epoch: 0,
            });
        sysvar.data = hashes;
        self.w.set_account(SLOT_HASHES, sysvar);
    }

    fn net(&self) -> vigil_ix::Network {
        self.w.network()
    }

    fn keys(&self) -> MarginKeys {
        MarginKeys::derive(&self.net().pool().pool, &self.owner)
    }

    fn read<T: anchor_lang::AccountDeserialize>(&self, key: &Pubkey) -> T {
        let data = self.w.account_data(key);
        T::try_deserialize(&mut data.as_slice()).expect("decodes")
    }

    fn pool(&self) -> Pool {
        self.read(&self.net().pool().pool)
    }

    fn margin(&self) -> MarginAccount {
        self.read(&self.keys().margin_account)
    }

    fn asset(&self) -> Asset {
        self.read(&vigil_ix::asset_address(
            &self.net().pool().pool,
            &self.w.mint,
        ))
    }

    /// The debt at the pool's last accrual (the program accrues first).
    fn debt(&self) -> u64 {
        let index = self.pool().ledger.borrow_index;
        u64::try_from((self.margin().debt_shares * index).div_ceil(WAD)).expect("debt")
    }

    fn escrow_raw(&self) -> u64 {
        self.margin().positions[0].amount
    }

    fn usdc_account(&self) -> Pubkey {
        vigil_ix::associated_token_address(&self.owner, &self.net().usdc_mint)
    }

    fn token_account(&self) -> Pubkey {
        vigil_ix::associated_token_address_for(&self.owner, &self.w.mint, &self.w.token_program)
    }

    fn wallet_usdc(&self) -> u64 {
        self.w.token_amount(&self.usdc_account())
    }

    fn wallet_tokens(&self) -> u64 {
        self.w.token_amount(&self.token_account())
    }

    fn lamports(&self) -> u64 {
        self.w.lamports(&self.owner)
    }

    fn vault(&self) -> u64 {
        self.w.token_amount(&self.net().pool().usdc_vault)
    }

    fn entry(&self) -> phoenix_cpi::PerpPriceEntry {
        let map = self.w.account_data(&self.net().perp_asset_map);
        phoenix_cpi::decode_perp_entry(&map, self.w.perp_index).expect("TSLA entry")
    }

    fn short(&self) -> i64 {
        phoenix_cpi::trader_base_lots(
            &self.w.account_data(&self.keys().hedge_trader),
            self.entry().asset_id,
        )
        .expect("hedge map")
    }

    fn trader_cash(&self, key: &Pubkey) -> i64 {
        phoenix_cpi::decode_trader_header(&self.w.account_data(key))
            .expect("trader")
            .quote_lot_collateral
    }

    fn state_line(&self) -> String {
        let keys = self.keys();
        format!(
            "debt {} | escrow {} raw | short {} lots | hedge cash {} | trade cash {} | wallet USDC {} TSLAx {} | vault {} | weights v{}",
            self.debt(),
            self.escrow_raw(),
            -self.short(),
            self.trader_cash(&keys.hedge_trader),
            self.trader_cash(&keys.trade_trader),
            self.wallet_usdc(),
            self.wallet_tokens(),
            self.vault(),
            self.asset().params_version,
        )
    }

    /// `status`'s health block, through the tool's reads.
    fn health(&mut self) -> serde_json::Value {
        let mut cluster = SnapshotCluster::new(&mut self.w);
        let mut out = Vec::new();
        let mut env = Env::connect(&self.config, &mut cluster, &mut out).expect("env");
        let v = read::status(&mut env, Some(self.owner))
            .map(|v| v["health"].clone())
            .expect("status");
        drop(env);
        if v.is_null() {
            let text = String::from_utf8_lossy(&out);
            println!("STATUS (health null) | {}", text.replace('\n', " / "));
            if let Some(m) = cluster.simulated.last() {
                println!("STATUS LOGS | {}", m.logs.join(" / "));
            }
        }
        v
    }

    fn record(&mut self, section: &'static str, label: &str, ran: &Ran, sent: bool, before: u64) {
        let last = ran.sent.last().or(ran.simulated.last());
        let lamports_after = self.lamports();
        let mut step = Step {
            section,
            label: label.to_string(),
            accepted: ran.result.is_ok(),
            sent: sent && ran.result.is_ok(),
            error: None,
            log_tail: Vec::new(),
            units: last.and_then(|m| m.units),
            limit: limit_of(&ran.out),
            wire: last.map(|m| m.wire_bytes),
            version: last.map(|m| m.version),
            lamports_delta: lamports_after as i64 - before as i64,
            lamports_after,
            after: String::new(),
        };
        match &ran.result {
            Ok(o) => {
                if let Some(r) = &o.receipt {
                    step.units = r["transaction"]["computeUnitsConsumed"].as_u64();
                }
            }
            Err(e) => {
                step.error = Some(e.to_string());
                let logs = match e {
                    CliError::SimulationFailed { logs, .. } => logs.clone(),
                    _ => last.map(|m| m.logs.clone()).unwrap_or_default(),
                };
                step.log_tail = logs.iter().rev().take(log_tail()).rev().cloned().collect();
            }
        }
        step.after = self.state_line();
        self.steps.push(step);
    }

    /// The runbook's rule: the dry run first, then the same command sent.
    /// Both are recorded; returns whether the send was accepted.
    fn step(
        &mut self,
        section: &'static str,
        label: &str,
        build: impl Fn(&mut Env<'_>) -> CliResult<Action>,
    ) -> bool {
        let slot = self.w.slot();
        let before = self.lamports();
        let dry = run(&mut self.w, &self.config, false, &build);
        assert_eq!(self.w.slot(), slot);
        self.last_out = dry.out.clone();
        self.record(section, &format!("{label} (dry run)"), &dry, false, before);
        if dry.result.is_err() {
            return false;
        }
        let ran = run(&mut self.w, &self.config, true, &build);
        if std::env::var_os("VIGIL_CLI_PRINT").is_some() {
            println!("{}", ran.out);
        }
        self.record(section, label, &ran, true, before);
        let ok = ran.result.is_ok();
        if ok {
            self.advance(STEP_SLOTS, STEP_SECONDS);
        }
        ok
    }

    /// A dry run only (a check, or a refusal the runbook expects).
    fn dry(
        &mut self,
        section: &'static str,
        label: &str,
        build: impl Fn(&mut Env<'_>) -> CliResult<Action>,
    ) -> Ran {
        let before = self.lamports();
        let ran = run(&mut self.w, &self.config, false, &build);
        self.record(section, label, &ran, false, before);
        ran
    }

    /// A transaction outside the tool (the table's two instructions, the
    /// unwind), compiled as the tool compiles, held to the packet limit,
    /// sent to the world; recorded like a step.
    fn raw(
        &mut self,
        section: &'static str,
        label: &str,
        instructions: &[Instruction],
        limit: u32,
        extra_signers: usize,
    ) -> Result<(), String> {
        let before = self.lamports();
        let simulate_only = label.starts_with("expect refusal");
        self.w.svm.expire_blockhash();
        let blockhash = self.w.svm.latest_blockhash();
        let owner = self.owner;
        let compiled = {
            let mut cluster = SnapshotCluster::new(&mut self.w);
            vigil_cli::transaction::compile(
                &mut cluster,
                Some(&TABLE),
                instructions,
                limit,
                &owner,
                &blockhash,
            )
        };
        let mut step = Step {
            section,
            label: label.to_string(),
            accepted: false,
            sent: false,
            error: None,
            log_tail: Vec::new(),
            units: None,
            limit: Some(u64::from(limit)),
            wire: None,
            version: None,
            lamports_delta: 0,
            lamports_after: before,
            after: String::new(),
        };
        let result = match compiled {
            Err(e) => Err(format!("compile: {e}")),
            Ok(c) => {
                let mut tx: VersionedTransaction = c.tx.clone();
                let required = usize::from(tx.message.header().num_required_signatures);
                assert_eq!(required, 1 + extra_signers, "{label}: signers");
                tx.signatures = (0..required)
                    .map(|i| {
                        let mut b = [0u8; 64];
                        b[..8].copy_from_slice(&(self.w.slot() + i as u64).to_le_bytes());
                        b[8..16].copy_from_slice(&(self.steps.len() as u64).to_le_bytes());
                        Signature::from(b)
                    })
                    .collect();
                let size = wire_bytes(&tx).len();
                step.wire = Some(size);
                step.version = Some(c.version());
                if size > PACKET_DATA_SIZE {
                    Err(format!("{size} bytes, above {PACKET_DATA_SIZE}"))
                } else {
                    // An expected refusal is simulated, as the tools do before
                    // sending: it costs nothing.
                    let outcome = if simulate_only {
                        self.w.svm.simulate_transaction(tx).map(|info| info.meta)
                    } else {
                        self.w.svm.send_transaction(tx)
                    };
                    match outcome {
                        Ok(meta) => {
                            step.units = Some(meta.compute_units_consumed);
                            Ok(())
                        }
                        Err(failed) => {
                            step.log_tail = failed
                                .meta
                                .logs
                                .iter()
                                .rev()
                                .take(log_tail())
                                .rev()
                                .cloned()
                                .collect();
                            Err(format!("{:?}", failed.err))
                        }
                    }
                }
            }
        };
        step.accepted = result.is_ok();
        step.sent = result.is_ok() && !simulate_only;
        step.error = result.as_ref().err().cloned();
        step.lamports_after = self.lamports();
        step.lamports_delta = step.lamports_after as i64 - before as i64;
        step.after = self.state_line();
        self.steps.push(step);
        if result.is_ok() && !simulate_only {
            self.advance(STEP_SLOTS, STEP_SECONDS);
        }
        result
    }

    fn print(&self, name: &str) {
        for n in &self.notes {
            println!("INTERVENTION | {name} | {n}");
        }
        for s in &self.steps {
            println!(
                "STEP | {name} | {} | {} | {} | cu {} of {} | {} bytes {} | lamports {:+} -> {} | {}{}",
                s.section,
                s.label,
                match (s.accepted, s.sent) {
                    (true, true) => "SENT",
                    (true, false) => "ACCEPTED (dry)",
                    _ => "REFUSED",
                },
                s.units.map_or("-".into(), |u| u.to_string()),
                s.limit.map_or("-".into(), |u| u.to_string()),
                s.wire.map_or("-".into(), |u| u.to_string()),
                s.version.unwrap_or("-"),
                s.lamports_delta,
                s.lamports_after,
                s.after,
                s.error
                    .as_ref()
                    .map(|e| format!(
                        " | ERROR {} | LOGS {}",
                        e.lines().next().unwrap_or(""),
                        s.log_tail.join(" / ")
                    ))
                    .unwrap_or_default()
            );
        }
    }

    /// Every step not labelled as a check or an expected refusal was accepted.
    fn require(&self, name: &str) {
        let refused: Vec<String> = self
            .steps
            .iter()
            .filter(|s| {
                !s.accepted
                    && !s.label.starts_with("expect refusal")
                    && !s.label.starts_with("check")
            })
            .map(|s| {
                format!(
                    "{} {}: {}",
                    s.section,
                    s.label,
                    s.error.clone().unwrap_or_default()
                )
            })
            .collect();
        assert!(
            refused.is_empty(),
            "{name}: refused steps:\n{}",
            refused.join("\n")
        );
    }

    fn sent(&self) -> usize {
        self.steps.iter().filter(|s| s.sent).count()
    }

    // --- the sequence's pieces -------------------------------------------

    fn release(&mut self, section: &'static str) {
        self.step(section, "set-hedge-floor TSLAx 0", |env| {
            borrower::set_hedge_floor(env, "TSLAx", 0)
        });
        let owner = self.owner;
        self.step(
            section,
            &format!("rebalance-hedge --owner {owner} TSLAx (release)"),
            |env| keeper::rebalance_hedge(env, &owner, "TSLAx"),
        );
        let again = self.dry(
            section,
            "expect refusal: rebalance-hedge again (6096, nothing to do)",
            |env| keeper::rebalance_hedge(env, &owner, "TSLAx"),
        );
        assert!(
            matches!(&again.result, Err(CliError::SimulationFailed { error, .. }) if error.contains("NothingToRebalance")),
            "after the release a second rebalance has nothing to do: {:?}",
            again.result.as_ref().err()
        );
    }

    fn lower(&mut self, section: &'static str) {
        let path = lowered_file();
        self.step(section, "set-weights TSLAx --risk-params scripts/mainnet/monday/risk-params-v3-tslax-lowered.json", |env| {
            admin::set_weights_from(env, "TSLAx", 100, 0, &path)
        });
    }

    fn restore(&mut self, section: &'static str) {
        let path = restored_file();
        self.step(
            section,
            "set-weights TSLAx --risk-params scripts/mainnet/monday/risk-params-v4-restored.json",
            |env| admin::set_weights_from(env, "TSLAx", 100, 0, &path),
        );
    }

    /// The liquidation by the owner's own wallet, repaying what it holds.
    /// Returns (cap, repaid, seized).
    fn liquidate(&mut self, section: &'static str, trim: bool) -> (Option<u64>, u64, u64) {
        let owner = self.owner;
        let balance = self.wallet_usdc();
        let usdc_before = balance;
        let debt_before = self.debt();
        let escrow_before = self.escrow_raw();
        let tokens_before = self.wallet_tokens();
        let short_before = self.short();
        let label = format!(
            "liquidate --owner {owner} TSLAx --repay cap{}",
            if trim { "" } else { " --no-trim" }
        );
        self.step(section, &label, |env| {
            keeper::liquidate(
                env,
                &owner,
                "TSLAx",
                keeper::Repay::Cap,
                trim,
                keeper::DEFAULT_CAP_MARGIN_BPS,
            )
        });
        // The program's cap, as the dry run printed it.
        let cap = self
            .last_out
            .lines()
            .find(|l| l.starts_with("repay bound"))
            .and_then(|l| {
                l.split("cap is ")
                    .nth(1)?
                    .split_whitespace()
                    .next()?
                    .replace('.', "")
                    .parse()
                    .ok()
            });
        let repaid = usdc_before - self.wallet_usdc();
        let seized = self.wallet_tokens() - tokens_before;
        assert_eq!(
            escrow_before - self.escrow_raw(),
            seized,
            "what left the escrow is what the wallet got"
        );
        println!(
            "LIQUIDATION | cap {cap:?} | wallet {balance} | repaid {repaid} | debt {debt_before} -> {} | seized {seized} raw | short {} -> {} | bound: {}",
            self.debt(),
            -short_before,
            -self.short(),
            self.last_out.lines().filter(|l| l.starts_with("repay bound") || l.starts_with("hedge short")).collect::<Vec<_>>().join(" / ")
        );
        (cap, repaid, seized)
    }

    /// The Vigil part of `unwind --amount UNWIND_RAW`: `begin_unwind`, the
    /// stand-in swap (intervention 4), `repay` of the proceeds, `end_unwind`,
    /// one v0 transaction through the table, as `scripts/g0-mainnet`
    /// composes it.
    fn unwind(&mut self, section: &'static str) -> Result<u64, String> {
        let net = self.net();
        let owner = self.owner;
        let mint = self.w.mint;
        let token_program = self.w.token_program;
        // The counterparty: its two token accounts, its USDC written.
        let maker = Pubkey::new_unique();
        self.w.set_lamports(&maker, 1_000_000_000);
        self.w.setup(
            &maker,
            &[
                vigil_ix::create_ata_idempotent(&maker, &maker, &net.usdc_mint),
                vigil_ix::create_ata_idempotent_for(&maker, &maker, &mint, &token_program),
            ],
        );
        let maker_usdc = vigil_ix::associated_token_address(&maker, &net.usdc_mint);
        let maker_tokens = vigil_ix::associated_token_address_for(&maker, &mint, &token_program);
        let e = self.entry();
        let price = e.micro_usd_per_unit(e.median_spot_ticks()).expect("price");
        let value =
            u64::try_from(u128::from(UNWIND_RAW) * u128::from(price) / 100_000_000).expect("value");
        let proceeds = value * (10_000 - UNWIND_DISCOUNT_BPS) / 10_000;
        self.w.set_token_amount(&maker_usdc, proceeds);
        self.notes.push(format!(
            "unwind: stand-in route sells {UNWIND_RAW} raw for {proceeds} USDC atoms ({UNWIND_DISCOUNT_BPS} bps under the {value} of Vigil's index); the counterparty's USDC written by the harness"
        ));
        let mut swap_ix = Vec::new();
        // Token-2022 TransferChecked (12): shares from the owner to the maker.
        let mut data = vec![12u8];
        data.extend_from_slice(&UNWIND_RAW.to_le_bytes());
        data.push(self.asset().decimals);
        swap_ix.push(Instruction {
            program_id: token_program,
            accounts: vec![
                AccountMeta::new(self.token_account(), false),
                AccountMeta::new_readonly(mint, false),
                AccountMeta::new(maker_tokens, false),
                AccountMeta::new_readonly(owner, true),
            ],
            data,
        });
        // SPL Token Transfer (3): USDC from the maker to the owner.
        let mut data = vec![3u8];
        data.extend_from_slice(&proceeds.to_le_bytes());
        swap_ix.push(Instruction {
            program_id: phoenix_cpi::SPL_TOKEN_PROGRAM_ID,
            accounts: vec![
                AccountMeta::new(maker_usdc, false),
                AccountMeta::new(self.usdc_account(), false),
                AccountMeta::new_readonly(maker, true),
            ],
            data,
        });
        let held = [mint];
        let plan = vigil_ix::UnwindPlan {
            owner,
            mint,
            token_program,
            destination: self.token_account(),
            amount: UNWIND_RAW,
            owner_usdc: self.usdc_account(),
            repay: proceeds,
            held_after: &held,
            compute_unit_limit: None,
        };
        let ixs = vigil_ix::unwind(&net, &plan, swap_ix);
        let debt = self.debt();
        let tokens = self.wallet_tokens();
        let usdc = self.wallet_usdc();
        self.raw(
            section,
            &format!("unwind --lut {TABLE} --amount {UNWIND_RAW} (Vigil part; stand-in swap)"),
            &ixs,
            600_000,
            1,
        )?;
        assert_eq!(
            self.wallet_tokens(),
            tokens,
            "the route sold exactly what begin_unwind released"
        );
        assert_eq!(self.wallet_usdc(), usdc, "the proceeds went to the debt");
        assert!(
            self.debt() + proceeds >= debt && self.debt() < debt,
            "the debt fell by the proceeds"
        );
        Ok(proceeds)
    }

    /// The table's two instructions as `lut --deactivate` and `lut --close`
    /// build them (`scripts/g0-mainnet/src/unwind/lut.ts`).
    fn table_ix(&self, tag: u32) -> Instruction {
        let mut accounts = vec![
            AccountMeta::new(TABLE, false),
            AccountMeta::new_readonly(self.owner, true),
        ];
        if tag == 4 {
            accounts.push(AccountMeta::new(self.owner, false));
        }
        Instruction {
            program_id: ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
            accounts,
            data: tag.to_le_bytes().to_vec(),
        }
    }

    fn deactivation_slot(&self) -> Option<u64> {
        self.w.account(&TABLE).map(|a| le(&a.data, 4))
    }

    /// The cash and the collateral back, the lender redeemed, the entry
    /// revoked. The table is deactivated first (nothing after the unwind
    /// needs it) and closed once its deactivation has left SlotHashes.
    fn exit(&mut self, exit: Exit) {
        let mut unwound = None;
        if exit == Exit::SellToRepay {
            unwound = Some(self.unwind("3.1").expect("the Vigil part of the unwind"));
        }
        // The table: nothing below needs it.
        let deactivate = self.table_ix(3);
        self.raw(
            "3.2",
            &format!("lut --deactivate --lut {TABLE}"),
            &[deactivate],
            200_000,
            0,
        )
        .expect("deactivate");
        let deactivated = self.deactivation_slot().expect("table");
        // A close now is refused: the deactivation slot is still in
        // SlotHashes (`lut --close` reads it and says how long remains).
        let close = self.table_ix(4);
        let early = self.raw(
            "3.2",
            &format!(
                "expect refusal: lut --close --lut {TABLE} right after (deactivation + {} slots)",
                self.w.slot() - deactivated
            ),
            &[close],
            200_000,
            0,
        );
        assert!(
            early.is_err(),
            "the table cannot close while its deactivation slot is in SlotHashes"
        );
        // Every command below runs with VIGIL_LOOKUP_TABLE still set to the
        // deactivating table: none needs it (each fits as legacy).
        self.step("3.3", "repay all --from trade", |env| {
            borrower::repay(env, "all", true)
        });
        let debt_left = self.debt();
        if debt_left > 0 {
            self.step("3.3", "repay all", |env| borrower::repay(env, "all", false));
        }
        self.step("3.4", "withdraw-cash all", |env| {
            borrower::withdraw_cash(env, "all")
        });
        self.step("3.5", "withdraw TSLAx all", |env| {
            borrower::withdraw(env, "TSLAx", "all")
        });
        let owner = self.owner;
        self.step("3.6", "redeem all", |env| lender::redeem(env, "all"));
        self.step("3.7", &format!("revoke {owner}"), |env| {
            admin::revoke(env, &owner)
        });
        // The close, once the deactivation slot has left SlotHashes (513
        // slots; the five commands above take about 750 at a minute each).
        let now = self.w.slot();
        let wait = (deactivated + 513).saturating_sub(now);
        if wait > 0 {
            self.advance(wait, i64::try_from(wait * 2 / 5).expect("s"));
        }
        let close = self.table_ix(4);
        let table_lamports = self.w.lamports(&TABLE);
        let before = self.lamports();
        let label = format!(
            "lut --close --lut {TABLE} (deactivation + {} slots)",
            self.w.slot() - deactivated
        );
        self.raw("3.8", &label, &[close], 200_000, 0)
            .expect("close");
        assert!(
            self.w.account(&TABLE).is_none_or(|a| a.lamports == 0),
            "the table is gone"
        );
        assert_eq!(
            self.lamports(),
            before + table_lamports - FEE,
            "the table's lamports came back"
        );
        println!(
            "EXIT | {exit:?} | unwound proceeds {unwound:?} | table deactivated at {deactivated}, closed at {} | debt after trade repay {debt_left}",
            self.w.slot()
        );
    }
}

impl Drop for Monday {
    fn drop(&mut self) {
        // On a failed assertion, the steps so far are the diagnosis.
        if std::thread::panicking() {
            self.print("PANIC");
        }
    }
}

/// The local build is the binary mainnet runs. This holds on the machine that
/// built the deployed binary and nowhere else: the ELF embeds a path of the
/// build machine, so another machine builds a program with the same source
/// and another hash. Run it there after any change under `programs/`:
/// `cargo test -p vigil-cli --test mainnet_monday -- --ignored the_local_build`.
#[test]
#[ignore = "holds only on the machine that built the deployed binary"]
fn the_local_build_is_the_binary_mainnet_runs() {
    let w = MainnetWorld::load_named(MONDAY_SNAPSHOT);
    assert_eq!(
        support::vigil_hash(),
        w.vigil_hash,
        "target/deploy/vigil.so is mainnet's Vigil"
    );
}

/// The two committed calibrations for Monday derive from the published one
/// exactly: v3 changes TSLAx's weight table and nothing else, v4 changes
/// nothing but the version. Both hashes are the canonical ones (the loader
/// refuses any other).
#[test]
fn the_monday_calibrations_derive_from_version_2() {
    let load = |p: &std::path::Path| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(p).expect("read")).expect("JSON")
    };
    let v2 = load(&repo_root().join("risk/out/risk-params.json"));
    let v3 = load(&lowered_file());
    let v4 = load(&restored_file());
    for (file, version) in [(&v3, 3), (&v4, 4)] {
        assert_eq!(file["hashed"]["params_version"], version);
        assert_eq!(file["unhashed"], v2["unhashed"]);
    }
    let rp3 = vigil_cli::inputs::load_risk_params(&lowered_file()).expect("v3 loads");
    let rp4 = vigil_cli::inputs::load_risk_params(&restored_file()).expect("v4 loads");
    let rp2 = vigil_cli::inputs::load_risk_params(&repo_root().join("risk/out/risk-params.json"))
        .expect("v2");
    // v4 = v2 but the version.
    let mut expected = v2["hashed"].clone();
    expected["params_version"] = serde_json::json!(4);
    assert_eq!(v4["hashed"], expected);
    // v3 = v2 but the version and TSLAx's table.
    let mut v3_back = v3["hashed"].clone();
    v3_back["params_version"] = serde_json::json!(2);
    let tsla = |h: &mut serde_json::Value| -> serde_json::Value {
        let a = h["assets"]
            .as_array_mut()
            .expect("assets")
            .iter_mut()
            .find(|a| a["token"] == "TSLAx")
            .expect("TSLAx");
        std::mem::take(&mut a["weight_table"])
    };
    let lowered_table = tsla(&mut v3_back);
    let mut v2_hashed = v2["hashed"].clone();
    let _ = tsla(&mut v2_hashed);
    assert_eq!(v3_back, v2_hashed, "v3 changes TSLAx's table only");
    for row in lowered_table["rows"].as_array().expect("rows") {
        for tier in row["tiers"].as_array().expect("tiers") {
            assert_eq!(
                (tier["initial"].as_u64(), tier["maintenance"].as_u64()),
                (Some(2_500), Some(3_000))
            );
        }
        assert_eq!(row["hedged"]["initial"], 3_000);
        assert_eq!(row["hedged"]["maintenance"], 3_400);
    }
    assert_eq!(
        rp4.token("TSLAx").expect("t").table,
        rp2.token("TSLAx").expect("t").table
    );
    assert_ne!(
        rp3.token("TSLAx").expect("t").table,
        rp2.token("TSLAx").expect("t").table
    );
    println!("CALIBRATIONS | v3 {} | v4 {}", rp3.hash_hex, rp4.hash_hex);
}

/// What `run_sequence` measured, for the comparison of the two orders.
struct Report {
    sent: usize,
    lamports_spent: i64,
    min_lamports: u64,
    usdc_end: u64,
    tokens_end: u64,
}

fn run_sequence(name: &str, order: Order, exit: Exit) -> Report {
    let mut m = Monday::new();
    let owner = m.owner;
    let start = (
        m.lamports(),
        m.wallet_usdc(),
        m.wallet_tokens(),
        m.escrow_raw(),
    );
    let weights_v2 = m.asset().weights;
    let shares_start = {
        let p: vigil::state::LenderPosition = m.read(&vigil_ix::lender_position_address(
            &m.net().pool().pool,
            &owner,
        ));
        p.shares
    };
    println!(
        "START | {name} | {} | lamports {} | shares {shares_start}",
        m.state_line(),
        start.0
    );
    let h = m.health();
    println!("HEALTH | {name} | Monday open, before anything | {h}");
    assert_eq!(h["healthy"], true);
    let lend_vault = m.vault();

    let mut release_return = 0;
    if order == Order::ReleaseFirst {
        let (vault, debt) = (m.vault(), m.debt());
        m.release("1");
        release_return = m.vault() - vault;
        println!("RELEASE | {name} | vault +{release_return} | debt {debt} -> {} | short {} | hedge cash {}", m.debt(), m.short(), m.trader_cash(&m.keys().hedge_trader));
        assert_eq!(m.short(), 0);
        assert_eq!(
            m.trader_cash(&m.keys().hedge_trader),
            0,
            "the release returned all the hedge's cash"
        );
    }

    m.lower("2.1");
    let h = m.health();
    println!("HEALTH | {name} | weights lowered | {h}");
    assert_eq!(
        h["healthy"], false,
        "the lowered weights make the account unhealthy"
    );
    // Anyone's rebalance now: what the bot's hedge-first or a keeper would do.
    let probe = m.dry(
        "2.2",
        "check: rebalance-hedge on the lowered weights (must NOT be sent)",
        |env| keeper::rebalance_hedge(env, &owner, "TSLAx"),
    );
    for line in probe
        .simulated
        .last()
        .map(|m| m.logs.clone())
        .unwrap_or_default()
        .iter()
        .filter(|l| l.starts_with("Program data: "))
    {
        println!("HEDGE-EVENT | {name} | grow on the lowered weights | {line}");
    }
    println!(
        "HEDGE-PROBE | {name} | accepted {} | {}",
        probe.result.is_ok(),
        probe
            .out
            .lines()
            .filter(|l| l.contains("pool USDC vault")
                || l.contains("short now")
                || l.contains("events"))
            .collect::<Vec<_>>()
            .join(" / ")
    );
    let (cap, repaid, seized) = m.liquidate("2.3", true);
    let h = m.health();
    println!("HEALTH | {name} | after the liquidation | {h}");
    // What the bot's trim (or a keeper) would send now, still on the
    // lowered weights: a hedge that grows.
    let after = m.dry(
        "2.3",
        "check: rebalance-hedge after the liquidation, weights still lowered (must NOT be sent)",
        |env| keeper::rebalance_hedge(env, &owner, "TSLAx"),
    );
    println!(
        "TRIM-PROBE | {name} | accepted {} | {}",
        after.result.is_ok(),
        after
            .out
            .lines()
            .filter(|l| l.contains("pool USDC vault  ") || l.contains("short now"))
            .collect::<Vec<_>>()
            .join(" / ")
    );
    m.restore("2.4");
    if order == Order::ReleaseFirst {
        // Floor 0, weights restored: nothing for anyone's rebalance to do.
        let quiet = m.dry(
            "2.4",
            "expect refusal: rebalance-hedge once the weights are restored (6096)",
            |env| keeper::rebalance_hedge(env, &owner, "TSLAx"),
        );
        assert!(
            matches!(&quiet.result, Err(CliError::SimulationFailed { error, .. }) if error.contains("NothingToRebalance")),
            "after the restore nothing would hedge: {:?}",
            quiet.result.as_ref().err().map(|e| e.to_string())
        );
    }
    assert_eq!(
        m.asset().weights,
        weights_v2,
        "today's weights are back, to the bps"
    );
    assert_eq!(m.pool().risk_params_version, 4);
    let h = m.health();
    println!("HEALTH | {name} | weights restored | {h}");

    if order == Order::LiquidateFirst {
        let (vault, debt) = (m.vault(), m.debt());
        m.release("1");
        release_return = m.vault() - vault;
        println!(
            "RELEASE | {name} | vault +{release_return} | debt {debt} -> {}",
            m.debt()
        );
    }

    m.exit(exit);
    // `status` with the closed table still configured: nothing needs it.
    let h = m.health();
    println!("HEALTH | {name} | the end, table closed but configured | {h}");
    assert_eq!(h["debt"], "0", "status reads the end state");

    m.print(name);
    m.require(name);
    let end_usdc = m.wallet_usdc();
    let end_tokens = m.wallet_tokens();
    let lamports_end = m.lamports();
    let pool = m.pool();
    // The end state.
    assert_eq!(m.debt(), 0, "no debt");
    assert_eq!(m.escrow_raw(), 0, "the escrow is empty");
    assert_eq!(
        m.w.token_amount(&vigil_ix::escrow_address(
            &m.keys().margin_account,
            &m.w.mint
        )),
        0
    );
    assert_eq!(m.short(), 0, "no short");
    assert_eq!(
        m.trader_cash(&m.keys().trade_trader),
        0,
        "trading account empty"
    );
    assert_eq!(
        m.trader_cash(&m.keys().hedge_trader),
        0,
        "hedge account empty"
    );
    let position: vigil::state::LenderPosition = m.read(&vigil_ix::lender_position_address(
        &m.net().pool().pool,
        &owner,
    ));
    assert_eq!(position.shares, 0, "the lender redeemed every share");
    assert!(
        m.w.account(&vigil_ix::allowed_address(&m.net().pool().pool, &owner))
            .is_none_or(|a| a.lamports == 0),
        "the allowlist entry is closed"
    );
    // Every raw unit of TSLAx: the escrow's, less what the unwind sold.
    let sold = if exit == Exit::SellToRepay {
        UNWIND_RAW
    } else {
        0
    };
    assert_eq!(
        end_tokens,
        start.2 + start.3 - sold,
        "every TSLAx raw unit is back but the sold ones"
    );
    // The lamports: one fee per transaction, the entry's and the table's rent back.
    let fees = m
        .steps
        .iter()
        .filter(|s| s.sent)
        .map(|s| {
            if s.label.starts_with("unwind") {
                2 * FEE
            } else {
                FEE
            }
        })
        .sum::<u64>();
    let spent = start.0 as i64 - lamports_end as i64;
    let min_lamports = m.steps.iter().map(|s| s.lamports_after).min().unwrap_or(0);
    println!(
        "END | {name} | {} | transactions {} | lamports {} -> {lamports_end} (spent {spent}, fees {fees}) | lowest {min_lamports} | USDC {} -> {end_usdc} | TSLAx {} -> {end_tokens} | vault left {} (was {lend_vault} with the debt out) | cap {cap:?} repaid {repaid} seized {seized} | release +{release_return}",
        m.state_line(),
        m.sent(),
        start.0,
        start.1,
        start.2,
        m.vault()
    );
    assert_eq!(
        pool.ledger.cash,
        m.vault(),
        "the books hold exactly the vault"
    );
    // The lamports, to the lamport: 5,000 a signature, the allowlist
    // entry's and the table's rent back. The stand-in swap adds a second
    // signature to the unwind that the real route does not have.
    let table_rent = 6_949_440;
    let entry_rent = 1_021_080;
    assert_eq!(
        lamports_end as i64,
        start.0 as i64 + table_rent + entry_rent - fees as i64,
        "the wallet's lamports reconcile"
    );
    let _ = std::fs::remove_dir_all(&m.receipts);
    Report {
        sent: m.sent(),
        lamports_spent: spent,
        min_lamports,
        usdc_end: end_usdc,
        tokens_end: end_tokens,
    }
}

#[test]
fn monday_release_first_then_liquidate_then_sell_to_repay() {
    let r = run_sequence("B-release-first", Order::ReleaseFirst, Exit::SellToRepay);
    println!("REPORT | release first | sent {} | lamports spent {} | lowest {} | USDC end {} | TSLAx end {}", r.sent, r.lamports_spent, r.min_lamports, r.usdc_end, r.tokens_end);
}

#[test]
fn monday_fallback_when_the_swap_leg_fails() {
    let r = run_sequence("B-fallback", Order::ReleaseFirst, Exit::Fallback);
    println!(
        "REPORT | fallback | sent {} | lamports spent {} | lowest {} | USDC end {} | TSLAx end {}",
        r.sent, r.lamports_spent, r.min_lamports, r.usdc_end, r.tokens_end
    );
}

#[test]
fn monday_liquidate_first_with_the_hedge_open() {
    let r = run_sequence(
        "A-liquidate-first",
        Order::LiquidateFirst,
        Exit::SellToRepay,
    );
    println!("REPORT | liquidate first | sent {} | lamports spent {} | lowest {} | USDC end {} | TSLAx end {}", r.sent, r.lamports_spent, r.min_lamports, r.usdc_end, r.tokens_end);
}

/// The launch's table closes 513 slots after its deactivation, not 512:
/// the lookup table program (mainnet's build) refuses while the slot is in
/// SlotHashes and says how many slots remain.
#[test]
fn the_lookup_table_closes_513_slots_after_its_deactivation() {
    let mut m = Monday::new();
    let deactivate = m.table_ix(3);
    m.raw("p", "lut --deactivate", &[deactivate], 200_000, 0)
        .expect("deactivate");
    let deactivated = m.deactivation_slot().expect("slot");
    let mut results = Vec::new();
    for target in [deactivated + 151, deactivated + 512, deactivated + 513] {
        let now = m.w.slot();
        if target > now {
            m.advance(target - now, 1);
        }
        let close = m.table_ix(4);
        let at = m.w.slot() - deactivated;
        let table_lamports = m.w.lamports(&TABLE);
        let before = m.lamports();
        let label = if at < 513 {
            format!("expect refusal: lut --close at deactivation + {at}")
        } else {
            format!("lut --close at deactivation + {at}")
        };
        let r = m.raw("p", &label, &[close], 200_000, 0);
        let said = m
            .steps
            .last()
            .map(|s| {
                s.log_tail
                    .iter()
                    .find(|l| l.contains("cannot be closed"))
                    .cloned()
            })
            .unwrap_or_default();
        println!(
            "TABLE | close at deactivation + {at} -> {} | {said:?}",
            if r.is_ok() { "closed" } else { "refused" }
        );
        if r.is_ok() {
            assert_eq!(
                m.lamports(),
                before + table_lamports - FEE,
                "the table's lamports came back"
            );
        }
        results.push((at, r.is_ok(), said));
    }
    m.print("table");
    assert!(!results[0].1, "refused at + 151");
    assert!(
        results[0]
            .2
            .as_deref()
            .is_some_and(|l| l.contains("362 blocks")),
        "{:?}",
        results[0]
    );
    assert!(!results[1].1, "refused at + 512");
    assert!(
        results[1]
            .2
            .as_deref()
            .is_some_and(|l| l.contains("1 blocks")),
        "{:?}",
        results[1]
    );
    assert!(results[2].1, "closed at + 513");
}

/// `liquidate --repay cap` repays at most what the liquidator's USDC
/// account holds (1.794819 here, under the program's cap of about 1.83);
/// with a richer wallet it repays the program's cap exactly. An amount above
/// the wallet is refused before any simulation.
#[test]
fn liquidate_repay_cap_is_held_to_the_liquidators_wallet() {
    let mut m = Monday::new();
    m.release("1");
    m.lower("2.1");
    let owner = m.owner;
    let wallet = m.wallet_usdc();
    let cap_of = |out: &str| -> Option<u64> {
        out.lines()
            .find(|l| l.starts_with("repay bound"))
            .and_then(|l| {
                l.split("cap is ")
                    .nth(1)?
                    .split_whitespace()
                    .next()?
                    .replace('.', "")
                    .parse()
                    .ok()
            })
    };
    let repay_of = |out: &str| -> Option<u64> {
        out.lines().find(|l| l.starts_with("repay ")).and_then(|l| {
            l.split(':')
                .nth(1)?
                .split_whitespace()
                .next()?
                .replace('.', "")
                .parse()
                .ok()
        })
    };
    let held = m.dry("p", "liquidate --repay cap (wallet below the cap)", |env| {
        keeper::liquidate(
            env,
            &owner,
            "TSLAx",
            keeper::Repay::Cap,
            true,
            keeper::DEFAULT_CAP_MARGIN_BPS,
        )
    });
    assert!(
        held.result.is_ok(),
        "{:?}",
        held.result.as_ref().err().map(|e| e.to_string())
    );
    let cap = cap_of(&held.out).expect("the cap is printed");
    assert!(
        cap > wallet,
        "the program's cap {cap} is above the wallet's {wallet}"
    );
    assert_eq!(
        repay_of(&held.out),
        Some(wallet),
        "repays what the wallet holds"
    );
    let above = m.dry(
        "p",
        "expect refusal: liquidate --repay (wallet + 1 atom)",
        |env| {
            keeper::liquidate(
                env,
                &owner,
                "TSLAx",
                keeper::Repay::Amount(wallet + 1),
                true,
                keeper::DEFAULT_CAP_MARGIN_BPS,
            )
        },
    );
    let error = above
        .result
        .as_ref()
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(error.contains("holds 1.794819 USDC"), "{error}");
    assert!(above.simulated.is_empty(), "refused before any simulation");
    let bound = held
        .out
        .lines()
        .find(|l| l.starts_with("repay bound"))
        .unwrap_or_default();
    assert!(bound.contains("no cap margin"), "{bound}");
    // Positive control: a wallet above the cap repays the cap, exactly with
    // `--cap-margin-bps 0`, less 50 bps by default.
    let usdc = m.usdc_account();
    m.w.set_token_amount(&usdc, 50 * USDC);
    let exact = m.dry(
        "p",
        "liquidate --repay cap --cap-margin-bps 0 (wallet above the cap)",
        |env| keeper::liquidate(env, &owner, "TSLAx", keeper::Repay::Cap, true, 0),
    );
    assert!(exact.result.is_ok());
    assert_eq!(repay_of(&exact.out), Some(cap), "repays the program's cap");
    let rich = m.dry("p", "liquidate --repay cap (wallet above the cap)", |env| {
        keeper::liquidate(
            env,
            &owner,
            "TSLAx",
            keeper::Repay::Cap,
            true,
            keeper::DEFAULT_CAP_MARGIN_BPS,
        )
    });
    assert!(rich.result.is_ok());
    assert_eq!(
        repay_of(&rich.out),
        Some(keeper::cap_less_margin(cap, 50)),
        "repays the cap less 50 bps"
    );
    m.print("cap");
    println!("CAP | program's cap {cap} | wallet {wallet}");
}

/// The repayment line's amount, in atoms.
fn repay_atoms(out: &str) -> Option<u64> {
    out.lines().find(|l| l.starts_with("repay ")).and_then(|l| {
        l.split(':')
            .nth(1)?
            .split_whitespace()
            .next()?
            .replace('.', "")
            .parse()
            .ok()
    })
}

/// The cap the `repay bound` line prints, in atoms.
fn bound_cap(out: &str) -> Option<u64> {
    out.lines()
        .find(|l| l.starts_with("repay bound"))
        .and_then(|l| {
            l.split("cap is ")
                .nth(1)?
                .split_whitespace()
                .next()?
                .replace('.', "")
                .parse()
                .ok()
        })
}

impl Monday {
    /// Scale the TSLA entry's mark and five oracle prices by
    /// `(10,000 + bps) / 10,000` ticks (rounded down): the price moving
    /// between a probe and a send (harness intervention for this test only).
    fn move_tsla_price(&mut self, bps: i64) -> (u64, u64) {
        let key = self.net().perp_asset_map;
        let mut account = self.w.account(&key).expect("map");
        let start = 48 + ENTRY_LEN * self.w.perp_index as usize;
        let before = self.entry().median_spot_ticks();
        let mut at = vec![start + 40];
        at.extend((0..5).map(|i| start + 48 + 16 * i + 8));
        for offset in at {
            let ticks = le(&account.data, offset);
            let moved = i128::from(ticks) * i128::from(10_000 + bps) / 10_000;
            let moved = u64::try_from(moved).expect("ticks");
            account.data[offset..offset + 8].copy_from_slice(&moved.to_le_bytes());
        }
        self.w.set_account(key, account);
        (before, self.entry().median_spot_ticks())
    }
}

/// The defect of 7 Dec 2026: with the cap binding (the liquidator holds more
/// USDC than the cap), a repayment of the exact cap probed a moment earlier
/// is refused 6117 when the price moved the cap down in between; the cap less
/// the default 50 bps margin, probed at the same moment, is accepted.
#[test]
fn liquidate_repay_cap_keeps_a_margin_below_a_cap_that_moves() {
    let mut m = Monday::new();
    m.release("1");
    m.lower("2.1");
    let owner = m.owner;
    // The cap binds: the liquidator's wallet holds 50 USDC, above the cap.
    let usdc = m.usdc_account();
    m.w.set_token_amount(&usdc, 50 * USDC);
    let probe = |m: &mut Monday, label: &str, margin: u16| -> Ran {
        m.dry("p", label, move |env| {
            keeper::liquidate(env, &owner, "TSLAx", keeper::Repay::Cap, true, margin)
        })
    };
    // The probe: what the tool would repay at this price, with and without
    // the margin.
    let exact = probe(
        &mut m,
        "liquidate --repay cap --cap-margin-bps 0 (probe)",
        0,
    );
    assert!(exact.result.is_ok(), "{:?}", exact.result.as_ref().err());
    let cap = bound_cap(&exact.out).expect("the cap is printed");
    assert_eq!(
        repay_atoms(&exact.out),
        Some(cap),
        "margin 0 repays the cap"
    );
    let margined = probe(&mut m, "liquidate --repay cap (probe, default margin)", 50);
    assert!(margined.result.is_ok());
    let with_margin = repay_atoms(&margined.out).expect("repay line");
    assert_eq!(with_margin, keeper::cap_less_margin(cap, 50));
    let bound = margined
        .out
        .lines()
        .find(|l| l.starts_with("repay bound"))
        .unwrap_or_default()
        .to_string();
    assert!(
        bound.contains("cap margin applied (50 bps")
            && bound.contains(&vigil_cli::units::usdc(cap))
            && bound.contains(&vigil_cli::units::usdc(with_margin)),
        "{bound}"
    );
    // The price moves up by 3 bps before the send (12 of 41,576 ticks): on
    // this account a higher price lowers the cap (measured here, not
    // derived), by about 0.06%: the order seen on 7 Dec, when it moved both
    // ways.
    let bps = 3;
    let ticks = m.move_tsla_price(bps);
    let again = probe(&mut m, "check: the cap after a 3 bps price move", 0);
    assert!(again.result.is_ok(), "{:?}", again.result.as_ref().err());
    let now = bound_cap(&again.out).expect("the cap is printed");
    println!("MOVE | {bps} bps | median ticks {ticks:?} | cap {cap} -> {now}");
    assert!(now < cap, "the move lowers the cap: {cap} -> {now}");
    assert!(
        now > with_margin,
        "the move stays within the margin: cap {cap} -> {now}, margined {with_margin}"
    );
    // The send of the exact cap probed before the move: refused 6117.
    let refused = m.dry(
        "p",
        &format!("expect refusal: liquidate --repay <the probed cap> after a {bps} bps move"),
        |env| {
            keeper::liquidate(
                env,
                &owner,
                "TSLAx",
                keeper::Repay::Amount(cap),
                true,
                keeper::DEFAULT_CAP_MARGIN_BPS,
            )
        },
    );
    let error = refused
        .result
        .as_ref()
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(error.contains("LiquidationAboveCap"), "{error}");
    // The send of the cap less the margin probed before the move: accepted.
    let accepted = m.dry(
        "p",
        &format!("liquidate --repay <the probed cap less 50 bps> after a {bps} bps move"),
        |env| {
            keeper::liquidate(
                env,
                &owner,
                "TSLAx",
                keeper::Repay::Amount(with_margin),
                true,
                keeper::DEFAULT_CAP_MARGIN_BPS,
            )
        },
    );
    assert!(
        accepted.result.is_ok(),
        "{:?}",
        accepted.result.as_ref().err().map(|e| e.to_string())
    );
    assert_eq!(repay_atoms(&accepted.out), Some(with_margin));
    m.print("cap-margin");
    println!(
        "CAP MARGIN | probed cap {cap} | after a {bps} bps move {now} | exact cap refused | cap less 50 bps {with_margin} accepted"
    );
}

// --- The programs as a person runs them, against the rehearsal's world ----

/// The keys the binary reads from its configuration file; the process
/// environment would override them, so they are removed for the child.
const CONFIG_KEYS: [&str; 10] = [
    "SOLANA_RPC_URL",
    "SOLANA_CLUSTER",
    "VIGIL_PROGRAM_ID",
    "VIGIL_PROGRAM_SHA256",
    "VIGIL_USDC_MINT",
    "VIGIL_SIGNER_PUBKEY",
    "VIGIL_KEYPAIR_PATH",
    "VIGIL_MAX_USDC_PER_COMMAND",
    "VIGIL_LOOKUP_TABLE",
    "APP_LOG_LEVEL",
];

/// What a child process printed and exited with.
struct ChildRun {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    served: support::rpc_server::Served,
}

impl Monday {
    fn rpc_world(&mut self) -> support::rpc_server::RpcWorld<'_> {
        let net = self.net();
        let keys = self.keys();
        let known = vec![
            keys.margin_account,
            vigil_ix::lender_position_address(&net.pool().pool, &self.owner),
            vigil_ix::allowed_address(&net.pool().pool, &self.owner),
            vigil_ix::hedge_phusd_address(&keys.margin_account),
        ];
        support::rpc_server::RpcWorld {
            world: &mut self.w,
            genesis: support::mainnet::snapshot_genesis(),
            known,
            served: Default::default(),
        }
    }

    /// Run `command` against this world: `setup` receives the endpoint's
    /// URL before the child starts (an argument, a file, a variable).
    fn spawn(&mut self, name: &str, setup: impl FnOnce(&str) -> std::process::Command) -> ChildRun {
        self.spawn_for(name, std::time::Duration::from_secs(180), setup)
    }

    /// As `spawn`, the child killed after `limit` (a process that loops).
    fn spawn_for(
        &mut self,
        name: &str,
        limit: std::time::Duration,
        setup: impl FnOnce(&str) -> std::process::Command,
    ) -> ChildRun {
        let dir = self
            .receipts
            .join(format!("child-{}-{name}", self.steps.len()));
        std::fs::create_dir_all(&dir).expect("dir");
        let out = dir.join("stdout");
        let err = dir.join("stderr");
        let (listener, url) = support::rpc_server::listener();
        let mut command = setup(&url);
        command
            .stdout(std::fs::File::create(&out).expect("stdout file"))
            .stderr(std::fs::File::create(&err).expect("stderr file"));
        let child = command
            .spawn()
            .unwrap_or_else(|e| panic!("spawn {name}: {e}"));
        let mut rpc = self.rpc_world();
        let status = rpc.serve(&listener, child, limit);
        let served = rpc.served.clone();
        ChildRun {
            code: status.code(),
            stdout: std::fs::read_to_string(&out).unwrap_or_default(),
            stderr: std::fs::read_to_string(&err).unwrap_or_default(),
            served,
        }
    }

    /// `./target/debug/vigil <args>` from the repository root, as MONDAY.md
    /// writes it, with `--config` pointing at a file for this world in place
    /// of `tools/vigil-cli/.env` (which nothing here reads).
    fn binary(&mut self, args: &[&str]) -> ChildRun {
        let file = self.receipts.join("rehearsal-config");
        let hash = vigil_cli::config::encode_hex(&self.w.vigil_hash);
        let genesis = support::mainnet::snapshot_genesis();
        let usdc_mint = self.net().usdc_mint;
        let owner = self.owner;
        let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        self.spawn("vigil", |url| {
            std::fs::write(
                &file,
                format!(
                    "SOLANA_RPC_URL={url}\nSOLANA_CLUSTER=localnet:{genesis}\nVIGIL_PROGRAM_ID={}\nVIGIL_PROGRAM_SHA256={hash}\nVIGIL_USDC_MINT={usdc_mint}\nVIGIL_SIGNER_PUBKEY={owner}\nVIGIL_MAX_USDC_PER_COMMAND=26\nVIGIL_LOOKUP_TABLE={TABLE}\nAPP_LOG_LEVEL=warn\n",
                    vigil::ID
                ),
            )
            .expect("configuration file");
            let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_vigil"));
            command.current_dir(repo_root());
            for key in CONFIG_KEYS {
                command.env_remove(key);
            }
            command.arg("--config").arg(&file).args(&args);
            command
        })
    }

    /// The runbook line `./target/debug/vigil <args>` (a dry run), recorded
    /// as a step with the size and units the endpoint simulated last.
    fn line(&mut self, section: &'static str, args: &[&str]) -> ChildRun {
        let run = self.binary(args);
        let last = run.served.simulations.last().cloned();
        let ok = run.code == Some(0);
        self.steps.push(Step {
            section,
            label: format!("./target/debug/vigil {} (binary, dry run)", args.join(" ")),
            accepted: ok,
            sent: false,
            error: (!ok).then(|| {
                run.stderr
                    .lines()
                    .find(|l| l.starts_with("REFUSED OR FAILED"))
                    .unwrap_or(run.stderr.as_str())
                    .to_string()
            }),
            log_tail: Vec::new(),
            units: last.as_ref().map(|s| s.2),
            limit: limit_of(&run.stdout),
            wire: last.as_ref().map(|s| s.0),
            version: None,
            lamports_delta: 0,
            lamports_after: self.lamports(),
            after: self.state_line(),
        });
        if std::env::var_os("VIGIL_CLI_PRINT").is_some() {
            println!("{}\n{}", run.stdout, run.stderr);
        }
        run
    }

    /// `node keeper/liquidator/main.ts --once` (simulation mode) as the
    /// owner's wallet, the variables MONDAY.md sets.
    fn bot(&mut self, hedge_first: bool) -> (Option<i32>, Vec<serde_json::Value>, String) {
        let owner = self.owner.to_string();
        let run = self.spawn("liquidator", |url| {
            let mut command = std::process::Command::new("node");
            command
                .current_dir(repo_root())
                .args(["keeper/liquidator/main.ts", "--once"]);
            for (key, _) in std::env::vars() {
                if key.starts_with("LIQUIDATOR_") {
                    command.env_remove(key);
                }
            }
            let vars = [
                ("LIQUIDATOR_RPC_URL", url.to_string()),
                ("LIQUIDATOR_ADDRESS", owner.clone()),
                ("LIQUIDATOR_SOL_PRICE_USDC", "150".to_string()),
                ("LIQUIDATOR_LOOKUP_TABLE", TABLE.to_string()),
                (
                    "LIQUIDATOR_HEDGE_FIRST",
                    if hedge_first { "true" } else { "false" }.to_string(),
                ),
                ("LIQUIDATOR_LOG_LEVEL", "info".to_string()),
            ];
            command.envs(vars);
            command
        });
        let lines: Vec<serde_json::Value> = run
            .stdout
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        (run.code, lines, run.stderr)
    }
}

/// Every `vigil` line of MONDAY.md, typed as it is written there (from the
/// repository root, `--risk-params` with its relative path), runs through
/// the binary against this world and exits 0 as a dry run; each is then
/// sent through the tool's functions before the next line. Sequence B, the
/// swap leg left to the fallback.
#[test]
fn monday_runbook_lines_run_through_the_binary() {
    let mut m = Monday::new();
    let owner_key = m.owner;
    let owner = m.owner.to_string();
    let o = owner.as_str();
    let lowered = "scripts/mainnet/monday/risk-params-v3-tslax-lowered.json";
    let restored = "scripts/mainnet/monday/risk-params-v4-restored.json";
    let mut count = 0;
    let mut check = |m: &mut Monday, section: &'static str, args: &[&str]| {
        let run = m.line(section, args);
        assert_eq!(
            run.code,
            Some(0),
            "{}: exit {:?}\n{}\n{}\nrefused methods {:?}",
            args.join(" "),
            run.code,
            run.stdout,
            run.stderr,
            run.served.refused
        );
        count += 1;
        run
    };
    for args in [
        vec!["check-config"],
        vec!["markets"],
        vec!["status"],
        vec!["clock"],
    ] {
        let run = check(&mut m, "0", &args);
        let lines: Vec<&str> = run
            .stdout
            .lines()
            .filter(|l| l.contains("TSLA") || l.starts_with("lookup table") || l.contains("OPEN"))
            .collect();
        println!("READ | {} | {}", args[0], lines.join(" / "));
    }
    check(&mut m, "1.1", &["set-hedge-floor", "TSLAx", "0"]);
    m.step("1.1", "set-hedge-floor TSLAx 0", |env| {
        borrower::set_hedge_floor(env, "TSLAx", 0)
    });
    check(&mut m, "1.2", &["rebalance-hedge", "--owner", o, "TSLAx"]);
    m.step("1.2", "rebalance-hedge (release)", |env| {
        keeper::rebalance_hedge(env, &owner_key, "TSLAx")
    });
    check(
        &mut m,
        "2.1",
        &["set-weights", "TSLAx", "--risk-params", lowered],
    );
    m.lower("2.1");
    check(&mut m, "2.1", &["status"]);
    check(
        &mut m,
        "2.3",
        &["liquidate", "--owner", o, "TSLAx", "--repay", "cap"],
    );
    m.liquidate("2.3", true);
    check(
        &mut m,
        "2.4",
        &["set-weights", "TSLAx", "--risk-params", restored],
    );
    m.restore("2.4");
    check(&mut m, "3.3", &["repay", "all", "--from", "trade"]);
    m.step("3.3", "repay all --from trade", |env| {
        borrower::repay(env, "all", true)
    });
    check(&mut m, "3.4", &["withdraw-cash", "all"]);
    m.step("3.4", "withdraw-cash all", |env| {
        borrower::withdraw_cash(env, "all")
    });
    check(&mut m, "3.5", &["withdraw", "TSLAx", "all"]);
    m.step("3.5", "withdraw TSLAx all", |env| {
        borrower::withdraw(env, "TSLAx", "all")
    });
    check(&mut m, "3.6", &["redeem", "all"]);
    m.step("3.6", "redeem all", |env| lender::redeem(env, "all"));
    check(&mut m, "3.7", &["revoke", o]);
    m.step("3.7", "revoke", |env| admin::revoke(env, &owner_key));
    check(&mut m, "3.9", &["status"]);
    // A refusal through the binary exits 1 with the reason: nothing to repay.
    let refused = m.binary(&["repay", "all"]);
    assert_eq!(refused.code, Some(1), "{}", refused.stderr);
    assert!(
        refused.stderr.contains("owes nothing"),
        "{}",
        refused.stderr
    );
    m.print("binary");
    m.require("binary");
    assert_eq!(m.debt(), 0);
    println!("BINARY | {count} lines ran through the binary, exit 0 each");
}

/// The liquidator bot (`keeper/liquidator`, simulation mode) as the owner's
/// own wallet, on the lowered weights, after the release: it plans the
/// repayment and seizure the operator tool then sends, to the atom. With
/// `LIQUIDATOR_HEDGE_FIRST` at its default (`true`) it reports that a hedge
/// would be opened first: Monday's run sets it to `false`.
///
/// Needs node 26 and `pnpm install` (the keeper's dependencies):
/// `cargo test -p vigil-cli --test mainnet_monday -- --ignored`.
#[test]
#[ignore = "runs node keeper/liquidator/main.ts: needs node 26 and pnpm install"]
fn monday_the_liquidator_bot_plans_the_owners_own_liquidation() {
    let mut m = Monday::new();
    m.release("1");
    m.lower("2.1");
    let (code, lines, stderr) = m.bot(false);
    let decision = lines
        .iter()
        .find(|l| l.get("status").is_some())
        .unwrap_or_else(|| panic!("no decision line (exit {code:?}): {lines:?}\n{stderr}"))
        .clone();
    println!("BOT | hedge first false | exit {code:?} | {decision}");
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(decision["status"], "would_liquidate", "{decision}");
    let plan = &decision["plan"];
    let number = |v: &serde_json::Value| -> u64 {
        v.as_str()
            .and_then(|t| t.parse().ok())
            .or_else(|| v.as_u64())
            .unwrap_or_else(|| panic!("a number: {v}"))
    };
    let repay = number(&plan["repay"]);
    let seized = number(&plan["seized"]);
    assert_eq!(
        repay,
        m.wallet_usdc(),
        "the bot repays what the wallet holds"
    );
    // The cross-check: the operator tool sends the same liquidation.
    let (_, repaid, tool_seized) = m.liquidate("2.3", true);
    assert_eq!(
        repaid, repay,
        "the operator tool repays what the bot planned"
    );
    assert_eq!(
        tool_seized, seized,
        "the operator tool seizes what the bot planned"
    );
    // The default hedge-first: a hedge would be opened on the lowered weights.
    let mut m2 = Monday::new();
    m2.release("1");
    m2.lower("2.1");
    let (code, lines, stderr) = m2.bot(true);
    let decision = lines
        .iter()
        .find(|l| l.get("status").is_some())
        .unwrap_or_else(|| panic!("no decision line (exit {code:?}): {lines:?}\n{stderr}"))
        .clone();
    println!("BOT | hedge first true | exit {code:?} | {decision}");
    let hedges = decision["hedges"].to_string();
    assert!(hedges.contains("would_be_accepted"), "{hedges}");
}

/// A liquidation that repays less than the cap (1 USDC here) leaves the
/// account below its initial level on the lowered weights: the program then
/// answers `rebalance_hedge` by opening a hedge. That is the call the bot
/// sends as its "trim" after a liquidation: `keeper/liquidator` now sends a
/// trim only when the program's `HedgeRebalanced` shows a short that shrinks
/// and no margin lent. At Monday's amounts (the wallet's 1.794819, cap
/// 1.830067) the same call answers 6096: nothing to trim.
#[test]
fn a_partial_liquidation_on_lowered_weights_leaves_a_rebalance_that_grows() {
    let mut m = Monday::new();
    m.release("1");
    m.lower("2.1");
    let owner = m.owner;
    m.step("2.3", "liquidate --owner <OWNER> TSLAx --repay 1", |env| {
        keeper::liquidate(
            env,
            &owner,
            "TSLAx",
            keeper::Repay::Amount(USDC),
            true,
            keeper::DEFAULT_CAP_MARGIN_BPS,
        )
    });
    let grow = m.dry(
        "2.3",
        "check: rebalance-hedge after a 1 USDC liquidation",
        |env| keeper::rebalance_hedge(env, &owner, "TSLAx"),
    );
    m.print("partial");
    assert!(
        grow.result.is_ok(),
        "{:?}",
        grow.result.as_ref().err().map(|e| e.to_string())
    );
    let vault_line = grow
        .out
        .lines()
        .find(|l| l.trim_start().starts_with("pool USDC vault") && l.contains("->"))
        .unwrap_or("")
        .to_string();
    println!("PARTIAL | the rebalance after a 1 USDC liquidation | {vault_line}");
    assert!(
        vault_line.contains("(-"),
        "the pool lends margin: a hedge is opened ({vault_line})"
    );
}

/// Step 4's side question, by running it: the team's keeper (`keeper/src`,
/// `pnpm --filter @vigil/keeper start`) with the owner as `KEEPER_CALLER`
/// and the launch's table, on the state after `set-hedge-floor TSLAx 0`.
/// It simulates the release (accepted, through the table) and sends
/// nothing: it has no signer and no send path; the only file it writes is
/// its state file (`KEEPER_STATE_FILE`, here a temporary one), no receipt.
///
/// Needs node 26 and `pnpm install`: run with `-- --ignored`.
#[test]
#[ignore = "runs node keeper/src/main.ts: needs node 26 and pnpm install"]
fn monday_the_team_keeper_simulates_the_release_and_sends_nothing() {
    let mut m = Monday::new();
    m.step("1.1", "set-hedge-floor TSLAx 0", |env| {
        borrower::set_hedge_floor(env, "TSLAx", 0)
    });
    let state_file = m.receipts.join("keeper-state.json");
    let owner = m.owner.to_string();
    let lamports = m.lamports();
    let debt = m.debt();
    let state_path = state_file.clone();
    let run = m.spawn_for("keeper", std::time::Duration::from_secs(25), |url| {
        let mut command = std::process::Command::new("node");
        command.current_dir(repo_root()).arg("keeper/src/main.ts");
        for (key, _) in std::env::vars() {
            if key.starts_with("KEEPER_") {
                command.env_remove(key);
            }
        }
        let vars = [
            ("KEEPER_RPC_URL", url.to_string()),
            ("KEEPER_CALLER", owner.clone()),
            ("KEEPER_LOOKUP_TABLE", TABLE.to_string()),
            ("KEEPER_STATE_FILE", state_path.display().to_string()),
            ("KEEPER_TICK_MS", "600000".to_string()),
        ];
        command.envs(vars);
        command
    });
    let lines: Vec<serde_json::Value> = run
        .stdout
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    for l in &lines {
        println!("KEEPER | {}", l);
    }
    let rebalance = lines
        .iter()
        .find(|l| {
            l["msg"]
                .as_str()
                .is_some_and(|m| m.starts_with("rebalance_hedge simulated"))
        })
        .unwrap_or_else(|| panic!("no rebalance line: {}\n{}", run.stdout, run.stderr));
    assert_eq!(rebalance["ok"], true, "the release simulates: {rebalance}");
    assert!(
        run.served.methods.iter().all(|m| m != "sendTransaction"),
        "nothing sent"
    );
    assert!(
        state_file.exists(),
        "the keeper's only file is its state file"
    );
    assert_eq!(m.lamports(), lamports, "no lamport moved");
    assert_eq!(m.debt(), debt, "the debt did not move: nothing was sent");
    println!("KEEPER | methods {:?}", {
        let mut methods = run.served.methods.clone();
        methods.sort();
        methods.dedup();
        methods
    });
}
