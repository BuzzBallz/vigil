//! The commands. A state-changing command is a function that reads what it
//! needs from the chain and returns an [`Action`] for the pipeline; the few
//! that take several transactions (`sweep`, `liquidate` with its cap) drive
//! the pipeline themselves. Read commands print and return their data.

pub mod admin;
pub mod borrower;
pub mod keeper;
pub mod lender;
pub mod plan;
pub mod read;
pub mod trade;

use phoenix_cpi::PerpPriceEntry;
use solana_pubkey::Pubkey;
use vigil::state::Asset;
use vigil_ix::{associated_token_address_for, MarginKeys, Network};

use crate::chain;
use crate::error::{CliError, CliResult};
use crate::pipeline::{Env, WatchKind};
use crate::state::{StateItem, StateKind};
use crate::units::{format_decimal, parse_decimal};

/// The spline collection of a Phoenix market: PDA `["spline", market]`
/// under Phoenix (the SDK's `get_spline_collection_address`).
pub fn spline_collection(market: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(
        &[b"spline", market.as_ref()],
        &phoenix_cpi::PHOENIX_PROGRAM_ID,
    )
    .0
}

/// The owner's USDC associated token account.
pub fn usdc_account(net: &Network, owner: &Pubkey) -> Pubkey {
    vigil_ix::associated_token_address(owner, &net.usdc_mint)
}

/// Resolve a token argument: a calibration token name (`TSLAx`) or a mint address.
pub fn resolve_mint(env: &Env<'_>, token: &str) -> CliResult<Pubkey> {
    if let Ok(mint) = token.parse::<Pubkey>() {
        return Ok(mint);
    }
    let rp = crate::inputs::load_risk_params(&env.config.risk_params_path)?;
    Ok(rp.token(token)?.mint)
}

/// The perp entry an asset is linked to, from Phoenix's map.
pub fn linked_entry(env: &mut Env<'_>, asset: &Asset) -> CliResult<PerpPriceEntry> {
    let map = chain::perp_map(env.cluster, &env.network)?;
    let entry = phoenix_cpi::decode_perp_entry(&map, asset.perp.perp_asset_index).map_err(|e| {
        CliError::Chain(format!("perp entry {}: {e:?}", asset.perp.perp_asset_index))
    })?;
    if entry.market_account != asset.perp.orderbook {
        return Err(CliError::Chain(format!(
            "the asset's orderbook {} is not entry {}'s market {}",
            asset.perp.orderbook, asset.perp.perp_asset_index, entry.market_account
        )));
    }
    Ok(entry)
}

/// Value in micro-USD of `amount` raw units of an asset at a perp price
/// (`ticks`), with the asset's recorded multiplier: the declared amount of
/// a collateral move, checked against the ceiling.
pub fn collateral_value(asset: &Asset, entry: &PerpPriceEntry, ticks: u64, amount: u64) -> u64 {
    let price = entry.micro_usd_per_unit(ticks).unwrap_or(0);
    let value = u128::from(amount) * u128::from(price) * u128::from(asset.last_multiplier)
        / 1_000_000_000_000u128
        / 10u128.pow(u32::from(asset.decimals));
    u64::try_from(value).unwrap_or(u64::MAX)
}

/// Parse a token amount in human units, or `all` (returns `None`).
pub fn parse_amount_or_all(text: &str, decimals: u8) -> CliResult<Option<u64>> {
    if text == "all" {
        return Ok(None);
    }
    parse_decimal(text, decimals)
        .map(Some)
        .map_err(|e| CliError::Refused(format!("amount: {e}")))
}

pub fn human(atoms: u64, decimals: u8) -> String {
    format_decimal(u128::from(atoms), decimals)
}

/// State items of the pool.
pub fn pool_items(net: &Network) -> Vec<StateItem> {
    let pool = net.pool();
    vec![
        StateItem::new("pool", pool.pool, StateKind::Pool),
        StateItem::new("pool USDC vault", pool.usdc_vault, StateKind::Token),
    ]
}

/// State items of one owner's margin account and Phoenix accounts.
pub fn owner_items(net: &Network, owner: &Pubkey) -> Vec<StateItem> {
    let keys = MarginKeys::derive(&net.pool().pool, owner);
    vec![
        StateItem::new("margin account", keys.margin_account, StateKind::Margin),
        StateItem::new(
            "Phoenix trading account",
            keys.trade_trader,
            StateKind::Trader,
        ),
        StateItem::new(
            "Phoenix hedge account",
            keys.hedge_trader,
            StateKind::Trader,
        ),
    ]
}

/// Watch entries of the pool's vault and the signer's USDC account.
pub fn usdc_watch(net: &Network, signer: &Pubkey) -> [(String, Pubkey, WatchKind); 2] {
    [
        (
            "signer USDC".to_string(),
            usdc_account(net, signer),
            WatchKind::Usdc,
        ),
        (
            "pool USDC vault".to_string(),
            net.pool().usdc_vault,
            WatchKind::Usdc,
        ),
    ]
}

/// The owner's token account of `mint` under `token_program`.
pub fn token_account(owner: &Pubkey, mint: &Pubkey, token_program: &Pubkey) -> Pubkey {
    associated_token_address_for(owner, mint, token_program)
}

/// Labels of an asset's accounts: the asset PDA, the mint, its perp market.
pub fn asset_labels(net: &Network, asset: &Asset, name: &str) -> Vec<(Pubkey, String)> {
    vec![
        (
            vigil_ix::asset_address(&net.pool().pool, &asset.mint),
            format!("{name} asset"),
        ),
        (asset.mint, format!("{name} mint")),
        (asset.perp.orderbook, format!("{name}'s perp orderbook")),
        (
            asset.perp.spline_collection,
            format!("{name}'s perp spline collection"),
        ),
    ]
}
