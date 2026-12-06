//! LiteSVM implementation of the tool's `Cluster`, and a bench that runs the
//! tool's own command functions on the fixture exchange (the mainnet Phoenix
//! binaries, `vigil_tests::harness`), signing with keys generated here.

#![allow(dead_code)]

pub mod mainnet;
pub mod rpc_server;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use litesvm::LiteSVM;
use solana_account::Account;
use solana_hash::Hash;
use solana_instruction::error::InstructionError;
use solana_instruction::Instruction;
use solana_keypair::Keypair;
use solana_pubkey::Pubkey;
use solana_signer::Signer;
use solana_transaction::versioned::VersionedTransaction;
use solana_transaction_error::TransactionError;
use vigil_cli::chain::binary_hash;
use vigil_cli::cluster::{Cluster, Confirmation, Simulation};
use vigil_cli::config::{repo_root, ClusterId, Config, LogLevel};
use vigil_cli::error::{CliError, CliResult};
use vigil_cli::pipeline::{self, Action, Env, Outcome};
use vigil_cli::signer::{sign, unsigned_transaction, KeypairSigner, SignerSource, TxSigner};
use vigil_tests::desk::freshen_oracles;
use vigil_tests::harness::{vigil_so_path, World};

/// The genesis hash the LiteSVM cluster answers (any 32 bytes).
pub fn litesvm_genesis() -> String {
    Hash::new_from_array([0x5a; 32]).to_string()
}

/// The tool's cluster over a LiteSVM world. Signatures are verified on
/// send and not on simulation (as an RPC simulation with `sigVerify: false`).
/// After every sent transaction the oracle writes are refreshed at the
/// current slot (`prices` are forged entries), as mainnet's oracles keep
/// writing: the fixture's own oracle is never fresh (`tests/src/desk.rs`).
pub struct LiteSvmCluster<'w> {
    pub world: &'w mut World,
    pub prices: BTreeMap<u32, u64>,
    pub genesis: String,
    pub sent: usize,
    /// Wire size of every transaction simulated, in order.
    pub sizes: Vec<usize>,
}

impl<'w> LiteSvmCluster<'w> {
    pub fn new(world: &'w mut World, prices: BTreeMap<u32, u64>) -> Self {
        Self {
            world,
            prices,
            genesis: litesvm_genesis(),
            sent: 0,
            sizes: Vec::new(),
        }
    }

    fn set_sigverify(&mut self, on: bool) {
        let svm = std::mem::take(&mut self.world.ctx.svm);
        self.world.ctx.svm = svm.with_sigverify(on);
    }
}

fn custom(err: &TransactionError) -> Option<(u8, u32)> {
    match err {
        TransactionError::InstructionError(i, InstructionError::Custom(c)) => Some((*i, *c)),
        _ => None,
    }
}

/// Solana's packet limit (`PACKET_DATA_SIZE`).
pub const PACKET_LIMIT: usize = 1_232;

/// An endpoint refuses a transaction above the packet limit before
/// simulating or sending it; LiteSVM does not, so the harness does.
fn packet_limit(method: &str, size: usize) -> CliResult<()> {
    if size > PACKET_LIMIT {
        return Err(CliError::Rpc(format!(
            "{method}: transaction too large: {size} bytes (max: {PACKET_LIMIT} bytes)"
        )));
    }
    Ok(())
}

impl Cluster for LiteSvmCluster<'_> {
    fn genesis_hash(&mut self) -> CliResult<String> {
        Ok(self.genesis.clone())
    }

    fn slot(&mut self) -> CliResult<u64> {
        Ok(self.world.slot())
    }

    fn get_accounts(&mut self, keys: &[Pubkey]) -> CliResult<Vec<Option<Account>>> {
        Ok(keys.iter().map(|k| self.world.account(k)).collect())
    }

    fn latest_blockhash(&mut self) -> CliResult<Hash> {
        // A new blockhash per transaction, so two identical commands never
        // collide as "already processed".
        self.world.ctx.svm.expire_blockhash();
        Ok(self.world.ctx.svm.latest_blockhash())
    }

    fn minimum_balance(&mut self, data_len: usize) -> CliResult<u64> {
        Ok(self
            .world
            .ctx
            .svm
            .minimum_balance_for_rent_exemption(data_len))
    }

    fn simulate(&mut self, tx: &VersionedTransaction, watch: &[Pubkey]) -> CliResult<Simulation> {
        let size = vigil_cli::transaction::wire_bytes(tx).len();
        packet_limit("simulateTransaction", size)?;
        self.sizes.push(size);
        self.set_sigverify(false);
        let result = self.world.ctx.svm.simulate_transaction(tx.clone());
        self.set_sigverify(true);
        let slot = self.world.slot();
        match result {
            Ok(info) => {
                let post_accounts = watch
                    .iter()
                    .map(|k| {
                        let after = info
                            .post_accounts
                            .iter()
                            .find(|(a, _)| a == k)
                            .map(|(_, shared)| Account::from(shared.clone()))
                            .or_else(|| self.world.account(k));
                        (*k, after)
                    })
                    .collect();
                let rd = &info.meta.return_data;
                Ok(Simulation {
                    error: None,
                    custom_error: None,
                    logs: info.meta.logs.clone(),
                    units_consumed: Some(info.meta.compute_units_consumed),
                    return_data: (!rd.data.is_empty()).then(|| (rd.program_id, rd.data.clone())),
                    post_accounts,
                    slot,
                })
            }
            Err(failed) => Ok(Simulation {
                error: Some(format!("{:?}", failed.err)),
                custom_error: custom(&failed.err),
                logs: failed.meta.logs.clone(),
                units_consumed: Some(failed.meta.compute_units_consumed),
                return_data: None,
                post_accounts: Vec::new(),
                slot,
            }),
        }
    }

    fn send_and_confirm(&mut self, tx: &VersionedTransaction) -> CliResult<Confirmation> {
        packet_limit(
            "sendTransaction",
            vigil_cli::transaction::wire_bytes(tx).len(),
        )?;
        let result = self.world.ctx.svm.send_transaction(tx.clone());
        let slot = self.world.slot();
        let outcome = match result {
            Ok(meta) => Ok(Confirmation {
                signature: meta.signature.to_string(),
                slot,
                units_consumed: Some(meta.compute_units_consumed),
                fee_lamports: Some(meta.fee),
                logs: meta.logs.clone(),
                error: None,
            }),
            // Preflight on a real endpoint refuses a failing transaction the same way.
            Err(failed) => Err(CliError::Send(format!(
                "rejected: {:?}\n{}",
                failed.err,
                failed.meta.logs.join("\n")
            ))),
        };
        self.sent += 1;
        freshen_oracles(self.world, &self.prices);
        outcome
    }
}

/// A signer that must never be used: the proof that a dry run signs nothing.
pub struct PanicSigner(pub Pubkey);

impl TxSigner for PanicSigner {
    fn pubkey(&self) -> Pubkey {
        self.0
    }
    fn sign_message(&self, _message: &[u8]) -> CliResult<solana_signature::Signature> {
        panic!("PanicSigner used: a dry run must never sign");
    }
}

pub fn provided(key: &Keypair) -> SignerSource {
    SignerSource::Provided(Box::new(KeypairSigner(key.insecure_clone())))
}

/// SHA-256 (trailing zeros removed) of the Vigil binary the world loaded.
pub fn vigil_hash() -> [u8; 32] {
    binary_hash(&std::fs::read(vigil_so_path()).expect("target/deploy/vigil.so"))
}

/// A fresh directory for one test's receipts.
pub fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "vigil-cli-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

/// The tool's configuration for `signer` on a LiteSVM world.
pub fn config_for(world: &World, signer: &Pubkey, max_usdc: u64, receipts: &Path) -> Config {
    let root = repo_root();
    Config {
        rpc_url: None,
        cluster: Some(ClusterId::Localnet {
            genesis_hash: litesvm_genesis(),
        }),
        program_sha256: Some(vigil_hash()),
        signer: Some(*signer),
        keypair_path: None,
        max_usdc: Some(max_usdc),
        lookup_table: None,
        log_level: LogLevel::Error,
        network: world.network(),
        receipts_dir: receipts.to_path_buf(),
        risk_params_path: root.join("risk/out/risk-params.json"),
        calendar_path: root.join("tests/fixtures/calendar/nyse-2026-12_2027-12.json"),
    }
}

/// Run one command through the tool's pipeline on `world`: build with
/// `build`, then simulate (and send when `send`), signing with `key`.
pub fn run(
    world: &mut World,
    prices: &BTreeMap<u32, u64>,
    config: &Config,
    key: &Keypair,
    send: bool,
    build: impl FnOnce(&mut Env<'_>) -> CliResult<Action>,
) -> (CliResult<Outcome>, String) {
    let mut out = Vec::new();
    let result = {
        let mut cluster = LiteSvmCluster::new(world, prices.clone());
        let mut env = match Env::connect(config, &mut cluster, &mut out) {
            Ok(env) => env,
            Err(e) => return (Err(e), String::new()),
        };
        match build(&mut env) {
            Ok(action) => pipeline::run(&mut env, action, send, provided(key)),
            Err(e) => Err(e),
        }
    };
    (result, String::from_utf8_lossy(&out).into_owned())
}

/// Sign and send setup instructions with a test key (not through the tool).
pub fn setup(world: &mut World, key: &Keypair, instructions: &[Instruction]) {
    let blockhash = {
        world.ctx.svm.expire_blockhash();
        world.ctx.svm.latest_blockhash()
    };
    let mut tx = unsigned_transaction(instructions, 400_000, &key.pubkey(), &blockhash);
    sign(&mut tx, &KeypairSigner(key.insecure_clone())).expect("sign");
    if let Err(failed) = world.ctx.svm.send_transaction(tx) {
        panic!(
            "setup failed: {:?}\n{}",
            failed.err,
            failed.meta.logs.join("\n")
        );
    }
}

/// A new key with SOL.
pub fn funded_key(world: &mut World, lamports: u64) -> Keypair {
    let key = Keypair::new();
    world
        .ctx
        .svm
        .airdrop(&key.pubkey(), lamports)
        .expect("airdrop");
    key
}

/// The key's USDC associated account, created and credited with `amount`.
pub fn usdc_for(world: &mut World, key: &Keypair, amount: u64) -> Pubkey {
    let mint = world.usdc_mint;
    setup(
        world,
        key,
        &[vigil_ix::create_ata_idempotent(
            &key.pubkey(),
            &key.pubkey(),
            &mint,
        )],
    );
    let ata = vigil_ix::associated_token_address(&key.pubkey(), &mint);
    if amount > 0 {
        world.mint_usdc(ata, amount);
    }
    ata
}

/// The key's token account of a mint fixture (its own token program),
/// created by the real token program and forged to `amount`.
pub fn tokens_for(
    world: &mut World,
    key: &Keypair,
    mint: &vigil_tests::mints::MintFixture,
    amount: u64,
) -> Pubkey {
    setup(
        world,
        key,
        &[vigil_ix::create_ata_idempotent_for(
            &key.pubkey(),
            &key.pubkey(),
            &mint.address,
            &mint.owner,
        )],
    );
    let ata = vigil_ix::associated_token_address_for(&key.pubkey(), &mint.address, &mint.owner);
    world.set_token_amount(&ata, amount);
    ata
}

/// Keep `LiteSVM` in scope for the type of `world.ctx.svm`.
pub type Svm = LiteSVM;

// ---------------------------------------------------------------------------
// Vigil's address lookup table, as `scripts/g0-mainnet` builds it.
// ---------------------------------------------------------------------------

/// `Sysvar1nstructions1111111111111111111111111`: in the TypeScript table
/// for `begin_unwind`; unused by this tool's commands.
pub const INSTRUCTIONS_SYSVAR: Pubkey =
    solana_pubkey::pubkey!("Sysvar1nstructions1111111111111111111111111");

/// One collateral position the table serves (`LookupPosition` of
/// `scripts/g0-mainnet/src/unwind/lut.ts`).
#[derive(Clone, Debug)]
pub struct TablePosition {
    pub asset: Pubkey,
    pub mint: Pubkey,
    pub token_program: Pubkey,
    pub escrow: Pubkey,
    pub owner_account: Pubkey,
    pub orderbook: Pubkey,
    pub spline_collection: Pubkey,
}

impl TablePosition {
    /// The position of `mint` for `owner`, with the token program and perp
    /// link given (the TypeScript tool reads them from the asset account).
    pub fn derive(
        net: &vigil_ix::Network,
        owner: &Pubkey,
        mint: &Pubkey,
        token_program: &Pubkey,
        orderbook: &Pubkey,
        spline_collection: &Pubkey,
    ) -> Self {
        let pool = net.pool().pool;
        let margin = vigil_ix::MarginKeys::derive(&pool, owner).margin_account;
        Self {
            asset: vigil_ix::asset_address(&pool, mint),
            mint: *mint,
            token_program: *token_program,
            escrow: vigil_ix::escrow_address(&margin, mint),
            owner_account: vigil_ix::associated_token_address_for(owner, mint, token_program),
            orderbook: *orderbook,
            spline_collection: *spline_collection,
        }
    }

    /// The position of a listed `mint`, read from its asset account in `world`.
    pub fn listed(world: &World, owner: &Pubkey, mint: &Pubkey) -> Self {
        let net = world.network();
        let asset: vigil::state::Asset = vigil_tests::client::read_account(
            world,
            &vigil_ix::asset_address(&net.pool().pool, mint),
        );
        Self::derive(
            &net,
            owner,
            mint,
            &asset.token_program,
            &asset.perp.orderbook,
            &asset.perp.spline_collection,
        )
    }
}

/// The addresses of Vigil's table for `owner`, in the order and with the
/// exclusions of `vigilLookupTableEntries` (`lut.ts`): the pool's and the
/// owner's accounts, Phoenix's, Ember's and Hawkeye's, the programs the
/// instructions name, the trader index lists, the owner's USDC account, then
/// seven per position; duplicates and the owner dropped, first kept.
pub fn vigil_table_addresses(
    net: &vigil_ix::Network,
    owner: &Pubkey,
    positions: &[TablePosition],
    owner_usdc: &Pubkey,
) -> Vec<Pubkey> {
    use phoenix_cpi::{
        EMBER_PROGRAM_ID, EMBER_STATE, EMBER_VAULT, HAWKEYE_PROGRAM_ID, PHOENIX_GLOBAL_CONFIG,
        PHOENIX_LOG_AUTHORITY, PHOENIX_PROGRAM_ID, SPL_TOKEN_PROGRAM_ID, SYSTEM_PROGRAM_ID,
    };
    let pool = net.pool();
    let keys = vigil_ix::MarginKeys::derive(&pool.pool, owner);
    let mut entries = vec![
        pool.pool,
        keys.margin_account,
        vigil_ix::calendar_address(&pool.pool),
        keys.hedge_trader,
        vigil_ix::allowed_address(&pool.pool, owner),
        keys.trade_authority,
        keys.trade_phusd,
        keys.trade_trader,
        keys.hedge_authority,
        vigil_ix::hedge_phusd_address(&keys.margin_account),
        pool.usdc_vault,
        pool.phusd_transit,
        net.usdc_mint,
        net.phusd_mint,
        net.phusd_global_vault,
        net.perp_asset_map,
        net.withdraw_queue,
        PHOENIX_PROGRAM_ID,
        PHOENIX_LOG_AUTHORITY,
        PHOENIX_GLOBAL_CONFIG,
        EMBER_PROGRAM_ID,
        EMBER_STATE,
        EMBER_VAULT,
        HAWKEYE_PROGRAM_ID,
        SPL_TOKEN_PROGRAM_ID,
        INSTRUCTIONS_SYSVAR,
        SYSTEM_PROGRAM_ID,
    ];
    entries.extend(net.trader_index.global_trader_index.iter().copied());
    entries.extend(net.trader_index.active_trader_buffer.iter().copied());
    entries.push(*owner_usdc);
    for p in positions {
        entries.extend([
            p.asset,
            p.mint,
            p.token_program,
            p.escrow,
            p.owner_account,
            p.orderbook,
            p.spline_collection,
        ]);
    }
    let mut seen = std::collections::BTreeSet::new();
    entries
        .into_iter()
        .filter(|a| a != owner && seen.insert(*a))
        .collect()
}

/// The bytes the address lookup table program holds for a table: the
/// bincode of `ProgramState::LookupTable(meta)` in 56 bytes, then the
/// addresses.
pub fn lookup_table_bytes(
    authority: Option<&Pubkey>,
    deactivation_slot: u64,
    last_extended_slot: u64,
    last_extended_slot_start_index: u8,
    addresses: &[Pubkey],
) -> Vec<u8> {
    let mut data = vec![0u8; vigil_cli::transaction::LOOKUP_TABLE_META_SIZE];
    data[0..4].copy_from_slice(&1u32.to_le_bytes());
    data[4..12].copy_from_slice(&deactivation_slot.to_le_bytes());
    data[12..20].copy_from_slice(&last_extended_slot.to_le_bytes());
    data[20] = last_extended_slot_start_index;
    if let Some(a) = authority {
        data[21] = 1;
        data[22..54].copy_from_slice(a.as_ref());
    }
    for a in addresses {
        data.extend_from_slice(a.as_ref());
    }
    data
}

/// Put a table account at `key`, owned by the lookup table program, rent-exempt.
pub fn install_lookup_table(world: &mut World, key: &Pubkey, data: Vec<u8>, owner: &Pubkey) {
    let lamports = world.ctx.svm.minimum_balance_for_rent_exemption(data.len());
    world.set_account(
        *key,
        Account {
            lamports,
            data,
            owner: *owner,
            executable: false,
            rent_epoch: 0,
        },
    );
}

/// Vigil's table for `owner` and the listed `mints`, authority `owner`,
/// extended for the last time one slot ago (usable now), at a new address.
/// Returns the address and the table's addresses.
pub fn install_vigil_table(
    world: &mut World,
    owner: &Pubkey,
    mints: &[Pubkey],
) -> (Pubkey, Vec<Pubkey>) {
    let net = world.network();
    let positions: Vec<TablePosition> = mints
        .iter()
        .map(|m| TablePosition::listed(world, owner, m))
        .collect();
    let owner_usdc = vigil_ix::associated_token_address(owner, &net.usdc_mint);
    let addresses = vigil_table_addresses(&net, owner, &positions, &owner_usdc);
    let slot = world.slot();
    assert!(slot > 0, "a table extended in slot 0 is usable from slot 1");
    let key = Pubkey::new_unique();
    let data = lookup_table_bytes(
        Some(owner),
        vigil_cli::transaction::LOOKUP_TABLE_ACTIVE,
        slot - 1,
        0,
        &addresses,
    );
    install_lookup_table(
        world,
        &key,
        data,
        &vigil_cli::transaction::ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
    );
    (key, addresses)
}

/// A transaction's size figures: `(version, wire bytes, legacy wire bytes,
/// static accounts, looked-up accounts)`.
pub type Size = (String, u64, u64, u64, u64);

/// The receipt's size figures.
pub fn receipt_size(receipt: &serde_json::Value) -> Size {
    let t = &receipt["transaction"];
    let wire = t["wireBytes"].as_u64().expect("wireBytes");
    let table = &t["lookupTable"];
    (
        t["version"].as_str().expect("version").to_string(),
        wire,
        table["legacyWireBytes"].as_u64().unwrap_or(wire),
        table["staticAccounts"]
            .as_u64()
            .unwrap_or_else(|| t["accounts"].as_u64().expect("accounts")),
        table["lookedUpAccounts"].as_u64().unwrap_or(0),
    )
}
