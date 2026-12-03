//! Vigil's address lookup table through the tool, on LiteSVM.
//!
//! - The addresses the tests put in the table are the TypeScript tool's
//!   (`scripts/g0-mainnet`, `vigilLookupTableEntries`): the list is computed
//!   by both and compared, address by address, so the two cannot drift
//!   apart silently.
//! - A keeper's `rebalance_hedge` (1,243 bytes or more as legacy) is refused
//!   before simulating for every unusable table, each with its positive
//!   control, and goes as v0 through a good one; a dry run of it never
//!   resolves the signer.
//! - LiteSVM resolves the table itself, and refuses, as the runtime does, a
//!   table whose addresses were added in the current slot: the tool's rule
//!   is the runtime's.

mod support;

use std::collections::BTreeMap;
use std::process::Command;

use solana_keypair::Keypair;
use solana_message::{v0, AddressLookupTableAccount, VersionedMessage};
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use solana_signer::Signer;
use solana_transaction::versioned::VersionedTransaction;
use support::{
    config_for, funded_key, install_lookup_table, install_vigil_table, lookup_table_bytes, run,
    temp_dir, usdc_for, vigil_table_addresses, LiteSvmCluster, PanicSigner, TablePosition,
};
use vigil_cli::cluster::Cluster;
use vigil_cli::commands::keeper;
use vigil_cli::config::{repo_root, Config};
use vigil_cli::error::CliError;
use vigil_cli::pipeline::{self, Env};
use vigil_cli::signer::SignerSource;
use vigil_cli::transaction::{ADDRESS_LOOKUP_TABLE_PROGRAM_ID, LOOKUP_TABLE_ACTIVE};
use vigil_tests::desk::{Desk, SEEDS};
use vigil_tests::mints::MintFixture;

const USDC: u64 = 1_000_000;

/// The TypeScript tool's list for one owner and one position, computed by
/// its own functions under node (`scripts/g0-mainnet`, node 26 strips the
/// types itself).
fn typescript_list(args: &[String]) -> Vec<String> {
    let src = repo_root().join("scripts/g0-mainnet/src");
    let script = format!(
        r#"
import {{ mainnetNetwork, deriveOwnerKeys, deriveAssetAddress, deriveEscrowAddress, deriveAssociatedTokenAddress }} from "{src}/unwind/keys.ts";
import {{ vigilLookupTableEntries }} from "{src}/unwind/lut.ts";
import {{ SPL_TOKEN_PROGRAM_ID }} from "{src}/constants.ts";
const [program, usdc, owner, mint, tokenProgram, orderbook, splineCollection] = process.argv.slice(1);
const network = mainnetNetwork(program, usdc);
const keys = await deriveOwnerKeys(network, owner);
const position = {{
  label: "p",
  asset: await deriveAssetAddress(program, keys.pool, mint),
  mint,
  tokenProgram,
  escrow: await deriveEscrowAddress(program, keys.marginAccount, mint),
  ownerAccount: await deriveAssociatedTokenAddress(owner, mint, tokenProgram),
  orderbook,
  splineCollection,
}};
const ownerUsdc = await deriveAssociatedTokenAddress(owner, usdc, SPL_TOKEN_PROGRAM_ID);
console.log(JSON.stringify(vigilLookupTableEntries({{ network, keys, positions: [position], ownerUsdc }}).map((e) => e.address)));
"#,
        src = src.display()
    );
    let output = Command::new("node")
        .args(["--input-type=module", "-e", &script])
        .args(args)
        .output()
        .unwrap_or_else(|e| {
            panic!("node is required for this cross-check (node >= 26, `pnpm install` done): {e}")
        });
    assert!(
        output.status.success(),
        "the TypeScript tool's list could not be computed (node >= 26 and `pnpm install` are required):\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("a JSON list of addresses")
}

#[test]
fn the_tables_addresses_are_the_typescript_tools_address_for_address() {
    let net = vigil_ix::Network::mainnet();
    let tslax: Pubkey = "XsDoVfqeBukxuZHWhdvWHBhgEHjGNst4MLodqsJHzoB"
        .parse()
        .expect("mint");
    // Two owners (one of `pda-vectors.json`, one random), a perp link of
    // arbitrary addresses: the derivations and the order are what is compared.
    for owner in [
        "8qbHbw2BbbTHBW1sbeqakYXVKRQM8Ne7pLK7m6CVfeR"
            .parse::<Pubkey>()
            .expect("owner"),
        Pubkey::new_unique(),
    ] {
        let (orderbook, spline) = (Pubkey::new_unique(), Pubkey::new_unique());
        let position = TablePosition::derive(
            &net,
            &owner,
            &tslax,
            &vigil_ix::TOKEN_2022_PROGRAM_ID,
            &orderbook,
            &spline,
        );
        let owner_usdc = vigil_ix::associated_token_address(&owner, &net.usdc_mint);
        let ours: Vec<String> = vigil_table_addresses(&net, &owner, &[position], &owner_usdc)
            .iter()
            .map(Pubkey::to_string)
            .collect();
        let theirs = typescript_list(&[
            vigil::ID.to_string(),
            net.usdc_mint.to_string(),
            owner.to_string(),
            tslax.to_string(),
            vigil_ix::TOKEN_2022_PROGRAM_ID.to_string(),
            orderbook.to_string(),
            spline.to_string(),
        ]);
        assert_eq!(
            ours.len(),
            37,
            "RUNBOOK-UNWIND.md: 37 addresses for one position"
        );
        assert_eq!(ours, theirs, "owner {owner}");
    }
}

/// A keeper's rebalance of the desk owner's TSLAx hedge (a 10% floor): the
/// transaction the tests measure the refusals on.
struct Bench {
    d: Desk,
    tsla: MintFixture,
    keeper: Keypair,
    owner: Pubkey,
    config: Config,
}

fn bench() -> Bench {
    let mut d = Desk::new(100_000 * USDC);
    let tsla = d.list_tslax();
    d.deposit(&tsla, 100 * 100_000_000);
    d.ok("floor 10%", d.floor_ix(&tsla.address, 1_000), SEEDS.user);
    let keeper = funded_key(&mut d.world, 10_000_000_000);
    usdc_for(&mut d.world, &keeper, 0);
    let owner = d.user;
    let config = config_for(
        &d.world,
        &keeper.pubkey(),
        10_000 * USDC,
        &temp_dir("lookup-table"),
    );
    Bench {
        d,
        tsla,
        keeper,
        owner,
        config,
    }
}

impl Bench {
    /// A dry run of the rebalance with `table` configured; `(result, output)`.
    fn dry(&mut self, table: Option<Pubkey>) -> (Result<bool, CliError>, String) {
        let mut config = self.config.clone();
        config.lookup_table = table;
        let (owner, mint) = (self.owner, self.tsla.address.to_string());
        let (result, out) = run(
            &mut self.d.world,
            &self.d.prices,
            &config,
            &self.keeper,
            false,
            |env| keeper::rebalance_hedge(env, &owner, &mint),
        );
        (result.map(|o| o.sent), out)
    }

    fn addresses(&self) -> Vec<Pubkey> {
        let net = self.d.world.network();
        let position = TablePosition::listed(&self.d.world, &self.owner, &self.tsla.address);
        let owner_usdc = vigil_ix::associated_token_address(&self.owner, &net.usdc_mint);
        vigil_table_addresses(&net, &self.owner, &[position], &owner_usdc)
    }

    /// A table at a new address with these fields.
    fn table(
        &mut self,
        owner: &Pubkey,
        deactivation: u64,
        extended: u64,
        start_index: u8,
        addresses: &[Pubkey],
    ) -> Pubkey {
        let key = Pubkey::new_unique();
        let data = lookup_table_bytes(
            Some(&self.owner),
            deactivation,
            extended,
            start_index,
            addresses,
        );
        install_lookup_table(&mut self.d.world, &key, data, owner);
        key
    }
}

fn refusal(result: Result<bool, CliError>, out: &str) -> String {
    match result {
        Err(e @ CliError::TooLarge { .. }) => {
            assert!(
                !out.contains("simulation (unsigned"),
                "refused before simulating:\n{out}"
            );
            e.to_string()
        }
        other => panic!("expected the size refusal, got {other:?}\n{out}"),
    }
}

#[test]
fn every_unusable_table_is_refused_before_simulating_and_a_good_one_carries_the_hedge() {
    let mut b = bench();
    let addresses = b.addresses();
    let slot = b.d.world.slot();
    assert!(slot > 1);

    // No table configured.
    let (r, out) = b.dry(None);
    let text = refusal(r, &out);
    assert!(
        text.contains("above Solana's limit of 1232 bytes") && text.contains("accounts)"),
        "{text}"
    );
    assert!(text.contains("no lookup table is configured"), "{text}");

    // No account at the configured address.
    let (r, out) = b.dry(Some(Pubkey::new_unique()));
    assert!(refusal(r, &out).contains("no account exists there"));

    // The right bytes, owned by another program.
    let foreign = b.table(&vigil::ID, LOOKUP_TABLE_ACTIVE, slot - 1, 0, &addresses);
    let (r, out) = b.dry(Some(foreign));
    assert!(refusal(r, &out).contains("not a lookup table"));

    // Deactivated (even while the runtime would still resolve it).
    let deactivated = b.table(
        &ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
        slot - 1,
        slot - 1,
        0,
        &addresses,
    );
    let (r, out) = b.dry(Some(deactivated));
    assert!(refusal(r, &out).contains("was deactivated in slot"));

    // Extended in the current slot.
    let fresh = b.table(
        &ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
        LOOKUP_TABLE_ACTIVE,
        slot,
        0,
        &addresses,
    );
    let (r, out) = b.dry(Some(fresh));
    let text = refusal(r, &out);
    assert!(text.contains(&format!("extended in slot {slot}")), "{text}");

    // A table that lacks accounts of the transaction: it holds only the
    // margin account, which saves 31 bytes and costs the lookup's 35.
    let partial = b.table(
        &ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
        LOOKUP_TABLE_ACTIVE,
        slot - 1,
        0,
        &addresses[1..2],
    );
    let (r, out) = b.dry(Some(partial));
    let text = refusal(r, &out);
    assert!(
        text.contains("even as v0") && text.contains("the table lacks"),
        "{text}"
    );
    assert!(text.contains("1 through the table"), "{text}");
    assert!(
        text.contains(&addresses[0].to_string()),
        "names the pool: {text}"
    );
    // Positive control of the same rule: a table lacking the first 12 still
    // brings it under the limit.
    let most = b.table(
        &ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
        LOOKUP_TABLE_ACTIVE,
        slot - 1,
        0,
        &addresses[12..],
    );
    let (r, out) = b.dry(Some(most));
    assert!(!r.unwrap_or_else(|e| panic!("{e}\n{out}")));

    // Positive controls: the same table one slot later, and the full table.
    b.d.world.warp_by(1);
    let (r, out) = b.dry(Some(fresh));
    assert!(!r.unwrap_or_else(|e| panic!("{e}\n{out}")));
    assert!(out.contains("v0 with lookup table"), "{out}");
    let (good, _) = install_vigil_table(&mut b.d.world, &b.owner, &[b.tsla.address]);
    let (r, out) = b.dry(Some(good));
    assert!(!r.unwrap_or_else(|e| panic!("{e}\n{out}")));
    // The keeper (fee payer and fee recipient's owner), its USDC account,
    // Vigil and the compute budget stay static.
    assert!(
        out.contains("(34 accounts: 4 static, 30 through the table"),
        "{out}"
    );

    // A dry run through the table never resolves the signer; sent, the
    // receipt records the table.
    let mut config = b.config.clone();
    config.lookup_table = Some(good);
    let (owner, mint) = (b.owner, b.tsla.address.to_string());
    let mut out = Vec::new();
    {
        let mut cluster = LiteSvmCluster::new(&mut b.d.world, b.d.prices.clone());
        let mut env = Env::connect(&config, &mut cluster, &mut out).expect("connect");
        let action = keeper::rebalance_hedge(&mut env, &owner, &mint).expect("builds");
        let panicking = SignerSource::Provided(Box::new(PanicSigner(b.keeper.pubkey())));
        let outcome = pipeline::run(&mut env, action, false, panicking).expect("dry run");
        assert!(!outcome.sent);
        assert_eq!(cluster.sent, 0);
    }
    let (r, out) = run(
        &mut b.d.world,
        &b.d.prices,
        &config,
        &b.keeper,
        true,
        |env| keeper::rebalance_hedge(env, &owner, &mint),
    );
    let outcome = r.unwrap_or_else(|e| panic!("{e}\n{out}"));
    let receipt = outcome.receipt.expect("receipt");
    let t = &receipt["transaction"];
    assert_eq!(t["version"], "v0");
    assert_eq!(t["lookupTable"]["address"], good.to_string());
    assert!(t["wireBytes"].as_u64().expect("size") <= 1_232);
    assert!(
        t["lookupTable"]["legacyWireBytes"]
            .as_u64()
            .expect("legacy")
            > 1_232
    );
    assert_eq!(
        b.d.short_lots(b.d.entry_index("SOL")),
        1_000,
        "the hedge is on"
    );
}

#[test]
fn litesvm_resolves_the_table_and_refuses_addresses_added_in_the_current_slot() {
    let mut b = bench();
    let addresses = b.addresses();
    let slot = b.d.world.slot();
    let ix = b.d.rebalance_ix(&b.tsla.address);
    let payer = b.d.keeper;
    let build = |table: Pubkey, blockhash: solana_hash::Hash| -> VersionedTransaction {
        let mut all = vec![vigil_ix::compute_unit_limit(750_000)];
        all.push(ix.clone());
        let message = v0::Message::try_compile(
            &payer,
            &all,
            &[AddressLookupTableAccount {
                key: table,
                addresses: addresses.clone(),
            }],
            blockhash,
        )
        .expect("compiles");
        VersionedTransaction {
            signatures: vec![Signature::default()],
            message: VersionedMessage::V0(message),
        }
    };
    // Extended in this very slot (start index 0: every address is new):
    // the runtime cannot load them.
    let fresh = b.table(
        &ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
        LOOKUP_TABLE_ACTIVE,
        slot,
        0,
        &addresses,
    );
    let tx = build(fresh, b.d.world.ctx.svm.latest_blockhash());
    let mut cluster = LiteSvmCluster::new(&mut b.d.world, BTreeMap::new());
    let sim = cluster.simulate(&tx, &[]).expect("answered");
    let error = sim.error.expect("refused by the runtime");
    assert!(
        error.contains("InvalidLookupIndex") || error.contains("AddressLookupTable"),
        "{error}"
    );
    // One slot later the same transaction loads its accounts and runs.
    drop(cluster);
    b.d.world.warp_by(1);
    let tx = build(fresh, b.d.world.ctx.svm.latest_blockhash());
    let mut cluster = LiteSvmCluster::new(&mut b.d.world, BTreeMap::new());
    let sim = cluster.simulate(&tx, &[]).expect("answered");
    assert!(
        sim.error.is_none(),
        "{:?}\n{}",
        sim.error,
        sim.logs.join("\n")
    );
    assert!(
        sim.logs.iter().any(|l| l.contains("RebalanceHedge")),
        "the program ran"
    );
}
