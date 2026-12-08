//! A read-only snapshot of the mainnet state the guarded launch touches, so
//! that the launch can be rehearsed on LiteSVM against real accounts
//! (`tools/vigil-cli/tests/mainnet_rehearsal.rs`, `docs/mainnet-state-rehearsal.md`).
//!
//! The account list is not written by hand: it is the union of every account
//! the launch's instructions name, built with the same builders the tool
//! sends (`vigil_ix`), for the owner, the token and its perp, plus the Clock,
//! Rent and LastRestartSlot sysvars. Accounts that do not exist yet (Vigil's own PDAs before
//! the deploy) are recorded as absent.
//!
//! Only read-only JSON-RPC methods are called: `getSlot`,
//! `getMultipleAccounts`, `getAccountInfo` and `getBlockTime`. Each call's
//! context slot is recorded in the manifest.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use phoenix_cpi::ix::{IocOrder, Side};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use solana_account::Account;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use vigil::state::PerpLink;
use vigil_ix::{MarginKeys, Network, TraderIndexKeys};

use crate::chain;
use crate::config::encode_hex;
use crate::error::{CliError, CliResult};
use crate::rpc::JsonRpcCluster;

/// Schema of `manifest.json`.
pub const SCHEMA: &str = "vigil.mainnet-state-snapshot/1";
/// Solana's public mainnet-beta endpoint (no key in the URL).
pub const PUBLIC_MAINNET_RPC: &str = "https://api.mainnet-beta.solana.com";
/// The launch's owner (GUARDED-LAUNCH.md; the `g0-mainnet-*` receipts).
pub const LAUNCH_OWNER: Pubkey =
    solana_pubkey::pubkey!("XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM");
/// `SysvarC1ock11111111111111111111111111111111`.
pub const SYSVAR_CLOCK: Pubkey =
    solana_pubkey::pubkey!("SysvarC1ock11111111111111111111111111111111");
/// `SysvarRent111111111111111111111111111111111`.
pub const SYSVAR_RENT: Pubkey =
    solana_pubkey::pubkey!("SysvarRent111111111111111111111111111111111");
/// `SysvarLastRestartS1ot1111111111111111111111`: Phoenix compares it with
/// the restart slot its global configuration acknowledged, and refuses
/// every action while the two differ (`ExchangeStateDisallowsAction`).
pub const SYSVAR_LAST_RESTART_SLOT: Pubkey =
    solana_pubkey::pubkey!("SysvarLastRestartS1ot1111111111111111111111");
/// The address lookup table program.
pub const ADDRESS_LOOKUP_TABLE_PROGRAM_ID: Pubkey =
    solana_pubkey::pubkey!("AddressLookupTab1e1111111111111111111111111");
/// BPF Loader 2 (non-upgradeable programs: the data is the ELF).
pub const BPF_LOADER_2_ID: Pubkey =
    solana_pubkey::pubkey!("BPFLoader2111111111111111111111111111111111");
/// Owner of feature-gate accounts.
pub const FEATURE_PROGRAM_ID: Pubkey =
    solana_pubkey::pubkey!("Feature111111111111111111111111111111111111");

/// The programs whose deployed binaries the snapshot hashes, with the file
/// of the pinned Phoenix dump when there is one
/// (`tests/fixtures/phoenix-mainnet`).
pub fn programs() -> Vec<(Pubkey, &'static str, Option<&'static str>)> {
    vec![
        (
            phoenix_cpi::PHOENIX_PROGRAM_ID,
            "Phoenix Eternal",
            Some("phoenix_eternal.so"),
        ),
        (
            phoenix_cpi::EMBER_PROGRAM_ID,
            "Phoenix Ember",
            Some("phoenix_ember_program.so"),
        ),
        (
            phoenix_cpi::HAWKEYE_PROGRAM_ID,
            "Phoenix Hawkeye",
            Some("phoenix_hawkeye.so"),
        ),
        (
            phoenix_cpi::FLIGHT_PROGRAM_ID,
            "Phoenix Flight",
            Some("phoenix_flight.so"),
        ),
        (
            phoenix_cpi::FLICKER_PROGRAM_ID,
            "Phoenix Flicker",
            Some("phoenix_flicker.so"),
        ),
        (phoenix_cpi::SPL_TOKEN_PROGRAM_ID, "SPL Token", None),
        (vigil_ix::TOKEN_2022_PROGRAM_ID, "Token-2022", None),
        (
            vigil_ix::ASSOCIATED_TOKEN_PROGRAM_ID,
            "Associated Token Account",
            None,
        ),
        (
            ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
            "Address Lookup Table",
            None,
        ),
    ]
}

/// What the launch is about: the owner, the collateral and its perp.
#[derive(Clone, Debug)]
pub struct Target {
    pub owner: Pubkey,
    pub token: String,
    pub mint: Pubkey,
    pub token_program: Pubkey,
    pub perp_symbol: String,
    pub perp: PerpLink,
}

/// `(address, label)` of every account an instruction of the launch names,
/// first occurrence first, each labelled by the first instruction naming it
/// unless it has a known role.
pub fn launch_accounts(net: &Network, t: &Target) -> Vec<(Pubkey, String)> {
    let owner = t.owner;
    let pool = net.pool();
    let keys = MarginKeys::derive(&pool.pool, &owner);
    let owner_usdc = vigil_ix::associated_token_address(&owner, &net.usdc_mint);
    let owner_token = vigil_ix::associated_token_address_for(&owner, &t.mint, &t.token_program);
    let held = [t.mint];
    let market = vigil_ix::MarketKeys {
        orderbook: t.perp.orderbook,
        spline_collection: t.perp.spline_collection,
    };
    let order = IocOrder::market(Side::Bid, 1, None);
    let named: Vec<(&str, Instruction)> = vec![
        ("init_pool", vigil_ix::init_pool(net, &owner)),
        (
            "init_calendar",
            vigil_ix::init_calendar(net, &owner, 0, 0, Vec::new(), Vec::new()),
        ),
        ("allow_owner", vigil_ix::allow_owner(net, &owner, &owner)),
        ("lend", vigil_ix::lend(net, &owner, &owner_usdc, 1)),
        (
            "open_margin_account",
            vigil_ix::open_margin_account(net, &owner),
        ),
        ("link_phoenix", vigil_ix::link_phoenix(net, &owner)),
        (
            "deposit_collateral",
            vigil_ix::deposit_collateral(net, &owner, &t.mint, &t.token_program, &owner_token, 1),
        ),
        ("borrow", vigil_ix::borrow(net, &owner, &held, 1)),
        (
            "place_market_order",
            phoenix_cpi::ix::place_market_order(
                &owner,
                &keys.trade_trader,
                &net.perp_asset_map,
                net.trader_index.index(),
                &t.perp.orderbook,
                &t.perp.spline_collection,
                &order,
            ),
        ),
        (
            "set_hedge_floor",
            vigil_ix::set_hedge_floor(net, &owner, &t.mint, 0),
        ),
        (
            "rebalance_hedge",
            vigil_ix::rebalance_hedge_with(
                net,
                &owner,
                &owner_usdc,
                &owner,
                &t.mint,
                &t.perp,
                &held,
            ),
        ),
        (
            "repay (trade account)",
            vigil_ix::repay(
                net,
                &owner,
                &owner_usdc,
                1,
                vigil::RepaySource::TradeAccount,
            ),
        ),
        (
            "withdraw_from_trade",
            vigil_ix::withdraw_from_trade(net, &owner, &owner_usdc, &held, 1),
        ),
        (
            "withdraw_collateral",
            vigil_ix::withdraw_collateral(net, &owner, &t.mint, &t.token_program, &owner_token, 1),
        ),
        ("redeem", vigil_ix::redeem(net, &owner, &owner_usdc, 1)),
        ("revoke_owner", vigil_ix::revoke_owner(net, &owner, &owner)),
        ("accrue", vigil_ix::accrue(net, &owner)),
        (
            "view_health",
            vigil_ix::view_health(net, &owner, &held, None),
        ),
        (
            "liquidate",
            vigil_ix::liquidate(
                net,
                &owner,
                &owner_usdc,
                &owner_token,
                &owner,
                &t.mint,
                &t.token_program,
                &held,
                1,
            ),
        ),
        (
            "sweep (market)",
            vigil_ix::sweep(
                net,
                &owner,
                &owner,
                &held,
                Some((t.perp.perp_asset_index, market)),
            ),
        ),
    ];
    let mut known: BTreeMap<Pubkey, String> = BTreeMap::new();
    for (k, v) in crate::pipeline::margin_labels(net, &owner, "owner") {
        known.insert(k, v);
    }
    for (k, v) in [
        (owner, "owner (wallet)".to_string()),
        (owner_usdc, "owner's USDC account".into()),
        (owner_token, format!("owner's {} account", t.token)),
        (pool.pool, "Vigil pool".into()),
        (pool.usdc_vault, "Vigil pool USDC vault".into()),
        (pool.phusd_transit, "Vigil pool PhUSD transit".into()),
        (
            vigil_ix::calendar_address(&pool.pool),
            "Vigil calendar".into(),
        ),
        (
            vigil_ix::asset_address(&pool.pool, &t.mint),
            format!("Vigil {} asset", t.token),
        ),
        (
            vigil_ix::escrow_address(&keys.margin_account, &t.mint),
            format!("owner's {} escrow", t.token),
        ),
        (
            vigil_ix::lender_position_address(&pool.pool, &owner),
            "owner's lender position".into(),
        ),
        (vigil::ID, "Vigil program".into()),
        (
            vigil_ix::program_data_address(&vigil::ID),
            "Vigil ProgramData".into(),
        ),
        (net.usdc_mint, "USDC mint".into()),
        (net.phusd_mint, "PhUSD mint".into()),
        (net.phusd_global_vault, "Phoenix global vault".into()),
        (net.perp_asset_map, "Phoenix perp asset map".into()),
        (net.withdraw_queue, "Phoenix withdraw queue".into()),
        (phoenix_cpi::PHOENIX_PROGRAM_ID, "Phoenix program".into()),
        (
            phoenix_cpi::PHOENIX_LOG_AUTHORITY,
            "Phoenix log authority".into(),
        ),
        (
            phoenix_cpi::PHOENIX_GLOBAL_CONFIG,
            "Phoenix global config".into(),
        ),
        (phoenix_cpi::EMBER_PROGRAM_ID, "Ember program".into()),
        (phoenix_cpi::EMBER_STATE, "Ember state".into()),
        (phoenix_cpi::EMBER_VAULT, "Ember vault".into()),
        (phoenix_cpi::HAWKEYE_PROGRAM_ID, "Hawkeye program".into()),
        (
            phoenix_cpi::SPL_TOKEN_PROGRAM_ID,
            "SPL Token program".into(),
        ),
        (vigil_ix::TOKEN_2022_PROGRAM_ID, "Token-2022 program".into()),
        (phoenix_cpi::SYSTEM_PROGRAM_ID, "System program".into()),
        (t.mint, format!("{} mint", t.token)),
        (
            t.perp.orderbook,
            format!("Phoenix {} orderbook", t.perp_symbol),
        ),
        (
            t.perp.spline_collection,
            format!("Phoenix {} spline collection", t.perp_symbol),
        ),
    ] {
        known.insert(k, v);
    }
    for (i, k) in net.trader_index.global_trader_index.iter().enumerate() {
        known.insert(
            *k,
            format!(
                "Phoenix GTI {}",
                if i == 0 {
                    "header".to_string()
                } else {
                    format!("arena {i}")
                }
            ),
        );
    }
    for (i, k) in net.trader_index.active_trader_buffer.iter().enumerate() {
        known.insert(
            *k,
            format!(
                "Phoenix ATB {}",
                if i == 0 {
                    "header".to_string()
                } else {
                    format!("arena {i}")
                }
            ),
        );
    }
    let mut out: Vec<(Pubkey, String)> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (name, ix) in &named {
        let keys = std::iter::once(ix.program_id).chain(ix.accounts.iter().map(|m| m.pubkey));
        for k in keys {
            if seen.insert(k) {
                let label = known
                    .get(&k)
                    .cloned()
                    .unwrap_or_else(|| format!("named by {name}"));
                out.push((k, label));
            }
        }
    }
    for (k, label) in [
        (SYSVAR_CLOCK, "Clock sysvar"),
        (SYSVAR_RENT, "Rent sysvar"),
        (SYSVAR_LAST_RESTART_SLOT, "LastRestartSlot sysvar"),
    ] {
        if seen.insert(k) {
            out.push((k, label.to_string()));
        }
    }
    out
}

/// SHA-256 of bytes, hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    encode_hex(&Sha256::digest(bytes))
}

/// Gzip `bytes` at the best compression.
pub fn gzip(bytes: &[u8]) -> CliResult<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    encoder
        .write_all(bytes)
        .and_then(|()| encoder.finish())
        .map_err(|e| CliError::Input(format!("gzip: {e}")))
}

/// Inflate a gzip file's bytes.
pub fn gunzip(bytes: &[u8]) -> CliResult<Vec<u8>> {
    let mut out = Vec::new();
    GzDecoder::new(bytes)
        .read_to_end(&mut out)
        .map_err(|e| CliError::Input(format!("gunzip: {e}")))?;
    Ok(out)
}

/// One RPC call as the manifest records it.
#[derive(Clone, Debug)]
pub struct CallRecord {
    pub method: String,
    pub what: String,
    pub context_slot: Option<u64>,
}

/// The read-only RPC calls of a snapshot, recorded.
pub struct Reader<'a> {
    rpc: &'a JsonRpcCluster,
    pub calls: Vec<CallRecord>,
}

impl<'a> Reader<'a> {
    pub fn new(rpc: &'a JsonRpcCluster) -> Self {
        Self {
            rpc,
            calls: Vec::new(),
        }
    }

    pub fn slot(&mut self) -> CliResult<u64> {
        let slot = self
            .rpc
            .call("getSlot", json!([{"commitment": "confirmed"}]))?
            .as_u64()
            .ok_or_else(|| CliError::Rpc("getSlot: not a number".into()))?;
        self.calls.push(CallRecord {
            method: "getSlot".into(),
            what: "commitment confirmed".into(),
            context_slot: Some(slot),
        });
        Ok(slot)
    }

    /// Up to 100 accounts in one call, with the call's context slot.
    pub fn multiple(
        &mut self,
        keys: &[Pubkey],
        what: &str,
    ) -> CliResult<(u64, Vec<Option<Account>>)> {
        if keys.len() > 100 {
            return Err(CliError::Rpc(format!(
                "getMultipleAccounts takes at most 100 accounts, {} asked",
                keys.len()
            )));
        }
        let addresses: Vec<String> = keys.iter().map(Pubkey::to_string).collect();
        let result = self.rpc.call(
            "getMultipleAccounts",
            json!([addresses, {"encoding": "base64", "commitment": "confirmed"}]),
        )?;
        let slot = result["context"]["slot"]
            .as_u64()
            .ok_or_else(|| CliError::Rpc("getMultipleAccounts: no context slot".into()))?;
        let values = result["value"]
            .as_array()
            .ok_or_else(|| CliError::Rpc("getMultipleAccounts: no value".into()))?;
        if values.len() != keys.len() {
            return Err(CliError::Rpc("getMultipleAccounts: wrong count".into()));
        }
        let accounts = values
            .iter()
            .map(crate::rpc::decode_account)
            .collect::<CliResult<Vec<_>>>()?;
        self.calls.push(CallRecord {
            method: "getMultipleAccounts".into(),
            what: format!("{what} ({} accounts)", keys.len()),
            context_slot: Some(slot),
        });
        Ok((slot, accounts))
    }

    pub fn account(&mut self, key: &Pubkey, what: &str) -> CliResult<(u64, Option<Account>)> {
        let result = self.rpc.call(
            "getAccountInfo",
            json!([key.to_string(), {"encoding": "base64", "commitment": "confirmed"}]),
        )?;
        let slot = result["context"]["slot"]
            .as_u64()
            .ok_or_else(|| CliError::Rpc("getAccountInfo: no context slot".into()))?;
        let account = crate::rpc::decode_account(&result["value"])?;
        self.calls.push(CallRecord {
            method: "getAccountInfo".into(),
            what: format!("{what} {key}"),
            context_slot: Some(slot),
        });
        Ok((slot, account))
    }

    pub fn block_time(&mut self, slot: u64) -> CliResult<Option<i64>> {
        let result = self.rpc.call("getBlockTime", json!([slot]));
        let value = match result {
            Ok(v) => v.as_i64(),
            // A skipped slot has no block: the error is the answer.
            Err(CliError::Rpc(e)) if e.contains("skipped") || e.contains("not available") => None,
            Err(e) => return Err(e),
        };
        self.calls.push(CallRecord {
            method: "getBlockTime".into(),
            what: format!("slot {slot}"),
            context_slot: None,
        });
        Ok(value)
    }
}

/// The ELF of a deployed program: the data of a BPF Loader 2 program, or
/// its ProgramData after the 45-byte metadata for an upgradeable one.
/// Returns `(loader, programdata address if any, elf)`.
pub fn program_elf(
    reader: &mut Reader<'_>,
    program: &Pubkey,
    account: &Account,
) -> CliResult<(Pubkey, Option<Pubkey>, Vec<u8>)> {
    if account.owner == vigil_ix::BPF_LOADER_UPGRADEABLE_ID {
        let data_key = account
            .data
            .get(4..36)
            .and_then(|b| Pubkey::try_from(b).ok())
            .ok_or_else(|| CliError::Chain(format!("{program}: not a Program account")))?;
        let (_, data) = reader.account(&data_key, "ProgramData of")?;
        let data = data.ok_or_else(|| {
            CliError::Chain(format!(
                "{program}: its ProgramData {data_key} does not exist"
            ))
        })?;
        let elf = data
            .data
            .get(vigil_ix::PROGRAM_DATA_METADATA_LEN..)
            .ok_or_else(|| CliError::Chain(format!("{program}: ProgramData too short")))?
            .to_vec();
        Ok((account.owner, Some(data_key), elf))
    } else {
        Ok((account.owner, None, account.data.clone()))
    }
}

/// Bytes with their trailing zeros removed (how a dump and a ProgramData
/// are compared: the account is padded to its allocated length).
pub fn trim_zeros(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().rposition(|b| *b != 0).map_or(0, |i| i + 1);
    &bytes[..end]
}

/// What [`take`] needs.
#[derive(Clone, Debug)]
pub struct TakeArgs {
    /// What the manifest says about the endpoint (never a URL with a key).
    pub endpoint_label: String,
    pub owner: Pubkey,
    /// The calibration's token name (`TSLAx`): its mint and perp.
    pub token: String,
    pub risk_params_path: PathBuf,
    /// `tests/fixtures/phoenix-mainnet`, to compare Phoenix's binaries.
    pub fixture_dir: PathBuf,
    /// Feature gates to read (the runtime's known features).
    pub feature_ids: Vec<Pubkey>,
    /// Accounts no instruction of the launch names but a later sequence
    /// reads (Vigil's lookup table), read in the same call as the rest.
    pub extra: Vec<Pubkey>,
    pub out: PathBuf,
}

/// The launch's accounts followed by `extra`, each once, an extra labelled
/// as such.
pub fn with_extra(mut list: Vec<(Pubkey, String)>, extra: &[Pubkey]) -> Vec<(Pubkey, String)> {
    for key in extra {
        if !list.iter().any(|(k, _)| k == key) {
            list.push((*key, "extra (--extra)".to_string()));
        }
    }
    list
}

/// Discover the network and the target, then read every account of the
/// launch in as few calls as possible, the programs' binaries and the
/// feature gates, and write the snapshot under `out`. Returns the manifest.
pub fn take(rpc: &JsonRpcCluster, args: &TakeArgs) -> CliResult<Value> {
    let TakeArgs {
        endpoint_label,
        owner,
        token,
        risk_params_path,
        fixture_dir,
        feature_ids,
        extra,
        out,
    } = args;
    let out = out.as_path();
    let rp = crate::inputs::load_risk_params(risk_params_path)?;
    let t = rp.token(token)?.clone();
    let mut reader = Reader::new(rpc);
    let start_slot = reader.slot()?;

    // 1. Discovery: the trader index headers, the perp map and the mint.
    let net0 = Network::mainnet();
    let (_, found) = reader.multiple(
        &[
            phoenix_cpi::GLOBAL_TRADER_INDEX_HEADER,
            phoenix_cpi::ACTIVE_TRADER_BUFFER_HEADER,
            net0.perp_asset_map,
            t.mint,
        ],
        "discovery: GTI and ATB headers, perp asset map, mint",
    )?;
    let count = |a: &Option<Account>, name: &str| -> CliResult<u16> {
        a.as_ref()
            .and_then(|a| vigil_ix::header_num_arenas(&a.data))
            .filter(|n| *n >= 1)
            .ok_or_else(|| CliError::Chain(format!("{name} header unreadable")))
    };
    let mut net = net0.clone();
    net.trader_index =
        TraderIndexKeys::with_arenas(count(&found[0], "GTI")?, count(&found[1], "ATB")?);
    let map = found[2]
        .as_ref()
        .ok_or_else(|| CliError::Chain("perp asset map missing".into()))?;
    let (index, entry) = chain::perp_by_symbol(&map.data, &t.perp)?;
    let mint = found[3]
        .as_ref()
        .ok_or_else(|| CliError::Chain(format!("{} mint missing", t.token)))?;
    let target = Target {
        owner: *owner,
        token: t.token.clone(),
        mint: t.mint,
        token_program: mint.owner,
        perp_symbol: t.perp.clone(),
        perp: PerpLink {
            perp_asset_index: index,
            orderbook: entry.market_account,
            spline_collection: crate::commands::spline_collection(&entry.market_account),
        },
    };

    // 2. The accounts, at one moment: one call per 100.
    let list = with_extra(launch_accounts(&net, &target), extra);
    let keys: Vec<Pubkey> = list.iter().map(|(k, _)| *k).collect();
    let mut accounts = Vec::new();
    let mut slots = Vec::new();
    for (i, chunk) in keys.chunks(100).enumerate() {
        let (slot, got) = reader.multiple(chunk, &format!("launch accounts, part {}", i + 1))?;
        slots.push(slot);
        accounts.extend(got);
    }
    let state_slot = slots.iter().copied().min().unwrap_or(start_slot);
    let block_time = reader.block_time(state_slot)?;

    // 3. Program binaries.
    let program_list = programs();
    let program_keys: Vec<Pubkey> = program_list.iter().map(|(k, _, _)| *k).collect();
    let (_, program_accounts) = reader.multiple(&program_keys, "program accounts")?;
    std::fs::create_dir_all(out.join("accounts"))
        .and_then(|()| std::fs::create_dir_all(out.join("programs")))
        .map_err(|e| CliError::Input(format!("create {}: {e}", out.display())))?;
    let mut program_rows = Vec::new();
    for ((key, label, dump), account) in program_list.iter().zip(&program_accounts) {
        let account = account
            .as_ref()
            .ok_or_else(|| CliError::Chain(format!("{label} {key} does not exist")))?;
        let (loader, program_data, elf) = program_elf(&mut reader, key, account)?;
        let mainnet_hash = sha256_hex(trim_zeros(&elf));
        let fixture_hash = match dump {
            Some(file) => {
                let bytes = std::fs::read(fixture_dir.join(file)).map_err(|e| {
                    CliError::Input(format!("{}: {e}", fixture_dir.join(file).display()))
                })?;
                Some(sha256_hex(trim_zeros(&bytes)))
            }
            None => None,
        };
        // Phoenix's binaries are kept only if they differ from the pinned
        // dumps; the token programs and the others always (the rehearsal
        // loads mainnet's build in place of LiteSVM's bundled one).
        // The ELF is stored as the account holds it, padding included: an
        // ELF may end in zero bytes of its own, so trimming is only for the
        // comparison.
        let keep = fixture_hash.as_deref() != Some(mainnet_hash.as_str());
        let file = if keep {
            let name = format!("programs/{key}.so.gz");
            write_file(&out.join(&name), &gzip(&elf)?)?;
            Some(name)
        } else {
            None
        };
        program_rows.push(json!({
            "programId": key.to_string(),
            "label": label,
            "loader": loader.to_string(),
            "programData": program_data.map(|k| k.to_string()),
            "elfBytes": trim_zeros(&elf).len(),
            "storedBytes": elf.len(),
            "sha256": mainnet_hash,
            "fileSha256": keep.then(|| sha256_hex(&elf)),
            "pinnedDumpSha256": fixture_hash,
            "sameAsPinnedDump": dump.map(|_| !keep),
            "file": file,
        }));
    }

    // 4. Feature gates: which of the runtime's known features mainnet has
    // activated, and at which slot.
    let mut features = Vec::new();
    for (i, chunk) in feature_ids.chunks(100).enumerate() {
        let (_, got) = reader.multiple(chunk, &format!("feature gates, part {}", i + 1))?;
        for (key, account) in chunk.iter().zip(got) {
            let activated = account
                .as_ref()
                .filter(|a| a.owner == FEATURE_PROGRAM_ID)
                .and_then(|a| match a.data.first() {
                    Some(1) => a
                        .data
                        .get(1..9)
                        .and_then(|b| b.try_into().ok())
                        .map(u64::from_le_bytes),
                    _ => None,
                });
            if let Some(slot) = activated {
                features.push(json!({"id": key.to_string(), "activatedAt": slot}));
            }
        }
    }

    // 5. Write the accounts and the manifest.
    let mut rows = Vec::new();
    for ((key, label), account) in list.iter().zip(&accounts) {
        let row = match account {
            None => json!({"address": key.to_string(), "label": label, "exists": false}),
            Some(a) => {
                let file = if a.executable {
                    None
                } else {
                    let name = format!("accounts/{key}.bin.gz");
                    write_file(&out.join(&name), &gzip(&a.data)?)?;
                    Some(name)
                };
                json!({
                    "address": key.to_string(), "label": label, "exists": true,
                    "owner": a.owner.to_string(), "lamports": a.lamports,
                    "executable": a.executable, "rentEpoch": a.rent_epoch,
                    "dataLen": a.data.len(), "sha256": sha256_hex(&a.data), "file": file,
                })
            }
        };
        rows.push(row);
    }
    let manifest = json!({
        "schema": SCHEMA,
        "takenAt": crate::log::now_iso8601(),
        "endpoint": endpoint_label,
        "methods": ["getSlot", "getMultipleAccounts", "getAccountInfo", "getBlockTime"],
        "slot": state_slot,
        "accountCallSlots": slots,
        "blockTime": block_time,
        "target": {
            "owner": target.owner.to_string(),
            "token": target.token,
            "mint": target.mint.to_string(),
            "tokenProgram": target.token_program.to_string(),
            "perp": target.perp_symbol,
            "perpAssetIndex": target.perp.perp_asset_index,
            "orderbook": target.perp.orderbook.to_string(),
            "splineCollection": target.perp.spline_collection.to_string(),
            "gtiArenas": net.trader_index.global_trader_index.len(),
            "atbArenas": net.trader_index.active_trader_buffer.len(),
        },
        "accounts": rows,
        "programs": program_rows,
        "features": features,
        "featuresQueried": feature_ids.len(),
        "calls": reader.calls.iter().map(|c| json!({
            "method": c.method, "what": c.what, "contextSlot": c.context_slot,
        })).collect::<Vec<_>>(),
    });
    let text = serde_json::to_string_pretty(&manifest)
        .map_err(|e| CliError::Input(format!("manifest: {e}")))?;
    write_file(&out.join("manifest.json"), format!("{text}\n").as_bytes())?;
    Ok(manifest)
}

fn write_file(path: &Path, bytes: &[u8]) -> CliResult<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| CliError::Input(format!("create {}: {e}", parent.display())))?;
    }
    std::fs::write(path, bytes)
        .map_err(|e| CliError::Input(format!("write {}: {e}", path.display())))
}

/// A snapshot read back from disk.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub dir: PathBuf,
    pub manifest: Value,
    /// Every account that existed, with its data.
    pub accounts: BTreeMap<Pubkey, Account>,
    /// Absent accounts of the list.
    pub absent: Vec<Pubkey>,
    /// `(program id, mainnet ELF with its ProgramData padding)` of the
    /// binaries the snapshot holds.
    pub program_elves: Vec<(Pubkey, Vec<u8>)>,
    /// `(feature id, activation slot)` of mainnet's active features.
    pub features: Vec<(Pubkey, u64)>,
}

fn key_of(value: &Value, field: &str) -> CliResult<Pubkey> {
    value[field]
        .as_str()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Input(format!("manifest: {field} is not an address")))
}

impl Snapshot {
    /// Read `dir/manifest.json` and every file it names, checking each
    /// account's SHA-256 against the manifest.
    pub fn load(dir: &Path) -> CliResult<Self> {
        let text = std::fs::read_to_string(dir.join("manifest.json")).map_err(|e| {
            CliError::Input(format!("{}: {e}", dir.join("manifest.json").display()))
        })?;
        let manifest: Value =
            serde_json::from_str(&text).map_err(|e| CliError::Input(format!("manifest: {e}")))?;
        if manifest["schema"] != SCHEMA {
            return Err(CliError::Input(format!("manifest schema is not {SCHEMA}")));
        }
        let mut accounts = BTreeMap::new();
        let mut absent = Vec::new();
        for row in manifest["accounts"].as_array().into_iter().flatten() {
            let key = key_of(row, "address")?;
            if row["exists"] != true {
                absent.push(key);
                continue;
            }
            let Some(file) = row["file"].as_str() else {
                // An executable account: loaded from its binary instead.
                continue;
            };
            let data = gunzip(
                &std::fs::read(dir.join(file))
                    .map_err(|e| CliError::Input(format!("{file}: {e}")))?,
            )?;
            if Some(sha256_hex(&data).as_str()) != row["sha256"].as_str() {
                return Err(CliError::Input(format!(
                    "{file}: SHA-256 differs from the manifest"
                )));
            }
            accounts.insert(
                key,
                Account {
                    lamports: row["lamports"].as_u64().unwrap_or(0),
                    data,
                    owner: key_of(row, "owner")?,
                    executable: false,
                    rent_epoch: row["rentEpoch"].as_u64().unwrap_or(u64::MAX),
                },
            );
        }
        let mut program_elves = Vec::new();
        for row in manifest["programs"].as_array().into_iter().flatten() {
            if let Some(file) = row["file"].as_str() {
                let elf = gunzip(
                    &std::fs::read(dir.join(file))
                        .map_err(|e| CliError::Input(format!("{file}: {e}")))?,
                )?;
                if Some(sha256_hex(&elf).as_str()) != row["fileSha256"].as_str()
                    || Some(sha256_hex(trim_zeros(&elf)).as_str()) != row["sha256"].as_str()
                {
                    return Err(CliError::Input(format!(
                        "{file}: SHA-256 differs from the manifest"
                    )));
                }
                program_elves.push((key_of(row, "programId")?, elf));
            }
        }
        let features = manifest["features"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|f| Ok((key_of(f, "id")?, f["activatedAt"].as_u64().unwrap_or(0))))
            .collect::<CliResult<Vec<_>>>()?;
        Ok(Self {
            dir: dir.to_path_buf(),
            manifest,
            accounts,
            absent,
            program_elves,
            features,
        })
    }

    pub fn slot(&self) -> u64 {
        self.manifest["slot"].as_u64().unwrap_or(0)
    }

    pub fn target_key(&self, field: &str) -> CliResult<Pubkey> {
        key_of(&self.manifest["target"], field)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gzip_round_trips_and_zeros_are_trimmed() {
        let data = b"vigil snapshot".repeat(50);
        assert_eq!(gunzip(&gzip(&data).expect("gzip")).expect("gunzip"), data);
        assert_eq!(trim_zeros(&[1, 0, 2, 0, 0]), &[1, 0, 2]);
        assert_eq!(trim_zeros(&[0, 0]), &[] as &[u8]);
    }

    #[test]
    fn the_launch_list_holds_phoenix_the_owner_and_the_perp() {
        let net = Network::mainnet();
        let orderbook = Pubkey::new_unique();
        let t = Target {
            owner: LAUNCH_OWNER,
            token: "TSLAx".into(),
            mint: Pubkey::new_unique(),
            token_program: vigil_ix::TOKEN_2022_PROGRAM_ID,
            perp_symbol: "TSLA".into(),
            perp: PerpLink {
                perp_asset_index: 42,
                orderbook,
                spline_collection: crate::commands::spline_collection(&orderbook),
            },
        };
        let list = launch_accounts(&net, &t);
        let keys: Vec<Pubkey> = list.iter().map(|(k, _)| *k).collect();
        let keys_margin = MarginKeys::derive(&net.pool().pool, &LAUNCH_OWNER);
        for must in [
            phoenix_cpi::PHOENIX_GLOBAL_CONFIG,
            phoenix_cpi::EMBER_STATE,
            phoenix_cpi::EMBER_VAULT,
            phoenix_cpi::GLOBAL_TRADER_INDEX_HEADER,
            phoenix_cpi::ACTIVE_TRADER_BUFFER_HEADER,
            net.perp_asset_map,
            net.withdraw_queue,
            net.phusd_mint,
            net.phusd_global_vault,
            net.usdc_mint,
            t.mint,
            orderbook,
            t.perp.spline_collection,
            keys_margin.trade_trader,
            keys_margin.hedge_trader,
            LAUNCH_OWNER,
            SYSVAR_CLOCK,
            SYSVAR_RENT,
            SYSVAR_LAST_RESTART_SLOT,
            vigil_ix::TOKEN_2022_PROGRAM_ID,
        ] {
            assert!(keys.contains(&must), "{must} missing from the list");
        }
        // Negative control: an unrelated address is not in it.
        assert!(!keys.contains(&Pubkey::new_unique()));
        // An extra account is appended once, labelled; one already listed
        // keeps its place and its label.
        let table = Pubkey::new_unique();
        let with = with_extra(list.clone(), &[table, LAUNCH_OWNER, table]);
        assert_eq!(with.len(), list.len() + 1);
        assert_eq!(with.last(), Some(&(table, "extra (--extra)".to_string())));
        assert_eq!(&with[..list.len()], &list[..]);
        // No duplicates.
        let unique: std::collections::BTreeSet<_> = keys.iter().collect();
        assert_eq!(unique.len(), keys.len());
        assert!(keys.len() <= 100, "one call: {}", keys.len());
    }
}
