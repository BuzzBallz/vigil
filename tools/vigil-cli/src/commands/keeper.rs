//! Keeper commands: `accrue`, `refresh-asset`, `rebalance-hedge`, `sweep`
//! (called until done or until a step fails), `liquidate` (with the hedge
//! trim in the same transaction).

use serde_json::json;
use solana_pubkey::Pubkey;
use vigil::state::MarginAccount;
use vigil::RecoveryState;
use vigil_ix::{MarginKeys, MarketKeys};

use super::{
    human, linked_entry, owner_items, pool_items, resolve_mint, spline_collection, token_account,
    usdc_account, usdc_watch,
};
use crate::chain::{self, held_mints};
use crate::cu::Kind;
use crate::error::{CliError, CliResult};
use crate::pipeline::{self, margin_labels, Action, Env, Outcome, WatchKind};
use crate::signer::SignerSource;
use crate::state::{StateItem, StateKind};
use crate::transaction::compile;
use crate::units::{parse_usdc, usdc};

/// The most transactions one `sweep` command sends.
pub const MAX_SWEEP_STEPS: usize = 16;

fn with_owner(mut action: Action, env: &Env<'_>, owner: &Pubkey, signer: &Pubkey) -> Action {
    for (k, v) in margin_labels(&env.network, owner, "owner") {
        action = action.label(k, &v);
    }
    for item in owner_items(&env.network, owner) {
        action = action.state(item);
    }
    for (label, key, kind) in usdc_watch(&env.network, signer) {
        action = action.watch(&label, key, kind);
    }
    for item in pool_items(&env.network) {
        action = action.state(item);
    }
    action
}

pub fn accrue(env: &mut Env<'_>) -> CliResult<Action> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    let pool = chain::require_pool(env.cluster, &net)?;
    let mut action = Action::new(
        "accrue",
        "bring the pool's books to the cluster's clock",
        json!({}),
    )
    .detail(
        "last accrual",
        format!("unix {}", pool.ledger.last_accrual_ts),
    )
    .ix(vigil_ix::accrue(&net, &signer), Kind::Accrue);
    for item in pool_items(&net) {
        action = action.state(item);
    }
    Ok(action)
}

pub fn refresh_asset(env: &mut Env<'_>, token: &str) -> CliResult<Action> {
    let net = env.network.clone();
    let mint = resolve_mint(env, token)?;
    chain::require_asset(env.cluster, &net, &mint)?;
    let asset = vigil_ix::asset_address(&net.pool().pool, &mint);
    Ok(Action::new(
        "refresh-asset",
        format!("store {token}'s current multiplier and corporate-action window"),
        json!({"token": token, "mint": mint.to_string()}),
    )
    .ix(vigil_ix::refresh_asset(&net, &mint), Kind::RefreshAsset)
    .state(StateItem::new("asset", asset, StateKind::Asset)))
}

/// The hedge account's base lots on the perp of `asset_id` (negative: short).
fn hedge_base_lots(env: &mut Env<'_>, owner: &Pubkey, asset_id: u32) -> CliResult<i64> {
    let keys = MarginKeys::derive(&env.network.pool().pool, owner);
    match env.cluster.get_account(&keys.hedge_trader)? {
        Some(a) => phoenix_cpi::trader_base_lots(&a.data, asset_id)
            .map_err(|e| CliError::Chain(format!("hedge account: {e:?}"))),
        None => Ok(0),
    }
}

fn rebalance_ix(
    env: &mut Env<'_>,
    owner: &Pubkey,
    mint: &Pubkey,
    held: &[Pubkey],
) -> CliResult<solana_instruction::Instruction> {
    let signer = env.config.signer()?;
    let asset = chain::require_asset(env.cluster, &env.network, mint)?;
    Ok(vigil_ix::rebalance_hedge_with(
        &env.network,
        &signer,
        &usdc_account(&env.network, &signer),
        owner,
        mint,
        &asset.perp,
        held,
    ))
}

pub fn rebalance_hedge(env: &mut Env<'_>, owner: &Pubkey, token: &str) -> CliResult<Action> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    let mint = resolve_mint(env, token)?;
    let asset = chain::require_asset(env.cluster, &net, &mint)?;
    let margin = chain::require_margin(env.cluster, &net, owner)?;
    let held = held_mints(&margin);
    let entry = linked_entry(env, &asset)?;
    let short = hedge_base_lots(env, owner, entry.asset_id)?;
    let floor = margin
        .positions
        .iter()
        .position(|p| p.mint == mint)
        .map(|slot| margin.hedge_floor_bps[slot]);
    let health = chain::view_health(
        env.cluster,
        &net,
        owner,
        &held,
        None,
        &signer,
        env.config.lookup_table.as_ref(),
    )?;
    let ix = rebalance_ix(env, owner, &mint, &held)?;
    let mut action = Action::new(
        "rebalance-hedge",
        format!("rebalance the hedge of {owner}'s {token} position (anyone may call; the program decides grow, top-up, shrink or nothing)"),
        json!({"owner": owner.to_string(), "token": token, "mint": mint.to_string()}),
    )
    .detail("perp", format!("{} (entry {})", String::from_utf8_lossy(entry.symbol_str()), asset.perp.perp_asset_index))
    .detail("short now", format!("{} base lots", -short.min(0)))
    .detail("carry floor", floor.map_or("no position: an orphaned short can only close".into(), |f| format!("{f} bps")))
    .detail(
        "health now",
        format!("healthy {} initial ok {} debt {} USDC", health.healthy, health.initial_ok, usdc(health.debt)),
    )
    .detail("hedge parameters", format!("slippage cap {} bps, fee {} bps", asset.hedge.max_slippage_bps, asset.hedge.rebalance_fee_bps))
    .ix(ix, Kind::RebalanceHedge);
    for (k, v) in super::asset_labels(&net, &asset, token) {
        action = action.label(k, &v);
    }
    action.positions = held.len();
    Ok(with_owner(action, env, owner, &signer))
}

/// The markets the trading account holds an entry on (position or resting
/// order), as `(map entry index, market accounts, base lots)`.
fn trading_markets(env: &mut Env<'_>, owner: &Pubkey) -> CliResult<Vec<(u32, MarketKeys, i64)>> {
    let keys = MarginKeys::derive(&env.network.pool().pool, owner);
    let trader = env
        .cluster
        .get_account(&keys.trade_trader)?
        .ok_or_else(|| CliError::Chain("no Phoenix trading account".into()))?;
    let map = chain::perp_map(env.cluster, &env.network)?;
    let mut out = Vec::new();
    for (index, entry) in chain::perp_entries(&map)? {
        if let Ok(Some((base, _))) = phoenix_cpi::trader_perp_entry(&trader.data, entry.asset_id) {
            out.push((
                index,
                MarketKeys {
                    orderbook: entry.market_account,
                    spline_collection: spline_collection(&entry.market_account),
                },
                base,
            ));
        }
    }
    Ok(out)
}

/// The next `sweep` step for an account, as an action.
pub fn sweep_step(
    env: &mut Env<'_>,
    owner: &Pubkey,
    after_c: bool,
) -> CliResult<Option<(Action, &'static str)>> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    let margin: MarginAccount = chain::require_margin(env.cluster, &net, owner)?;
    if !margin.linked {
        return Err(CliError::Refused(
            "the margin account is not linked: nothing to sweep".into(),
        ));
    }
    let held = held_mints(&margin);
    let (market, kind, step) = match margin.recovery {
        RecoveryState::Active => (
            None,
            Kind::SweepA,
            "A (check the condition, revoke the delegate)",
        ),
        RecoveryState::Sweeping => match trading_markets(env, owner)?.first() {
            Some((i, m, _)) => (
                Some((*i, *m)),
                Kind::SweepB,
                "B (cancel and close one market reduce-only)",
            ),
            None => (
                None,
                Kind::SweepC,
                "C (trading account flat: withdraw and repay)",
            ),
        },
        RecoveryState::Swept if after_c => return Ok(None),
        RecoveryState::Swept => (
            None,
            Kind::SweepC,
            "C again or write-off (the program decides)",
        ),
    };
    let mut action = Action::new(
        "sweep",
        format!("sweep {owner}'s margin account, step {step}"),
        json!({"owner": owner.to_string(), "market": market.map(|(i, _)| i)}),
    )
    .detail("recovery state", format!("{:?}", margin.recovery))
    .detail("step", step)
    .ix(vigil_ix::sweep(&net, &signer, owner, &held, market), kind);
    action.positions = held.len();
    Ok(Some((with_owner(action, env, owner, &signer), step)))
}

/// `sweep`: steps until the account is swept, or until a step fails. In a
/// dry run only the next step is simulated (the later ones depend on it).
pub fn sweep(
    env: &mut Env<'_>,
    owner: &Pubkey,
    send: bool,
    signer: &mut dyn FnMut() -> SignerSource,
) -> CliResult<Vec<Outcome>> {
    let mut outcomes = Vec::new();
    let mut after_c = false;
    let mut last_markets: Option<Vec<(u32, i64)>> = None;
    for _ in 0..MAX_SWEEP_STEPS {
        let state_before = chain::require_margin(env.cluster, &env.network, owner)?.recovery;
        let Some((action, step)) = sweep_step(env, owner, after_c)? else {
            env.line("sweep: done, the account is swept.");
            return Ok(outcomes);
        };
        // A step B that left the market unchanged would loop: stop.
        if step.starts_with('B') {
            let markets: Vec<(u32, i64)> = trading_markets(env, owner)?
                .iter()
                .map(|(i, _, b)| (*i, *b))
                .collect();
            if last_markets.as_ref() == Some(&markets) {
                return Err(CliError::Refused(format!(
                    "step B left the trading account unchanged ({markets:?}): stopping"
                )));
            }
            last_markets = Some(markets);
        }
        let outcome = pipeline::run(env, action, send, signer())?;
        outcomes.push(outcome);
        if !send {
            env.line("sweep: dry run of the next step only; the following steps depend on it.");
            return Ok(outcomes);
        }
        let state_after = chain::require_margin(env.cluster, &env.network, owner)?.recovery;
        if step.starts_with('C') && state_after == RecoveryState::Swept {
            after_c = true;
            if state_before == RecoveryState::Swept {
                env.line("sweep: the swept account's call is done.");
                return Ok(outcomes);
            }
        }
    }
    Err(CliError::Refused(format!(
        "sweep: still not done after {MAX_SWEEP_STEPS} steps"
    )))
}

/// Repay argument of `liquidate`: an amount, or the program's cap.
pub enum Repay {
    Cap,
    Amount(u64),
}

pub fn parse_repay(text: &str) -> CliResult<Repay> {
    if text == "cap" {
        Ok(Repay::Cap)
    } else {
        parse_usdc(text)
            .map(Repay::Amount)
            .map_err(|e| CliError::Refused(format!("repay: {e}")))
    }
}

/// Default `--cap-margin-bps` of `liquidate`: the cap less 0.5%.
pub const DEFAULT_CAP_MARGIN_BPS: u16 = 50;
/// The largest `--cap-margin-bps` accepted (10%).
pub const MAX_CAP_MARGIN_BPS: u16 = 1_000;

/// `--cap-margin-bps`: 0 (repay the cap exactly) to [`MAX_CAP_MARGIN_BPS`].
pub fn check_cap_margin_bps(bps: u16) -> CliResult<u16> {
    if bps > MAX_CAP_MARGIN_BPS {
        return Err(CliError::Refused(format!(
            "--cap-margin-bps {bps}: from 0 to {MAX_CAP_MARGIN_BPS}"
        )));
    }
    Ok(bps)
}

/// The cap less `bps`, rounded down, never below 1 atom (for a cap of at
/// least 1). The program computes the cap from the live price, which moves
/// between the probe and the send: on 7 Dec 2026 a cap probed at 1,229,222
/// atoms was 1,229,210 a second later, and a repayment of the probed cap
/// was refused 6117 for 12 atoms.
pub fn cap_less_margin(cap: u64, bps: u16) -> u64 {
    if cap == 0 {
        return 0;
    }
    let kept = u128::from(cap) * u128::from(10_000 - bps.min(10_000)) / 10_000;
    u64::try_from(kept).unwrap_or(cap).max(1)
}

/// What `--repay cap` repays, and which bound set it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapRepay {
    /// The cap less the margin (`margin_bps` may be 0: the cap exactly).
    Cap { amount: u64, margin_bps: u16 },
    /// The liquidator's USDC balance, below the cap less the margin: no margin.
    Balance { amount: u64 },
}

impl CapRepay {
    pub fn amount(self) -> u64 {
        match self {
            CapRepay::Cap { amount, .. } | CapRepay::Balance { amount } => amount,
        }
    }
}

/// `min(cap less the margin, balance)`. The balance is compared with the cap
/// after its margin: a balance between the two would meet the same moving
/// cap, so the margined cap is repaid. The margin applies only when the cap
/// is the bound.
pub fn choose_cap_repay(cap: u64, balance: u64, margin_bps: u16) -> CapRepay {
    let margined = cap_less_margin(cap, margin_bps);
    if balance < margined {
        CapRepay::Balance { amount: balance }
    } else {
        CapRepay::Cap {
            amount: margined,
            margin_bps,
        }
    }
}

/// The cap the program logs when a repayment is above it (6117).
fn logged_cap(logs: &[String]) -> Option<u64> {
    logs.iter()
        .find_map(|l| l.split("liquidation cap ").nth(1)?.trim().parse().ok())
}

/// `liquidate`: in `OPEN`, repay up to the cap and receive the collateral
/// with the bonus; when the hedge account is short on the asset's perp, a
/// `rebalance_hedge` in the same transaction trims the short. With `--repay
/// cap`, the repayment is the cap less `cap_margin_bps` when the cap is the
/// bound (see [`choose_cap_repay`]).
pub fn liquidate(
    env: &mut Env<'_>,
    owner: &Pubkey,
    token: &str,
    repay: Repay,
    trim: bool,
    cap_margin_bps: u16,
) -> CliResult<Action> {
    let cap_margin_bps = check_cap_margin_bps(cap_margin_bps)?;
    let signer = env.config.signer()?;
    let net = env.network.clone();
    let mint = resolve_mint(env, token)?;
    let asset = chain::require_asset(env.cluster, &net, &mint)?;
    let margin = chain::require_margin(env.cluster, &net, owner)?;
    let held = held_mints(&margin);
    let position = margin
        .positions
        .iter()
        .find(|p| p.mint == mint)
        .map(|p| p.amount)
        .ok_or_else(|| CliError::Refused(format!("{owner} holds no {token}")))?;
    let liquidator_usdc = usdc_account(&net, &signer);
    let collateral_account = token_account(&signer, &mint, &asset.token_program);
    let create = env.cluster.get_account(&collateral_account)?.is_none();
    let create_ix =
        vigil_ix::create_ata_idempotent_for(&signer, &signer, &mint, &asset.token_program);
    let liquidate_ix = |amount: u64| {
        vigil_ix::liquidate(
            &net,
            &signer,
            &liquidator_usdc,
            &collateral_account,
            owner,
            &mint,
            &asset.token_program,
            &held,
            amount,
        )
    };
    let keys = MarginKeys::derive(&net.pool().pool, owner);
    // Probe: the cap (from the program's own refusal), and the positions
    // the liquidation leaves (for the trim's account list).
    let probe = |env: &mut Env<'_>,
                 amount: u64,
                 trim: Option<&solana_instruction::Instruction>|
     -> CliResult<crate::cluster::Simulation> {
        let mut ixs = Vec::new();
        if create {
            ixs.push(create_ix.clone());
        }
        ixs.push(liquidate_ix(amount));
        let mut kinds = vec![Kind::CreateTokenAccount, Kind::Liquidate];
        if let Some(ix) = trim {
            ixs.push(ix.clone());
            kinds.push(Kind::RebalanceHedge);
        }
        let blockhash = env.cluster.latest_blockhash()?;
        let limit = crate::cu::transaction_limit(&kinds, held.len());
        let compiled = compile(
            env.cluster,
            env.config.lookup_table.as_ref(),
            &ixs,
            limit,
            &signer,
            &blockhash,
        )?;
        env.cluster.simulate(&compiled.tx, &[keys.margin_account])
    };
    // The liquidator pays from its USDC account: a repayment above what it
    // holds fails inside the token transfer, which the program cannot name.
    let balance = chain::token_balance(env.cluster, &liquidator_usdc)?.unwrap_or(0);
    let mut cap_note = None;
    let mut logged: Option<(u64, CapRepay)> = None;
    let amount = match repay {
        Repay::Amount(a) => {
            if a > balance {
                return Err(CliError::Refused(format!(
                    "repay {} USDC: the liquidator's USDC account {liquidator_usdc} holds {} USDC",
                    usdc(a),
                    usdc(balance)
                )));
            }
            a
        }
        Repay::Cap => {
            let debt = super::borrower::debt_now(env, &margin)?;
            let sim = probe(env, debt.saturating_mul(2).max(1), None)?;
            let cap = match (sim.error, logged_cap(&sim.logs)) {
                (_, Some(cap)) => cap,
                (None, None) => debt.saturating_mul(2).max(1),
                (Some(_), None) => {
                    return Err(CliError::SimulationFailed {
                        error: format!(
                            "liquidation refused before the cap was computed: {}",
                            sim.custom_error
                                .and_then(|(_, c)| crate::idl::error(c))
                                .map_or("see the logs".to_string(), |(n, m)| format!("{n}: {m}"))
                        ),
                        logs: sim.logs,
                    })
                }
            };
            if balance == 0 {
                return Err(CliError::Refused(format!(
                    "the program's cap is {} USDC, but the liquidator's USDC account {liquidator_usdc} holds nothing",
                    usdc(cap)
                )));
            }
            let chosen = choose_cap_repay(cap, balance, cap_margin_bps);
            cap_note = Some(match chosen {
                CapRepay::Balance { amount } => format!(
                    "the program's cap is {} USDC; the liquidator's USDC account holds {} USDC: repaying what it holds (no cap margin)",
                    usdc(cap),
                    usdc(amount)
                ),
                CapRepay::Cap { margin_bps: 0, .. } => format!(
                    "the program's cap is {} USDC: repaying it exactly (--cap-margin-bps 0, no margin)",
                    usdc(cap)
                ),
                CapRepay::Cap { amount, margin_bps } => format!(
                    "the program's cap is {} USDC; cap margin applied ({margin_bps} bps, --cap-margin-bps): repaying {} USDC",
                    usdc(cap),
                    usdc(amount)
                ),
            });
            logged = Some((cap, chosen));
            chosen.amount()
        }
    };
    let sim = probe(env, amount, None)?;
    let held_after = sim
        .post_accounts
        .first()
        .and_then(|(_, a)| a.as_ref())
        .and_then(|a| {
            chain::decode_vigil::<MarginAccount>(a, &keys.margin_account, "margin account").ok()
        })
        .map(|m| held_mints(&m))
        .unwrap_or_else(|| held.clone());
    let entry = linked_entry(env, &asset)?;
    let short = hedge_base_lots(env, owner, entry.asset_id)?;
    // The trim is a `rebalance_hedge` after the liquidation. When the
    // liquidation leaves the short within the floor and the margin within
    // tolerance (a partial liquidation of a lightly hedged position), the
    // program refuses that rebalance with `NothingToRebalance`, which would
    // refuse the liquidation with it: probe the whole transaction and leave
    // the trim out in that case only.
    let trim_ix = if trim && short < 0 {
        Some(rebalance_ix(env, owner, &mint, &held_after)?)
    } else {
        None
    };
    let mut trim_note = None;
    let trim_ix = match trim_ix {
        Some(ix) => {
            let with_trim = probe(env, amount, Some(&ix))?;
            let last = u8::try_from(usize::from(create) + 2).unwrap_or(u8::MAX);
            let nothing = vigil_ix::error_code(vigil::error::VigilError::NothingToRebalance);
            if with_trim.custom_error == Some((last, nothing)) {
                trim_note = Some(
                    "left out: after this liquidation the program has nothing to rebalance (6096 NothingToRebalance)",
                );
                None
            } else {
                Some(ix)
            }
        }
        None => None,
    };
    let do_trim = trim_ix.is_some();
    let mut action = Action::new(
        "liquidate",
        format!(
            "liquidate {owner}'s {token}: repay {} USDC, receive the collateral with the {} bps bonus{}",
            usdc(amount),
            asset.hedge.liq_bonus_bps,
            if do_trim { ", then trim the hedge in the same transaction" } else { "" }
        ),
        json!({
            "owner": owner.to_string(),
            "token": token,
            "mint": mint.to_string(),
            "repayAtoms": amount.to_string(),
            "trim": do_trim,
            "capAtoms": logged.map(|(cap, _)| cap.to_string()),
            "capMarginBps": logged.map(|(_, chosen)| match chosen {
                CapRepay::Cap { margin_bps, .. } => margin_bps,
                CapRepay::Balance { .. } => 0,
            }),
        }),
    )
    .detail("repay", format!("{} USDC from {liquidator_usdc}", usdc(amount)))
    .detail(
        "repay bound",
        cap_note.unwrap_or_else(|| match repay {
            Repay::Cap => "the program's cap".to_string(),
            Repay::Amount(_) => "the amount asked (no cap margin)".to_string(),
        }),
    )
    .detail("position", format!("{} {token}", human(position, asset.decimals)))
    .detail(
        "hedge short",
        format!(
            "{} base lots{}",
            -short.min(0),
            match (do_trim, trim_note) {
                (true, _) => ": trimmed by rebalance_hedge".to_string(),
                (false, Some(note)) => format!("; trim {note}"),
                (false, None) => String::new(),
            }
        ),
    )
    .usdc("repay amount", amount)
    .watch("liquidator collateral account", collateral_account, WatchKind::Token(asset.decimals));
    if create {
        action = action.ix(create_ix, Kind::CreateTokenAccount);
    }
    action = action.ix(liquidate_ix(amount), Kind::Liquidate);
    if let Some(ix) = trim_ix {
        action = action.ix(ix, Kind::RebalanceHedge);
    }
    for (k, v) in super::asset_labels(&net, &asset, token) {
        action = action.label(k, &v);
    }
    action = action.label(collateral_account, "liquidator's collateral account");
    action.positions = held.len();
    let action = action.state(StateItem::new(
        "asset",
        vigil_ix::asset_address(&net.pool().pool, &mint),
        StateKind::Asset,
    ));
    Ok(with_owner(action, env, owner, &signer))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The caps of 7 Dec 2026 on mainnet: probed at 1,229,222 atoms, met a
    /// second later at 1,229,210.
    const PROBED: u64 = 1_229_222;
    const MET: u64 = 1_229_210;

    #[test]
    fn the_margin_is_taken_off_the_cap_rounded_down() {
        // 1,229,222 x 9,950 / 10,000 = 1,223,075.889
        assert_eq!(cap_less_margin(PROBED, 50), 1_223_075);
        assert_eq!(cap_less_margin(PROBED, 0), PROBED);
        // 199 x 9,950 / 10,000 = 198.005
        assert_eq!(cap_less_margin(199, 50), 198);
        assert_eq!(cap_less_margin(10_000, 1_000), 9_000);
        assert_eq!(
            cap_less_margin(u64::MAX, 50),
            (u128::from(u64::MAX) * 9_950 / 10_000) as u64
        );
    }

    #[test]
    fn the_margin_never_leaves_less_than_one_atom() {
        assert_eq!(cap_less_margin(1, 50), 1);
        assert_eq!(cap_less_margin(1, 1_000), 1);
        assert_eq!(cap_less_margin(0, 50), 0);
    }

    #[test]
    fn with_the_default_margin_the_repayment_of_7_dec_is_below_the_cap_met() {
        let chosen = choose_cap_repay(PROBED, 50 * 1_000_000, DEFAULT_CAP_MARGIN_BPS);
        assert_eq!(
            chosen,
            CapRepay::Cap {
                amount: 1_223_075,
                margin_bps: 50
            }
        );
        assert!(chosen.amount() <= MET);
        // Margin 0 is the old behaviour: the probed cap, above the cap met.
        let exact = choose_cap_repay(PROBED, 50 * 1_000_000, 0);
        assert_eq!(
            exact,
            CapRepay::Cap {
                amount: PROBED,
                margin_bps: 0
            }
        );
        assert!(exact.amount() > MET);
    }

    #[test]
    fn a_balance_below_the_margined_cap_is_repaid_without_margin() {
        assert_eq!(
            choose_cap_repay(PROBED, 1_000_000, 50),
            CapRepay::Balance { amount: 1_000_000 }
        );
        // Between the margined cap and the cap: the margined cap binds.
        assert_eq!(
            choose_cap_repay(PROBED, 1_225_000, 50),
            CapRepay::Cap {
                amount: 1_223_075,
                margin_bps: 50
            }
        );
        // A tie goes to the cap.
        assert_eq!(
            choose_cap_repay(PROBED, 1_223_075, 50),
            CapRepay::Cap {
                amount: 1_223_075,
                margin_bps: 50
            }
        );
    }

    #[test]
    fn the_margin_option_is_validated() {
        assert_eq!(check_cap_margin_bps(0).ok(), Some(0));
        assert_eq!(check_cap_margin_bps(50).ok(), Some(50));
        assert_eq!(check_cap_margin_bps(1_000).ok(), Some(1_000));
        let refused = check_cap_margin_bps(1_001).expect_err("above 1,000");
        assert!(
            refused
                .to_string()
                .contains("--cap-margin-bps 1001: from 0 to 1000"),
            "{refused}"
        );
        assert!(check_cap_margin_bps(u16::MAX).is_err());
    }

    #[test]
    fn the_cap_is_read_from_the_programs_log_line() {
        let logs = vec![
            "Program log: Instruction: Liquidate".to_string(),
            "Program log: liquidation cap 8645650000".to_string(),
        ];
        assert_eq!(logged_cap(&logs), Some(8_645_650_000));
        assert_eq!(logged_cap(&logs[..1]), None);
    }
}
