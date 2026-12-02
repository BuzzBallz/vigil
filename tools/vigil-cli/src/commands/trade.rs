//! `trade`: a small immediate-or-cancel order placed **directly on Phoenix**
//! by the wallet, which `link_phoenix` made position authority of its
//! trading account. Vigil is not in the path: this is "the user trades
//! natively". Built with the Phoenix SDK's market-order builder
//! (`phoenix-rise-ix`, rise-public 930d600), as the tests build Phoenix
//! orders, and checked against Phoenix's pinned program id.

use phoenix_rise_ix::market_order::{create_place_market_order_ix, MarketOrderParams};
use phoenix_rise_ix::types::{OrderFlags, Side};
use serde_json::json;
use vigil_ix::MarginKeys;

use super::{owner_items, spline_collection};
use crate::chain;
use crate::cu::Kind;
use crate::error::{CliError, CliResult};
use crate::pipeline::{margin_labels, Action, Env};
use crate::units::{parse_usdc, usdc};

/// Limit price: in USD per unit of the underlying, or in ticks.
pub enum Limit {
    Usd(String),
    Ticks(u64),
}

pub fn trade(
    env: &mut Env<'_>,
    symbol: &str,
    buy: bool,
    lots: u64,
    limit: Limit,
    reduce_only: bool,
) -> CliResult<Action> {
    let signer = env.config.signer()?;
    let net = env.network.clone();
    if lots == 0 {
        return Err(CliError::Refused("lots must be above 0".into()));
    }
    let keys = MarginKeys::derive(&net.pool().pool, &signer);
    let trader = env
        .cluster
        .get_account(&keys.trade_trader)?
        .ok_or_else(|| {
            CliError::Refused(format!(
                "the trading account {} does not exist",
                keys.trade_trader
            ))
        })?;
    let header = phoenix_cpi::decode_trader_header(&trader.data)
        .map_err(|e| CliError::Chain(format!("trading account: {e:?}")))?;
    if header.position_authority != signer {
        return Err(CliError::Refused(format!(
            "the trading account's position authority is {}, not the signer: link-phoenix first, or the account is being swept",
            header.position_authority
        )));
    }
    let map = chain::perp_map(env.cluster, &net)?;
    let (index, entry) = chain::perp_by_symbol(&map, symbol)?;
    let ticks = match limit {
        Limit::Ticks(t) => t,
        Limit::Usd(text) => {
            let micro = parse_usdc(&text).map_err(|e| CliError::Refused(format!("limit: {e}")))?;
            let per_tick = entry
                .micro_usd_per_unit(1)
                .filter(|p| *p > 0)
                .ok_or_else(|| {
                    CliError::Refused(format!(
                        "{symbol}: a tick is below one micro-USD per unit; give --limit-ticks"
                    ))
                })?;
            if micro % per_tick != 0 {
                return Err(CliError::Refused(format!(
                    "{symbol}: the limit must be a multiple of the tick, {} USD",
                    usdc(per_tick)
                )));
            }
            micro / per_tick
        }
    };
    if ticks == 0 {
        return Err(CliError::Refused("the limit price must be above 0".into()));
    }
    // One base lot's notional at the limit: ticks · tick_size micro-USD.
    let notional = u128::from(lots) * u128::from(ticks) * u128::from(entry.tick_size);
    let notional = u64::try_from(notional).unwrap_or(u64::MAX);
    let orderbook = entry.market_account;
    let spline = spline_collection(&orderbook);
    let params = MarketOrderParams::builder()
        .trader(signer)
        .trader_account(keys.trade_trader)
        .perp_asset_map(net.perp_asset_map)
        .orderbook(orderbook)
        .spline_collection(spline)
        .global_trader_index(net.trader_index.global_trader_index.clone())
        .active_trader_buffer(net.trader_index.active_trader_buffer.clone())
        .side(if buy { Side::Bid } else { Side::Ask })
        .price_in_ticks(ticks)
        .num_base_lots(lots)
        .order_flags(if reduce_only {
            OrderFlags::ReduceOnly
        } else {
            OrderFlags::None
        })
        .symbol(symbol)
        .build()
        .map_err(|e| CliError::Refused(format!("order: {e}")))?;
    let ix: solana_instruction::Instruction = create_place_market_order_ix(params)
        .map_err(|e| CliError::Refused(format!("order: {e}")))?
        .into();
    if ix.program_id != phoenix_cpi::PHOENIX_PROGRAM_ID {
        return Err(CliError::Refused(format!(
            "the SDK built an order for program {}, not Phoenix {} (is PHOENIX_ENV set?)",
            ix.program_id,
            phoenix_cpi::PHOENIX_PROGRAM_ID
        )));
    }
    let price = entry.micro_usd_per_unit(ticks).unwrap_or(0);
    let mut action = Action::new(
        "trade",
        format!(
            "{} {lots} base lots of {symbol} immediate-or-cancel{}, signed by the wallet as position authority (Vigil is not in the path)",
            if buy { "buy" } else { "sell" },
            if reduce_only { ", reduce-only" } else { "" }
        ),
        json!({"symbol": symbol, "side": if buy { "buy" } else { "sell" }, "lots": lots, "limitTicks": ticks, "reduceOnly": reduce_only}),
    )
    .detail("market", format!("{symbol} (map entry {index}), orderbook {orderbook}"))
    .detail("limit", format!("{ticks} ticks = {} USD per unit", usdc(price)))
    .detail("notional at the limit", format!("{} USD", usdc(notional)))
    .detail("trading-account cash", format!("{} USDC", usdc(u64::try_from(header.quote_lot_collateral.max(0)).unwrap_or(0))))
    .usdc("order notional at the limit", notional)
    .label(orderbook, &format!("{symbol} orderbook"))
    .label(spline, &format!("{symbol} spline collection"))
    .ix(ix, Kind::PhoenixMarketOrder);
    for (k, v) in margin_labels(&net, &signer, "signer") {
        action = action.label(k, &v);
    }
    for item in owner_items(&net, &signer) {
        action = action.state(item);
    }
    Ok(action)
}
