//! LiteSVM world: the mainnet Phoenix binaries on the SDK's fixture exchange.
//!
//! Everything Phoenix-side is loaded from `tests/fixtures/phoenix-mainnet`
//! after its SHA-256 has been checked. The exchange state (markets, oracle
//! prices, maker liquidity, a fake USDC mint) comes from
//! `phoenix-rise-litesvm-test` at rise-public 930d600. Nothing here touches
//! the network.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use litesvm::types::{FailedTransactionMetadata, TransactionMetadata};
use phoenix_cpi::ix::IocOrder;
use phoenix_cpi::TraderHeader;
use phoenix_rise_litesvm_test::{
    default_sdk_localnet_fixture, parse_pubkey, SdkLocalnetContext, SdkLocalnetProgram,
    SdkLocalnetProgramPaths,
};
use solana_account::Account;
use solana_instruction::error::InstructionError;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use solana_transaction_error::TransactionError;

use crate::fixtures;

/// SPL Associated Token Account program.
pub const ASSOCIATED_TOKEN_PROGRAM_ID: Pubkey =
    solana_pubkey::pubkey!("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");
/// Compute Budget program.
pub const COMPUTE_BUDGET_PROGRAM_ID: Pubkey =
    solana_pubkey::pubkey!("ComputeBudget111111111111111111111111111111");

/// Seed of the fixture's funded payer (also the fake USDC mint authority).
pub const PAYER: &str = "payer";

/// Orderbook and spline collection of one fixture market (defined with the
/// shared builders, `tools/vigil-ix`).
pub use vigil_ix::MarketKeys;

/// BPF Loader Upgradeable, the loader mainnet programs are deployed with.
pub const BPF_LOADER_UPGRADEABLE_ID: Pubkey =
    solana_pubkey::pubkey!("BPFLoaderUpgradeab1e11111111111111111111111");

/// Length of the ProgramData metadata: u32 tag, u64 slot, `Option<Pubkey>`.
pub const PROGRAM_DATA_METADATA_LEN: usize = 45;

/// The ProgramData account of an upgradeable program: PDA `[program_id]` under the loader.
pub fn program_data_address(program_id: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[program_id.as_ref()], &BPF_LOADER_UPGRADEABLE_ID).0
}

/// Phoenix's global trader index and active trader buffer lists, header
/// first (defined with the shared builders, `tools/vigil-ix`).
pub use vigil_ix::TraderIndexKeys;

/// Overflow arena `index` (1-based) of Phoenix's global trader index.
pub fn global_trader_index_arena(index: u16) -> Pubkey {
    Pubkey::find_program_address(
        &[b"global_trader_index", &index.to_le_bytes()],
        &phoenix_cpi::PHOENIX_PROGRAM_ID,
    )
    .0
}

/// Overflow arena `index` (1-based) of Phoenix's active trader buffer.
pub fn active_trader_buffer_arena(index: u16) -> Pubkey {
    Pubkey::find_program_address(
        &[b"active_trader_buffer", &index.to_le_bytes()],
        &phoenix_cpi::PHOENIX_PROGRAM_ID,
    )
    .0
}

/// Offsets in a multi-arena header account (`MultiArenaHeaderView` then `SuperblockView`).
const SUPERBLOCK_NUM_ARENAS: usize = 52;
const SUPERBLOCK_NUM_ACTIVE_ARENAS: usize = 54;

/// The LiteSVM instance plus the addresses of the fixture exchange.
pub struct World {
    pub ctx: SdkLocalnetContext,
    pub usdc_mint: Pubkey,
    pub phusd_mint: Pubkey,
    pub perp_asset_map: Pubkey,
    pub withdraw_queue: Pubkey,
    pub phusd_global_vault: Pubkey,
    /// The GTI and ATB lists clients must pass; headers only unless
    /// [`World::add_empty_overflow_arenas`] registered more.
    pub trader_index: TraderIndexKeys,
}

/// Path of the Vigil SBF artifact, `target/deploy/vigil.so` unless `VIGIL_SO` overrides it.
pub fn vigil_so_path() -> PathBuf {
    match std::env::var_os("VIGIL_SO") {
        Some(path) => PathBuf::from(path),
        None => repo_root().join("target/deploy/vigil.so"),
    }
}

/// The repository root (the parent of this crate's directory).
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the tests crate lives one level below the repository root")
        .to_path_buf()
}

/// The files under `dir` that are compiled only under `cfg(test)`: the file
/// (`NAME.rs`, or the directory `NAME/`) of every out-of-line module declared
/// right after a `#[cfg(test)]` line (`#[cfg(test)]` then `mod NAME;`),
/// looked up where rustc looks for it (next to a `lib.rs`, `main.rs` or
/// `mod.rs`, else in the directory named after the declaring file).
pub fn cfg_test_only_paths(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let module_dir = match path.file_name().and_then(|n| n.to_str()) {
                Some("lib.rs" | "main.rs" | "mod.rs") => path.parent().map(Path::to_path_buf),
                _ => path.parent().zip(path.file_stem()).map(|(p, s)| p.join(s)),
            };
            let Some(module_dir) = module_dir else {
                continue;
            };
            let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
            while let Some(line) = lines.next() {
                if line != "#[cfg(test)]" {
                    continue;
                }
                let Some(next) = lines.clone().next() else {
                    break;
                };
                let declared = next
                    .trim_start_matches("pub(crate) ")
                    .trim_start_matches("pub ")
                    .strip_prefix("mod ")
                    .and_then(|rest| rest.strip_suffix(';'));
                if let Some(name) = declared {
                    out.push(module_dir.join(format!("{name}.rs")));
                    out.push(module_dir.join(name));
                }
            }
        }
    }
    out
}

fn newest_source_mtime(dir: &Path, excluded: &[PathBuf]) -> Option<(SystemTime, PathBuf)> {
    let mut newest: Option<(SystemTime, PathBuf)> = None;
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if excluded.iter().any(|e| path.starts_with(e)) {
            continue;
        }
        let candidate = if path.is_dir() {
            newest_source_mtime(&path, excluded)
        } else {
            entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|t| (t, path))
        };
        if let Some((time, file)) = candidate {
            if newest.as_ref().is_none_or(|(current, _)| time > *current) {
                newest = Some((time, file));
            }
        }
    }
    newest
}

/// The newest file under `roots` that is part of the build and newer than
/// `artifact_time`, if any. Files compiled only under `cfg(test)`
/// ([`cfg_test_only_paths`]) are ignored: the SBF artifact never contains them.
pub fn source_newer_than(artifact_time: SystemTime, roots: &[PathBuf]) -> Option<PathBuf> {
    roots.iter().find_map(|root| {
        let excluded = cfg_test_only_paths(root);
        newest_source_mtime(root, &excluded)
            .filter(|(time, _)| *time > artifact_time)
            .map(|(_, file)| file)
    })
}

/// The Vigil program artifact, refused if absent or older than its sources.
///
/// A stale `.so` would make the suite test a program that no longer matches
/// the tree, which is the one failure a green run cannot show.
pub fn vigil_program() -> SdkLocalnetProgram {
    let path = vigil_so_path();
    let so_time = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .unwrap_or_else(|error| {
            panic!(
                "Vigil SBF artifact not found at {} ({error}). Build it first: \
                 cargo build-sbf --manifest-path programs/vigil/Cargo.toml",
                path.display()
            )
        });
    let root = repo_root();
    let roots = [
        root.join("programs/vigil/src"),
        root.join("crates/phoenix-cpi/src"),
    ];
    if let Some(newer) = source_newer_than(so_time, &roots) {
        panic!(
            "{} is older than {}: rebuild with \
             cargo build-sbf --manifest-path programs/vigil/Cargo.toml",
            path.display(),
            newer.display()
        );
    }
    SdkLocalnetProgram::new(vigil::ID, path)
}

impl World {
    /// Phoenix only.
    pub fn phoenix_only() -> Self {
        Self::with_programs(Vec::new())
    }

    /// Phoenix plus the Vigil program built by `cargo build-sbf`.
    pub fn with_vigil() -> Self {
        Self::with_programs(vec![vigil_program()])
    }

    /// Phoenix plus Vigil, with the exchange set up at `unix_timestamp`
    /// (the fixture's own clock starts at 0, outside any calendar).
    ///
    /// The time is written before Phoenix's setup runs, because moving the
    /// Clock by years after the setup makes the fixture's next oracle
    /// update run out of compute (`tests/pool.rs`); small moves afterwards
    /// (hours, days) refresh fine.
    pub fn with_vigil_at(unix_timestamp: i64) -> Self {
        Self::with_programs_at(vec![vigil_program()], Some(unix_timestamp))
    }

    fn with_programs(extra: Vec<SdkLocalnetProgram>) -> Self {
        Self::with_programs_at(extra, None)
    }

    fn with_programs_at(extra: Vec<SdkLocalnetProgram>, start: Option<i64>) -> Self {
        for (var, reason) in [
            (
                "PHOENIX_MAINNET_BPF_PROGRAMS",
                "it makes the SDK harness download program binaries instead of using the pinned dumps",
            ),
            (
                "PHOENIX_ENV",
                "it can switch the SDK constants to the beta deployment",
            ),
        ] {
            assert!(
                std::env::var_os(var).is_none(),
                "unset {var} before running these tests: {reason}"
            );
        }

        let dir = fixtures::default_fixture_dir();
        if let Err(error) = fixtures::verify_fixture_dir(&dir) {
            panic!("{error}");
        }
        let paths = SdkLocalnetProgramPaths {
            phoenix_eternal: dir.join(fixtures::ETERNAL.file),
            ember: dir.join(fixtures::EMBER.file),
            hawkeye: Some(dir.join(fixtures::HAWKEYE.file)),
            flight: Some(dir.join(fixtures::FLIGHT.file)),
            flicker: Some(dir.join(fixtures::FLICKER.file)),
        };

        let fixture = default_sdk_localnet_fixture().expect("SDK fixture JSON should deserialize");
        let pk = |s: &str| parse_pubkey(s).expect("fixture pubkey should parse");

        // The fixture exchange must live at the addresses phoenix-cpi pins.
        assert_eq!(
            pk(&fixture.programs.phoenix_eternal),
            phoenix_cpi::PHOENIX_PROGRAM_ID
        );
        assert_eq!(pk(&fixture.programs.ember), phoenix_cpi::EMBER_PROGRAM_ID);
        assert_eq!(
            pk(&fixture.programs.spl_token),
            phoenix_cpi::SPL_TOKEN_PROGRAM_ID
        );
        assert_eq!(
            pk(&fixture.addresses.global_config),
            phoenix_cpi::PHOENIX_GLOBAL_CONFIG
        );
        assert_eq!(
            pk(&fixture.addresses.log_authority),
            phoenix_cpi::PHOENIX_LOG_AUTHORITY
        );
        assert_eq!(pk(&fixture.addresses.ember_state), phoenix_cpi::EMBER_STATE);
        assert_eq!(pk(&fixture.addresses.ember_vault), phoenix_cpi::EMBER_VAULT);
        assert_eq!(
            fixture.addresses.global_trader_index,
            vec![phoenix_cpi::GLOBAL_TRADER_INDEX_HEADER.to_string()]
        );
        assert_eq!(
            fixture.addresses.active_trader_buffer,
            vec![phoenix_cpi::ACTIVE_TRADER_BUFFER_HEADER.to_string()]
        );

        let perp_asset_map = pk(&fixture.addresses.perp_asset_map);
        let withdraw_queue = pk(&fixture.addresses.withdraw_queue);
        let phusd_global_vault = pk(&fixture.addresses.global_vault);

        let mut ctx = SdkLocalnetContext::new_with_programs(fixture, paths, extra);
        if let Some(unix_timestamp) = start {
            let mut clock: solana_clock::Clock = ctx.svm.get_sysvar();
            clock.unix_timestamp = unix_timestamp;
            ctx.svm.set_sysvar(&clock);
        }
        ctx.execute_setup();

        let usdc_mint = ctx.fake_usdc_mint();
        let phusd_mint = ctx.phoenix_collateral_mint();
        assert_eq!(
            phoenix_cpi::find_global_vault(&phusd_mint).0,
            phusd_global_vault,
            "the fixture's global vault should be the PDA of its collateral mint"
        );

        let mut world = Self {
            ctx,
            usdc_mint,
            phusd_mint,
            perp_asset_map,
            withdraw_queue,
            phusd_global_vault,
            trader_index: TraderIndexKeys::headers_only(),
        };
        // Leave the setup slot behind, as the SDK's own program tests do.
        world.warp_by(200);
        world
    }

    /// Phoenix plus Vigil, deployed the way mainnet deploys it: upgradeable
    /// loader, with `upgrade_authority` written into its ProgramData account.
    ///
    /// LiteSVM's `add_program` already creates the program account and its
    /// ProgramData under the upgradeable loader, but with no upgrade
    /// authority; this rewrites only the authority field of that metadata.
    pub fn with_vigil_upgrade_authority(upgrade_authority: Option<Pubkey>) -> Self {
        let mut world = Self::with_vigil();
        world.set_vigil_upgrade_authority(upgrade_authority);
        world
    }

    /// Rewrite the upgrade authority of the loaded Vigil program, as
    /// `solana program set-upgrade-authority` (or `--final` for `None`) would.
    pub fn set_vigil_upgrade_authority(&mut self, upgrade_authority: Option<Pubkey>) {
        let program = self
            .account(&vigil::ID)
            .expect("the Vigil program account should exist");
        assert_eq!(program.owner, BPF_LOADER_UPGRADEABLE_ID);
        assert!(program.executable);
        let program_data_key = program_data_address(&vigil::ID);
        assert_eq!(
            program.data.get(..4),
            Some(2u32.to_le_bytes().as_slice()),
            "the program account should be in the Program state"
        );
        assert_eq!(
            program.data.get(4..36),
            Some(program_data_key.as_ref()),
            "the program account should name its ProgramData PDA"
        );
        let mut program_data = self
            .account(&program_data_key)
            .expect("the Vigil ProgramData account should exist");
        assert_eq!(program_data.owner, BPF_LOADER_UPGRADEABLE_ID);
        assert_eq!(
            program_data.data.get(..4),
            Some(3u32.to_le_bytes().as_slice()),
            "the ProgramData account should be in the ProgramData state"
        );
        let metadata = &mut program_data.data[12..PROGRAM_DATA_METADATA_LEN];
        match upgrade_authority {
            Some(authority) => {
                metadata[0] = 1;
                metadata[1..].copy_from_slice(authority.as_ref());
            }
            None => metadata.fill(0),
        }
        self.set_account(program_data_key, program_data);
        assert_eq!(self.vigil_upgrade_authority(), upgrade_authority);
    }

    /// The upgrade authority recorded in Vigil's ProgramData, decoded by
    /// Anchor's own `ProgramData` deserializer (the bincode layout the loader writes).
    pub fn vigil_upgrade_authority(&self) -> Option<Pubkey> {
        use anchor_lang::AccountDeserialize;
        let program_data = self
            .account(&program_data_address(&vigil::ID))
            .expect("the Vigil ProgramData account should exist");
        anchor_lang::prelude::ProgramData::try_deserialize(&mut program_data.data.as_slice())
            .expect("Anchor should decode the ProgramData metadata")
            .upgrade_authority_address
    }

    /// Register `extra` empty overflow arenas after each of Phoenix's GTI and
    /// ATB headers, and make every client pass them from now on.
    ///
    /// Phoenix has no instruction in the SDK fixture that adds an arena, so
    /// this writes what such an instruction would leave: the header's
    /// superblock counts `1 + extra` registered arenas (active count unchanged),
    /// and each arena `i` is a Phoenix-owned PDA `[name, i as u16 LE]` holding
    /// only its 32-byte arena header (discriminant, index). The SDK's decoders
    /// must accept the result, which the function asserts; whether the Phoenix
    /// binary accepts it is what the caller's test finds out.
    pub fn add_empty_overflow_arenas(&mut self, extra: u16) {
        use phoenix_rise_accounts::discriminants::PhoenixAccount;
        let groups = [
            (
                phoenix_cpi::GLOBAL_TRADER_INDEX_HEADER,
                PhoenixAccount::GlobalTraderIndexArenaHeader,
                global_trader_index_arena as fn(u16) -> Pubkey,
            ),
            (
                phoenix_cpi::ACTIVE_TRADER_BUFFER_HEADER,
                PhoenixAccount::ActiveTraderBufferArenaHeader,
                active_trader_buffer_arena as fn(u16) -> Pubkey,
            ),
        ];
        let mut lists: Vec<Vec<Pubkey>> = Vec::new();
        for (header_key, arena_kind, arena_address) in groups {
            let mut header = self
                .account(&header_key)
                .unwrap_or_else(|| panic!("{header_key} should exist"));
            let read_u16 = |data: &[u8], offset: usize| {
                u16::from_le_bytes(data[offset..offset + 2].try_into().expect("2 bytes"))
            };
            let registered = read_u16(&header.data, SUPERBLOCK_NUM_ARENAS);
            let active = read_u16(&header.data, SUPERBLOCK_NUM_ACTIVE_ARENAS);
            assert_eq!(
                (registered, active),
                (1, 1),
                "{header_key}: the fixture should start with the header arena only"
            );
            let total = registered + extra;
            header.data[SUPERBLOCK_NUM_ARENAS..SUPERBLOCK_NUM_ARENAS + 2]
                .copy_from_slice(&total.to_le_bytes());
            self.set_account(header_key, header);

            let mut list = vec![header_key];
            for index in 1..total {
                let mut data = vec![0u8; 32];
                data[..8].copy_from_slice(&arena_kind.discriminant());
                data[8..10].copy_from_slice(&index.to_le_bytes());
                let address = arena_address(index);
                let lamports = self.ctx.svm.minimum_balance_for_rent_exemption(data.len());
                self.set_account(
                    address,
                    Account {
                        lamports,
                        data,
                        owner: phoenix_cpi::PHOENIX_PROGRAM_ID,
                        executable: false,
                        rent_epoch: 0,
                    },
                );
                list.push(address);
            }
            lists.push(list);
        }
        let active_trader_buffer = lists.pop().expect("two groups");
        let global_trader_index = lists.pop().expect("two groups");
        self.trader_index = TraderIndexKeys {
            global_trader_index,
            active_trader_buffer,
        };

        // The SDK's own decoders accept the forged layout, and refuse it
        // without the arenas (positive and negative control of the forgery).
        let data_of = |keys: &[Pubkey]| -> Vec<Vec<u8>> {
            keys.iter().map(|key| self.account_data(key)).collect()
        };
        let gti = data_of(&self.trader_index.global_trader_index);
        let atb = data_of(&self.trader_index.active_trader_buffer);
        use phoenix_rise_accounts::active_trader_buffer::ActiveTraderBuffer;
        use phoenix_rise_accounts::global_trader_index::GlobalTraderIndex;
        GlobalTraderIndex::try_from_account_buffers(gti.iter().map(Vec::as_slice))
            .expect("SDK should decode the GTI with its overflow arenas");
        ActiveTraderBuffer::try_from_account_buffers(atb.iter().map(Vec::as_slice))
            .expect("SDK should decode the ATB with its overflow arenas");
        assert!(
            GlobalTraderIndex::try_from_account_buffers(gti.iter().take(1).map(Vec::as_slice))
                .is_err(),
            "SDK should refuse the GTI header alone once arenas are registered"
        );
        assert!(
            ActiveTraderBuffer::try_from_account_buffers(atb.iter().take(1).map(Vec::as_slice))
                .is_err(),
            "SDK should refuse the ATB header alone once arenas are registered"
        );
    }

    /// The cluster-dependent addresses the shared builders (`vigil_ix`) take.
    pub fn network(&self) -> vigil_ix::Network {
        vigil_ix::Network {
            usdc_mint: self.usdc_mint,
            phusd_mint: self.phusd_mint,
            phusd_global_vault: self.phusd_global_vault,
            perp_asset_map: self.perp_asset_map,
            withdraw_queue: self.withdraw_queue,
            trader_index: self.trader_index.clone(),
        }
    }

    /// Current slot of the Clock sysvar.
    pub fn slot(&self) -> u64 {
        self.ctx.svm.get_sysvar::<solana_clock::Clock>().slot
    }

    /// Advance the clock, then refresh oracle and spline prices so that
    /// Phoenix does not see stale marks.
    pub fn warp_by(&mut self, slots: u64) {
        let target = self.slot() + slots;
        self.ctx.svm.warp_to_slot(target);
        self.refresh_prices();
    }

    /// Replay the fixture's oracle and spline updates at the current slot.
    pub fn refresh_prices(&mut self) {
        self.ctx.send_fixture_transaction("oracleSetPrices");
        self.ctx.send_fixture_transaction("splineUpdatePrices");
    }

    /// Add a deterministic funded signer and return its pubkey.
    pub fn add_signer(&mut self, seed: &str, lamports: u64) -> Pubkey {
        self.ctx.add_signer(seed, lamports)
    }

    /// Send one transaction. Every signer must be a fixture signer or one
    /// added with [`World::add_signer`]; program-derived signers therefore
    /// cannot be faked at the top level.
    // The error type is LiteSVM's own; boxing it here would only move the
    // allocation into every call site of a test helper.
    #[allow(clippy::result_large_err)]
    ///
    /// `rebalance_hedge` needs more than the default 200,000 compute units
    /// (a deposit, an order and up to three Hawkeye views), and so may
    /// `sweep`, `liquidate` and `restore_delegate`: as any client
    /// must, a transaction that carries one and no compute-budget
    /// instruction gets `SetComputeUnitLimit(1,400,000)` appended **after**
    /// the others, so instruction indices (and error indices) do not move.
    pub fn send(
        &mut self,
        mut instructions: Vec<Instruction>,
        fee_payer_seed: &str,
    ) -> Result<TransactionMetadata, FailedTransactionMetadata> {
        use anchor_lang::Discriminator;
        let rebalance = instructions.iter().any(|ix| {
            ix.program_id == vigil::ID
                && [
                    vigil::instruction::RebalanceHedge::DISCRIMINATOR,
                    vigil::instruction::Sweep::DISCRIMINATOR,
                    vigil::instruction::Liquidate::DISCRIMINATOR,
                    vigil::instruction::RestoreDelegate::DISCRIMINATOR,
                ]
                .iter()
                .any(|d| ix.data.starts_with(d))
        });
        let budgeted = instructions
            .iter()
            .any(|ix| ix.program_id == COMPUTE_BUDGET_PROGRAM_ID);
        if rebalance && !budgeted {
            instructions.push(compute_unit_limit(1_400_000));
        }
        self.ctx
            .try_send_instructions_with_metadata(instructions, fee_payer_seed)
    }

    /// Send and require success, printing the logs on failure.
    pub fn send_ok(
        &mut self,
        label: &str,
        instructions: Vec<Instruction>,
        fee_payer_seed: &str,
    ) -> TransactionMetadata {
        match self.send(instructions, fee_payer_seed) {
            Ok(meta) => meta,
            Err(failed) => panic!(
                "{label} should succeed but failed with {:?}\n{}",
                failed.err,
                failed.meta.logs.join("\n")
            ),
        }
    }

    /// Send and require failure; returns the failure for inspection.
    pub fn send_err(
        &mut self,
        label: &str,
        instructions: Vec<Instruction>,
        fee_payer_seed: &str,
    ) -> FailedTransactionMetadata {
        match self.send(instructions, fee_payer_seed) {
            Ok(meta) => panic!(
                "{label} should fail but succeeded\n{}",
                meta.logs.join("\n")
            ),
            Err(failed) => failed,
        }
    }

    pub fn account(&self, address: &Pubkey) -> Option<Account> {
        self.ctx.svm.get_account(address)
    }

    pub fn account_data(&self, address: &Pubkey) -> Vec<u8> {
        self.account(address)
            .unwrap_or_else(|| panic!("account {address} does not exist"))
            .data
    }

    /// Overwrite an account. Used only to build negative cases that no
    /// instruction can produce (see the call sites).
    pub fn set_account(&mut self, address: Pubkey, account: Account) {
        self.ctx
            .svm
            .set_account(address, account)
            .unwrap_or_else(|error| panic!("set_account {address}: {error:?}"));
    }

    /// Amount held by an SPL token account; 0 when the account does not exist.
    pub fn token_amount(&self, token_account: &Pubkey) -> u64 {
        match self.account(token_account) {
            Some(account) if account.data.len() >= 72 => {
                u64::from_le_bytes(account.data[64..72].try_into().expect("8 bytes"))
            }
            _ => 0,
        }
    }

    /// Owner field of an SPL token account.
    pub fn token_owner(&self, token_account: &Pubkey) -> Pubkey {
        let data = self.account_data(token_account);
        Pubkey::new_from_array(data[32..64].try_into().expect("32 bytes"))
    }

    /// Decode a trader header with phoenix-cpi and cross-check every field
    /// against the SDK's decoder on the same live bytes.
    pub fn trader(&self, trader_account: &Pubkey) -> TraderHeader {
        let account = self
            .account(trader_account)
            .unwrap_or_else(|| panic!("trader account {trader_account} does not exist"));
        assert_eq!(
            account.owner,
            phoenix_cpi::PHOENIX_PROGRAM_ID,
            "trader account {trader_account} should be owned by Phoenix"
        );
        let mine = phoenix_cpi::decode_trader_header(&account.data)
            .unwrap_or_else(|error| panic!("decode trader {trader_account}: {error:?}"));
        let sdk =
            phoenix_rise_accounts::trader::TraderHeader::try_read_from_account_bytes(&account.data)
                .unwrap_or_else(|error| panic!("SDK decode of trader {trader_account}: {error:?}"));
        assert_eq!(mine.key.to_bytes(), *sdk.key());
        assert_eq!(mine.authority.to_bytes(), *sdk.authority());
        assert_eq!(
            i128::from(mine.quote_lot_collateral),
            sdk.state().quote_lot_collateral.as_i128()
        );
        assert_eq!(mine.capability_flags, sdk.flags());
        assert_eq!(mine.max_positions, sdk.max_positions());
        assert_eq!(mine.preference_bits, sdk.trader_preference_bits());
        assert_eq!(
            mine.position_authority.to_bytes(),
            *sdk.position_authority()
        );
        assert_eq!(mine.pda_index, sdk.trader_pda_index());
        assert_eq!(mine.subaccount_index, sdk.trader_subaccount_index());
        assert_eq!(mine.last_deposit_slot, sdk.last_deposit_slot());
        mine
    }

    /// Non-flat perp positions of a trader account as `(asset id, base lots)`,
    /// read with the SDK decoder.
    pub fn open_positions(&self, trader_account: &Pubkey) -> Vec<(u64, i128)> {
        let data = self.account_data(trader_account);
        let trader = phoenix_rise_accounts::trader::Trader::try_from_account_bytes(&data)
            .unwrap_or_else(|error| panic!("SDK decode of trader {trader_account}: {error:?}"));
        trader
            .positions()
            .filter_map(|(asset, position)| {
                let base = position.base_lot_position().as_i128();
                (base != 0).then_some((asset, base))
            })
            .collect()
    }

    pub fn market(&self, symbol: &str) -> MarketKeys {
        let market = self.ctx.market(symbol);
        MarketKeys {
            orderbook: parse_pubkey(&market.orderbook).expect("orderbook pubkey"),
            spline_collection: parse_pubkey(&market.spline).expect("spline pubkey"),
        }
    }

    /// Convert a USD price to ticks of a fixture market.
    pub fn price_ticks(&self, symbol: &str, price_usd: f64) -> u64 {
        self.ctx.market(symbol).price_usd_to_ticks(price_usd, 6)
    }

    /// A market order sent straight to Phoenix (no Vigil in the path).
    pub fn direct_market_order(
        &self,
        signer: &Pubkey,
        trader_account: &Pubkey,
        symbol: &str,
        order: &IocOrder,
    ) -> Instruction {
        let market = self.market(symbol);
        phoenix_cpi::ix::place_market_order(
            signer,
            trader_account,
            &self.perp_asset_map,
            self.trader_index.index(),
            &market.orderbook,
            &market.spline_collection,
            order,
        )
    }

    /// Mint fake USDC (fixture mint authority = payer) to a token account.
    pub fn mint_usdc(&mut self, token_account: Pubkey, amount: u64) {
        self.ctx
            .mint_fake_usdc_to_token_account(token_account, amount);
    }
}

/// The associated token account of `owner` for `mint` (legacy SPL Token).
pub fn associated_token_address(owner: &Pubkey, mint: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(
        &[
            owner.as_ref(),
            phoenix_cpi::SPL_TOKEN_PROGRAM_ID.as_ref(),
            mint.as_ref(),
        ],
        &ASSOCIATED_TOKEN_PROGRAM_ID,
    )
    .0
}

/// `CreateIdempotent` of the Associated Token Account program.
pub fn create_ata_idempotent(payer: &Pubkey, owner: &Pubkey, mint: &Pubkey) -> Instruction {
    Instruction {
        program_id: ASSOCIATED_TOKEN_PROGRAM_ID,
        accounts: vec![
            AccountMeta::new(*payer, true),
            AccountMeta::new(associated_token_address(owner, mint), false),
            AccountMeta::new_readonly(*owner, false),
            AccountMeta::new_readonly(*mint, false),
            AccountMeta::new_readonly(phoenix_cpi::SYSTEM_PROGRAM_ID, false),
            AccountMeta::new_readonly(phoenix_cpi::SPL_TOKEN_PROGRAM_ID, false),
        ],
        data: vec![1],
    }
}

/// `SetComputeUnitLimit`.
pub fn compute_unit_limit(units: u32) -> Instruction {
    let mut data = vec![2u8];
    data.extend_from_slice(&units.to_le_bytes());
    Instruction {
        program_id: COMPUTE_BUDGET_PROGRAM_ID,
        accounts: Vec::new(),
        data,
    }
}

/// `(instruction index, error)` of a failed transaction, if it failed inside an instruction.
pub fn instruction_error(failed: &FailedTransactionMetadata) -> Option<(u8, InstructionError)> {
    match &failed.err {
        TransactionError::InstructionError(index, error) => Some((*index, error.clone())),
        _ => None,
    }
}

/// Require that the transaction failed in instruction `index` with `Custom(code)`.
pub fn assert_custom_error(label: &str, failed: &FailedTransactionMetadata, index: u8, code: u32) {
    assert_eq!(
        instruction_error(failed),
        Some((index, InstructionError::Custom(code))),
        "{label}: expected Custom({code}) in instruction {index}, got {:?}\n{}",
        failed.err,
        failed.meta.logs.join("\n")
    );
}

/// Require that the transaction failed in instruction `index` with exactly `expected`.
pub fn assert_instruction_error(
    label: &str,
    failed: &FailedTransactionMetadata,
    index: u8,
    expected: InstructionError,
) {
    assert_eq!(
        instruction_error(failed),
        Some((index, expected)),
        "{label}: unexpected error {:?}\n{}",
        failed.err,
        failed.meta.logs.join("\n")
    );
}

/// Compute units consumed by the outermost invocation of `program_id`,
/// parsed from the runtime's own `consumed N of M compute units` log line.
pub fn program_compute_units(logs: &[String], program_id: &Pubkey) -> u64 {
    let prefix = format!("Program {program_id} consumed ");
    logs.iter()
        .rev()
        .find_map(|line| {
            let rest = line.strip_prefix(&prefix)?;
            rest.split(' ').next()?.parse::<u64>().ok()
        })
        .unwrap_or_else(|| {
            panic!(
                "no compute-unit line for program {program_id} in logs:\n{}",
                logs.join("\n")
            )
        })
}

/// True when a log line mentions `needle`.
pub fn logs_contain(logs: &[String], needle: &str) -> bool {
    logs.iter().any(|line| line.contains(needle))
}

/// How to build the test-only CPI forwarder (`tests/cpi-forwarder`).
pub const CPI_FORWARDER_BUILD: &str =
    "scripts/build-programs.sh (or: cargo build-sbf --manifest-path tests/cpi-forwarder/Cargo.toml)";

/// `target/deploy/vigil_cpi_forwarder.so`, the artifact `tests/unwind.rs` loads.
pub fn cpi_forwarder_path() -> PathBuf {
    repo_root().join("target/deploy/vigil_cpi_forwarder.so")
}

/// `Ok` when the forwarder at `path` exists and is newer than its sources;
/// otherwise the reason and the command that fixes it.
pub fn check_cpi_forwarder(path: &Path) -> Result<(), String> {
    let built = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .map_err(|error| {
            format!(
                "CPI forwarder not found at {} ({error}). Build it: {CPI_FORWARDER_BUILD}",
                path.display()
            )
        })?;
    match source_newer_than(built, &[repo_root().join("tests/cpi-forwarder/src")]) {
        Some(newer) => Err(format!(
            "{} is older than {}. Rebuild it: {CPI_FORWARDER_BUILD}",
            path.display(),
            newer.display()
        )),
        None => Ok(()),
    }
}
