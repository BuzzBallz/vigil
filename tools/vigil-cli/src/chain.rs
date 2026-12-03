//! Reading the chain through a [`Cluster`]: decoded Vigil accounts, token
//! balances, the trader index lists, the program binary's hash, the cluster's
//! identity, and `view_health` by simulation.

use anchor_lang::AccountDeserialize;
use phoenix_cpi::{decode_perp_entry, perp_asset_map_slots_used, PerpPriceEntry};
use sha2::{Digest, Sha256};
use solana_account::Account;
use solana_pubkey::Pubkey;
use vigil::state::{Asset, LenderPosition, MarginAccount, Pool};
use vigil_ix::{
    program_data_address, MarginKeys, Network, TraderIndexKeys, BPF_LOADER_UPGRADEABLE_ID,
    PROGRAM_DATA_METADATA_LEN,
};

use crate::cluster::Cluster;
use crate::config::{encode_hex, Config};
use crate::error::{CliError, CliResult};
use crate::transaction::compile;

/// Decode an Anchor account of Vigil; `None` when absent.
pub fn vigil_account<T: AccountDeserialize>(
    cluster: &mut dyn Cluster,
    key: &Pubkey,
    what: &str,
) -> CliResult<Option<T>> {
    match cluster.get_account(key)? {
        None => Ok(None),
        Some(account) => decode_vigil(&account, key, what).map(Some),
    }
}

pub fn decode_vigil<T: AccountDeserialize>(
    account: &Account,
    key: &Pubkey,
    what: &str,
) -> CliResult<T> {
    if account.owner != vigil::ID {
        return Err(CliError::Chain(format!(
            "{what} {key} is owned by {}, not by Vigil",
            account.owner
        )));
    }
    T::try_deserialize(&mut account.data.as_slice())
        .map_err(|e| CliError::Chain(format!("{what} {key} does not decode: {e}")))
}

pub fn pool(cluster: &mut dyn Cluster, net: &Network) -> CliResult<Option<Pool>> {
    vigil_account(cluster, &net.pool().pool, "pool")
}

pub fn require_pool(cluster: &mut dyn Cluster, net: &Network) -> CliResult<Pool> {
    pool(cluster, net)?.ok_or_else(|| {
        CliError::Refused(format!(
            "no pool at {} yet: run init-pool first",
            net.pool().pool
        ))
    })
}

pub fn margin(
    cluster: &mut dyn Cluster,
    net: &Network,
    owner: &Pubkey,
) -> CliResult<Option<MarginAccount>> {
    let keys = MarginKeys::derive(&net.pool().pool, owner);
    vigil_account(cluster, &keys.margin_account, "margin account")
}

pub fn require_margin(
    cluster: &mut dyn Cluster,
    net: &Network,
    owner: &Pubkey,
) -> CliResult<MarginAccount> {
    margin(cluster, net, owner)?.ok_or_else(|| {
        CliError::Refused(format!(
            "{owner} has no margin account in this pool: run open-account first"
        ))
    })
}

pub fn asset(cluster: &mut dyn Cluster, net: &Network, mint: &Pubkey) -> CliResult<Option<Asset>> {
    vigil_account(
        cluster,
        &vigil_ix::asset_address(&net.pool().pool, mint),
        "asset",
    )
}

pub fn require_asset(cluster: &mut dyn Cluster, net: &Network, mint: &Pubkey) -> CliResult<Asset> {
    asset(cluster, net, mint)?
        .ok_or_else(|| CliError::Refused(format!("{mint} is not listed in this pool")))
}

pub fn lender_position(
    cluster: &mut dyn Cluster,
    net: &Network,
    lender: &Pubkey,
) -> CliResult<Option<LenderPosition>> {
    vigil_account(
        cluster,
        &vigil_ix::lender_position_address(&net.pool().pool, lender),
        "lender position",
    )
}

/// Non-empty positions' mints, in slot order.
pub fn held_mints(margin: &MarginAccount) -> Vec<Pubkey> {
    margin
        .positions
        .iter()
        .filter(|p| p.mint != Pubkey::default())
        .map(|p| p.mint)
        .collect()
}

/// Amount of an SPL token account (either token program); `None` if absent.
pub fn token_amount(account: Option<&Account>) -> Option<u64> {
    let data = &account?.data;
    let bytes: [u8; 8] = data.get(64..72)?.try_into().ok()?;
    Some(u64::from_le_bytes(bytes))
}

pub fn token_balance(cluster: &mut dyn Cluster, key: &Pubkey) -> CliResult<Option<u64>> {
    Ok(token_amount(cluster.get_account(key)?.as_ref()))
}

/// A mint's token program (its owner) and decimals.
pub fn mint_info(cluster: &mut dyn Cluster, mint: &Pubkey) -> CliResult<(Pubkey, u8)> {
    let account = cluster
        .get_account(mint)?
        .ok_or_else(|| CliError::Chain(format!("mint {mint} does not exist")))?;
    if account.owner != phoenix_cpi::SPL_TOKEN_PROGRAM_ID
        && account.owner != vigil_ix::TOKEN_2022_PROGRAM_ID
    {
        return Err(CliError::Chain(format!(
            "{mint} is owned by {}, not by a token program",
            account.owner
        )));
    }
    let decimals = *account
        .data
        .get(44)
        .ok_or_else(|| CliError::Chain(format!("{mint} is not a mint")))?;
    if account.data.get(45) != Some(&1) {
        return Err(CliError::Chain(format!(
            "{mint} is not an initialized mint"
        )));
    }
    Ok((account.owner, decimals))
}

/// Re-read the GTI and ATB headers and set the lists the builders append.
pub fn refresh_trader_index(cluster: &mut dyn Cluster, net: &mut Network) -> CliResult<()> {
    let headers = cluster.get_accounts(&[
        phoenix_cpi::GLOBAL_TRADER_INDEX_HEADER,
        phoenix_cpi::ACTIVE_TRADER_BUFFER_HEADER,
    ])?;
    let mut counts = [0u16; 2];
    for (i, (account, name)) in headers.iter().zip(["GTI", "ATB"]).enumerate() {
        let account = account
            .as_ref()
            .ok_or_else(|| CliError::Chain(format!("Phoenix's {name} header does not exist")))?;
        if account.owner != phoenix_cpi::PHOENIX_PROGRAM_ID {
            return Err(CliError::Chain(format!(
                "Phoenix's {name} header is not owned by Phoenix"
            )));
        }
        counts[i] = vigil_ix::header_num_arenas(&account.data)
            .filter(|n| *n >= 1)
            .ok_or_else(|| {
                CliError::Chain(format!("Phoenix's {name} header has no arena count"))
            })?;
    }
    net.trader_index = TraderIndexKeys::with_arenas(counts[0], counts[1]);
    Ok(())
}

/// Phoenix's perp asset map bytes.
pub fn perp_map(cluster: &mut dyn Cluster, net: &Network) -> CliResult<Vec<u8>> {
    let account = cluster
        .get_account(&net.perp_asset_map)?
        .ok_or_else(|| CliError::Chain("Phoenix's perp asset map does not exist".into()))?;
    if account.owner != phoenix_cpi::PHOENIX_PROGRAM_ID {
        return Err(CliError::Chain(
            "the perp asset map is not owned by Phoenix".into(),
        ));
    }
    Ok(account.data)
}

/// Every perp entry of the map, as `(index, entry)`.
pub fn perp_entries(map: &[u8]) -> CliResult<Vec<(u32, PerpPriceEntry)>> {
    let used = perp_asset_map_slots_used(map)
        .map_err(|e| CliError::Chain(format!("perp asset map: {e:?}")))?;
    Ok((0..used)
        .filter_map(|i| decode_perp_entry(map, i).ok().map(|e| (i, e)))
        .collect())
}

/// The entry of `symbol` (exact, e.g. `TSLA`).
pub fn perp_by_symbol(map: &[u8], symbol: &str) -> CliResult<(u32, PerpPriceEntry)> {
    perp_entries(map)?
        .into_iter()
        .find(|(_, e)| e.symbol_str() == symbol.as_bytes())
        .ok_or_else(|| CliError::Refused(format!("no perp {symbol:?} in Phoenix's perp asset map")))
}

/// SHA-256 of a program binary with its trailing zero bytes removed: the
/// ProgramData account holds the ELF followed by zero padding up to its
/// allocated length, so the two are compared after the same trim.
pub fn binary_hash(bytes: &[u8]) -> [u8; 32] {
    let end = bytes.iter().rposition(|b| *b != 0).map_or(0, |i| i + 1);
    Sha256::digest(&bytes[..end]).into()
}

/// What the chain says about the program at `vigil::ID`.
#[derive(Clone, Debug)]
pub struct ProgramInfo {
    pub program_data: Pubkey,
    pub upgrade_authority: Option<Pubkey>,
    pub last_deploy_slot: u64,
    /// ProgramData bytes after its metadata (ELF and padding).
    pub data_len: usize,
    pub sha256: [u8; 32],
    pub program_data_lamports: u64,
}

pub fn program_info(cluster: &mut dyn Cluster) -> CliResult<ProgramInfo> {
    let program_data = program_data_address(&vigil::ID);
    let accounts = cluster.get_accounts(&[vigil::ID, program_data])?;
    let program = accounts[0].as_ref().ok_or_else(|| {
        CliError::ProgramMismatch(format!("no account at {}: not deployed", vigil::ID))
    })?;
    if program.owner != BPF_LOADER_UPGRADEABLE_ID || !program.executable {
        return Err(CliError::ProgramMismatch(format!(
            "{} is not an executable upgradeable program (owner {})",
            vigil::ID,
            program.owner
        )));
    }
    if program.data.get(..4) != Some(&2u32.to_le_bytes()[..])
        || program.data.get(4..36) != Some(program_data.as_ref())
    {
        return Err(CliError::ProgramMismatch(format!(
            "{} does not name its ProgramData {program_data}",
            vigil::ID
        )));
    }
    let data = accounts[1].as_ref().ok_or_else(|| {
        CliError::ProgramMismatch("the ProgramData account does not exist (closed program?)".into())
    })?;
    if data.owner != BPF_LOADER_UPGRADEABLE_ID
        || data.data.get(..4) != Some(&3u32.to_le_bytes()[..])
        || data.data.len() < PROGRAM_DATA_METADATA_LEN
    {
        return Err(CliError::ProgramMismatch(
            "the ProgramData account is not in the ProgramData state".into(),
        ));
    }
    let slot = u64::from_le_bytes(data.data[4..12].try_into().unwrap_or_default());
    let upgrade_authority = (data.data[12] == 1)
        .then(|| Pubkey::try_from(&data.data[13..45]).ok())
        .flatten();
    let elf = &data.data[PROGRAM_DATA_METADATA_LEN..];
    Ok(ProgramInfo {
        program_data,
        upgrade_authority,
        last_deploy_slot: slot,
        data_len: elf.len(),
        sha256: binary_hash(elf),
        program_data_lamports: data.lamports,
    })
}

/// Refuse unless the endpoint is the configured cluster.
pub fn check_cluster(cluster: &mut dyn Cluster, config: &Config) -> CliResult<String> {
    let expected = config.cluster()?;
    let actual = cluster.genesis_hash()?;
    if actual != expected.genesis_hash() {
        return Err(CliError::WrongCluster {
            cluster: expected.name().to_string(),
            expected: expected.genesis_hash().to_string(),
            actual,
        });
    }
    Ok(actual)
}

/// Refuse unless the program at the configured id is the expected binary.
pub fn check_program(cluster: &mut dyn Cluster, config: &Config) -> CliResult<ProgramInfo> {
    let expected = config.program_sha256()?;
    let info = program_info(cluster)?;
    if info.sha256 != expected {
        return Err(CliError::ProgramMismatch(format!(
            "the binary at {} hashes to {}, but VIGIL_PROGRAM_SHA256 is {}",
            vigil::ID,
            encode_hex(&info.sha256),
            encode_hex(&expected)
        )));
    }
    Ok(info)
}

/// `view_health`'s answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HealthView {
    pub flags: u16,
    pub session: u8,
    pub next_session: u8,
    pub session_override: u8,
    pub initial_ok: bool,
    pub healthy: bool,
    pub linked: bool,
    pub ts: i64,
    pub slot: u64,
    pub credit_init: u64,
    pub credit_maint: u64,
    pub equity: i64,
    pub debt: u64,
    pub initial_excess: i64,
    pub positions: Vec<HealthPosition>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HealthPosition {
    pub mint: Pubkey,
    pub amount: u64,
    pub multiplier: u64,
    pub price_init: u64,
    pub price_maint: u64,
    pub value_init: u64,
    pub value: u64,
    pub credit_init: u64,
    pub credit_maint: u64,
    pub hedged_init: u64,
    pub hedged_maint: u64,
    pub flags: u16,
}

fn u64_at(data: &[u8], at: usize) -> u64 {
    data.get(at..at + 8)
        .and_then(|b| b.try_into().ok())
        .map(u64::from_le_bytes)
        .unwrap_or(0)
}

/// Decode `view_health`'s return data by the documented layout.
pub fn decode_health(data: &[u8]) -> CliResult<HealthView> {
    use vigil::health::{VIEW_HEALTH_HEADER_LEN, VIEW_HEALTH_POSITION_LEN, VIEW_HEALTH_VERSION};
    if data.first() != Some(&VIEW_HEALTH_VERSION) {
        return Err(CliError::Chain("view_health: unknown version".into()));
    }
    let count = usize::from(data[1]);
    if data.len() != VIEW_HEALTH_HEADER_LEN + count * VIEW_HEALTH_POSITION_LEN {
        return Err(CliError::Chain("view_health: wrong length".into()));
    }
    let positions = (0..count)
        .map(|i| {
            let p = &data[VIEW_HEALTH_HEADER_LEN + i * VIEW_HEALTH_POSITION_LEN..];
            HealthPosition {
                mint: Pubkey::try_from(&p[..32]).unwrap_or_default(),
                amount: u64_at(p, 32),
                multiplier: u64_at(p, 40),
                price_init: u64_at(p, 48),
                price_maint: u64_at(p, 56),
                value_init: u64_at(p, 64),
                value: u64_at(p, 72),
                credit_init: u64_at(p, 80),
                credit_maint: u64_at(p, 88),
                hedged_init: u64_at(p, 96),
                hedged_maint: u64_at(p, 104),
                flags: u16::from_le_bytes([p[112], p[113]]),
            }
        })
        .collect();
    Ok(HealthView {
        flags: u16::from_le_bytes([data[2], data[3]]),
        session: data[4],
        next_session: data[5],
        session_override: data[6],
        initial_ok: data[7] & 1 != 0,
        healthy: data[7] & 2 != 0,
        linked: data[7] & 4 != 0,
        ts: u64_at(data, 8) as i64,
        slot: u64_at(data, 16),
        credit_init: u64_at(data, 24),
        credit_maint: u64_at(data, 32),
        equity: u64_at(data, 40) as i64,
        debt: u64_at(data, 48),
        initial_excess: u64_at(data, 56) as i64,
        positions,
    })
}

/// `view_health` of `owner`'s margin account by simulation; `payer` is any
/// key with lamports (the simulation does not verify signatures);
/// `lookup_table` is used only if the transaction would not fit without it.
pub fn view_health(
    cluster: &mut dyn Cluster,
    net: &Network,
    owner: &Pubkey,
    held: &[Pubkey],
    session_override: Option<u8>,
    payer: &Pubkey,
    lookup_table: Option<&Pubkey>,
) -> CliResult<HealthView> {
    let ix = vigil_ix::view_health(net, owner, held, session_override);
    let limit = crate::cu::recommended(crate::cu::Kind::ViewHealth, held.len());
    let blockhash = cluster.latest_blockhash().unwrap_or_default();
    let compiled = compile(cluster, lookup_table, &[ix], limit, payer, &blockhash)?;
    let sim = cluster.simulate(&compiled.tx, &[])?;
    if let Some(error) = sim.error {
        return Err(CliError::SimulationFailed {
            error: format!("view_health: {error}"),
            logs: sim.logs,
        });
    }
    match sim.return_data {
        Some((program, data)) if program == vigil::ID => decode_health(&data),
        _ => Err(CliError::Chain("view_health returned no data".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_binary_hash_ignores_zero_padding_only() {
        let elf = [0x7f, b'E', b'L', b'F', 0, 1, 0];
        let mut padded = elf.to_vec();
        padded.extend([0u8; 100]);
        assert_eq!(binary_hash(&elf), binary_hash(&padded));
        let mut changed = elf.to_vec();
        changed[5] = 2;
        assert_ne!(binary_hash(&elf), binary_hash(&changed));
    }
}
