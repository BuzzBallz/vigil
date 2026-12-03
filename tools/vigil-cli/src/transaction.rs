//! Building the transaction a command sends, legacy or v0.
//!
//! Rule [D]: the legacy transaction is built first; if its wire size is at
//! most Solana's packet limit (1,232 bytes) it is the one simulated and sent,
//! unchanged. Only a larger one needs an address lookup table: the table at
//! `VIGIL_LOOKUP_TABLE` is read from the cluster, checked (owner, active, not
//! extended in the current slot), and a v0 message is compiled with it; its
//! wire size is checked again. Every refusal happens here, before anything is
//! simulated, and says the size, the limit, the account count and what to do.
//!
//! The table itself is created by the TypeScript tool (`scripts/g0-mainnet`,
//! `pnpm run lut`), never by this one.

use solana_hash::Hash;
use solana_instruction::Instruction;
use solana_message::{v0, AddressLookupTableAccount, Message, VersionedMessage};
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use solana_transaction::versioned::VersionedTransaction;

use crate::cluster::Cluster;
use crate::error::{CliError, CliResult};

/// Solana's packet limit: the most wire bytes a transaction may have
/// (`PACKET_DATA_SIZE`).
pub const PACKET_DATA_SIZE: usize = 1_232;

/// The address lookup table program: the owner of every table.
pub const ADDRESS_LOOKUP_TABLE_PROGRAM_ID: Pubkey =
    solana_pubkey::pubkey!("AddressLookupTab1e1111111111111111111111111");

/// Bytes of a table's metadata; the addresses follow, 32 bytes each.
pub const LOOKUP_TABLE_META_SIZE: usize = 56;

/// A table's `deactivation_slot` while it is active.
pub const LOOKUP_TABLE_ACTIVE: u64 = u64::MAX;

/// An address lookup table as its program stores it: the bincode of
/// `ProgramState::LookupTable(LookupTableMeta)` in the first 56 bytes (a u32
/// tag, 1; `deactivation_slot` u64; `last_extended_slot` u64;
/// `last_extended_slot_start_index` u8; `authority` as an option tag and 32
/// bytes; padding), then the addresses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LookupTable {
    pub key: Pubkey,
    pub deactivation_slot: u64,
    pub last_extended_slot: u64,
    pub last_extended_slot_start_index: u8,
    pub authority: Option<Pubkey>,
    pub addresses: Vec<Pubkey>,
}

fn u64_at(data: &[u8], offset: usize) -> Option<u64> {
    let bytes: [u8; 8] = data.get(offset..offset + 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(bytes))
}

/// Decode a table's account data; the error says what is wrong.
pub fn decode_lookup_table(key: &Pubkey, data: &[u8]) -> Result<LookupTable, String> {
    if data.len() < LOOKUP_TABLE_META_SIZE {
        return Err(format!(
            "{} bytes, fewer than the {LOOKUP_TABLE_META_SIZE} of a table's header",
            data.len()
        ));
    }
    let tag = data
        .get(0..4)
        .and_then(|b| <[u8; 4]>::try_from(b).ok())
        .map(u32::from_le_bytes);
    if tag != Some(1) {
        return Err(format!(
            "state tag {tag:?}, expected 1 (an initialised lookup table)"
        ));
    }
    let deactivation_slot = u64_at(data, 4).ok_or("no deactivation slot")?;
    let last_extended_slot = u64_at(data, 12).ok_or("no last extended slot")?;
    let last_extended_slot_start_index = data[20];
    let authority = match data[21] {
        0 => None,
        1 => {
            let bytes: [u8; 32] = data
                .get(22..54)
                .and_then(|b| b.try_into().ok())
                .ok_or("a truncated authority")?;
            Some(Pubkey::new_from_array(bytes))
        }
        other => return Err(format!("authority option tag {other}, expected 0 or 1")),
    };
    let body = &data[LOOKUP_TABLE_META_SIZE..];
    if !body.len().is_multiple_of(32) {
        return Err(format!(
            "{} bytes is not {LOOKUP_TABLE_META_SIZE} + 32 per address",
            data.len()
        ));
    }
    let addresses = body
        .as_chunks::<32>()
        .0
        .iter()
        .map(|bytes| Pubkey::new_from_array(*bytes))
        .collect();
    Ok(LookupTable {
        key: *key,
        deactivation_slot,
        last_extended_slot,
        last_extended_slot_start_index,
        authority,
        addresses,
    })
}

/// How a v0 transaction used the table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableUse {
    pub table: Pubkey,
    /// Accounts written in the message itself (signer, invoked programs, and
    /// whatever the table does not hold).
    pub static_accounts: usize,
    /// Accounts loaded through the table (one byte each instead of 32).
    pub looked_up: usize,
    /// The legacy transaction's wire size, which made the table necessary.
    pub legacy_bytes: usize,
}

/// A transaction ready to simulate (or to sign): unsigned, with one default
/// signature per required signer.
#[derive(Clone, Debug)]
pub struct Compiled {
    pub tx: VersionedTransaction,
    pub wire_bytes: usize,
    /// Every account the transaction locks, static and looked up.
    pub accounts: usize,
    /// `None` for a legacy transaction.
    pub table: Option<TableUse>,
}

impl Compiled {
    pub fn version(&self) -> &'static str {
        match self.tx.message {
            VersionedMessage::Legacy(_) => "legacy",
            VersionedMessage::V0(_) => "v0",
            VersionedMessage::V1(_) => "v1",
        }
    }

    /// One line for the plan the tool prints.
    pub fn describe(&self) -> String {
        match &self.table {
            None => format!(
                "{} of {PACKET_DATA_SIZE} bytes, legacy ({} accounts)",
                self.wire_bytes, self.accounts
            ),
            Some(t) => format!(
                "{} of {PACKET_DATA_SIZE} bytes, v0 with lookup table {} ({} accounts: {} static, {} through the table; {} bytes as legacy)",
                self.wire_bytes, t.table, self.accounts, t.static_accounts, t.looked_up, t.legacy_bytes
            ),
        }
    }
}

/// The wire bytes of a transaction: compact-u16 signature count, the
/// signatures, then the message (a v0 message starts with its version byte).
pub fn wire_bytes(tx: &VersionedTransaction) -> Vec<u8> {
    let mut out = Vec::new();
    let mut n = tx.signatures.len();
    loop {
        let mut byte = (n & 0x7f) as u8;
        n >>= 7;
        if n != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if n == 0 {
            break;
        }
    }
    for signature in &tx.signatures {
        out.extend_from_slice(signature.as_ref());
    }
    out.extend_from_slice(&tx.message.serialize());
    out
}

fn unsigned(message: VersionedMessage) -> VersionedTransaction {
    let required = usize::from(message.header().num_required_signatures);
    VersionedTransaction {
        signatures: vec![Signature::default(); required],
        message,
    }
}

/// `SetComputeUnitLimit` first, then the instructions (a read's return data
/// is the last instruction's, so the budget must come before it). An error's
/// instruction index is therefore the command's own index plus one.
fn with_budget(instructions: &[Instruction], cu_limit: u32) -> Vec<Instruction> {
    let mut all = vec![vigil_ix::compute_unit_limit(cu_limit)];
    all.extend_from_slice(instructions);
    all
}

/// The legacy transaction, unsigned.
pub fn legacy_transaction(
    instructions: &[Instruction],
    cu_limit: u32,
    payer: &Pubkey,
    blockhash: &Hash,
) -> VersionedTransaction {
    let message =
        Message::new_with_blockhash(&with_budget(instructions, cu_limit), Some(payer), blockhash);
    unsigned(VersionedMessage::Legacy(message))
}

/// Read and check the table at `key`; `size` and `accounts` describe the
/// legacy transaction that needs it (for the refusal's text).
fn usable_table(
    cluster: &mut dyn Cluster,
    key: &Pubkey,
    size: usize,
    accounts: usize,
) -> CliResult<LookupTable> {
    let refuse = |reason: String| CliError::TooLarge {
        size,
        limit: PACKET_DATA_SIZE,
        accounts,
        reason,
    };
    let account = cluster.get_account(key)?.ok_or_else(|| {
        refuse(format!(
            "VIGIL_LOOKUP_TABLE is {key}, but no account exists there on this cluster: check the address, or create Vigil's table (scripts/g0-mainnet, `pnpm run lut`)"
        ))
    })?;
    if account.owner != ADDRESS_LOOKUP_TABLE_PROGRAM_ID {
        return Err(refuse(format!(
            "VIGIL_LOOKUP_TABLE is {key}, which is owned by {}, not by the address lookup table program {ADDRESS_LOOKUP_TABLE_PROGRAM_ID}: it is not a lookup table; set the address `pnpm run lut` printed",
            account.owner
        )));
    }
    let table = decode_lookup_table(key, &account.data).map_err(|e| {
        refuse(format!(
            "the lookup table {key} cannot be decoded ({e}): set the address `pnpm run lut` printed"
        ))
    })?;
    if table.deactivation_slot != LOOKUP_TABLE_ACTIVE {
        return Err(refuse(format!(
            "the lookup table {key} was deactivated in slot {}: it can no longer be relied on; create a new one (`pnpm run lut`) and set VIGIL_LOOKUP_TABLE to it",
            table.deactivation_slot
        )));
    }
    let slot = cluster.slot()?;
    if table.last_extended_slot >= slot {
        return Err(refuse(format!(
            "the lookup table {key} was extended in slot {} and the cluster is at slot {slot}: addresses become usable one slot after their extension; run the command again in a few seconds",
            table.last_extended_slot
        )));
    }
    Ok(table)
}

/// `check-config`'s line for the configured table: what a command that
/// needs it would find (read only; an unusable table is reported, not
/// refused, since most commands do not need it).
pub fn table_status(cluster: &mut dyn Cluster, key: Option<&Pubkey>) -> CliResult<String> {
    let Some(key) = key else {
        return Ok("not configured (VIGIL_LOOKUP_TABLE): rebalance-hedge and liquidate with the trim will be refused".into());
    };
    let Some(account) = cluster.get_account(key)? else {
        return Ok(format!("{key}: NO ACCOUNT on this cluster"));
    };
    if account.owner != ADDRESS_LOOKUP_TABLE_PROGRAM_ID {
        return Ok(format!(
            "{key}: NOT A LOOKUP TABLE (owner {})",
            account.owner
        ));
    }
    let table = match decode_lookup_table(key, &account.data) {
        Ok(t) => t,
        Err(e) => return Ok(format!("{key}: UNDECODABLE ({e})")),
    };
    let slot = cluster.slot()?;
    let state = if table.deactivation_slot != LOOKUP_TABLE_ACTIVE {
        format!("DEACTIVATED in slot {}", table.deactivation_slot)
    } else if table.last_extended_slot >= slot {
        format!(
            "active, extended in slot {} (usable from the next slot)",
            table.last_extended_slot
        )
    } else {
        "active".to_string()
    };
    Ok(format!(
        "{key}: {state}, {} addresses, authority {}, {} lamports",
        table.addresses.len(),
        table
            .authority
            .map_or("none (frozen)".to_string(), |a| a.to_string()),
        account.lamports
    ))
}

/// Build the transaction of `instructions` (after the compute budget):
/// legacy if it fits, v0 with the table at `lookup_table` otherwise, or a
/// refusal. Nothing is simulated or signed here.
pub fn compile(
    cluster: &mut dyn Cluster,
    lookup_table: Option<&Pubkey>,
    instructions: &[Instruction],
    cu_limit: u32,
    payer: &Pubkey,
    blockhash: &Hash,
) -> CliResult<Compiled> {
    let legacy = legacy_transaction(instructions, cu_limit, payer, blockhash);
    let legacy_bytes = wire_bytes(&legacy).len();
    let accounts = legacy.message.static_account_keys().len();
    if legacy_bytes <= PACKET_DATA_SIZE {
        return Ok(Compiled {
            tx: legacy,
            wire_bytes: legacy_bytes,
            accounts,
            table: None,
        });
    }
    let key = lookup_table.ok_or_else(|| CliError::TooLarge {
        size: legacy_bytes,
        limit: PACKET_DATA_SIZE,
        accounts,
        reason: "no lookup table is configured: create Vigil's table for this owner and mint (scripts/g0-mainnet, `pnpm run lut`, RUNBOOK-UNWIND.md section 3) and set VIGIL_LOOKUP_TABLE to its address".into(),
    })?;
    let table = usable_table(cluster, key, legacy_bytes, accounts)?;
    let message = v0::Message::try_compile(
        payer,
        &with_budget(instructions, cu_limit),
        &[AddressLookupTableAccount {
            key: table.key,
            addresses: table.addresses.clone(),
        }],
        *blockhash,
    )
    .map_err(|e| CliError::TooLarge {
        size: legacy_bytes,
        limit: PACKET_DATA_SIZE,
        accounts,
        reason: format!("the v0 message cannot be compiled with the lookup table {key}: {e}"),
    })?;
    let looked_up: usize = message
        .address_table_lookups
        .iter()
        .map(|l| l.writable_indexes.len() + l.readonly_indexes.len())
        .sum();
    let static_keys = message.account_keys.clone();
    let tx = unsigned(VersionedMessage::V0(message));
    let size = wire_bytes(&tx).len();
    if size > PACKET_DATA_SIZE {
        // The static accounts the table could have held: neither the fee
        // payer nor a program the transaction invokes.
        let invoked: Vec<Pubkey> = instructions
            .iter()
            .map(|ix| ix.program_id)
            .chain([vigil_ix::COMPUTE_BUDGET_PROGRAM_ID])
            .collect();
        let missing: Vec<String> = static_keys
            .iter()
            .filter(|k| *k != payer && !invoked.contains(k))
            .map(Pubkey::to_string)
            .collect();
        return Err(CliError::TooLarge {
            size,
            limit: PACKET_DATA_SIZE,
            accounts,
            reason: format!(
                "even as v0 with the lookup table {key} ({} static, {looked_up} through the table; {legacy_bytes} bytes as legacy): the table lacks accounts of this transaction ({}); extend it for this owner and mint (`pnpm run lut --lut {key}`)",
                static_keys.len(),
                missing.join(", ")
            ),
        });
    }
    Ok(Compiled {
        tx,
        wire_bytes: size,
        accounts: static_keys.len() + looked_up,
        table: Some(TableUse {
            table: table.key,
            static_accounts: static_keys.len(),
            looked_up,
            legacy_bytes,
        }),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use solana_account::Account;
    use solana_instruction::AccountMeta;
    use solana_transaction::Transaction;

    use super::*;
    use crate::cluster::{Confirmation, Simulation};

    /// A cluster that answers accounts and the slot, nothing else.
    struct Accounts {
        accounts: BTreeMap<Pubkey, Account>,
        slot: u64,
    }

    impl Cluster for Accounts {
        fn genesis_hash(&mut self) -> CliResult<String> {
            Err(CliError::Rpc("not used".into()))
        }
        fn slot(&mut self) -> CliResult<u64> {
            Ok(self.slot)
        }
        fn get_accounts(&mut self, keys: &[Pubkey]) -> CliResult<Vec<Option<Account>>> {
            Ok(keys.iter().map(|k| self.accounts.get(k).cloned()).collect())
        }
        fn latest_blockhash(&mut self) -> CliResult<Hash> {
            Ok(Hash::default())
        }
        fn minimum_balance(&mut self, _: usize) -> CliResult<u64> {
            Ok(0)
        }
        fn simulate(&mut self, _: &VersionedTransaction, _: &[Pubkey]) -> CliResult<Simulation> {
            Err(CliError::Rpc("not used".into()))
        }
        fn send_and_confirm(&mut self, _: &VersionedTransaction) -> CliResult<Confirmation> {
            Err(CliError::Rpc("not used".into()))
        }
    }

    /// The bytes the lookup table program writes for these values.
    fn table_bytes(
        deactivation_slot: u64,
        last_extended_slot: u64,
        authority: Option<Pubkey>,
        addresses: &[Pubkey],
    ) -> Vec<u8> {
        let mut data = vec![0u8; LOOKUP_TABLE_META_SIZE];
        data[0..4].copy_from_slice(&1u32.to_le_bytes());
        data[4..12].copy_from_slice(&deactivation_slot.to_le_bytes());
        data[12..20].copy_from_slice(&last_extended_slot.to_le_bytes());
        if let Some(a) = authority {
            data[21] = 1;
            data[22..54].copy_from_slice(a.as_ref());
        }
        for a in addresses {
            data.extend_from_slice(a.as_ref());
        }
        data
    }

    fn keys(n: usize) -> Vec<Pubkey> {
        (0..n).map(|_| Pubkey::new_unique()).collect()
    }

    /// One instruction naming `accounts` (none signs): 45 of them make a
    /// legacy transaction of about 1,500 bytes.
    fn big(program: &Pubkey, accounts: &[Pubkey]) -> Vec<Instruction> {
        vec![Instruction {
            program_id: *program,
            accounts: accounts
                .iter()
                .enumerate()
                .map(|(i, k)| {
                    if i % 2 == 0 {
                        AccountMeta::new(*k, false)
                    } else {
                        AccountMeta::new_readonly(*k, false)
                    }
                })
                .collect(),
            data: vec![7; 8],
        }]
    }

    struct Case {
        cluster: Accounts,
        table: Pubkey,
        payer: Pubkey,
        program: Pubkey,
        accounts: Vec<Pubkey>,
    }

    fn case(owner: Pubkey, deactivation: u64, extended: u64, slot: u64, held: usize) -> Case {
        let payer = Pubkey::new_unique();
        let program = Pubkey::new_unique();
        let accounts = keys(45);
        let table = Pubkey::new_unique();
        let mut map = BTreeMap::new();
        map.insert(
            table,
            Account {
                lamports: 1,
                data: table_bytes(deactivation, extended, Some(payer), &accounts[..held]),
                owner,
                executable: false,
                rent_epoch: 0,
            },
        );
        Case {
            cluster: Accounts {
                accounts: map,
                slot,
            },
            table,
            payer,
            program,
            accounts,
        }
    }

    fn run(c: &mut Case, table: Option<Pubkey>) -> CliResult<Compiled> {
        compile(
            &mut c.cluster,
            table.as_ref(),
            &big(&c.program, &c.accounts),
            200_000,
            &c.payer,
            &Hash::new_from_array([3; 32]),
        )
    }

    fn reason(result: CliResult<Compiled>) -> String {
        match result {
            Err(e @ CliError::TooLarge { .. }) => e.to_string(),
            other => panic!("expected a size refusal, got {other:?}"),
        }
    }

    #[test]
    fn a_transaction_that_fits_stays_legacy_with_the_old_bytes() {
        let payer = Pubkey::new_unique();
        let program = Pubkey::new_unique();
        let accounts = keys(10);
        let ixs = big(&program, &accounts);
        let blockhash = Hash::new_from_array([9; 32]);
        // No table configured, and a cluster that holds nothing: never read.
        let mut empty = Accounts {
            accounts: BTreeMap::new(),
            slot: 5,
        };
        let compiled = compile(&mut empty, None, &ixs, 50_000, &payer, &blockhash).expect("fits");
        assert_eq!(compiled.version(), "legacy");
        assert!(compiled.table.is_none());
        // The bytes are the ones the legacy path produced before v0 existed.
        let mut all = vec![vigil_ix::compute_unit_limit(50_000)];
        all.extend(ixs);
        let old =
            Transaction::new_unsigned(Message::new_with_blockhash(&all, Some(&payer), &blockhash));
        let mut old_wire = vec![1u8];
        old_wire.extend_from_slice(old.signatures[0].as_ref());
        old_wire.extend_from_slice(&old.message.serialize());
        assert_eq!(wire_bytes(&compiled.tx), old_wire);
        assert_eq!(compiled.wire_bytes, old_wire.len());
        assert_eq!(compiled.accounts, 13);
        // A table configured but not needed is not read either.
        let unused = Pubkey::new_unique();
        let again = compile(
            &mut empty,
            Some(&unused),
            &all[1..],
            50_000,
            &payer,
            &blockhash,
        )
        .expect("fits");
        assert_eq!(again.version(), "legacy");
    }

    #[test]
    fn a_large_transaction_goes_through_a_good_table_and_fits() {
        let mut c = case(
            ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
            LOOKUP_TABLE_ACTIVE,
            9,
            10,
            45,
        );
        let table = c.table;
        let compiled = run(&mut c, Some(table)).expect("compiles");
        assert_eq!(compiled.version(), "v0");
        let used = compiled.table.clone().expect("a table");
        assert!(
            used.legacy_bytes > PACKET_DATA_SIZE,
            "{}",
            used.legacy_bytes
        );
        assert!(compiled.wire_bytes <= PACKET_DATA_SIZE);
        // Payer, program and compute budget stay static; the 45 go through the table.
        assert_eq!((used.static_accounts, used.looked_up), (3, 45));
        assert_eq!(compiled.accounts, 48);
        assert!(compiled
            .describe()
            .contains("3 static, 45 through the table"));
        // The serialized message starts with the v0 prefix.
        assert_eq!(compiled.tx.message.serialize()[0], 0x80);
    }

    #[test]
    fn every_unusable_table_is_refused_before_simulating_with_the_size() {
        // No table configured.
        let mut c = case(
            ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
            LOOKUP_TABLE_ACTIVE,
            9,
            10,
            45,
        );
        let r = reason(run(&mut c, None));
        assert!(
            r.contains("limit of 1232 bytes (48 accounts)") && r.contains("before simulating"),
            "{r}"
        );
        assert!(r.contains("no lookup table is configured"), "{r}");
        // No account at the address.
        let r = reason(run(&mut c, Some(Pubkey::new_unique())));
        assert!(r.contains("no account exists there"), "{r}");
        // Wrong owner.
        let mut c = case(Pubkey::new_unique(), LOOKUP_TABLE_ACTIVE, 9, 10, 45);
        let table = c.table;
        let r = reason(run(&mut c, Some(table)));
        assert!(r.contains("not a lookup table"), "{r}");
        // Deactivated.
        let mut c = case(ADDRESS_LOOKUP_TABLE_PROGRAM_ID, 8, 7, 10, 45);
        let table = c.table;
        let r = reason(run(&mut c, Some(table)));
        assert!(r.contains("deactivated in slot 8"), "{r}");
        // Extended in the current slot.
        let mut c = case(
            ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
            LOOKUP_TABLE_ACTIVE,
            10,
            10,
            45,
        );
        let table = c.table;
        let r = reason(run(&mut c, Some(table)));
        assert!(
            r.contains("extended in slot 10") && r.contains("slot 10"),
            "{r}"
        );
        // Positive control: one slot later the same table is used.
        c.cluster.slot = 11;
        assert_eq!(run(&mut c, Some(table)).expect("next slot").version(), "v0");
        // Still too large: the table holds only 5 of the 45 accounts.
        let mut c = case(
            ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
            LOOKUP_TABLE_ACTIVE,
            9,
            10,
            5,
        );
        let table = c.table;
        let r = reason(run(&mut c, Some(table)));
        assert!(
            r.contains("even as v0") && r.contains("the table lacks"),
            "{r}"
        );
        assert!(
            r.contains(&c.accounts[44].to_string()),
            "names a missing account: {r}"
        );
        assert!(!r.contains(&c.payer.to_string()), "never the payer: {r}");
        // Not a table's bytes.
        let mut c = case(
            ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
            LOOKUP_TABLE_ACTIVE,
            9,
            10,
            45,
        );
        let table = c.table;
        if let Some(a) = c.cluster.accounts.get_mut(&table) {
            a.data[0] = 0;
        }
        let r = reason(run(&mut c, Some(table)));
        assert!(r.contains("cannot be decoded"), "{r}");
    }

    #[test]
    fn a_mainnet_table_decodes() {
        // A table read from mainnet on 3 Dec 2026 by the TypeScript tool's
        // tests (scripts/g0-mainnet/test/fixtures/unwind): 250 addresses,
        // active, an authority.
        use base64::Engine;
        let path = crate::config::repo_root()
            .join("scripts/g0-mainnet/test/fixtures/unwind/lookup-table-E28C.json");
        let text = std::fs::read_to_string(path).expect("fixture");
        let json: serde_json::Value = serde_json::from_str(&text).expect("json");
        let key: Pubkey = json["address"]
            .as_str()
            .expect("address")
            .parse()
            .expect("key");
        assert_eq!(
            json["owner"].as_str(),
            Some(ADDRESS_LOOKUP_TABLE_PROGRAM_ID.to_string().as_str())
        );
        let data = base64::engine::general_purpose::STANDARD
            .decode(json["data_base64"].as_str().expect("data"))
            .expect("base64");
        let table = decode_lookup_table(&key, &data).expect("decodes");
        assert_eq!(table.addresses.len(), 250);
        assert_eq!(table.deactivation_slot, LOOKUP_TABLE_ACTIVE);
        assert!(table.authority.is_some());
        assert!(table.last_extended_slot > 0);
        // The test bytes above have the same layout.
        let ours = table_bytes(
            table.deactivation_slot,
            table.last_extended_slot,
            table.authority,
            &table.addresses,
        );
        let mut theirs = data.clone();
        theirs[20] = 0; // start index: not written by `table_bytes`
        assert_eq!(ours, theirs);
        // Truncated or misaligned data is refused.
        assert!(decode_lookup_table(&key, &data[..40]).is_err());
        assert!(decode_lookup_table(&key, &data[..data.len() - 1]).is_err());
    }
}
