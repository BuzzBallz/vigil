//! Lender commands: `lend`, `redeem`.

use serde_json::json;
use vigil::state::Pool;

use super::{pool_items, usdc_account, usdc_watch};
use crate::chain;
use crate::cu::Kind;
use crate::error::{CliError, CliResult};
use crate::pipeline::{Action, Env};
use crate::state::{StateItem, StateKind};
use crate::units::{parse_usdc, usdc};

const WAD: u128 = 1_000_000_000_000_000_000;

/// USDC a redemption of `shares` pays at the books' current state (no
/// accrual): `floor(shares · (floor(A) + 1) / (S + 1000))`.
pub fn redemption_estimate(pool: &Pool, shares: u128) -> u64 {
    let l = &pool.ledger;
    let assets_scaled =
        u128::from(l.cash) * WAD + l.total_debt_shares.saturating_mul(l.borrow_index);
    let assets = assets_scaled.saturating_sub(l.reserve_scaled) / WAD;
    let paid = shares.saturating_mul(assets + 1) / (l.total_shares + 1_000);
    u64::try_from(paid).unwrap_or(u64::MAX)
}

pub fn lend(env: &mut Env<'_>, amount: &str) -> CliResult<Action> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    let amount = parse_usdc(amount).map_err(|e| CliError::Refused(format!("amount: {e}")))?;
    let pool = chain::require_pool(env.cluster, &net)?;
    let source = usdc_account(&net, &signer);
    let balance = chain::token_balance(env.cluster, &source)?
        .ok_or_else(|| CliError::Refused(format!("the signer has no USDC account {source}")))?;
    if balance < amount {
        return Err(CliError::Refused(format!(
            "the signer's USDC account holds {} USDC, less than {}",
            usdc(balance),
            usdc(amount)
        )));
    }
    let mut action = Action::new(
        "lend",
        format!("lend {} USDC into the pool against shares", usdc(amount)),
        json!({"amountAtoms": amount.to_string()}),
    )
    .detail("amount", format!("{} USDC from {source}", usdc(amount)))
    .detail(
        "pool cap",
        format!("max total lent {} USDC", usdc(pool.lending.max_total_lent)),
    )
    .usdc("lend amount", amount)
    .ix(vigil_ix::lend(&net, &signer, &source, amount), Kind::Lend)
    .state(StateItem::new(
        "lender position",
        vigil_ix::lender_position_address(&net.pool().pool, &signer),
        StateKind::Lender,
    ));
    for (label, key, kind) in usdc_watch(&net, &signer) {
        action = action.watch(&label, key, kind);
    }
    for item in pool_items(&net) {
        action = action.state(item);
    }
    Ok(action)
}

/// `shares`: a number of shares or `all`.
pub fn redeem(env: &mut Env<'_>, shares: &str) -> CliResult<Action> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    let pool = chain::require_pool(env.cluster, &net)?;
    let position = chain::lender_position(env.cluster, &net, &signer)?
        .ok_or_else(|| CliError::Refused(format!("{signer} has no lender position")))?;
    let shares = if shares == "all" {
        position.shares
    } else {
        shares.parse::<u128>().map_err(|_| {
            CliError::Refused(format!("shares: {shares:?} is not a whole number or all"))
        })?
    };
    if shares == 0 || shares > position.shares {
        return Err(CliError::Refused(format!(
            "shares must be 1 to {} (the position)",
            position.shares
        )));
    }
    let estimate = redemption_estimate(&pool, shares);
    let destination = usdc_account(&net, &signer);
    let mut action = Action::new(
        "redeem",
        format!("redeem {shares} shares for about {} USDC", usdc(estimate)),
        json!({"shares": shares.to_string()}),
    )
    .detail("shares", format!("{shares} of {}", position.shares))
    .detail(
        "estimated payment",
        format!("{} USDC (before accrual) to {destination}", usdc(estimate)),
    )
    .detail(
        "available now",
        format!("{} USDC of cash in the books", usdc(pool.ledger.cash)),
    )
    .usdc("estimated redemption", estimate)
    .ix(
        vigil_ix::redeem(&net, &signer, &destination, shares),
        Kind::Redeem,
    )
    .state(StateItem::new(
        "lender position",
        vigil_ix::lender_position_address(&net.pool().pool, &signer),
        StateKind::Lender,
    ));
    for (label, key, kind) in usdc_watch(&net, &signer) {
        action = action.watch(&label, key, kind);
    }
    for item in pool_items(&net) {
        action = action.state(item);
    }
    Ok(action)
}
