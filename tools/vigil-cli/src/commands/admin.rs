//! Admin commands: the pool, its lending parameters and caps, the calendar,
//! listing an asset from the calibration, its weights and hedge parameters,
//! valuation guards, the allowlist, the pool switches, the admin transfer.

use serde_json::json;
use solana_pubkey::Pubkey;
use vigil::state::{AssetStatus, LendingParams, PerpLink, ValuationKind};
use vigil::ListAssetParams;

use super::{human, pool_items, resolve_mint};
use crate::chain;
use crate::cu::Kind;
use crate::error::{CliError, CliResult};
use crate::inputs::{load_calendar, load_risk_params};
use crate::pipeline::{margin_labels, Action, Env};
use crate::state::{StateItem, StateKind};
use crate::units::usdc;

/// The signer must be the pool admin.
fn require_admin(env: &mut Env<'_>) -> CliResult<Pubkey> {
    let signer = env.config.signer()?;
    let pool = chain::require_pool(env.cluster, &env.network)?;
    if pool.admin != signer {
        return Err(CliError::Refused(format!(
            "the pool admin is {}, not the signer {signer}",
            pool.admin
        )));
    }
    Ok(signer)
}

pub fn init_pool(env: &mut Env<'_>) -> CliResult<Action> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    if chain::pool(env.cluster, &net)?.is_some() {
        return Err(CliError::Refused(format!(
            "the pool {} already exists",
            net.pool().pool
        )));
    }
    let program = chain::program_info(env.cluster)?;
    if program.upgrade_authority != Some(signer) {
        return Err(CliError::Refused(format!(
            "init_pool is reserved to the program's upgrade authority ({}), not the signer {signer}",
            program
                .upgrade_authority
                .map_or("none: deployed final".into(), |a| a.to_string())
        )));
    }
    let mut action = Action::new(
        "init-pool",
        "create the USDC pool, its USDC vault and PhUSD transit (guarded, launch lending parameters: 200 USDC lending cap, no borrowing until the caps are raised)",
        json!({}),
    )
    .detail("pool", net.pool().pool.to_string())
    .detail("USDC mint", net.usdc_mint.to_string())
    .detail("admin (becomes)", signer.to_string())
    .ix(vigil_ix::init_pool(&net, &signer), Kind::InitPool);
    for item in pool_items(&net) {
        action = action.state(item);
    }
    Ok(action)
}

/// Lending parameters and caps; every field not given keeps its current value.
#[derive(Clone, Debug, Default)]
pub struct LendingArgs {
    pub max_total_lent: Option<u64>,
    pub max_total_debt: Option<u64>,
    pub max_debt_per_account: Option<u64>,
    pub max_utilisation_bps: Option<u16>,
    pub base_rate_bps: Option<u16>,
    pub slope_below_bps: Option<u16>,
    pub kink_utilisation_bps: Option<u16>,
    pub slope_above_bps: Option<u16>,
    pub reserve_factor_bps: Option<u16>,
    pub sweep_slippage_bps: Option<u16>,
}

pub fn set_lending(env: &mut Env<'_>, args: &LendingArgs) -> CliResult<Action> {
    let signer = require_admin(env)?;
    let net = env.network.clone();
    let old = chain::require_pool(env.cluster, &net)?.lending;
    let mut new: LendingParams = old;
    new.max_total_lent = args.max_total_lent.unwrap_or(old.max_total_lent);
    new.max_total_debt = args.max_total_debt.unwrap_or(old.max_total_debt);
    new.max_debt_per_account = args
        .max_debt_per_account
        .unwrap_or(old.max_debt_per_account);
    new.max_utilisation_bps = args.max_utilisation_bps.unwrap_or(old.max_utilisation_bps);
    new.curve.base_rate_bps = args.base_rate_bps.unwrap_or(old.curve.base_rate_bps);
    new.curve.slope_below_bps = args.slope_below_bps.unwrap_or(old.curve.slope_below_bps);
    new.curve.kink_utilisation_bps = args
        .kink_utilisation_bps
        .unwrap_or(old.curve.kink_utilisation_bps);
    new.curve.slope_above_bps = args.slope_above_bps.unwrap_or(old.curve.slope_above_bps);
    new.reserve_factor_bps = args.reserve_factor_bps.unwrap_or(old.reserve_factor_bps);
    new.sweep_slippage_bps = args.sweep_slippage_bps.unwrap_or(old.sweep_slippage_bps);
    if new == old {
        return Err(CliError::Refused(
            "nothing to change: give at least one new value".into(),
        ));
    }
    let change = |a: u64, b: u64| {
        if a == b {
            usdc(a)
        } else {
            format!("{} -> {}", usdc(a), usdc(b))
        }
    };
    let bps = |a: u16, b: u16| {
        if a == b {
            format!("{a} bps")
        } else {
            format!("{a} -> {b} bps")
        }
    };
    let mut action = Action::new(
        "set-lending",
        "set the pool's lending parameters and caps (accrues at the old ones first)",
        json!({
            "maxTotalLent": new.max_total_lent.to_string(),
            "maxTotalDebt": new.max_total_debt.to_string(),
            "maxDebtPerAccount": new.max_debt_per_account.to_string(),
            "maxUtilisationBps": new.max_utilisation_bps,
            "curve": [new.curve.base_rate_bps, new.curve.slope_below_bps, new.curve.kink_utilisation_bps, new.curve.slope_above_bps],
            "reserveFactorBps": new.reserve_factor_bps,
            "sweepSlippageBps": new.sweep_slippage_bps,
        }),
    )
    .detail("max total lent (USDC)", change(old.max_total_lent, new.max_total_lent))
    .detail("max total debt (USDC)", change(old.max_total_debt, new.max_total_debt))
    .detail("max debt per account (USDC)", change(old.max_debt_per_account, new.max_debt_per_account))
    .detail("borrowing ceiling (utilisation)", bps(old.max_utilisation_bps, new.max_utilisation_bps))
    .detail(
        "rate curve base/below/kink/above",
        format!(
            "{}/{}/{}/{} -> {}/{}/{}/{} bps",
            old.curve.base_rate_bps, old.curve.slope_below_bps, old.curve.kink_utilisation_bps, old.curve.slope_above_bps,
            new.curve.base_rate_bps, new.curve.slope_below_bps, new.curve.kink_utilisation_bps, new.curve.slope_above_bps
        ),
    )
    .detail("reserve factor", bps(old.reserve_factor_bps, new.reserve_factor_bps))
    .detail("sweep slippage cap", bps(old.sweep_slippage_bps, new.sweep_slippage_bps))
    .ix(vigil_ix::set_lending_params(&net, &signer, new), Kind::SetLendingParams);
    for item in pool_items(&net) {
        action = action.state(item);
    }
    Ok(action)
}

pub fn init_calendar(env: &mut Env<'_>) -> CliResult<Action> {
    let signer = require_admin(env)?;
    let net = env.network.clone();
    let dates = load_calendar(&env.config.calendar_path)?;
    let calendar = vigil_ix::calendar_address(&net.pool().pool);
    if env.cluster.get_account(&calendar)?.is_some() {
        return Err(CliError::Refused(format!(
            "the calendar {calendar} already exists"
        )));
    }
    Ok(Action::new(
        "init-calendar",
        "create the pool's NYSE calendar from the committed file",
        json!({"firstDay": dates.first_iso, "lastDay": dates.last_iso, "closures": dates.closures, "earlyCloses": dates.early_closes}),
    )
    .detail("coverage", format!("{} to {}", dates.first_iso, dates.last_iso))
    .detail(
        "dates",
        format!("{} full closures, {} early closes (13:00 ET)", dates.closures.len(), dates.early_closes.len()),
    )
    .ix(
        vigil_ix::init_calendar(
            &net,
            &signer,
            dates.first_day,
            dates.last_day,
            dates.closures.clone(),
            dates.early_closes.clone(),
        ),
        Kind::InitCalendar,
    )
    .state(StateItem::new("calendar", calendar, StateKind::Calendar)))
}

/// `list-asset`: a token of the calibration, on the perp the calibration
/// names (or `perp_override`, e.g. a fixture perp in a test), with a cap in
/// the token's own units.
pub fn list_asset(
    env: &mut Env<'_>,
    token: &str,
    perp_override: Option<&str>,
    cap: &str,
) -> CliResult<Action> {
    let signer = require_admin(env)?;
    let net = env.network.clone();
    let rp = load_risk_params(&env.config.risk_params_path)?;
    let t = rp.token(token)?.clone();
    if !t.listed {
        return Err(CliError::Refused(format!(
            "{} is not listed by the calibration (listing rule): refused",
            t.token
        )));
    }
    if chain::asset(env.cluster, &net, &t.mint)?.is_some() {
        return Err(CliError::Refused(format!("{} is already listed", t.token)));
    }
    let (token_program, decimals) = chain::mint_info(env.cluster, &t.mint)?;
    if decimals != t.decimals {
        return Err(CliError::Refused(format!(
            "{}: the mint has {decimals} decimals on chain, the calibration says {}",
            t.token, t.decimals
        )));
    }
    let cap_raw = super::parse_amount_or_all(cap, decimals)?
        .ok_or_else(|| CliError::Refused("the cap must be an amount, not all".into()))?;
    let symbol = perp_override.unwrap_or(&t.perp);
    let map = chain::perp_map(env.cluster, &net)?;
    let (index, entry) = chain::perp_by_symbol(&map, symbol)?;
    let orderbook = entry.market_account;
    let spline = super::spline_collection(&orderbook);
    let params = ListAssetParams {
        class: t.class(),
        issuer_id: t.issuer_id(),
        valuation: ValuationKind::PhoenixIndex {
            perp_asset_index: index,
        },
        perp: PerpLink {
            perp_asset_index: index,
            orderbook,
            spline_collection: spline,
        },
        cap_raw,
    };
    let asset = vigil_ix::asset_address(&net.pool().pool, &t.mint);
    Ok(Action::new(
        "list-asset",
        format!("list {} as collateral on Phoenix's {symbol} perp (weights all zero until set-weights)", t.token),
        json!({"token": t.token, "mint": t.mint.to_string(), "perp": symbol, "perpAssetIndex": index, "capRaw": cap_raw.to_string()}),
    )
    .detail("token", format!("{} ({}, {}, {} decimals)", t.token, t.mint, t.issuer, decimals))
    .detail("token program", token_program.to_string())
    .detail("perp", format!("{symbol}, map entry {index}, orderbook {orderbook}, spline collection {spline}"))
    .detail("deposit cap", format!("{} {}", human(cap_raw, decimals), t.token))
    .label(asset, &format!("{} asset", t.token))
    .label(t.mint, &format!("{} mint", t.token))
    .ix(vigil_ix::list_asset(&net, &signer, &t.mint, params), Kind::ListAsset)
    .state(StateItem::new("asset", asset, StateKind::Asset)))
}

/// `set-weights`: the token's weight table and hedge parameters from the
/// calibration, with the file's version and hash.
pub fn set_weights(
    env: &mut Env<'_>,
    token: &str,
    max_slippage_bps: u16,
    rebalance_fee_bps: u16,
) -> CliResult<Action> {
    let path = env.config.risk_params_path.clone();
    set_weights_from(env, token, max_slippage_bps, rebalance_fee_bps, &path)
}

/// `set-weights --risk-params <FILE>`: the same, from another calibration
/// file than `risk/out/risk-params.json` (a version that lowers or restores
/// a weight table, `scripts/mainnet/monday/`). The file is held to the same
/// rules: a canonical hash, a version not below the pool's.
pub fn set_weights_from(
    env: &mut Env<'_>,
    token: &str,
    max_slippage_bps: u16,
    rebalance_fee_bps: u16,
    risk_params: &std::path::Path,
) -> CliResult<Action> {
    let signer = require_admin(env)?;
    let net = env.network.clone();
    let rp = load_risk_params(risk_params)?;
    let t = rp.token(token)?.clone();
    let table = t.table.ok_or_else(|| {
        CliError::Refused(format!("{} has no weight table (not listed)", t.token))
    })?;
    chain::require_asset(env.cluster, &net, &t.mint)?;
    let pool = chain::require_pool(env.cluster, &net)?;
    if pool.risk_params_version > rp.version {
        return Err(CliError::Refused(format!(
            "the pool holds risk parameters version {}, the file is version {}",
            pool.risk_params_version, rp.version
        )));
    }
    if pool.risk_params_version == rp.version && pool.risk_params_hash != rp.hash {
        return Err(CliError::Refused(format!(
            "the pool holds version {} with another hash: the file changed without a new version",
            rp.version
        )));
    }
    let hedge = t.hedge(max_slippage_bps, rebalance_fee_bps);
    let asset = vigil_ix::asset_address(&net.pool().pool, &t.mint);
    let rows = crate::inputs::ROW_ORDER
        .iter()
        .enumerate()
        .map(|(i, r)| {
            format!(
                "{r} {}/{} hedged {}/{} margin {}/{}",
                table.rows[i].tiers[0].initial,
                table.rows[i].tiers[0].maintenance,
                table.rows[i].hedged.initial,
                table.rows[i].hedged.maintenance,
                hedge.margin_bps[i].initial,
                hedge.margin_bps[i].maintenance
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    Ok(Action::new(
        "set-weights",
        format!("write {}'s weight table and hedge parameters from the calibration", t.token),
        json!({"token": t.token, "riskParamsVersion": rp.version, "riskParamsHash": rp.hash_hex, "maxSlippageBps": max_slippage_bps, "rebalanceFeeBps": rebalance_fee_bps}),
    )
    .detail("calibration", format!("version {}, {} , hash {}", rp.version, rp.calibration_date, rp.hash_hex))
    .detail("calibration file", risk_params.display().to_string())
    .detail("tier 0 initial/maintenance (bps)", rows)
    .detail(
        "size thresholds (USD)",
        format!("{} / {}", usdc(table.size_thresholds_usd[0]), usdc(table.size_thresholds_usd[1])),
    )
    .detail(
        "hedge policy (not in the file)",
        format!("slippage cap {max_slippage_bps} bps, rebalance fee {rebalance_fee_bps} bps; liquidation bonus {} bps", hedge.liq_bonus_bps),
    )
    .label(asset, &format!("{} asset", t.token))
    .ix(
        vigil_ix::set_weight_table(&net, &signer, &t.mint, table, rp.version, rp.hash, hedge),
        Kind::SetWeightTable,
    )
    .state(StateItem::new("asset", asset, StateKind::Asset))
    .state(StateItem::new("pool", net.pool().pool, StateKind::Pool)))
}

pub fn set_guards(
    env: &mut Env<'_>,
    token: &str,
    deviation: u16,
    band: u16,
    corporate: u16,
) -> CliResult<Action> {
    let signer = require_admin(env)?;
    let net = env.network.clone();
    let mint = resolve_mint(env, token)?;
    let a = chain::require_asset(env.cluster, &net, &mint)?;
    let asset = vigil_ix::asset_address(&net.pool().pool, &mint);
    Ok(Action::new(
        "set-guards",
        format!("set the valuation guards of {token}"),
        json!({"token": token, "deviationLimitBps": deviation, "bandMarginBps": band, "corporateActionThresholdBps": corporate}),
    )
    .detail(
        "deviation / band margin / corporate action",
        format!(
            "{}/{}/{} -> {deviation}/{band}/{corporate} bps",
            a.deviation_limit_bps, a.band_margin_bps, a.corporate_action_threshold_bps
        ),
    )
    .ix(vigil_ix::set_valuation_guards(&net, &signer, &mint, deviation, band, corporate), Kind::SetValuationGuards)
    .state(StateItem::new("asset", asset, StateKind::Asset)))
}

pub fn set_asset_config(
    env: &mut Env<'_>,
    token: &str,
    cap: Option<&str>,
    deposits_paused: Option<bool>,
    borrowing_frozen: Option<bool>,
    delisted: Option<bool>,
) -> CliResult<Action> {
    let signer = require_admin(env)?;
    let net = env.network.clone();
    let mint = resolve_mint(env, token)?;
    let a = chain::require_asset(env.cluster, &net, &mint)?;
    let cap_raw = match cap {
        Some(text) => super::parse_amount_or_all(text, a.decimals)?
            .ok_or_else(|| CliError::Refused("the cap must be an amount".into()))?,
        None => a.cap_raw,
    };
    let status = AssetStatus {
        deposits_paused: deposits_paused.unwrap_or(a.status.deposits_paused),
        borrowing_frozen: borrowing_frozen.unwrap_or(a.status.borrowing_frozen),
        delisted: delisted.unwrap_or(a.status.delisted),
    };
    let asset = vigil_ix::asset_address(&net.pool().pool, &mint);
    Ok(Action::new(
        "set-asset-config",
        format!("set {token}'s status and deposit cap"),
        json!({"token": token, "capRaw": cap_raw.to_string(), "depositsPaused": status.deposits_paused, "borrowingFrozen": status.borrowing_frozen, "delisted": status.delisted}),
    )
    .detail("deposit cap", format!("{} -> {}", human(a.cap_raw, a.decimals), human(cap_raw, a.decimals)))
    .detail(
        "deposits paused / borrowing frozen / delisted",
        format!(
            "{}/{}/{} -> {}/{}/{}",
            a.status.deposits_paused, a.status.borrowing_frozen, a.status.delisted,
            status.deposits_paused, status.borrowing_frozen, status.delisted
        ),
    )
    .ix(vigil_ix::set_asset_config(&net, &signer, &mint, status, cap_raw), Kind::SetAssetConfig)
    .state(StateItem::new("asset", asset, StateKind::Asset)))
}

pub fn allow(env: &mut Env<'_>, owner: &Pubkey) -> CliResult<Action> {
    let signer = require_admin(env)?;
    let net = env.network.clone();
    let allowed = vigil_ix::allowed_address(&net.pool().pool, owner);
    if env.cluster.get_account(&allowed)?.is_some() {
        return Err(CliError::Refused(format!("{owner} is already allowlisted")));
    }
    let mut action = Action::new(
        "allow",
        format!("allowlist {owner} (lend, open a margin account, deposit, borrow while the pool is guarded)"),
        json!({"owner": owner.to_string()}),
    )
    .ix(vigil_ix::allow_owner(&net, &signer, owner), Kind::AllowOwner)
    .state(StateItem::new("allowlist entry", allowed, StateKind::Allowed));
    for (k, v) in margin_labels(&net, owner, "allowed owner") {
        action = action.label(k, &v);
    }
    Ok(action)
}

pub fn revoke(env: &mut Env<'_>, owner: &Pubkey) -> CliResult<Action> {
    let signer = require_admin(env)?;
    let net = env.network.clone();
    let allowed = vigil_ix::allowed_address(&net.pool().pool, owner);
    if env.cluster.get_account(&allowed)?.is_none() {
        return Err(CliError::Refused(format!("{owner} is not allowlisted")));
    }
    Ok(Action::new(
        "revoke",
        format!("close {owner}'s allowlist entry (rent back to the admin; blocks new deposits, lending and borrowing while guarded, never withdrawals or repayments)"),
        json!({"owner": owner.to_string()}),
    )
    .ix(vigil_ix::revoke_owner(&net, &signer, owner), Kind::RevokeOwner)
    .state(StateItem::new("allowlist entry", allowed, StateKind::Allowed)))
}

pub fn set_switches(
    env: &mut Env<'_>,
    guarded: Option<bool>,
    deposits_paused: Option<bool>,
    borrowing_paused: Option<bool>,
) -> CliResult<Action> {
    let signer = require_admin(env)?;
    let net = env.network.clone();
    let pool = chain::require_pool(env.cluster, &net)?;
    let new = (
        guarded.unwrap_or(pool.guarded),
        deposits_paused.unwrap_or(pool.deposits_paused),
        borrowing_paused.unwrap_or(pool.borrowing_paused),
    );
    Ok(Action::new(
        "set-switches",
        "set the pool's switches",
        json!({"guarded": new.0, "depositsPaused": new.1, "borrowingPaused": new.2}),
    )
    .detail(
        "guarded / deposits paused / borrowing paused",
        format!(
            "{}/{}/{} -> {}/{}/{}",
            pool.guarded, pool.deposits_paused, pool.borrowing_paused, new.0, new.1, new.2
        ),
    )
    .ix(
        vigil_ix::set_pool_switches(&net, &signer, new.0, new.1, new.2),
        Kind::SetPoolSwitches,
    )
    .state(StateItem::new("pool", net.pool().pool, StateKind::Pool)))
}

pub fn propose_admin(env: &mut Env<'_>, new_admin: &Pubkey) -> CliResult<Action> {
    let signer = require_admin(env)?;
    let net = env.network.clone();
    Ok(Action::new(
        "propose-admin",
        if *new_admin == Pubkey::default() {
            "cancel the pending admin proposal".to_string()
        } else {
            format!("propose {new_admin} as pool admin (it must accept-admin; the signer stays admin until then)")
        },
        json!({"newAdmin": new_admin.to_string()}),
    )
    .ix(vigil_ix::propose_admin(&net, &signer, new_admin), Kind::ProposeAdmin)
    .state(StateItem::new("pool", net.pool().pool, StateKind::Pool)))
}

pub fn accept_admin(env: &mut Env<'_>) -> CliResult<Action> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    let pool = chain::require_pool(env.cluster, &net)?;
    if pool.pending_admin != signer {
        return Err(CliError::Refused(format!(
            "the pending admin is {}, not the signer {signer}",
            pool.pending_admin
        )));
    }
    Ok(
        Action::new("accept-admin", "accept the pool admin role", json!({}))
            .detail("admin", format!("{} -> {signer}", pool.admin))
            .ix(vigil_ix::accept_admin(&net, &signer), Kind::AcceptAdmin)
            .state(StateItem::new("pool", net.pool().pool, StateKind::Pool)),
    )
}
