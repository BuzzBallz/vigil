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
use phoenix_cpi::ix::{IocOrder, TraderIndex};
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

/// Orderbook and spline collection of one fixture market.
#[derive(Clone, Copy, Debug)]
pub struct MarketKeys {
    pub orderbook: Pubkey,
    pub spline_collection: Pubkey,
}

/// The LiteSVM instance plus the addresses of the fixture exchange.
pub struct World {
    pub ctx: SdkLocalnetContext,
    pub usdc_mint: Pubkey,
    pub phusd_mint: Pubkey,
    pub perp_asset_map: Pubkey,
    pub withdraw_queue: Pubkey,
    pub phusd_global_vault: Pubkey,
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

fn newest_source_mtime(dir: &Path) -> Option<SystemTime> {
    let mut newest = None;
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let candidate = if path.is_dir() {
            newest_source_mtime(&path)
        } else {
            entry.metadata().ok().and_then(|m| m.modified().ok())
        };
        if let Some(time) = candidate {
            if newest.is_none_or(|current| time > current) {
                newest = Some(time);
            }
        }
    }
    newest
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
    for sources in ["programs/vigil/src", "crates/phoenix-cpi/src"] {
        if let Some(src_time) = newest_source_mtime(&root.join(sources)) {
            assert!(
                so_time >= src_time,
                "{} is older than {sources}: rebuild with \
                 cargo build-sbf --manifest-path programs/vigil/Cargo.toml",
                path.display()
            );
        }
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

    fn with_programs(extra: Vec<SdkLocalnetProgram>) -> Self {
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
        };
        // Leave the setup slot behind, as the SDK's own program tests do.
        world.warp_by(200);
        world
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
    pub fn send(
        &mut self,
        instructions: Vec<Instruction>,
        fee_payer_seed: &str,
    ) -> Result<TransactionMetadata, FailedTransactionMetadata> {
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
            TraderIndex::HEADERS_ONLY,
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
