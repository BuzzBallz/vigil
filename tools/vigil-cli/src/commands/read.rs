//! Read commands: `status`, `clock`, `markets`, `program-check`, and the
//! local `program-hash`. They never sign anything; `view_health` is read by
//! simulation (no signature verified, nothing sent).

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use solana_pubkey::Pubkey;
use vigil::valuation::{flag, price_state, PriceGuards};
use vigil_ix::MarginKeys;

use crate::chain::{self, held_mints, HealthView};
use crate::config::encode_hex;
use crate::error::{CliError, CliResult};
use crate::inputs::load_risk_params;
use crate::pipeline::Env;
use crate::state::{margin_json, pool_json};
use crate::units::{sol, usdc};

const WAD: u128 = 1_000_000_000_000_000_000;

/// Names of the set bits of a valuation/health flags word.
pub fn flag_names(flags: u16) -> String {
    let names = [
        (flag::STALE, "STALE"),
        (flag::DEVIATION, "DEVIATION"),
        (flag::TWO_CLOCK_DISAGREEMENT, "TWO_CLOCK_DISAGREEMENT"),
        (flag::BAND_SATURATED, "BAND_SATURATED"),
        (flag::EVENT_ACTIVE, "EVENT_ACTIVE"),
        (flag::CORPORATE_ACTION, "CORPORATE_ACTION"),
        (flag::INTERNAL_REGIME, "INTERNAL_REGIME"),
        (flag::REOPEN, "REOPEN"),
        (flag::CLOCK_UNAVAILABLE, "CLOCK_UNAVAILABLE"),
        (flag::PRE, "PRE"),
        (flag::ASSET_FROZEN, "ASSET_FROZEN"),
        (flag::POOL_PAUSED, "POOL_PAUSED"),
        (flag::HEDGE_WITHHELD, "HEDGE_WITHHELD"),
        (flag::NOT_LINKED, "NOT_LINKED"),
        (flag::SESSION_OVERRIDE, "SESSION_OVERRIDE"),
        (flag::BORROWING_FROZEN, "BORROWING_FROZEN"),
    ];
    let set: Vec<&str> = names
        .iter()
        .filter(|(bit, _)| flags & bit != 0)
        .map(|(_, n)| *n)
        .collect();
    if set.is_empty() {
        "none".into()
    } else {
        set.join("|")
    }
}

pub fn session_name(code: u8) -> &'static str {
    match code {
        0 => "OPEN",
        1 => "EXTENDED",
        2 => "NIGHT",
        3 => "WEEKEND",
        4 => "EVENT",
        255 => "none (calendar does not cover now)",
        _ => "?",
    }
}

fn signed_usd(micro: i64) -> String {
    let sign = if micro < 0 { "-" } else { "" };
    format!("{sign}{}", usdc(micro.unsigned_abs()))
}

fn health_json(h: &HealthView) -> Value {
    json!({
        "session": session_name(h.session), "nextSession": session_name(h.next_session),
        "flags": flag_names(h.flags), "initialOk": h.initial_ok, "healthy": h.healthy, "linked": h.linked,
        "creditInit": h.credit_init.to_string(), "creditMaint": h.credit_maint.to_string(),
        "equity": h.equity.to_string(), "debt": h.debt.to_string(), "initialExcess": h.initial_excess.to_string(),
        "positions": h.positions.iter().map(|p| json!({
            "mint": p.mint.to_string(), "amount": p.amount.to_string(), "priceInit": p.price_init.to_string(),
            "priceMaint": p.price_maint.to_string(), "value": p.value.to_string(), "creditInit": p.credit_init.to_string(),
            "creditMaint": p.credit_maint.to_string(), "hedgedMaint": p.hedged_maint.to_string(), "flags": flag_names(p.flags),
        })).collect::<Vec<_>>(),
    })
}

/// `status`: the program, the pool, and `owner`'s accounts with their health.
pub fn status(env: &mut Env<'_>, owner: Option<Pubkey>) -> CliResult<Value> {
    let net = env.network.clone();
    let mut out = serde_json::Map::new();
    env.line("=== status ===");
    match chain::program_info(env.cluster) {
        Ok(p) => {
            let matches = env.config.program_sha256.map(|h| h == p.sha256);
            env.field(
                "program",
                format!(
                    "{} sha256 {}{}; upgrade authority {}",
                    vigil::ID,
                    encode_hex(&p.sha256),
                    match matches {
                        Some(true) => " (as configured)",
                        Some(false) => " (NOT the configured binary)",
                        None => "",
                    },
                    p.upgrade_authority.map_or("none".into(), |a| a.to_string())
                ),
            );
            out.insert("program".into(), json!({"sha256": encode_hex(&p.sha256), "upgradeAuthority": p.upgrade_authority.map(|a| a.to_string()), "dataLen": p.data_len}));
        }
        Err(e) => {
            env.field("program", e.to_string());
            out.insert("program".into(), Value::Null);
        }
    }
    let pool = chain::pool(env.cluster, &net)?;
    let Some(pool) = pool else {
        env.field("pool", format!("{} does not exist", net.pool().pool));
        out.insert("pool".into(), Value::Null);
        return Ok(Value::Object(out));
    };
    let vault = chain::token_balance(env.cluster, &net.pool().usdc_vault)?.unwrap_or(0);
    let l = &pool.ledger;
    let debt =
        u64::try_from((l.total_debt_shares * l.borrow_index).div_ceil(WAD)).unwrap_or(u64::MAX);
    env.field("pool", net.pool().pool.to_string());
    env.field("admin", pool.admin.to_string());
    env.field(
        "switches",
        format!(
            "guarded {} deposits paused {} borrowing paused {}",
            pool.guarded, pool.deposits_paused, pool.borrowing_paused
        ),
    );
    env.field(
        "caps (USDC)",
        format!(
            "lent {} total debt {} per account {}; ceiling {} bps",
            usdc(pool.lending.max_total_lent),
            usdc(pool.lending.max_total_debt),
            usdc(pool.lending.max_debt_per_account),
            pool.lending.max_utilisation_bps
        ),
    );
    env.field(
        "books (USDC)",
        format!(
            "cash {} debt {} reserve {} shares {}; vault holds {}",
            usdc(l.cash),
            usdc(debt),
            usdc(u64::try_from(l.reserve_scaled / WAD).unwrap_or(u64::MAX)),
            l.total_shares,
            usdc(vault)
        ),
    );
    env.field(
        "risk parameters",
        format!(
            "version {} hash {}",
            pool.risk_params_version,
            encode_hex(&pool.risk_params_hash)
        ),
    );
    out.insert("pool".into(), pool_json(&pool));
    out.insert("vault".into(), json!(vault.to_string()));

    let Some(owner) = owner.or(env.config.signer) else {
        return Ok(Value::Object(out));
    };
    let allowed = env
        .cluster
        .get_account(&vigil_ix::allowed_address(&net.pool().pool, &owner))?
        .is_some();
    env.field("owner", format!("{owner} (allowlisted {allowed})"));
    if let Some(lp) = chain::lender_position(env.cluster, &net, &owner)? {
        let value = crate::commands::lender::redemption_estimate(&pool, lp.shares);
        env.field(
            "lender position",
            format!("{} shares, worth about {} USDC", lp.shares, usdc(value)),
        );
        out.insert(
            "lender".into(),
            json!({"shares": lp.shares.to_string(), "estimate": value.to_string()}),
        );
    }
    let Some(margin) = chain::margin(env.cluster, &net, &owner)? else {
        env.field("margin account", "none");
        return Ok(Value::Object(out));
    };
    let keys = MarginKeys::derive(&net.pool().pool, &owner);
    env.field(
        "margin account",
        format!(
            "{} linked {} recovery {:?}",
            keys.margin_account, margin.linked, margin.recovery
        ),
    );
    for (slot, p) in margin
        .positions
        .iter()
        .enumerate()
        .filter(|(_, p)| p.mint != Pubkey::default())
    {
        let asset = chain::asset(env.cluster, &net, &p.mint)?;
        let decimals = asset.as_ref().map_or(0, |a| a.decimals);
        env.field(
            &format!("  position {slot}"),
            format!(
                "{} {} (floor {} bps)",
                crate::commands::human(p.amount, decimals),
                p.mint,
                margin.hedge_floor_bps[slot]
            ),
        );
    }
    for (name, key) in [
        ("trading account", keys.trade_trader),
        ("hedge account", keys.hedge_trader),
    ] {
        match env.cluster.get_account(&key)? {
            Some(a) => match phoenix_cpi::decode_trader_header(&a.data) {
                Ok(h) => env.field(
                    name,
                    format!(
                        "{key} cash {} USDC, position authority {}{}",
                        signed_usd(h.quote_lot_collateral),
                        h.position_authority,
                        phoenix_cpi::trader_perp_activity(&a.data)
                            .map(|(e, o)| format!(", {e} perp entries ({o} open)"))
                            .unwrap_or_default()
                    ),
                ),
                Err(e) => env.field(name, format!("{key} undecodable: {e:?}")),
            },
            None => env.field(name, format!("{key} not registered")),
        }
    }
    out.insert("margin".into(), margin_json(&margin));
    let held = held_mints(&margin);
    match chain::view_health(
        env.cluster,
        &net,
        &owner,
        &held,
        None,
        &owner,
        env.config.lookup_table.as_ref(),
    ) {
        Ok(h) => {
            env.field(
                "health",
                format!(
                    "{} (next {}): C_init {} C_maint {} E {} D {} initial excess {} | healthy {} initial ok {}",
                    session_name(h.session),
                    session_name(h.next_session),
                    usdc(h.credit_init),
                    usdc(h.credit_maint),
                    signed_usd(h.equity),
                    usdc(h.debt),
                    signed_usd(h.initial_excess),
                    h.healthy,
                    h.initial_ok
                ),
            );
            env.field("health flags", flag_names(h.flags));
            for p in &h.positions {
                env.field(
                    &format!("  {}", p.mint),
                    format!(
                        "P_init {} P_maint {} value {} credit {}/{} hedged {} flags {}",
                        usdc(p.price_init),
                        usdc(p.price_maint),
                        usdc(p.value),
                        usdc(p.credit_init),
                        usdc(p.credit_maint),
                        usdc(p.hedged_maint),
                        flag_names(p.flags)
                    ),
                );
            }
            out.insert("health".into(), health_json(&h));
        }
        Err(e) => {
            env.field("health", format!("view_health failed: {e}"));
            out.insert("health".into(), Value::Null);
        }
    }
    Ok(Value::Object(out))
}

/// `clock`: buying power (the initial excess, `C_init + E - D`) now and
/// under each session override of `view_health`.
pub fn clock(env: &mut Env<'_>, owner: Option<Pubkey>) -> CliResult<Value> {
    let net = env.network.clone();
    let owner = owner
        .or(env.config.signer)
        .ok_or_else(|| CliError::Refused("give --owner (or set VIGIL_SIGNER_PUBKEY)".into()))?;
    let margin = chain::require_margin(env.cluster, &net, &owner)?;
    let held = held_mints(&margin);
    env.line(format!("=== clock of {owner} ==="));
    env.line(format!(
        "{:<22} {:>16} {:>16} {:>16} {:>8} {:>8}",
        "session", "buying power", "C_init", "C_maint", "healthy", "init ok"
    ));
    let mut rows = Vec::new();
    for (label, session) in [
        ("now", None),
        ("OPEN", Some(0u8)),
        ("EXTENDED", Some(1)),
        ("NIGHT", Some(2)),
        ("WEEKEND", Some(3)),
        ("EVENT (earnings)", Some(4)),
    ] {
        let h = chain::view_health(
            env.cluster,
            &net,
            &owner,
            &held,
            session,
            &owner,
            env.config.lookup_table.as_ref(),
        )?;
        let label = if session.is_none() {
            format!("now ({})", session_name(h.session))
        } else {
            label.to_string()
        };
        env.line(format!(
            "{:<22} {:>16} {:>16} {:>16} {:>8} {:>8}",
            label,
            signed_usd(h.initial_excess),
            usdc(h.credit_init),
            usdc(h.credit_maint),
            h.healthy,
            h.initial_ok
        ));
        rows.push(json!({"session": label, "buyingPower": h.initial_excess.to_string(), "creditInit": h.credit_init.to_string(), "creditMaint": h.credit_maint.to_string(), "healthy": h.healthy, "initialOk": h.initial_ok, "flags": flag_names(h.flags)}));
    }
    env.line("(an override forces the exit clock's session and takes the two clocks to agree; prices are read as they are now)");
    Ok(json!(rows))
}

/// `markets`: for each token of the calibration, the perp it is (or would
/// be) linked to, with its price, flags and freshness.
pub fn markets(env: &mut Env<'_>) -> CliResult<Value> {
    let net = env.network.clone();
    let rp = load_risk_params(&env.config.risk_params_path)?;
    let map = chain::perp_map(env.cluster, &net)?;
    let slot = env.cluster.slot()?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let entries = chain::perp_entries(&map)?;
    env.line(format!(
        "=== markets (slot {slot}, {} perps in Phoenix's map) ===",
        entries.len()
    ));
    env.line(format!(
        "{:<8} {:<6} {:>5} {:<9} {:>12} {:>12} {:>12} {:>6} {:>8} {:<9} flags",
        "token",
        "perp",
        "entry",
        "listed",
        "mark",
        "index",
        "P_init",
        "fresh",
        "mark age",
        "regime"
    ));
    let mut rows = Vec::new();
    for t in &rp.tokens {
        let asset = chain::asset(env.cluster, &net, &t.mint)?;
        let found = match &asset {
            Some(a) => phoenix_cpi::decode_perp_entry(&map, a.perp.perp_asset_index)
                .ok()
                .map(|e| (a.perp.perp_asset_index, e)),
            None => entries
                .iter()
                .find(|(_, e)| e.symbol_str() == t.perp.as_bytes())
                .map(|(i, e)| (*i, *e)),
        };
        let Some((index, entry)) = found else {
            env.line(format!("{:<8} {:<6} not found in the map", t.token, t.perp));
            rows.push(json!({"token": t.token, "perp": t.perp, "found": false}));
            continue;
        };
        let guards = PriceGuards {
            deviation_limit_bps: asset
                .as_ref()
                .map_or(vigil::constants::DEFAULT_DEVIATION_LIMIT_BPS, |a| {
                    a.deviation_limit_bps
                }),
            band_margin_bps: asset
                .as_ref()
                .map_or(vigil::constants::DEFAULT_BAND_MARGIN_BPS, |a| {
                    a.band_margin_bps
                }),
        };
        let state = price_state(&entry, slot, now, &guards);
        let price = |ticks: u64| entry.micro_usd_per_unit(ticks).map_or("?".into(), usdc);
        let age = slot.saturating_sub(entry.mark.slot);
        let regime = if entry.is_internal() {
            "internal"
        } else {
            "external"
        };
        let listed = if asset.is_some() {
            "on chain"
        } else {
            "file only"
        };
        env.line(format!(
            "{:<8} {:<6} {:>5} {:<9} {:>12} {:>12} {:>12} {:>6} {:>8} {:<9} {}",
            t.token,
            String::from_utf8_lossy(entry.symbol_str()),
            index,
            listed,
            price(entry.mark.ticks),
            price(state.index_ticks),
            price(state.init_ticks),
            format!("{}/5", state.fresh_oracles),
            age,
            regime,
            flag_names(state.flags)
        ));
        rows.push(json!({
            "token": t.token, "perp": String::from_utf8_lossy(entry.symbol_str()), "entry": index,
            "listedOnChain": asset.is_some(), "listedByCalibration": t.listed,
            "orderbook": entry.market_account.to_string(), "assetId": entry.asset_id,
            "markTicks": entry.mark.ticks, "markSlot": entry.mark.slot, "markAgeSlots": age,
            "indexTicks": state.index_ticks, "initTicks": state.init_ticks, "maintTicks": state.maint_ticks,
            "markMicroUsd": entry.micro_usd_per_unit(entry.mark.ticks), "freshOracles": state.fresh_oracles,
            "regime": regime, "flags": flag_names(state.flags), "tickSize": entry.tick_size,
            "baseLotDecimals": entry.base_lot_decimals,
        }));
    }
    env.line("(prices in USD per unit; fresh = oracle writes at most 50 slots old; flags by the program's own price rules, vigil::valuation::price_state)");
    Ok(json!(rows))
}

/// `program-check`: the deployed binary against `VIGIL_PROGRAM_SHA256`.
pub fn program_check(env: &mut Env<'_>) -> CliResult<Value> {
    let genesis = chain::check_cluster(env.cluster, env.config)?;
    let info = chain::check_program(env.cluster, env.config)?;
    env.line("=== program-check ===");
    env.field(
        "cluster",
        format!("{} (genesis {genesis})", env.config.cluster()?.name()),
    );
    env.field("program", vigil::ID.to_string());
    env.field("ProgramData", info.program_data.to_string());
    env.field(
        "binary sha256",
        format!("{} (as configured)", encode_hex(&info.sha256)),
    );
    env.field(
        "ProgramData bytes after metadata",
        info.data_len.to_string(),
    );
    env.field(
        "ProgramData lamports",
        format!("{} SOL", sol(info.program_data_lamports)),
    );
    env.field("last deploy slot", info.last_deploy_slot.to_string());
    env.field(
        "upgrade authority",
        info.upgrade_authority
            .map_or("none (final)".into(), |a| a.to_string()),
    );
    Ok(json!({
        "sha256": encode_hex(&info.sha256), "programData": info.program_data.to_string(),
        "dataLen": info.data_len, "upgradeAuthority": info.upgrade_authority.map(|a| a.to_string()),
        "lastDeploySlot": info.last_deploy_slot,
    }))
}

/// `check-config`: the configuration against the chain, read only: the
/// cluster, the USDC mint (SPL Token, initialized, 6 decimals), Phoenix's
/// perp asset map and trader index headers, and whether the program and the
/// pool exist yet.
pub fn check_config(env: &mut Env<'_>) -> CliResult<Value> {
    let net = env.network.clone();
    env.line("=== check-config ===");
    let genesis = chain::check_cluster(env.cluster, env.config)?;
    env.field(
        "cluster",
        format!(
            "{} (genesis {genesis}): as configured",
            env.config.cluster()?.name()
        ),
    );
    let (owner, decimals) = chain::mint_info(env.cluster, &net.usdc_mint)?;
    if owner != phoenix_cpi::SPL_TOKEN_PROGRAM_ID || decimals != 6 {
        return Err(CliError::Chain(format!(
            "{} is not a 6-decimal SPL Token mint (owner {owner}, {decimals} decimals)",
            net.usdc_mint
        )));
    }
    env.field(
        "USDC mint",
        format!("{}: SPL Token, initialized, 6 decimals", net.usdc_mint),
    );
    let map = chain::perp_map(env.cluster, &net)?;
    let perps = chain::perp_entries(&map)?.len();
    env.field(
        "Phoenix perp asset map",
        format!("{}: {perps} perps", net.perp_asset_map),
    );
    env.field(
        "Phoenix trader index",
        format!(
            "GTI {} account(s), ATB {} account(s) (from the headers' num_arenas)",
            net.trader_index.global_trader_index.len(),
            net.trader_index.active_trader_buffer.len()
        ),
    );
    let vault = phoenix_cpi::find_global_vault(&net.phusd_mint).0;
    if vault != net.phusd_global_vault {
        return Err(CliError::Chain(
            "the PhUSD global vault is not the vault PDA of the PhUSD mint".into(),
        ));
    }
    let program = match chain::program_info(env.cluster) {
        Ok(p) => format!("deployed, sha256 {}", encode_hex(&p.sha256)),
        Err(e) => format!("not usable yet ({e})"),
    };
    env.field("program", program.clone());
    let pool = chain::pool(env.cluster, &net)?.is_some();
    env.field("pool", if pool { "exists" } else { "not created yet" });
    let table = crate::transaction::table_status(env.cluster, env.config.lookup_table.as_ref())?;
    env.field("lookup table", &table);
    Ok(
        json!({"genesis": genesis, "usdcMint": net.usdc_mint.to_string(), "perps": perps, "program": program, "pool": pool,
        "gti": net.trader_index.global_trader_index.len(), "atb": net.trader_index.active_trader_buffer.len(), "lookupTable": table}),
    )
}

/// `program-hash <so>`: the hash `VIGIL_PROGRAM_SHA256` must hold (local file only).
pub fn program_hash(path: &Path) -> CliResult<(String, usize)> {
    let bytes = std::fs::read(path)
        .map_err(|e| CliError::Input(format!("cannot read {}: {e}", path.display())))?;
    Ok((encode_hex(&chain::binary_hash(&bytes)), bytes.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_are_named() {
        assert_eq!(flag_names(0), "none");
        assert_eq!(
            flag_names(flag::STALE | flag::BORROWING_FROZEN),
            "STALE|BORROWING_FROZEN"
        );
    }
}
