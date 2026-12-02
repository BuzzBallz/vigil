//! JSON summaries of the accounts a command changes, for the receipt's
//! "before" and "after" and for `status`. Large integers are strings.

use serde_json::{json, Value};
use solana_account::Account;
use solana_pubkey::Pubkey;
use vigil::state::{Asset, Calendar, LenderPosition, MarginAccount, Pool};

use crate::chain::{decode_vigil, token_amount};
use crate::config::encode_hex;

/// What an account is, to summarise it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateKind {
    Pool,
    Margin,
    Asset,
    Lender,
    Allowed,
    Calendar,
    Token,
    Trader,
    Lamports,
}

/// One account of a receipt's state.
#[derive(Clone, Debug)]
pub struct StateItem {
    pub label: String,
    pub key: Pubkey,
    pub kind: StateKind,
}

impl StateItem {
    pub fn new(label: impl Into<String>, key: Pubkey, kind: StateKind) -> Self {
        Self {
            label: label.into(),
            key,
            kind,
        }
    }
}

pub fn pool_json(p: &Pool) -> Value {
    json!({
        "admin": p.admin.to_string(),
        "pendingAdmin": p.pending_admin.to_string(),
        "guarded": p.guarded,
        "depositsPaused": p.deposits_paused,
        "borrowingPaused": p.borrowing_paused,
        "riskParamsVersion": p.risk_params_version,
        "riskParamsHash": encode_hex(&p.risk_params_hash),
        "usdcFunded": p.usdc_funded.to_string(),
        "usdcDefunded": p.usdc_defunded.to_string(),
        "lending": {
            "baseRateBps": p.lending.curve.base_rate_bps,
            "slopeBelowBps": p.lending.curve.slope_below_bps,
            "kinkUtilisationBps": p.lending.curve.kink_utilisation_bps,
            "slopeAboveBps": p.lending.curve.slope_above_bps,
            "reserveFactorBps": p.lending.reserve_factor_bps,
            "maxTotalLent": p.lending.max_total_lent.to_string(),
            "maxTotalDebt": p.lending.max_total_debt.to_string(),
            "maxDebtPerAccount": p.lending.max_debt_per_account.to_string(),
            "maxUtilisationBps": p.lending.max_utilisation_bps,
            "sweepSlippageBps": p.lending.sweep_slippage_bps,
        },
        "ledger": {
            "cash": p.ledger.cash.to_string(),
            "totalShares": p.ledger.total_shares.to_string(),
            "totalDebtShares": p.ledger.total_debt_shares.to_string(),
            "borrowIndex": p.ledger.borrow_index.to_string(),
            "reserveScaled": p.ledger.reserve_scaled.to_string(),
            "lastAccrualTs": p.ledger.last_accrual_ts,
        },
    })
}

pub fn margin_json(m: &MarginAccount) -> Value {
    let positions: Vec<Value> = m
        .positions
        .iter()
        .enumerate()
        .filter(|(_, p)| p.mint != Pubkey::default())
        .map(|(slot, p)| {
            json!({
                "slot": slot,
                "mint": p.mint.to_string(),
                "amount": p.amount.to_string(),
                "hedgeFloorBps": m.hedge_floor_bps[slot],
            })
        })
        .collect();
    json!({
        "owner": m.owner.to_string(),
        "linked": m.linked,
        "layoutVersion": m.layout_version,
        "positions": positions,
        "debtShares": m.debt_shares.to_string(),
        "recovery": format!("{:?}", m.recovery),
        "usdcFunded": m.usdc_funded.to_string(),
        "usdcDefunded": m.usdc_defunded.to_string(),
    })
}

pub fn asset_json(a: &Asset) -> Value {
    json!({
        "mint": a.mint.to_string(),
        "tokenProgram": a.token_program.to_string(),
        "decimals": a.decimals,
        "perp": {
            "perpAssetIndex": a.perp.perp_asset_index,
            "orderbook": a.perp.orderbook.to_string(),
            "splineCollection": a.perp.spline_collection.to_string(),
        },
        "status": {
            "depositsPaused": a.status.deposits_paused,
            "borrowingFrozen": a.status.borrowing_frozen,
            "delisted": a.status.delisted,
        },
        "capRaw": a.cap_raw.to_string(),
        "totalEscrowedRaw": a.total_escrowed_raw.to_string(),
        "paramsVersion": a.params_version,
        "openTier0": [a.weights.rows[0].tiers[0].initial, a.weights.rows[0].tiers[0].maintenance],
        "weekendHedged": [a.weights.rows[3].hedged.initial, a.weights.rows[3].hedged.maintenance],
        "hedge": {
            "marginBps": a.hedge.margin_bps.iter().map(|p| [p.initial, p.maintenance]).collect::<Vec<_>>(),
            "maxSlippageBps": a.hedge.max_slippage_bps,
            "rebalanceFeeBps": a.hedge.rebalance_fee_bps,
            "liqBonusBps": a.hedge.liq_bonus_bps,
        },
        "guards": {
            "deviationLimitBps": a.deviation_limit_bps,
            "bandMarginBps": a.band_margin_bps,
            "corporateActionThresholdBps": a.corporate_action_threshold_bps,
        },
        "lastMultiplier": a.last_multiplier.to_string(),
        "corporateActionUntil": a.corporate_action_until,
    })
}

fn trader_json(account: &Account) -> Value {
    match phoenix_cpi::decode_trader_header(&account.data) {
        Ok(h) => {
            let activity = phoenix_cpi::trader_perp_activity(&account.data)
                .map(|(entries, open)| json!({"entries": entries, "open": open}))
                .unwrap_or(Value::Null);
            json!({
                "authority": h.authority.to_string(),
                "positionAuthority": h.position_authority.to_string(),
                "quoteLotCollateral": h.quote_lot_collateral.to_string(),
                "capabilityFlags": format!("0x{:x}", h.capability_flags),
                "lastDepositSlot": h.last_deposit_slot,
                "hot": h.capability_flags & phoenix_cpi::CAPABILITY_HOT != 0,
                "perpEntries": activity,
            })
        }
        Err(e) => json!({"undecodable": format!("{e:?}")}),
    }
}

/// Summary of one account; `null` when it does not exist.
pub fn describe(kind: StateKind, key: &Pubkey, account: Option<&Account>) -> Value {
    let Some(account) = account else {
        return Value::Null;
    };
    let decoded = match kind {
        StateKind::Pool => decode_vigil::<Pool>(account, key, "pool").map(|p| pool_json(&p)),
        StateKind::Margin => {
            decode_vigil::<MarginAccount>(account, key, "margin account").map(|m| margin_json(&m))
        }
        StateKind::Asset => decode_vigil::<Asset>(account, key, "asset").map(|a| asset_json(&a)),
        StateKind::Lender => decode_vigil::<LenderPosition>(account, key, "lender position")
            .map(|l| json!({"owner": l.owner.to_string(), "shares": l.shares.to_string()})),
        StateKind::Allowed => Ok(json!({"exists": true, "lamports": account.lamports})),
        StateKind::Calendar => decode_vigil::<Calendar>(account, key, "calendar").map(|c| {
            json!({
                "firstDay": c.first_day,
                "lastDay": c.last_day,
                "closures": c.closure_count,
                "earlyCloses": c.early_close_count,
                "revision": c.revision,
            })
        }),
        StateKind::Token => Ok(json!({
            "amount": token_amount(Some(account)).map(|a| a.to_string()),
        })),
        StateKind::Trader => Ok(trader_json(account)),
        StateKind::Lamports => Ok(json!({"lamports": account.lamports.to_string()})),
    };
    decoded.unwrap_or_else(|e| json!({"undecodable": e.to_string()}))
}
