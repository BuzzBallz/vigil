//! A LiteSVM world built from a snapshot of mainnet's state
//! (`tests/fixtures/mainnet-state/<UTC>/`, taken by `vigil-snapshot`), and
//! the tool's `Cluster` over it.
//!
//! What the world holds, and nothing else: mainnet's feature gates as the
//! snapshot read them; the programs mainnet ran at the snapshot (Phoenix's
//! from the pinned dumps when their hash is mainnet's, from the snapshot
//! otherwise; SPL Token, Token-2022, the Associated Token Account and the
//! Address Lookup Table programs from the snapshot in place of LiteSVM's
//! bundled builds); the Vigil binary at its program id, its upgrade
//! authority the owner; every snapshot account byte for byte, the Clock and
//! Rent sysvars included. Signatures are not verified: a transaction is
//! "signed" by the owner's real address with [`AddressOnlySigner`], which
//! holds no key.

use std::collections::BTreeMap;
use std::path::PathBuf;

use litesvm::LiteSVM;
use sha2::{Digest, Sha256};
use solana_account::Account;
use solana_hash::Hash;
use solana_instruction::error::InstructionError;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use solana_transaction::versioned::VersionedTransaction;
use solana_transaction_error::TransactionError;
use vigil_cli::cluster::{Cluster, Confirmation, Simulation};
use vigil_cli::config::{repo_root, ClusterId, Config, LogLevel};
use vigil_cli::error::{CliError, CliResult};
use vigil_cli::pipeline::{self, Action, Env, Outcome};
use vigil_cli::signer::{sign, unsigned_transaction, SignerSource, TxSigner};
use vigil_cli::snapshot::Snapshot;
use vigil_cli::transaction::{wire_bytes, PACKET_DATA_SIZE};
use vigil_tests::harness::vigil_so_path;

/// The committed snapshot the rehearsal runs on.
pub const SNAPSHOT: &str = "20261203T152838Z";

/// The snapshot of the live launch, taken on Sunday 6 Dec (session
/// `WEEKEND`), that Monday's sequence is rehearsed on
/// (`tests/mainnet_monday.rs`).
pub const MONDAY_SNAPSHOT: &str = "20261206T201655Z";

pub fn snapshot_dir() -> PathBuf {
    snapshot_dir_named(SNAPSHOT)
}

pub fn snapshot_dir_named(name: &str) -> PathBuf {
    repo_root().join("tests/fixtures/mainnet-state").join(name)
}

/// The genesis hash this cluster answers: a local cluster with mainnet's
/// accounts (`SOLANA_CLUSTER=localnet:<hash>`), so that nothing it writes
/// can be taken for mainnet's.
pub fn snapshot_genesis() -> String {
    Hash::new_from_array([0x4d; 32]).to_string()
}

/// The Clock sysvar's fields.
pub fn clock(svm: &LiteSVM) -> solana_clock::Clock {
    svm.get_sysvar()
}

/// A signer that holds no key: the "signature" is a digest of the message,
/// unique per message, which only a cluster that does not verify
/// signatures accepts. The owner's real address signs nothing.
pub struct AddressOnlySigner(pub Pubkey);

impl TxSigner for AddressOnlySigner {
    fn pubkey(&self) -> Pubkey {
        self.0
    }
    fn sign_message(&self, message: &[u8]) -> CliResult<Signature> {
        let first: [u8; 32] = Sha256::digest(message).into();
        let second: [u8; 32] = Sha256::digest(first).into();
        let mut bytes = [0u8; 64];
        bytes[..32].copy_from_slice(&first);
        bytes[32..].copy_from_slice(&second);
        Ok(Signature::from(bytes))
    }
}

pub fn address_only(key: &Pubkey) -> SignerSource {
    SignerSource::Provided(Box::new(AddressOnlySigner(*key)))
}

/// The snapshot's world.
pub struct MainnetWorld {
    pub svm: LiteSVM,
    pub snap: Snapshot,
    pub owner: Pubkey,
    pub mint: Pubkey,
    pub token_program: Pubkey,
    pub perp_index: u32,
    pub orderbook: Pubkey,
    pub spline: Pubkey,
    /// SHA-256 (trailing zeros removed) of the Vigil binary this world runs.
    pub vigil_hash: [u8; 32],
    /// What the world's construction changed or chose, for the report.
    pub notes: Vec<String>,
}

fn loader_of(snap: &Snapshot, program: &Pubkey) -> Pubkey {
    snap.manifest["programs"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["programId"].as_str() == Some(program.to_string().as_str()))
        .and_then(|p| p["loader"].as_str()?.parse().ok())
        .unwrap_or(vigil_ix::BPF_LOADER_UPGRADEABLE_ID)
}

impl MainnetWorld {
    pub fn load() -> Self {
        Self::load_named(SNAPSHOT)
    }

    /// The world of the committed snapshot `name`.
    pub fn load_named(name: &str) -> Self {
        let snap = Snapshot::load(&snapshot_dir_named(name)).expect("the committed snapshot loads");
        let mut notes = Vec::new();

        // Mainnet's feature gates as read at the snapshot.
        let wanted: BTreeMap<[u8; 32], u64> = snap
            .features
            .iter()
            .map(|(k, slot)| (k.to_bytes(), *slot))
            .collect();
        let mut features = agave_feature_set::FeatureSet::default();
        let known: Vec<_> = features
            .inactive()
            .iter()
            .filter(|k| wanted.contains_key(&k.to_bytes()))
            .copied()
            .collect();
        assert_eq!(known.len(), wanted.len(), "every snapshot feature is known");
        for id in &known {
            features.activate(id, wanted[&id.to_bytes()]);
        }
        notes.push(format!(
            "feature gates: {} of {} active as read on mainnet",
            known.len(),
            snap.manifest["featuresQueried"]
        ));

        let mut svm = LiteSVM::default()
            .with_feature_set(features)
            .with_builtins()
            .with_lamports(1_000_000_000_000_000)
            .with_sysvars()
            .with_feature_accounts()
            .with_default_programs()
            .with_sigverify(false)
            .with_blockhash_check(true);

        // Programs: mainnet's binaries.
        for (id, elf) in &snap.program_elves {
            let loader = loader_of(&snap, id);
            svm.add_program_with_loader(*id, elf, loader)
                .unwrap_or_else(|e| panic!("load mainnet's {id}: {e:?}"));
        }
        let fixtures = repo_root().join("tests/fixtures/phoenix-mainnet");
        for p in snap.manifest["programs"].as_array().into_iter().flatten() {
            if p["sameAsPinnedDump"] == true {
                let id: Pubkey = p["programId"]
                    .as_str()
                    .and_then(|s| s.parse().ok())
                    .expect("id");
                let file = vigil_tests::fixtures::ALL
                    .iter()
                    .find(|d| d.program_id == id)
                    .expect("a pinned dump")
                    .file;
                let bytes = std::fs::read(fixtures.join(file)).expect("pinned dump");
                svm.add_program(id, &bytes)
                    .unwrap_or_else(|e| panic!("load the pinned {file}: {e:?}"));
            }
        }
        // Vigil: the bytes mainnet runs when the snapshot holds them (one taken
        // after the deploy has the ProgramData account), the local build
        // otherwise. A build on another machine is not byte-identical to
        // mainnet's (the ELF embeds a path of the build machine), so a
        // post-deploy world does not depend on `target/deploy/vigil.so`.
        let vigil = match snap
            .accounts
            .get(&vigil_ix::program_data_address(&vigil::ID))
        {
            Some(account) => account.data[vigil_ix::PROGRAM_DATA_METADATA_LEN..].to_vec(),
            None => std::fs::read(vigil_so_path()).expect("target/deploy/vigil.so"),
        };
        let vigil_hash = vigil_cli::chain::binary_hash(&vigil);
        svm.add_program(vigil::ID, &vigil).expect("load Vigil");

        // Accounts, then the sysvars (the Clock last).
        let clock_key = vigil_cli::snapshot::SYSVAR_CLOCK;
        for (key, account) in &snap.accounts {
            if *key != clock_key {
                svm.set_account(*key, account.clone())
                    .unwrap_or_else(|e| panic!("set {key}: {e:?}"));
            }
        }
        let clock_account = snap.accounts.get(&clock_key).expect("the Clock").clone();
        svm.set_account(clock_key, clock_account).expect("Clock");

        let target = |f: &str| snap.target_key(f).expect(f);
        let owner = target("owner");
        let mint = target("mint");
        let token_program = target("tokenProgram");
        let orderbook = target("orderbook");
        let spline = target("splineCollection");
        let perp_index = u32::try_from(
            snap.manifest["target"]["perpAssetIndex"]
                .as_u64()
                .expect("index"),
        )
        .expect("u32");
        let mut world = Self {
            svm,
            snap,
            owner,
            mint,
            token_program,
            perp_index,
            orderbook,
            spline,
            vigil_hash,
            notes,
        };
        world.set_vigil_upgrade_authority(&owner);
        world
    }

    pub fn slot(&self) -> u64 {
        clock(&self.svm).slot
    }

    pub fn account(&self, key: &Pubkey) -> Option<Account> {
        self.svm.get_account(key)
    }

    pub fn account_data(&self, key: &Pubkey) -> Vec<u8> {
        self.account(key)
            .unwrap_or_else(|| panic!("{key} does not exist"))
            .data
    }

    pub fn set_account(&mut self, key: Pubkey, account: Account) {
        self.svm
            .set_account(key, account)
            .unwrap_or_else(|e| panic!("set {key}: {e:?}"));
    }

    pub fn token_amount(&self, key: &Pubkey) -> u64 {
        vigil_cli::chain::token_amount(self.account(key).as_ref()).unwrap_or(0)
    }

    pub fn lamports(&self, key: &Pubkey) -> u64 {
        self.account(key).map_or(0, |a| a.lamports)
    }

    /// Write the amount of a token account (either token program).
    pub fn set_token_amount(&mut self, key: &Pubkey, amount: u64) {
        let mut account = self.account(key).expect("token account");
        account.data[64..72].copy_from_slice(&amount.to_le_bytes());
        self.set_account(*key, account);
    }

    pub fn set_lamports(&mut self, key: &Pubkey, lamports: u64) {
        let mut account = self.account(key).unwrap_or(Account {
            lamports: 0,
            data: Vec::new(),
            owner: solana_pubkey::Pubkey::default(),
            executable: false,
            rent_epoch: 0,
        });
        account.lamports = lamports;
        self.set_account(*key, account);
    }

    fn set_vigil_upgrade_authority(&mut self, authority: &Pubkey) {
        let key = vigil_ix::program_data_address(&vigil::ID);
        let mut data = self.account(&key).expect("Vigil ProgramData");
        assert_eq!(data.data.get(..4), Some(3u32.to_le_bytes().as_slice()));
        data.data[12] = 1;
        data.data[13..45].copy_from_slice(authority.as_ref());
        self.set_account(key, data);
    }

    /// Send instructions outside the tool (the world's setup), paid by
    /// `payer`, "signed" by its address only.
    pub fn setup(&mut self, payer: &Pubkey, instructions: &[Instruction]) {
        self.svm.expire_blockhash();
        let blockhash = self.svm.latest_blockhash();
        let mut tx = unsigned_transaction(instructions, 400_000, payer, &blockhash);
        sign(&mut tx, &AddressOnlySigner(*payer)).expect("sign");
        if let Err(failed) = self.svm.send_transaction(tx) {
            panic!(
                "setup failed: {:?}\n{}",
                failed.err,
                failed.meta.logs.join("\n")
            );
        }
    }

    /// Advance the clock by `slots` slots and `seconds` seconds.
    pub fn advance(&mut self, slots: u64, seconds: i64) {
        let mut c = clock(&self.svm);
        c.slot += slots;
        c.unix_timestamp += seconds;
        self.svm.set_sysvar(&c);
    }

    pub fn network(&self) -> vigil_ix::Network {
        let mut net = vigil_ix::Network::mainnet();
        let gti = self.snap.manifest["target"]["gtiArenas"]
            .as_u64()
            .unwrap_or(1);
        let atb = self.snap.manifest["target"]["atbArenas"]
            .as_u64()
            .unwrap_or(1);
        net.trader_index = vigil_ix::TraderIndexKeys::with_arenas(
            u16::try_from(gti).expect("u16"),
            u16::try_from(atb).expect("u16"),
        );
        net
    }

    /// The tool's configuration for `signer` on this world.
    pub fn config(&self, signer: &Pubkey, max_usdc: u64, receipts: &std::path::Path) -> Config {
        let root = repo_root();
        Config {
            rpc_url: None,
            cluster: Some(ClusterId::Localnet {
                genesis_hash: snapshot_genesis(),
            }),
            program_sha256: Some(self.vigil_hash),
            signer: Some(*signer),
            keypair_path: None,
            max_usdc: Some(max_usdc),
            lookup_table: None,
            log_level: LogLevel::Error,
            network: self.network(),
            receipts_dir: receipts.to_path_buf(),
            risk_params_path: root.join("risk/out/risk-params.json"),
            calendar_path: root.join("tests/fixtures/calendar/nyse-2026-12_2027-12.json"),
        }
    }
}

fn custom(err: &TransactionError) -> Option<(u8, u32)> {
    match err {
        TransactionError::InstructionError(i, InstructionError::Custom(c)) => Some((*i, *c)),
        _ => None,
    }
}

/// An endpoint refuses a transaction above the packet limit before
/// simulating or sending it; LiteSVM does not, so this cluster does.
fn packet_limit(method: &str, size: usize) -> CliResult<()> {
    if size > PACKET_DATA_SIZE {
        return Err(CliError::Rpc(format!(
            "{method}: transaction too large: {size} bytes (max: {PACKET_DATA_SIZE} bytes)"
        )));
    }
    Ok(())
}

/// What one simulation or send measured.
#[derive(Clone, Debug, Default)]
pub struct Measure {
    pub wire_bytes: usize,
    pub version: &'static str,
    pub units: Option<u64>,
    pub logs: Vec<String>,
}

/// The tool's cluster over the snapshot world. Nothing is verified about
/// signatures (the world was built without), every transaction is held to
/// the packet limit, and nothing advances the clock unless the test does.
pub struct SnapshotCluster<'w> {
    pub world: &'w mut MainnetWorld,
    pub simulated: Vec<Measure>,
    pub sent: Vec<Measure>,
}

impl<'w> SnapshotCluster<'w> {
    pub fn new(world: &'w mut MainnetWorld) -> Self {
        Self {
            world,
            simulated: Vec::new(),
            sent: Vec::new(),
        }
    }
}

fn version_of(tx: &VersionedTransaction) -> &'static str {
    if tx.message.address_table_lookups().is_some() {
        "v0"
    } else {
        "legacy"
    }
}

impl Cluster for SnapshotCluster<'_> {
    fn genesis_hash(&mut self) -> CliResult<String> {
        Ok(snapshot_genesis())
    }

    fn slot(&mut self) -> CliResult<u64> {
        Ok(self.world.slot())
    }

    fn get_accounts(&mut self, keys: &[Pubkey]) -> CliResult<Vec<Option<Account>>> {
        Ok(keys.iter().map(|k| self.world.account(k)).collect())
    }

    fn latest_blockhash(&mut self) -> CliResult<Hash> {
        self.world.svm.expire_blockhash();
        Ok(self.world.svm.latest_blockhash())
    }

    fn minimum_balance(&mut self, data_len: usize) -> CliResult<u64> {
        Ok(self.world.svm.minimum_balance_for_rent_exemption(data_len))
    }

    fn simulate(&mut self, tx: &VersionedTransaction, watch: &[Pubkey]) -> CliResult<Simulation> {
        let size = wire_bytes(tx).len();
        packet_limit("simulateTransaction", size)?;
        let result = self.world.svm.simulate_transaction(tx.clone());
        let slot = self.world.slot();
        let mut measure = Measure {
            wire_bytes: size,
            version: version_of(tx),
            ..Measure::default()
        };
        let sim = match result {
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
                Simulation {
                    error: None,
                    custom_error: None,
                    logs: info.meta.logs.clone(),
                    units_consumed: Some(info.meta.compute_units_consumed),
                    return_data: (!rd.data.is_empty()).then(|| (rd.program_id, rd.data.clone())),
                    post_accounts,
                    slot,
                }
            }
            Err(failed) => Simulation {
                error: Some(format!("{:?}", failed.err)),
                custom_error: custom(&failed.err),
                logs: failed.meta.logs.clone(),
                units_consumed: Some(failed.meta.compute_units_consumed),
                return_data: None,
                post_accounts: Vec::new(),
                slot,
            },
        };
        measure.units = sim.units_consumed;
        measure.logs = sim.logs.clone();
        self.simulated.push(measure);
        Ok(sim)
    }

    fn send_and_confirm(&mut self, tx: &VersionedTransaction) -> CliResult<Confirmation> {
        let size = wire_bytes(tx).len();
        packet_limit("sendTransaction", size)?;
        let result = self.world.svm.send_transaction(tx.clone());
        let slot = self.world.slot();
        match result {
            Ok(meta) => {
                self.sent.push(Measure {
                    wire_bytes: size,
                    version: version_of(tx),
                    units: Some(meta.compute_units_consumed),
                    logs: meta.logs.clone(),
                });
                Ok(Confirmation {
                    signature: meta.signature.to_string(),
                    slot,
                    units_consumed: Some(meta.compute_units_consumed),
                    fee_lamports: Some(meta.fee),
                    logs: meta.logs.clone(),
                    error: None,
                })
            }
            Err(failed) => Err(CliError::Send(format!(
                "rejected: {:?}\n{}",
                failed.err,
                failed.meta.logs.join("\n")
            ))),
        }
    }
}

/// What one command through the tool gave.
pub struct Ran {
    pub result: CliResult<Outcome>,
    pub out: String,
    pub simulated: Vec<Measure>,
    pub sent: Vec<Measure>,
}

/// Run one command through the tool's pipeline on the snapshot world,
/// "signed" by `config.signer`'s address only.
pub fn run(
    world: &mut MainnetWorld,
    config: &Config,
    send: bool,
    build: impl FnOnce(&mut Env<'_>) -> CliResult<Action>,
) -> Ran {
    let signer = config.signer.expect("a signer");
    let mut out = Vec::new();
    let mut cluster = SnapshotCluster::new(world);
    let result = {
        match Env::connect(config, &mut cluster, &mut out) {
            Ok(mut env) => match build(&mut env) {
                Ok(action) => pipeline::run(&mut env, action, send, address_only(&signer)),
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        }
    };
    Ran {
        result,
        out: String::from_utf8_lossy(&out).into_owned(),
        simulated: cluster.simulated,
        sent: cluster.sent,
    }
}
