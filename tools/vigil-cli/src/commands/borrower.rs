//! Borrower commands: open the margin account, link the two Phoenix
//! accounts, deposit and withdraw collateral, borrow, repay, take cash out
//! of the trading account, the carry floor, and taking the delegation back.

use serde_json::json;
use solana_pubkey::Pubkey;
use vigil::state::MarginAccount;
use vigil_ix::MarginKeys;

use super::{
    collateral_value, human, linked_entry, owner_items, parse_amount_or_all, pool_items,
    resolve_mint, token_account, usdc_account, usdc_watch,
};
use crate::chain::{self, held_mints};
use crate::cu::Kind;
use crate::error::{CliError, CliResult};
use crate::pipeline::{margin_labels, Action, Env, WatchKind};
use crate::state::{StateItem, StateKind};
use crate::units::{parse_usdc, usdc};

const WAD: u128 = 1_000_000_000_000_000_000;

/// Slack added to `repay all` so that interest accrued between the
/// simulation and the landing is covered; the program caps a repayment at
/// the debt, so the excess never leaves the source.
pub const REPAY_ALL_SLACK: u64 = 10_000;

/// The account's debt at the books' index (no accrual), rounded up.
pub fn debt_now(env: &mut Env<'_>, margin: &MarginAccount) -> CliResult<u64> {
    let pool = chain::require_pool(env.cluster, &env.network)?;
    let debt = (margin.debt_shares * pool.ledger.borrow_index).div_ceil(WAD);
    Ok(u64::try_from(debt).unwrap_or(u64::MAX))
}

fn with_owner(mut action: Action, env: &Env<'_>, owner: &Pubkey) -> Action {
    for (k, v) in margin_labels(&env.network, owner, "owner") {
        action = action.label(k, &v);
    }
    for item in owner_items(&env.network, owner) {
        action = action.state(item);
    }
    action
}

fn with_pool(mut action: Action, env: &Env<'_>, signer: &Pubkey) -> Action {
    for (label, key, kind) in usdc_watch(&env.network, signer) {
        action = action.watch(&label, key, kind);
    }
    for item in pool_items(&env.network) {
        action = action.state(item);
    }
    action
}

pub fn open_account(env: &mut Env<'_>) -> CliResult<Action> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    let pool = chain::require_pool(env.cluster, &net)?;
    if chain::margin(env.cluster, &net, &signer)?.is_some() {
        return Err(CliError::Refused(
            "the signer already has a margin account".into(),
        ));
    }
    if pool.guarded
        && env
            .cluster
            .get_account(&vigil_ix::allowed_address(&net.pool().pool, &signer))?
            .is_none()
    {
        return Err(CliError::Refused(
            "the pool is guarded and the signer is not allowlisted".into(),
        ));
    }
    let keys = MarginKeys::derive(&net.pool().pool, &signer);
    let action = Action::new(
        "open-account",
        "open the signer's margin account and its trade PhUSD account",
        json!({}),
    )
    .detail("margin account", keys.margin_account.to_string())
    .detail(
        "next",
        format!(
            "register the two Phoenix accounts (scripts/g0-mainnet: trade authority {}, hedge authority {}), then link-phoenix",
            keys.trade_authority, keys.hedge_authority
        ),
    )
    .ix(vigil_ix::open_margin_account(&net, &signer), Kind::OpenMarginAccount);
    Ok(with_owner(action, env, &signer))
}

pub fn link_phoenix(env: &mut Env<'_>) -> CliResult<Action> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    let margin = chain::require_margin(env.cluster, &net, &signer)?;
    if margin.linked {
        return Err(CliError::Refused(
            "the margin account is already linked".into(),
        ));
    }
    let keys = MarginKeys::derive(&net.pool().pool, &signer);
    for (name, key) in [("trading", keys.trade_trader), ("hedge", keys.hedge_trader)] {
        match env.cluster.get_account(&key)? {
            Some(a) if a.owner == phoenix_cpi::PHOENIX_PROGRAM_ID => {}
            _ => {
                return Err(CliError::Refused(format!(
                    "the Phoenix {name} account {key} is not registered yet (scripts/g0-mainnet/RUNBOOK.md)"
                )))
            }
        }
    }
    let action = Action::new(
        "link-phoenix",
        "verify both Phoenix accounts and make the signer position authority of the trading account",
        json!({}),
    )
    .detail("trading account", keys.trade_trader.to_string())
    .detail("hedge account", keys.hedge_trader.to_string())
    .ix(vigil_ix::link_phoenix(&net, &signer), Kind::LinkPhoenix);
    Ok(with_owner(action, env, &signer))
}

pub fn deposit(env: &mut Env<'_>, token: &str, amount: &str) -> CliResult<Action> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    let mint = resolve_mint(env, token)?;
    let asset = chain::require_asset(env.cluster, &net, &mint)?;
    chain::require_margin(env.cluster, &net, &signer)?;
    let amount = parse_amount_or_all(amount, asset.decimals)?
        .ok_or_else(|| CliError::Refused("give an amount to deposit".into()))?;
    let source = token_account(&signer, &mint, &asset.token_program);
    let balance = chain::token_balance(env.cluster, &source)?.unwrap_or(0);
    if balance < amount {
        return Err(CliError::Refused(format!(
            "the signer's account {source} holds {} {token}, less than {}",
            human(balance, asset.decimals),
            human(amount, asset.decimals)
        )));
    }
    let entry = linked_entry(env, &asset)?;
    let value = collateral_value(&asset, &entry, entry.median_spot_ticks(), amount);
    let keys = MarginKeys::derive(&net.pool().pool, &signer);
    let escrow = vigil_ix::escrow_address(&keys.margin_account, &mint);
    let first = env.cluster.get_account(&escrow)?.is_none();
    let action = Action::new(
        "deposit",
        format!(
            "deposit {} {token} into the escrow",
            human(amount, asset.decimals)
        ),
        json!({"token": token, "mint": mint.to_string(), "amountRaw": amount.to_string()}),
    )
    .detail(
        "amount",
        format!(
            "{} {token} ({amount} raw) from {source}",
            human(amount, asset.decimals)
        ),
    )
    .detail(
        "value at Phoenix's median oracle",
        format!("{} USD", usdc(value)),
    )
    .detail(
        "escrow",
        format!("{escrow}{}", if first { " (created now)" } else { "" }),
    )
    .usdc("collateral value (USD)", value)
    .label(source, "signer's token account")
    .label(escrow, "escrow")
    .watch(
        "signer token account",
        source,
        WatchKind::Token(asset.decimals),
    )
    .watch("escrow", escrow, WatchKind::Token(asset.decimals))
    .ix(
        vigil_ix::deposit_collateral(&net, &signer, &mint, &asset.token_program, &source, amount),
        if first {
            Kind::DepositFirst
        } else {
            Kind::Deposit
        },
    )
    .state(StateItem::new(
        "asset",
        vigil_ix::asset_address(&net.pool().pool, &mint),
        StateKind::Asset,
    ));
    let mut action = action;
    for (k, v) in super::asset_labels(&net, &asset, token) {
        action = action.label(k, &v);
    }
    Ok(with_owner(action, env, &signer))
}

pub fn withdraw(env: &mut Env<'_>, token: &str, amount: &str) -> CliResult<Action> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    let mint = resolve_mint(env, token)?;
    let asset = chain::require_asset(env.cluster, &net, &mint)?;
    let margin = chain::require_margin(env.cluster, &net, &signer)?;
    let held = held_mints(&margin);
    let position = margin
        .positions
        .iter()
        .find(|p| p.mint == mint)
        .map(|p| p.amount)
        .ok_or_else(|| CliError::Refused(format!("the margin account holds no {token}")))?;
    let amount = parse_amount_or_all(amount, asset.decimals)?.unwrap_or(position);
    if amount == 0 || amount > position {
        return Err(CliError::Refused(format!(
            "amount must be above 0 and at most the position, {}",
            human(position, asset.decimals)
        )));
    }
    let entry = linked_entry(env, &asset)?;
    let value = collateral_value(&asset, &entry, entry.median_spot_ticks(), amount);
    let destination = token_account(&signer, &mint, &asset.token_program);
    let mut action = Action::new(
        "withdraw",
        format!(
            "withdraw {} {token} from the escrow",
            human(amount, asset.decimals)
        ),
        json!({"token": token, "mint": mint.to_string(), "amountRaw": amount.to_string()}),
    )
    .detail(
        "amount",
        format!(
            "{} of {} {token}",
            human(amount, asset.decimals),
            human(position, asset.decimals)
        ),
    )
    .detail(
        "value at Phoenix's median oracle",
        format!("{} USD", usdc(value)),
    )
    .usdc("collateral value (USD)", value);
    if env.cluster.get_account(&destination)?.is_none() {
        action = action.ix(
            vigil_ix::create_ata_idempotent_for(&signer, &signer, &mint, &asset.token_program),
            Kind::CreateTokenAccount,
        );
        action = action.detail("destination", format!("{destination} (created first)"));
    } else {
        action = action.detail("destination", destination.to_string());
    }
    let ix = if margin.debt_shares == 0 {
        action = action.detail("health", "no debt: the health accounts are not read");
        (
            vigil_ix::withdraw_collateral(
                &net,
                &signer,
                &mint,
                &asset.token_program,
                &destination,
                amount,
            ),
            Kind::WithdrawNoDebt,
        )
    } else {
        let after: Vec<Pubkey> = if amount == position {
            held.iter().copied().filter(|m| *m != mint).collect()
        } else {
            held.clone()
        };
        action = action.detail(
            "health",
            "debt owed: C_init + E >= D must hold after the withdrawal",
        );
        (
            vigil_ix::withdraw_collateral_with_health(
                &net,
                &signer,
                &mint,
                &asset.token_program,
                &destination,
                amount,
                &after,
            ),
            Kind::WithdrawWithDebt,
        )
    };
    action.positions = held.len();
    let escrow = vigil_ix::escrow_address(
        &MarginKeys::derive(&net.pool().pool, &signer).margin_account,
        &mint,
    );
    let action = action
        .ix(ix.0, ix.1)
        .label(destination, "signer's token account")
        .label(escrow, "escrow")
        .watch(
            "signer token account",
            destination,
            WatchKind::Token(asset.decimals),
        )
        .watch("escrow", escrow, WatchKind::Token(asset.decimals))
        .state(StateItem::new(
            "asset",
            vigil_ix::asset_address(&net.pool().pool, &mint),
            StateKind::Asset,
        ));
    let mut action = action;
    for (k, v) in super::asset_labels(&net, &asset, token) {
        action = action.label(k, &v);
    }
    Ok(with_owner(action, env, &signer))
}

pub fn borrow(env: &mut Env<'_>, amount: &str) -> CliResult<Action> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    let amount = parse_usdc(amount).map_err(|e| CliError::Refused(format!("amount: {e}")))?;
    let margin = chain::require_margin(env.cluster, &net, &signer)?;
    if !margin.linked {
        return Err(CliError::Refused("link-phoenix first".into()));
    }
    let held = held_mints(&margin);
    let health = chain::view_health(
        env.cluster,
        &net,
        &signer,
        &held,
        None,
        &signer,
        env.config.lookup_table.as_ref(),
    )?;
    let mut action = Action::new(
        "borrow",
        format!(
            "borrow {} USDC from the pool into the Phoenix trading account",
            usdc(amount)
        ),
        json!({"amountAtoms": amount.to_string()}),
    )
    .detail("amount", format!("{} USDC", usdc(amount)))
    .detail(
        "health now",
        format!(
            "C_init {} + E {} - D {} = {} USD of headroom",
            usdc(health.credit_init),
            health.equity,
            usdc(health.debt),
            health.initial_excess
        ),
    )
    .usdc("borrow amount", amount)
    .ix(vigil_ix::borrow(&net, &signer, &held, amount), Kind::Borrow);
    action.positions = held.len();
    let action = with_pool(action, env, &signer);
    Ok(with_owner(action, env, &signer))
}

/// `from_trade`: repay from the trading account rather than the wallet.
pub fn repay(env: &mut Env<'_>, amount: &str, from_trade: bool) -> CliResult<Action> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    let margin = chain::require_margin(env.cluster, &net, &signer)?;
    let held = held_mints(&margin);
    let debt = if margin.linked {
        chain::view_health(
            env.cluster,
            &net,
            &signer,
            &held,
            None,
            &signer,
            env.config.lookup_table.as_ref(),
        )?
        .debt
    } else {
        debt_now(env, &margin)?
    };
    if debt == 0 {
        return Err(CliError::Refused("the margin account owes nothing".into()));
    }
    let amount = if amount == "all" && from_trade {
        // From the trading account: at most its cash (Phoenix refuses more).
        let keys = MarginKeys::derive(&net.pool().pool, &signer);
        let cash = env
            .cluster
            .get_account(&keys.trade_trader)?
            .and_then(|a| phoenix_cpi::decode_trader_header(&a.data).ok())
            .map_or(0, |h| {
                u64::try_from(h.quote_lot_collateral.max(0)).unwrap_or(0)
            });
        (debt + REPAY_ALL_SLACK).min(cash)
    } else if amount == "all" {
        debt + REPAY_ALL_SLACK
    } else {
        parse_usdc(amount).map_err(|e| CliError::Refused(format!("amount: {e}")))?
    };
    let source = usdc_account(&net, &signer);
    if !from_trade {
        let balance = chain::token_balance(env.cluster, &source)?.unwrap_or(0);
        if balance < amount.min(debt) {
            return Err(CliError::Refused(format!(
                "the signer's USDC account holds {} USDC, less than {}",
                usdc(balance),
                usdc(amount.min(debt))
            )));
        }
    }
    let source_kind = if from_trade {
        vigil::RepaySource::TradeAccount
    } else {
        vigil::RepaySource::Wallet
    };
    let action = Action::new(
        "repay",
        format!(
            "repay up to {} USDC from the {} (capped at the debt before anything moves)",
            usdc(amount),
            if from_trade { "trading account" } else { "wallet" }
        ),
        json!({"amountAtoms": amount.to_string(), "source": if from_trade { "trade" } else { "wallet" }}),
    )
    .detail("debt now", format!("{} USDC (accrued at the cluster's clock)", usdc(debt)))
    .detail("amount", format!("{} USDC", usdc(amount)))
    .usdc("repay amount", amount.min(debt))
    .ix(
        vigil_ix::repay(&net, &signer, &source, amount, source_kind),
        if from_trade { Kind::RepayTrade } else { Kind::RepayWallet },
    );
    let action = with_pool(action, env, &signer);
    Ok(with_owner(action, env, &signer))
}

/// `withdraw-cash`: trading-account cash to the signer's USDC account.
pub fn withdraw_cash(env: &mut Env<'_>, amount: &str) -> CliResult<Action> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    let margin = chain::require_margin(env.cluster, &net, &signer)?;
    let held = held_mints(&margin);
    let keys = MarginKeys::derive(&net.pool().pool, &signer);
    let trader = env
        .cluster
        .get_account(&keys.trade_trader)?
        .ok_or_else(|| CliError::Refused("no Phoenix trading account".into()))?;
    let header = phoenix_cpi::decode_trader_header(&trader.data)
        .map_err(|e| CliError::Chain(format!("trading account: {e:?}")))?;
    let cash = u64::try_from(header.quote_lot_collateral.max(0)).unwrap_or(0);
    let amount = if amount == "all" {
        let (_, open) = phoenix_cpi::trader_perp_activity(&trader.data)
            .map_err(|e| CliError::Chain(format!("trading account: {e:?}")))?;
        if open > 0 {
            return Err(CliError::Refused(
                "the trading account holds a position: give an amount (Phoenix keeps the margin it needs)".into(),
            ));
        }
        cash
    } else {
        parse_usdc(amount).map_err(|e| CliError::Refused(format!("amount: {e}")))?
    };
    if amount == 0 {
        return Err(CliError::Refused("nothing to withdraw".into()));
    }
    let destination = usdc_account(&net, &signer);
    let mut action = Action::new(
        "withdraw-cash",
        format!(
            "withdraw {} USDC of trading-account cash to the signer's wallet",
            usdc(amount)
        ),
        json!({"amountAtoms": amount.to_string()}),
    )
    .detail("trading-account cash", format!("{} USDC", usdc(cash)))
    .detail("destination", destination.to_string())
    .usdc("withdrawal", amount)
    .ix(
        vigil_ix::withdraw_from_trade(&net, &signer, &destination, &held, amount),
        Kind::WithdrawFromTrade,
    );
    action.positions = held.len();
    let action = with_pool(action, env, &signer);
    Ok(with_owner(action, env, &signer))
}

pub fn set_hedge_floor(env: &mut Env<'_>, token: &str, floor_bps: u16) -> CliResult<Action> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    let mint = resolve_mint(env, token)?;
    let margin = chain::require_margin(env.cluster, &net, &signer)?;
    let slot = margin
        .positions
        .iter()
        .position(|p| p.mint == mint)
        .ok_or_else(|| CliError::Refused(format!("the margin account holds no {token}")))?;
    let old = margin.hedge_floor_bps[slot];
    let action = Action::new(
        "set-hedge-floor",
        format!("set the carry floor of the {token} position (the minimum hedged share rebalance-hedge keeps)"),
        json!({"token": token, "mint": mint.to_string(), "floorBps": floor_bps}),
    )
    .detail("floor", format!("{old} -> {floor_bps} bps of the position's value"))
    .ix(vigil_ix::set_hedge_floor(&net, &signer, &mint, floor_bps), Kind::SetHedgeFloor);
    Ok(with_owner(action, env, &signer))
}

pub fn restore_delegate(env: &mut Env<'_>) -> CliResult<Action> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    let margin = chain::require_margin(env.cluster, &net, &signer)?;
    if margin.recovery == vigil::RecoveryState::Active {
        return Err(CliError::Refused(
            "no sweep to restore from: the account is Active".into(),
        ));
    }
    let held = held_mints(&margin);
    let mut action = Action::new(
        "restore-delegate",
        "take the trading account's delegation back after a sweep (needs C_init + E >= D)",
        json!({}),
    )
    .detail("recovery state", format!("{:?}", margin.recovery))
    .ix(
        vigil_ix::restore_delegate(&net, &signer, &held),
        Kind::RestoreDelegate,
    );
    action.positions = held.len();
    Ok(with_owner(action, env, &signer))
}
