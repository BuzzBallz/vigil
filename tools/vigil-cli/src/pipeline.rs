//! The one pipeline every state-changing command goes through:
//!
//! 1. the command builds its instruction(s) with the shared builders
//!    (`vigil_ix`) into an [`Action`];
//! 2. a plain summary is printed: what, which accounts, amounts in human
//!    units, who signs, the compute-unit limit;
//! 3. checks before simulating: the cluster (genesis hash), the program
//!    binary (hash of its ProgramData), the declared USDC amounts against
//!    the ceiling; the transaction's size (legacy if it fits in 1,232
//!    bytes, v0 through `VIGIL_LOOKUP_TABLE` otherwise, refused if neither);
//! 4. simulation on the cluster, unsigned: compute units, logs on failure
//!    (with the error's name), balance changes of the signer and the pool;
//!    refused if it fails or if a USDC balance moves by more than the ceiling;
//! 5. without `--send`, stop: nothing was signed;
//! 6. with `--send`: the signer is resolved (the keypair file is read only
//!    now) and refused unless it is the configured key; fresh blockhash,
//!    sign, send, confirm, read the changed accounts back, write a receipt.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Value};
use solana_account::Account;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use vigil_ix::{MarginKeys, Network};

use crate::chain;
use crate::cluster::{Cluster, Confirmation, Simulation};
use crate::config::{encode_hex, Config};
use crate::cu::{self, Kind};
use crate::error::{CliError, CliResult};
use crate::idl;
use crate::log;
use crate::receipt;
use crate::signer::{sign, SignerSource};
use crate::state::{describe, StateItem};
use crate::transaction::{compile, PACKET_DATA_SIZE};
use crate::units::{format_decimal, format_signed, sol, usdc};

/// Everything a command needs: configuration, cluster, output, and the
/// network addresses with the trader index lists read from the chain.
pub struct Env<'a> {
    pub config: &'a Config,
    pub cluster: &'a mut dyn Cluster,
    pub out: &'a mut dyn Write,
    pub network: Network,
}

impl<'a> Env<'a> {
    /// Read the GTI and ATB headers once, so every builder appends the right lists.
    pub fn connect(
        config: &'a Config,
        cluster: &'a mut dyn Cluster,
        out: &'a mut dyn Write,
    ) -> CliResult<Self> {
        let mut network = config.network.clone();
        chain::refresh_trader_index(cluster, &mut network)?;
        Ok(Self {
            config,
            cluster,
            out,
            network,
        })
    }

    /// Print one line of human output (stdout in the binary).
    pub fn line(&mut self, text: impl AsRef<str>) {
        // Human output that cannot be written must not hide a refusal: the
        // result of the command still carries it.
        let _ = writeln!(self.out, "{}", text.as_ref());
    }

    pub fn field(&mut self, label: &str, value: impl AsRef<str>) {
        self.line(format!("{label:<34}: {}", value.as_ref()));
    }
}

/// A balance the simulation reports before and after.
#[derive(Clone, Debug)]
pub struct Watch {
    pub label: String,
    pub key: Pubkey,
    pub kind: WatchKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchKind {
    /// SOL of a wallet.
    Lamports,
    /// A USDC token account: its change counts against the ceiling.
    Usdc,
    /// Another token account, with its decimals (shown, not checked).
    Token(u8),
}

/// One state-changing command, ready for the pipeline.
pub struct Action {
    pub command: String,
    pub args: Value,
    pub what: String,
    pub details: Vec<(String, String)>,
    pub instructions: Vec<Instruction>,
    pub cu_kinds: Vec<Kind>,
    /// Collateral positions of the margin account concerned (selects the
    /// compute-unit column); 0 when none.
    pub positions: usize,
    /// USDC amounts the command declares, checked against the ceiling
    /// before simulating.
    pub usdc_amounts: Vec<(String, u64)>,
    pub watch: Vec<Watch>,
    pub state: Vec<StateItem>,
    pub labels: Vec<(Pubkey, String)>,
}

impl Action {
    pub fn new(command: &str, what: impl Into<String>, args: Value) -> Self {
        Self {
            command: command.to_string(),
            args,
            what: what.into(),
            details: Vec::new(),
            instructions: Vec::new(),
            cu_kinds: Vec::new(),
            positions: 0,
            usdc_amounts: Vec::new(),
            watch: Vec::new(),
            state: Vec::new(),
            labels: Vec::new(),
        }
    }

    pub fn detail(mut self, label: &str, value: impl Into<String>) -> Self {
        self.details.push((label.to_string(), value.into()));
        self
    }

    pub fn ix(mut self, ix: Instruction, kind: Kind) -> Self {
        self.instructions.push(ix);
        self.cu_kinds.push(kind);
        self
    }

    pub fn usdc(mut self, label: &str, atoms: u64) -> Self {
        self.usdc_amounts.push((label.to_string(), atoms));
        self
    }

    pub fn watch(mut self, label: &str, key: Pubkey, kind: WatchKind) -> Self {
        self.watch.push(Watch {
            label: label.to_string(),
            key,
            kind,
        });
        self
    }

    pub fn state(mut self, item: StateItem) -> Self {
        self.state.push(item);
        self
    }

    pub fn label(mut self, key: Pubkey, label: &str) -> Self {
        self.labels.push((key, label.to_string()));
        self
    }

    pub fn cu_limit(&self) -> u32 {
        cu::transaction_limit(&self.cu_kinds, self.positions)
    }
}

/// What the pipeline did.
#[derive(Debug)]
pub struct Outcome {
    pub sent: bool,
    pub simulation: Simulation,
    pub confirmation: Option<Confirmation>,
    pub receipt: Option<Value>,
    pub receipt_path: Option<PathBuf>,
}

/// Labels of the addresses every command shares.
fn base_labels(net: &Network, signer: &Pubkey) -> BTreeMap<Pubkey, String> {
    let pool = net.pool();
    let mut labels = BTreeMap::new();
    let mut add = |k: Pubkey, v: &str| {
        labels.entry(k).or_insert_with(|| v.to_string());
    };
    add(*signer, "signer (fee payer)");
    add(vigil::ID, "Vigil program");
    add(pool.pool, "pool");
    add(pool.usdc_vault, "pool USDC vault");
    add(pool.phusd_transit, "pool PhUSD transit");
    add(vigil_ix::calendar_address(&pool.pool), "calendar");
    add(
        vigil_ix::program_data_address(&vigil::ID),
        "Vigil ProgramData",
    );
    add(net.usdc_mint, "USDC mint");
    add(net.phusd_mint, "PhUSD mint");
    add(net.phusd_global_vault, "Phoenix global vault");
    add(net.perp_asset_map, "Phoenix perp asset map");
    add(net.withdraw_queue, "Phoenix withdraw queue");
    add(phoenix_cpi::PHOENIX_PROGRAM_ID, "Phoenix program");
    add(phoenix_cpi::PHOENIX_LOG_AUTHORITY, "Phoenix log authority");
    add(phoenix_cpi::PHOENIX_GLOBAL_CONFIG, "Phoenix global config");
    add(phoenix_cpi::EMBER_PROGRAM_ID, "Ember program");
    add(phoenix_cpi::EMBER_STATE, "Ember state");
    add(phoenix_cpi::EMBER_VAULT, "Ember vault");
    add(phoenix_cpi::HAWKEYE_PROGRAM_ID, "Hawkeye program");
    add(phoenix_cpi::SPL_TOKEN_PROGRAM_ID, "SPL Token program");
    add(vigil_ix::TOKEN_2022_PROGRAM_ID, "Token-2022 program");
    add(phoenix_cpi::SYSTEM_PROGRAM_ID, "System program");
    add(
        vigil_ix::ASSOCIATED_TOKEN_PROGRAM_ID,
        "Associated Token program",
    );
    add(
        vigil_ix::associated_token_address(signer, &net.usdc_mint),
        "signer's USDC account",
    );
    add(
        vigil_ix::lender_position_address(&pool.pool, signer),
        "signer's lender position",
    );
    for (k, v) in margin_labels(net, signer, "signer") {
        add(k, &v);
    }
    for (i, k) in net.trader_index.global_trader_index.iter().enumerate() {
        add(
            *k,
            if i == 0 {
                "Phoenix GTI header"
            } else {
                "Phoenix GTI arena"
            },
        );
    }
    for (i, k) in net.trader_index.active_trader_buffer.iter().enumerate() {
        add(
            *k,
            if i == 0 {
                "Phoenix ATB header"
            } else {
                "Phoenix ATB arena"
            },
        );
    }
    labels
}

/// Labels of one owner's margin account and its Phoenix accounts.
pub fn margin_labels(net: &Network, owner: &Pubkey, who: &str) -> Vec<(Pubkey, String)> {
    let keys = MarginKeys::derive(&net.pool().pool, owner);
    vec![
        (*owner, format!("{who} (owner)")),
        (keys.margin_account, format!("{who}'s margin account")),
        (
            keys.trade_authority,
            format!("{who}'s trade authority (PDA)"),
        ),
        (
            keys.hedge_authority,
            format!("{who}'s hedge authority (PDA)"),
        ),
        (keys.trade_phusd, format!("{who}'s trade PhUSD account")),
        (
            keys.trade_trader,
            format!("{who}'s Phoenix trading account"),
        ),
        (keys.hedge_trader, format!("{who}'s Phoenix hedge account")),
        (
            vigil_ix::hedge_phusd_address(&keys.margin_account),
            format!("{who}'s hedge PhUSD account"),
        ),
        (
            vigil_ix::allowed_address(&net.pool().pool, owner),
            format!("{who}'s allowlist entry"),
        ),
    ]
}

/// The error of a failed simulation, by name when it is Vigil's.
pub fn explain_failure(sim: &Simulation, action: &Action) -> String {
    let Some(error) = &sim.error else {
        return "none".to_string();
    };
    match sim.custom_error {
        Some((index, code)) => {
            // Instruction 0 of the transaction is the compute budget.
            let program = usize::from(index)
                .checked_sub(1)
                .and_then(|i| action.instructions.get(i))
                .map(|ix| ix.program_id);
            if program == Some(vigil::ID) {
                if let Some((name, msg)) = idl::error(code) {
                    return format!("instruction {index}: Vigil error {code} {name}: {msg}");
                }
            }
            let base = format!(
                "instruction {index}: custom error {code} of {}",
                program.map_or("?".into(), |p| p.to_string())
            );
            match innermost_failure(&sim.logs) {
                Some((failed, message)) if Some(failed) != program => format!(
                    "{base}, raised inside it by {}{}",
                    program_name(&failed),
                    message.map_or(String::new(), |m| format!(": {m}"))
                ),
                _ => base,
            }
        }
        None => error.clone(),
    }
}

/// The program whose failure the others propagated (the first `failed`
/// line of the logs) and the last message it logged before failing.
pub fn innermost_failure(logs: &[String]) -> Option<(Pubkey, Option<String>)> {
    let at = logs
        .iter()
        .position(|l| l.starts_with("Program ") && l.contains(" failed: "))?;
    let program: Pubkey = logs[at].split_whitespace().nth(1)?.parse().ok()?;
    let message = logs[..at]
        .iter()
        .rev()
        .take_while(|l| !l.starts_with(&format!("Program {program} invoke")))
        .find_map(|l| l.strip_prefix("Program log: "))
        .map(|m| m.chars().take(160).collect());
    Some((program, message))
}

fn program_name(program: &Pubkey) -> String {
    let name = match *program {
        p if p == phoenix_cpi::SPL_TOKEN_PROGRAM_ID => "SPL Token",
        p if p == vigil_ix::TOKEN_2022_PROGRAM_ID => "Token-2022",
        p if p == phoenix_cpi::PHOENIX_PROGRAM_ID => "Phoenix Eternal",
        p if p == phoenix_cpi::EMBER_PROGRAM_ID => "Phoenix Ember",
        p if p == phoenix_cpi::HAWKEYE_PROGRAM_ID => "Phoenix Hawkeye",
        _ => return program.to_string(),
    };
    format!("{name} ({program})")
}

/// `(event name, base64 data)` of every `Program data:` line.
pub fn events(logs: &[String]) -> Vec<(String, String)> {
    logs.iter()
        .filter_map(|l| l.strip_prefix("Program data: "))
        .map(|data| {
            let name = B64
                .decode(data)
                .ok()
                .and_then(|bytes| idl::event(&bytes).map(str::to_string))
                .unwrap_or_else(|| "unknown".into());
            (name, data.to_string())
        })
        .collect()
}

fn balance_of(kind: WatchKind, account: Option<&Account>) -> u64 {
    match kind {
        WatchKind::Lamports => account.map_or(0, |a| a.lamports),
        WatchKind::Usdc | WatchKind::Token(_) => chain::token_amount(account).unwrap_or(0),
    }
}

fn decimals_of(kind: WatchKind) -> u8 {
    match kind {
        WatchKind::Lamports => 9,
        WatchKind::Usdc => 6,
        WatchKind::Token(d) => d,
    }
}

fn unit_of(kind: WatchKind) -> &'static str {
    match kind {
        WatchKind::Lamports => "SOL",
        WatchKind::Usdc => "USDC",
        WatchKind::Token(_) => "raw/10^d",
    }
}

/// Run `action` through the pipeline. Without `send`, the pipeline stops
/// after the simulation: `signer` is never resolved (no keypair file is
/// read, nothing is signed).
pub fn run(
    env: &mut Env<'_>,
    mut action: Action,
    send: bool,
    signer: SignerSource,
) -> CliResult<Outcome> {
    let signer_key = env.config.signer()?;
    let ceiling = env.config.max_usdc()?;
    let cu_limit = action.cu_limit();
    let mut labels = base_labels(&env.network, &signer_key);
    for (k, v) in action.labels.drain(..) {
        labels.insert(k, v);
    }
    // The signer always appears in the watch list.
    if !action.watch.iter().any(|w| w.key == signer_key) {
        action.watch.insert(
            0,
            Watch {
                label: "signer SOL".into(),
                key: signer_key,
                kind: WatchKind::Lamports,
            },
        );
    }

    // 2. Summary.
    env.line(format!("=== {} ===", action.command));
    env.field(
        "mode",
        if send {
            "SEND (signs and sends after every check)"
        } else {
            "DRY RUN (nothing is signed, nothing is sent)"
        },
    );
    env.field("what", &action.what);
    env.field("signer (fee payer, only signature)", signer_key.to_string());
    for (label, value) in action.details.clone() {
        env.field(&label, value);
    }
    env.field(
        "compute-unit limit",
        format!(
            "{cu_limit} (interface document: {})",
            action
                .cu_kinds
                .iter()
                .map(|k| format!("{k:?}"))
                .collect::<Vec<_>>()
                .join(" + ")
        ),
    );
    for (i, ix) in action.instructions.iter().enumerate() {
        let name = if ix.program_id == vigil::ID {
            idl::instruction(&ix.data)
                .unwrap_or("unknown Vigil instruction")
                .to_string()
        } else {
            labels
                .get(&ix.program_id)
                .cloned()
                .unwrap_or_else(|| ix.program_id.to_string())
        };
        env.field(
            &format!("instruction {i}"),
            format!("{name} ({} accounts)", ix.accounts.len()),
        );
        for (j, meta) in ix.accounts.iter().enumerate() {
            let flags = format!(
                "{}{}",
                if meta.is_writable { "w" } else { "-" },
                if meta.is_signer { "s" } else { "-" }
            );
            let label = labels.get(&meta.pubkey).cloned().unwrap_or_default();
            env.line(format!("    {j:>2} {flags} {} {label}", meta.pubkey));
        }
    }

    // 3. Checks before simulating.
    let genesis = chain::check_cluster(env.cluster, env.config)?;
    env.field(
        "cluster",
        format!(
            "{} (genesis {genesis}): as configured",
            env.config.cluster()?.name()
        ),
    );
    let program = chain::check_program(env.cluster, env.config)?;
    env.field(
        "program binary",
        format!(
            "sha256 {} as configured; upgrade authority {}",
            encode_hex(&program.sha256),
            program
                .upgrade_authority
                .map_or("none (final)".into(), |a| a.to_string())
        ),
    );
    for (label, amount) in &action.usdc_amounts {
        if *amount > ceiling {
            return Err(CliError::AboveCeiling {
                what: label.clone(),
                amount: usdc(*amount),
                ceiling: usdc(ceiling),
            });
        }
    }
    if !action.usdc_amounts.is_empty() {
        env.field(
            "ceiling",
            format!("{} USDC per command: amounts within it", usdc(ceiling)),
        );
    }

    // The transaction: legacy if it fits in a packet, v0 through the lookup
    // table otherwise, or a refusal before anything is simulated.
    let blockhash = env.cluster.latest_blockhash()?;
    let lookup_table = env.config.lookup_table;
    let compiled = compile(
        env.cluster,
        lookup_table.as_ref(),
        &action.instructions,
        cu_limit,
        &signer_key,
        &blockhash,
    )?;
    env.field("transaction size", compiled.describe());

    // 4. Simulation.
    let watch_keys: Vec<Pubkey> = action.watch.iter().map(|w| w.key).collect();
    let state_keys: Vec<Pubkey> = action.state.iter().map(|s| s.key).collect();
    let before_watch = env.cluster.get_accounts(&watch_keys)?;
    let before_state = env.cluster.get_accounts(&state_keys)?;
    let sim = env.cluster.simulate(&compiled.tx, &watch_keys)?;
    log::info(
        "pipeline",
        "simulated",
        &[
            ("command", action.command.clone().into()),
            ("ok", sim.error.is_none().into()),
            ("units", sim.units_consumed.into()),
        ],
    );
    env.line("simulation (unsigned, signatures not verified)");
    env.field("  slot", sim.slot.to_string());
    env.field(
        "  outcome",
        match &sim.error {
            None => format!("success, {} compute units", sim.units_consumed.unwrap_or(0)),
            Some(_) => format!("FAILED: {}", explain_failure(&sim, &action)),
        },
    );
    if sim.error.is_some() {
        env.line("  logs:");
        for l in &sim.logs {
            env.line(format!("    {l}"));
        }
        return Err(CliError::SimulationFailed {
            error: explain_failure(&sim, &action),
            logs: sim.logs.clone(),
        });
    }
    let mut changes = Vec::new();
    for (w, before) in action.watch.iter().zip(&before_watch) {
        let after = sim
            .post_accounts
            .iter()
            .find(|(k, _)| *k == w.key)
            .map(|(_, a)| a.as_ref());
        let b = balance_of(w.kind, before.as_ref());
        let a = after.map_or(b, |a| balance_of(w.kind, a));
        let delta = i128::from(a) - i128::from(b);
        let d = decimals_of(w.kind);
        env.field(
            &format!("  {}", w.label),
            format!(
                "{} -> {} {} ({})",
                format_decimal(u128::from(b), d),
                format_decimal(u128::from(a), d),
                unit_of(w.kind),
                format_signed(delta, d)
            ),
        );
        changes.push(json!({
            "label": w.label, "account": w.key.to_string(), "unit": unit_of(w.kind),
            "before": b.to_string(), "after": a.to_string(), "delta": delta.to_string(),
        }));
        if w.kind == WatchKind::Usdc && delta.unsigned_abs() > u128::from(ceiling) {
            return Err(CliError::AboveCeiling {
                what: format!("the simulated change of {}", w.label),
                amount: format_decimal(delta.unsigned_abs(), 6),
                ceiling: usdc(ceiling),
            });
        }
    }
    let evs = events(&sim.logs);
    if !evs.is_empty() {
        env.field(
            "  events",
            evs.iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        );
    }

    // 5. Dry run stops here.
    if !send {
        env.line("DRY RUN: every check passed; nothing was signed, nothing was sent. Add --send to sign and send.");
        return Ok(Outcome {
            sent: false,
            simulation: sim,
            confirmation: None,
            receipt: None,
            receipt_path: None,
        });
    }

    // 6. Sign and send.
    let signer = signer.resolve(&signer_key)?;
    let blockhash = env.cluster.latest_blockhash()?;
    // Built again with the fresh blockhash (the table is read and checked
    // again); it must have the shape that was simulated.
    let fresh = compile(
        env.cluster,
        lookup_table.as_ref(),
        &action.instructions,
        cu_limit,
        &signer_key,
        &blockhash,
    )?;
    if fresh.version() != compiled.version()
        || fresh.wire_bytes != compiled.wire_bytes
        || fresh.tx.message.static_account_keys() != compiled.tx.message.static_account_keys()
        || fresh.tx.message.address_table_lookups() != compiled.tx.message.address_table_lookups()
    {
        return Err(CliError::Refused(format!(
            "the transaction changed between the simulation ({}) and signing ({}): run the command again",
            compiled.describe(),
            fresh.describe()
        )));
    }
    let mut tx = fresh.tx;
    sign(&mut tx, signer.as_ref())?;
    log::info(
        "pipeline",
        "sending",
        &[("command", action.command.clone().into())],
    );
    let confirmation = env.cluster.send_and_confirm(&tx)?;
    let after_state = env.cluster.get_accounts(&state_keys)?;
    let after_watch = env.cluster.get_accounts(&watch_keys)?;
    env.field(
        "sent",
        format!(
            "signature {} slot {} ({} compute units, fee {})",
            confirmation.signature,
            confirmation.slot,
            confirmation
                .units_consumed
                .map_or("?".into(), |u| u.to_string()),
            confirmation
                .fee_lamports
                .map_or("?".into(), |f| format!("{} SOL", sol(f)))
        ),
    );

    let state_json = |accounts: &[Option<Account>]| -> Value {
        let mut map = serde_json::Map::new();
        for (item, account) in action.state.iter().zip(accounts) {
            map.insert(
                item.label.clone(),
                json!({"account": item.key.to_string(), "state": describe(item.kind, &item.key, account.as_ref())}),
            );
        }
        Value::Object(map)
    };
    let balances_after: Vec<Value> = action
        .watch
        .iter()
        .zip(&after_watch)
        .map(|(w, a)| json!({"label": w.label, "account": w.key.to_string(), "after": balance_of(w.kind, a.as_ref()).to_string()}))
        .collect();
    let mut sent_instructions = vec![vigil_ix::compute_unit_limit(cu_limit)];
    sent_instructions.extend(action.instructions.iter().cloned());
    let instructions: Vec<Value> = sent_instructions
        .iter()
        .map(|ix| {
            json!({
                "program": ix.program_id.to_string(),
                "name": if ix.program_id == vigil::ID { idl::instruction(&ix.data).map(str::to_string) } else { labels.get(&ix.program_id).cloned() },
                "accounts": ix.accounts.iter().map(|m| json!({
                    "pubkey": m.pubkey.to_string(), "label": labels.get(&m.pubkey), "writable": m.is_writable, "signer": m.is_signer,
                })).collect::<Vec<_>>(),
                "dataHex": encode_hex(&ix.data),
            })
        })
        .collect();
    let receipt = json!({
        "schema": receipt::SCHEMA,
        "writtenAt": log::now_iso8601(),
        "cluster": env.config.cluster()?.name(),
        "genesisHash": genesis,
        "programId": vigil::ID.to_string(),
        "programSha256": encode_hex(&program.sha256),
        "command": action.command,
        "arguments": action.args,
        "signer": signer_key.to_string(),
        "outcome": if confirmation.error.is_none() { "success" } else { "failed" },
        "transaction": {
            "signature": confirmation.signature,
            "slot": confirmation.slot,
            "error": confirmation.error,
            "computeUnitsConsumed": confirmation.units_consumed,
            "computeUnitLimit": cu_limit,
            "version": compiled.version(),
            "wireBytes": compiled.wire_bytes,
            "wireLimit": PACKET_DATA_SIZE,
            "accounts": compiled.accounts,
            "lookupTable": compiled.table.as_ref().map(|t| json!({
                "address": t.table.to_string(),
                "staticAccounts": t.static_accounts,
                "lookedUpAccounts": t.looked_up,
                "legacyWireBytes": t.legacy_bytes,
            })),
            "feeLamports": confirmation.fee_lamports.map(|f| f.to_string()),
            "instructions": instructions,
            "events": events(&confirmation.logs).into_iter().map(|(n, d)| json!({"name": n, "data": d})).collect::<Vec<_>>(),
        },
        "simulationBeforeSigning": {
            "slot": sim.slot,
            "unitsConsumed": sim.units_consumed,
            "balanceChanges": changes,
        },
        "balancesAfter": balances_after,
        "state": {
            "before": state_json(&before_state),
            "after": state_json(&after_state),
        },
    });
    let receipt_path = match receipt::write(&env.config.receipts_dir, &receipt) {
        Ok(path) => {
            env.field("receipt", path.display().to_string());
            Some(path)
        }
        Err(e) => {
            env.line(format!(
                "receipt NOT WRITTEN ({e}); its JSON follows, save it under docs/receipts/:"
            ));
            env.line(receipt.to_string());
            None
        }
    };
    if let Some(error) = &confirmation.error {
        return Err(CliError::Send(format!(
            "transaction {} landed but failed: {error}",
            confirmation.signature
        )));
    }
    Ok(Outcome {
        sent: true,
        simulation: sim,
        confirmation: Some(confirmation),
        receipt: Some(receipt),
        receipt_path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logs(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|l| (*l).to_string()).collect()
    }

    /// The liquidation of 6 Dec's rehearsal whose repayment exceeded the
    /// wallet: the program's code 1 is SPL Token's `InsufficientFunds`.
    #[test]
    fn a_failure_raised_inside_a_cpi_names_the_inner_program_and_its_message() {
        let token = phoenix_cpi::SPL_TOKEN_PROGRAM_ID;
        let sim = Simulation {
            error: Some("InstructionError(1, Custom(1))".into()),
            custom_error: Some((1, 1)),
            logs: logs(&[
                "Program BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY invoke [1]",
                "Program log: Instruction: Liquidate",
                &format!("Program {token} invoke [2]"),
                "Program log: Instruction: Transfer",
                "Program log: Error: insufficient funds",
                &format!("Program {token} consumed 192 of 424022 compute units"),
                &format!("Program {token} failed: custom program error: 0x1"),
                "Program BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY consumed 276170 of 700000 compute units",
                "Program BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY failed: custom program error: 0x1",
            ]),
            units_consumed: None,
            return_data: None,
            post_accounts: Vec::new(),
            slot: 0,
        };
        let action = Action::new("liquidate", "test", json!({})).ix(
            Instruction {
                program_id: vigil::ID,
                accounts: Vec::new(),
                data: Vec::new(),
            },
            Kind::Liquidate,
        );
        assert_eq!(
            explain_failure(&sim, &action),
            format!("instruction 1: custom error 1 of {}, raised inside it by SPL Token ({token}): Error: insufficient funds", vigil::ID)
        );
        // A failure of the instruction's own program keeps the short form.
        let own = Simulation {
            logs: logs(&[
                "Program BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY invoke [1]",
                "Program BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY failed: custom program error: 0x1",
            ]),
            ..sim
        };
        assert_eq!(
            explain_failure(&own, &action),
            format!("instruction 1: custom error 1 of {}", vigil::ID)
        );
    }
}
