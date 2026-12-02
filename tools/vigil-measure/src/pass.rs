//! One measurement pass: for every market, its `PerpAssetMap` entry (band
//! and oracles), Hawkeye's book and funding views, and order quotes both
//! ways at each size. A failed read is recorded in the pass, never fatal.

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::Result;
use phoenix_cpi::PerpPriceEntry;
use phoenix_rise_ix::prelude as px;
use serde::Serialize;
use solana_pubkey::Pubkey;

use crate::clock;
use crate::log;
use crate::phoenix::{self, MarketKeys, QuoteSide, TraderLists};
use crate::rpc::{Rpc, Simulation};

pub const PASS_SCHEMA: &str = "vigil.measure.pass/1";

/// The 11 perps of the calibrated tokens, plus TLT for continuity with the
/// night run of 1 to 2 Dec.
pub const DEFAULT_MARKETS: &[&str] = &[
    "AAPL", "ANT", "CRCL", "GOOGL", "META", "MU", "NVDA", "QQQ", "SPCX", "SPY", "TLT", "TSLA",
];
pub const DEFAULT_SIZES_USD: &[u64] = &[1_000, 10_000, 100_000];
/// Scratch size the night run used for every quote.
pub const DEFAULT_SCRATCH_BYTES: u64 = 4_000_000;

#[derive(Clone, Debug)]
pub struct PassConfig {
    pub payer: Pubkey,
    pub trader: Pubkey,
    pub markets: Vec<String>,
    pub sizes_usd: Vec<u64>,
    pub scratch_bytes: u64,
    /// Pause between two simulations (the public endpoint rate-limits).
    pub pause: Duration,
    /// False when `--rpc` named another endpoint than the public default.
    pub default_rpc: bool,
}

#[derive(Debug, Serialize)]
pub struct PassRecord {
    pub schema: &'static str,
    pub utc: String,
    pub unix_ms: u64,
    pub finished_unix_ms: u64,
    /// Slot of the `PerpAssetMap` read.
    pub map_slot: u64,
    pub rpc: &'static str,
    pub payer: String,
    pub trader: String,
    pub sizes_usd: Vec<u64>,
    pub markets: BTreeMap<String, MarketRecord>,
    pub missing: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct MarketRecord {
    pub pam: PamRecord,
    pub bbo: ViewRecord<BboRecord>,
    pub funding: ViewRecord<FundingRecord>,
    pub quotes: Vec<QuoteRecord>,
}

/// The entry fields, raw (ticks, slots) and in USD per share.
#[derive(Debug, Serialize)]
pub struct PamRecord {
    pub index: u32,
    pub asset_id: u32,
    pub market_account: String,
    pub spline_collection: String,
    pub tick_size: u64,
    pub base_lot_decimals: i8,
    /// `[slot, ticks]`.
    pub mark: [u64; 2],
    /// Five `[slot, ticks]`; the index is their median.
    pub spot: Vec<[u64; 2]>,
    pub median_spot_ticks: u64,
    pub spot_stale_threshold: u64,
    pub asset_flags: u8,
    /// Phoenix prices internally inside a band (after hours).
    pub internal: bool,
    pub reopen: bool,
    pub after_hours_radius_ticks: u64,
    pub after_hours_radius_bps: u64,
    pub last_known_index_ticks: u64,
    pub last_index_expiry_ts: u64,
    pub mark_usd: Option<f64>,
    pub index_usd: Option<f64>,
}

impl PamRecord {
    pub fn of(entry: &PerpPriceEntry, spline: &Pubkey) -> Self {
        let usd = |ticks: u64| entry.micro_usd_per_unit(ticks).map(|m| m as f64 / 1e6);
        let median = entry.median_spot_ticks();
        Self {
            index: entry.index,
            asset_id: entry.asset_id,
            market_account: entry.market_account.to_string(),
            spline_collection: spline.to_string(),
            tick_size: entry.tick_size,
            base_lot_decimals: entry.base_lot_decimals,
            mark: [entry.mark.slot, entry.mark.ticks],
            spot: entry.spot.iter().map(|s| [s.slot, s.ticks]).collect(),
            median_spot_ticks: median,
            spot_stale_threshold: entry.spot_stale_threshold,
            asset_flags: entry.asset_flags,
            internal: entry.is_internal(),
            reopen: entry.is_reopen(),
            after_hours_radius_ticks: entry.after_hours_radius_ticks,
            after_hours_radius_bps: entry.after_hours_radius_bps,
            last_known_index_ticks: entry.last_known_index_ticks,
            last_index_expiry_ts: entry.last_index_expiry_timestamp,
            mark_usd: usd(entry.mark.ticks),
            index_usd: usd(median),
        }
    }
}

/// A simulation's outcome, and the decoded view when Hawkeye answered.
#[derive(Debug, Serialize)]
pub struct ViewRecord<T> {
    pub slot: u64,
    pub units: Option<u64>,
    pub err: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub logs_tail: Vec<String>,
    pub view: Option<T>,
}

impl<T> ViewRecord<T> {
    fn of(sim: Result<Simulation>, decode: impl FnOnce(&Simulation) -> Option<T>) -> Self {
        match sim {
            Ok(sim) => {
                let view = decode(&sim);
                let err = match (&sim.err, &view) {
                    (Some(e), _) => Some(e.clone()),
                    (None, None) => Some("no Hawkeye answer of the expected kind".into()),
                    (None, Some(_)) => None,
                };
                Self {
                    slot: sim.slot,
                    units: sim.units,
                    err,
                    logs_tail: sim.logs_tail,
                    view,
                }
            }
            Err(e) => Self {
                slot: 0,
                units: None,
                err: Some(format!("{e:#}")),
                logs_tail: Vec::new(),
                view: None,
            },
        }
    }
}

#[derive(Debug, Serialize)]
pub struct BboRecord {
    pub best_bid_ticks: Option<u64>,
    pub best_ask_ticks: Option<u64>,
    pub mark_ticks: u64,
    pub index_ticks: u64,
    pub mark_slot: u64,
    pub index_slot: u64,
}

#[derive(Debug, Serialize)]
pub struct FundingRecord {
    pub current_rate_micro_bps: i64,
    pub projected_1h_rate_micro_bps: i64,
}

#[derive(Debug, Serialize)]
pub struct QuoteRecord {
    pub side: QuoteSide,
    pub usd: u64,
    pub lots: u64,
    /// The mark the order is sized from and its cost measured against.
    pub reference_ticks: u64,
    /// "bbo" (the book view taken just before the quotes) or "pam" (the map read at the start of the pass).
    pub reference_source: &'static str,
    pub sim: ViewRecord<QuoteView>,
}

#[derive(Debug, Serialize)]
pub struct QuoteView {
    /// "accepted", "rejected" or "unsupported".
    pub outcome: String,
    /// Phoenix's rejection reason, "None" when accepted.
    pub rejection: String,
    pub requested_base_lots: u64,
    pub filled_base_lots: u64,
    /// Gross notional filled, micro-USD, fees excluded.
    pub filled_quote_lots: u64,
    pub fee_quote_lots: u64,
    pub posted_base_lots: u64,
    pub unfilled_base_lots: u64,
    pub average_price_quote_lots_per_base_lot: Option<u64>,
    /// Hawkeye's slippage against `reference_ticks` (the mark), bps, positive adverse.
    pub slippage_bps: Option<i64>,
    pub quote_slot: u64,
    /// Average fill price, USD per share.
    pub average_usd: Option<f64>,
    /// Cost against `reference_ticks`, bps, positive adverse, fees excluded.
    pub cost_vs_mark_bps: Option<f64>,
}

fn quote_view(
    q: &px::ViewOrderQuoteReturn,
    side: QuoteSide,
    entry: &PerpPriceEntry,
    reference_ticks: u64,
) -> QuoteView {
    let outcome = match q.outcome() {
        Some(px::OrderQuoteOutcome::Accepted) => "accepted",
        Some(px::OrderQuoteOutcome::Rejected) => "rejected",
        Some(px::OrderQuoteOutcome::Unsupported) => "unsupported",
        None => "unknown",
    };
    let rejection = q.rejection_reason().map_or_else(
        || format!("code {}", q.rejection_reason),
        |r| format!("{r:?}"),
    );
    // Quote lots per base lot -> USD per share: divide by tick size to get
    // ticks, then use the entry's tick-to-USD conversion.
    let average_usd = (q.filled_base_lots > 0).then(|| {
        let micro_usd_per_lot = q.filled_quote_lots as f64 / q.filled_base_lots as f64;
        micro_usd_per_lot * 10f64.powi(i32::from(entry.base_lot_decimals)) / 1e6
    });
    let mark_usd = entry
        .micro_usd_per_unit(reference_ticks)
        .map(|m| m as f64 / 1e6);
    let cost_vs_mark_bps = match (average_usd, mark_usd) {
        (Some(avg), Some(mark)) if mark > 0.0 => Some(match side {
            QuoteSide::Sell => (mark - avg) / mark * 1e4,
            QuoteSide::Buy => (avg - mark) / mark * 1e4,
        }),
        _ => None,
    };
    QuoteView {
        outcome: outcome.into(),
        rejection,
        requested_base_lots: q.requested_base_lots,
        filled_base_lots: q.filled_base_lots,
        filled_quote_lots: q.filled_quote_lots,
        fee_quote_lots: q.fee_quote_lots,
        posted_base_lots: q.posted_base_lots,
        unfilled_base_lots: q.unfilled_base_lots,
        average_price_quote_lots_per_base_lot: q.average_price_quote_lots_per_base_lot(),
        slippage_bps: q.slippage_bps(),
        quote_slot: q.slot,
        average_usd,
        cost_vs_mark_bps,
    }
}

/// Run one pass. Only a failure to read the map or the trader lists fails it.
pub fn run_pass(rpc: &Rpc, cfg: &PassConfig) -> Result<PassRecord> {
    let started = clock::now_ms();
    let lists: TraderLists = phoenix::trader_lists(rpc)?;
    let map = phoenix::read_map(rpc, &cfg.markets)?;
    let mut errors = Vec::new();
    let mut markets = BTreeMap::new();
    for (symbol, entry) in &map.entries {
        let spline = phoenix::spline_collection(&entry.market_account);
        let keys = MarketKeys {
            lists: &lists,
            market: entry.market_account,
            spline,
            asset_id: entry.asset_id,
        };

        let bbo = ViewRecord::of(rpc.simulate(&phoenix::bbo_tx(&keys, &cfg.payer)), |sim| {
            match phoenix::hawkeye_answer(sim)? {
                px::HawkeyeReturnData::Bbo(b) => Some(BboRecord {
                    best_bid_ticks: b.best_bid_ticks(),
                    best_ask_ticks: b.best_ask_ticks(),
                    mark_ticks: b.mark_price_ticks,
                    index_ticks: b.index_price_ticks,
                    mark_slot: b.mark_price_last_updated_slot,
                    index_slot: b.index_price_last_updated_slot,
                }),
                _ => None,
            }
        });
        std::thread::sleep(cfg.pause);

        let funding = ViewRecord::of(
            rpc.simulate(&phoenix::funding_tx(&keys, &cfg.trader, &cfg.payer)),
            |sim| match phoenix::hawkeye_answer(sim)? {
                px::HawkeyeReturnData::Funding(f) => Some(FundingRecord {
                    current_rate_micro_bps: f.current_funding_rate_micro_bps,
                    projected_1h_rate_micro_bps: f.projected_1h_funding_rate_micro_bps,
                }),
                _ => None,
            },
        );
        std::thread::sleep(cfg.pause);

        // Size every order from the mark of the book view just taken (the map
        // was read up to a minute earlier), so a $100k quote is $100k and its
        // cost is measured against the mark of the moment.
        let (reference, reference_source) =
            match bbo.view.as_ref().map(|b| b.mark_ticks).filter(|t| *t > 0) {
                Some(ticks) => (ticks, "bbo"),
                None if entry.mark.ticks > 0 => (entry.mark.ticks, "pam"),
                None => (entry.median_spot_ticks(), "pam"),
            };
        let mut quotes = Vec::new();
        for &usd in &cfg.sizes_usd {
            let Some(lots) = phoenix::lots_for_usd(usd, reference, entry.tick_size) else {
                errors.push(format!("{symbol}: no price to size ${usd}"));
                continue;
            };
            for side in [QuoteSide::Sell, QuoteSide::Buy] {
                let scratch =
                    phoenix::scratch_address(&entry.market_account, side, lots, clock::now_ms());
                let order = phoenix::QuoteOrder {
                    side,
                    lots,
                    reference_ticks: reference,
                };
                let tx = phoenix::quote_tx(
                    &keys,
                    &cfg.trader,
                    &cfg.payer,
                    order,
                    &scratch,
                    cfg.scratch_bytes,
                );
                let sim = ViewRecord::of(rpc.simulate(&tx), |sim| {
                    match phoenix::hawkeye_answer(sim)? {
                        px::HawkeyeReturnData::OrderQuote(q) => {
                            Some(quote_view(&q, side, entry, reference))
                        }
                        _ => None,
                    }
                });
                quotes.push(QuoteRecord {
                    side,
                    usd,
                    lots,
                    reference_ticks: reference,
                    reference_source,
                    sim,
                });
                std::thread::sleep(cfg.pause);
            }
        }
        let failed = [bbo.err.is_some(), funding.err.is_some()]
            .iter()
            .filter(|x| **x)
            .count()
            + quotes.iter().filter(|q| q.sim.err.is_some()).count();
        if failed > 0 {
            log::warn("pass", &format!("{symbol}: {failed} view(s) failed"));
        }
        markets.insert(
            symbol.clone(),
            MarketRecord {
                pam: PamRecord::of(entry, &spline),
                bbo,
                funding,
                quotes,
            },
        );
    }
    Ok(PassRecord {
        schema: PASS_SCHEMA,
        utc: clock::iso(started / 1000),
        unix_ms: started,
        finished_unix_ms: clock::now_ms(),
        map_slot: map.slot,
        rpc: if cfg.default_rpc {
            "public mainnet endpoint"
        } else {
            "another endpoint (not recorded)"
        },
        payer: cfg.payer.to_string(),
        trader: cfg.trader.to_string(),
        sizes_usd: cfg.sizes_usd.clone(),
        markets,
        missing: map.missing,
        errors,
    })
}
