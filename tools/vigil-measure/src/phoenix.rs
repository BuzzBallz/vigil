//! Phoenix reads: the `PerpAssetMap` entries, the trader-index lists, and the
//! Hawkeye views (`view_bbo`, `view_funding`, `view_order_quote`) built with
//! the Phoenix SDK (rise-public 930d600) and simulated, never sent.

use std::collections::BTreeMap;

use anyhow::{anyhow, bail, Result};
use phoenix_cpi::mainnet::PERP_ASSET_MAP;
use phoenix_cpi::{
    decode_perp_entry, perp_asset_map_slots_used, PerpPriceEntry, ACTIVE_TRADER_BUFFER_HEADER,
    GLOBAL_TRADER_INDEX_HEADER, PERP_ASSET_MAP_ENTRY_LEN, PERP_ASSET_MAP_HEADER_LEN,
    PHOENIX_GLOBAL_CONFIG, PHOENIX_PROGRAM_ID,
};
use phoenix_rise_ix::prelude as px;
use sha2::{Digest, Sha256};
use solana_hash::Hash;
use solana_instruction::{AccountMeta, Instruction};
use solana_message::Message;
use solana_pubkey::{pubkey, Pubkey};
use solana_transaction::Transaction;

use crate::rpc::{Rpc, Simulation};

pub const HAWKEYE_PROGRAM_ID: Pubkey = pubkey!("RiSeVw3ZjNfsaXPRb4mgaqYaEEt41pNNJoDvVh7pgQj");
const COMPUTE_BUDGET_PROGRAM_ID: Pubkey = pubkey!("ComputeBudget111111111111111111111111111111");
const SYSTEM_PROGRAM_ID: Pubkey = pubkey!("11111111111111111111111111111111");
/// Compute limit of an order quote (the night run's highest was 203,098).
pub const QUOTE_CU_LIMIT: u32 = 1_400_000;
/// Compute limit of a book or funding view.
pub const VIEW_CU_LIMIT: u32 = 400_000;
/// Byte of a GTI or ATB header that holds its arena count, header included.
const NUM_ARENAS_OFFSET: usize = 52;

/// The decoded entries of the requested symbols, with the slot they were read at.
pub struct MapRead {
    pub slot: u64,
    pub entries: BTreeMap<String, PerpPriceEntry>,
    /// Requested symbols with no live perp entry.
    pub missing: Vec<String>,
}

fn symbol_of(entry: &PerpPriceEntry) -> String {
    String::from_utf8_lossy(entry.symbol_str()).into_owned()
}

/// Read the used part of the `PerpAssetMap` and decode the entries of `symbols`.
pub fn read_map(rpc: &Rpc, symbols: &[String]) -> Result<MapRead> {
    let (_, header) = rpc
        .account_data(&PERP_ASSET_MAP, Some((0, PERP_ASSET_MAP_HEADER_LEN)))?
        .ok_or_else(|| anyhow!("the PerpAssetMap does not exist"))?;
    let used =
        perp_asset_map_slots_used(&header).map_err(|e| anyhow!("PerpAssetMap header: {e:?}"))?;
    let length = PERP_ASSET_MAP_HEADER_LEN + used as usize * PERP_ASSET_MAP_ENTRY_LEN;
    let (slot, data) = rpc
        .account_data(&PERP_ASSET_MAP, Some((0, length)))?
        .ok_or_else(|| anyhow!("the PerpAssetMap does not exist"))?;
    let mut entries = BTreeMap::new();
    for index in 0..perp_asset_map_slots_used(&data).map_err(|e| anyhow!("PerpAssetMap: {e:?}"))? {
        // Spot-collateral slots and tombstoned entries are not perps: skip them.
        if let Ok(entry) = decode_perp_entry(&data, index) {
            let symbol = symbol_of(&entry);
            if symbols.contains(&symbol) {
                entries.entry(symbol).or_insert(entry);
            }
        }
    }
    let missing = symbols
        .iter()
        .filter(|s| !entries.contains_key(*s))
        .cloned()
        .collect();
    Ok(MapRead {
        slot,
        entries,
        missing,
    })
}

/// Re-read the entries already located by [`read_map`], with one sliced
/// read spanning them (the cadence loop's cheap read).
pub fn reread_entries(
    rpc: &Rpc,
    located: &BTreeMap<String, PerpPriceEntry>,
) -> Result<(u64, BTreeMap<String, PerpPriceEntry>)> {
    let lo = located
        .values()
        .map(|e| e.index)
        .min()
        .ok_or_else(|| anyhow!("no entry to re-read"))?;
    let hi = located.values().map(|e| e.index).max().unwrap_or(lo);
    let (_, header) = rpc
        .account_data(&PERP_ASSET_MAP, Some((0, PERP_ASSET_MAP_HEADER_LEN)))?
        .ok_or_else(|| anyhow!("the PerpAssetMap does not exist"))?;
    let offset = PERP_ASSET_MAP_HEADER_LEN + lo as usize * PERP_ASSET_MAP_ENTRY_LEN;
    let length = (hi - lo + 1) as usize * PERP_ASSET_MAP_ENTRY_LEN;
    let (slot, slice) = rpc
        .account_data(&PERP_ASSET_MAP, Some((offset, length)))?
        .ok_or_else(|| anyhow!("the PerpAssetMap does not exist"))?;
    // Rebuild a buffer the decoder accepts: the live header, zeros up to the
    // first entry read, then the slice.
    let mut data = header;
    data.resize(offset, 0);
    data.extend_from_slice(&slice);
    let mut out = BTreeMap::new();
    for (symbol, old) in located {
        let entry = decode_perp_entry(&data, old.index).map_err(|e| anyhow!("{symbol}: {e:?}"))?;
        if symbol_of(&entry) != *symbol {
            bail!(
                "{symbol}: entry {} now holds {:?}",
                old.index,
                symbol_of(&entry)
            );
        }
        out.insert(symbol.clone(), entry);
    }
    Ok((slot, out))
}

/// The global trader index and active trader buffer lists, header first,
/// from each header's arena count.
pub struct TraderLists {
    pub global_trader_index: Vec<Pubkey>,
    pub active_trader_buffer: Vec<Pubkey>,
}

pub fn trader_lists(rpc: &Rpc) -> Result<TraderLists> {
    let list = |header: Pubkey, seed: &[u8]| -> Result<Vec<Pubkey>> {
        let (_, data) = rpc
            .account_data(&header, Some((NUM_ARENAS_OFFSET, 2)))?
            .ok_or_else(|| anyhow!("Phoenix header {header} does not exist"))?;
        let arenas = u16::from_le_bytes(
            data.get(..2)
                .and_then(|b| b.try_into().ok())
                .ok_or_else(|| anyhow!("Phoenix header {header} has no arena count"))?,
        );
        let mut keys = vec![header];
        for i in 1..arenas {
            keys.push(
                Pubkey::find_program_address(&[seed, &i.to_le_bytes()], &PHOENIX_PROGRAM_ID).0,
            );
        }
        Ok(keys)
    };
    Ok(TraderLists {
        global_trader_index: list(GLOBAL_TRADER_INDEX_HEADER, b"global_trader_index")?,
        active_trader_buffer: list(ACTIVE_TRADER_BUFFER_HEADER, b"active_trader_buffer")?,
    })
}

/// The spline collection of a market: PDA `["spline", market]` under Phoenix.
pub fn spline_collection(market: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[b"spline", market.as_ref()], &PHOENIX_PROGRAM_ID).0
}

fn compute_unit_limit(units: u32) -> Instruction {
    let mut data = vec![2u8];
    data.extend_from_slice(&units.to_le_bytes());
    Instruction {
        program_id: COMPUTE_BUDGET_PROGRAM_ID,
        accounts: vec![],
        data,
    }
}

/// System `CreateAccount` of a zero-lamport scratch account owned by
/// Hawkeye, which the quote needs and closes after a successful quote.
fn create_scratch(payer: &Pubkey, scratch: &Pubkey, space: u64) -> Instruction {
    let mut data = 0u32.to_le_bytes().to_vec();
    data.extend_from_slice(&0u64.to_le_bytes());
    data.extend_from_slice(&space.to_le_bytes());
    data.extend_from_slice(HAWKEYE_PROGRAM_ID.as_ref());
    Instruction {
        program_id: SYSTEM_PROGRAM_ID,
        accounts: vec![
            AccountMeta::new(*payer, true),
            AccountMeta::new(*scratch, true),
        ],
        data,
    }
}

/// Unsigned wire bytes: a compact-u16 signature count, zeroed signatures,
/// then the message. Only ever simulated with `sigVerify` off.
pub fn wire(instructions: &[Instruction], payer: &Pubkey) -> Vec<u8> {
    let message = Message::new_with_blockhash(instructions, Some(payer), &Hash::default());
    let tx = Transaction::new_unsigned(message);
    let mut out = Vec::new();
    let mut n = tx.signatures.len();
    loop {
        let mut byte = (n & 0x7f) as u8;
        n >>= 7;
        if n != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if n == 0 {
            break;
        }
    }
    for signature in &tx.signatures {
        out.extend_from_slice(signature.as_ref());
    }
    out.extend_from_slice(&tx.message.serialize());
    out
}

/// Everything a view of one market needs.
pub struct MarketKeys<'a> {
    pub lists: &'a TraderLists,
    pub market: Pubkey,
    pub spline: Pubkey,
    pub asset_id: u32,
}

impl MarketKeys<'_> {
    fn bbo_accounts(&self) -> px::HawkeyeBboViewAccounts {
        px::HawkeyeBboViewAccounts {
            phoenix_program_id: PHOENIX_PROGRAM_ID,
            global_config: PHOENIX_GLOBAL_CONFIG,
            global_trader_index: self.lists.global_trader_index.clone(),
            active_trader_buffer: self.lists.active_trader_buffer.clone(),
            perp_asset_map: PERP_ASSET_MAP,
            orderbook: self.market,
            spline_collection: self.spline,
        }
    }
}

/// `view_bbo` of one market.
pub fn bbo_tx(keys: &MarketKeys<'_>, payer: &Pubkey) -> Vec<u8> {
    let view: Instruction = px::create_hawkeye_view_bbo_ix(keys.bbo_accounts()).into();
    wire(&[compute_unit_limit(VIEW_CU_LIMIT), view], payer)
}

/// `view_funding` of one asset, through `trader`'s view (the rate is the market's).
pub fn funding_tx(keys: &MarketKeys<'_>, trader: &Pubkey, payer: &Pubkey) -> Vec<u8> {
    let view: Instruction = px::create_hawkeye_view_funding_ix(
        px::HawkeyeTraderViewAccounts {
            phoenix_program_id: PHOENIX_PROGRAM_ID,
            global_config: PHOENIX_GLOBAL_CONFIG,
            global_trader_index: keys.lists.global_trader_index.clone(),
            active_trader_buffer: keys.lists.active_trader_buffer.clone(),
            perp_asset_map: PERP_ASSET_MAP,
            trader: *trader,
        },
        keys.asset_id,
    )
    .into();
    wire(&[compute_unit_limit(VIEW_CU_LIMIT), view], payer)
}

/// Order side of a quote.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum QuoteSide {
    /// Sell into the bids (Phoenix `Ask`): how a short hedge opens.
    Sell,
    /// Buy from the asks (Phoenix `Bid`): how a short hedge closes.
    Buy,
}

/// A fresh scratch address per quote: SHA-256 of the market, side, size and
/// the current time. It never needs a private key, since nothing is signed.
pub fn scratch_address(market: &Pubkey, side: QuoteSide, lots: u64, nonce: u64) -> Pubkey {
    let mut h = Sha256::new();
    h.update(b"vigil-measure scratch");
    h.update(market.as_ref());
    h.update([side as u8]);
    h.update(lots.to_le_bytes());
    h.update(nonce.to_le_bytes());
    Pubkey::new_from_array(h.finalize().into())
}

/// An immediate-or-cancel order of `lots` base lots with no limit price.
/// `reference_ticks` is the price Hawkeye measures slippage against (0 omits it).
#[derive(Clone, Copy, Debug)]
pub struct QuoteOrder {
    pub side: QuoteSide,
    pub lots: u64,
    pub reference_ticks: u64,
}

/// `view_order_quote` of `order` against the live book, for `trader`, with a
/// scratch account of `scratch_bytes` at `scratch`.
pub fn quote_tx(
    keys: &MarketKeys<'_>,
    trader: &Pubkey,
    payer: &Pubkey,
    order: QuoteOrder,
    scratch: &Pubkey,
    scratch_bytes: u64,
) -> Vec<u8> {
    let QuoteOrder {
        side,
        lots,
        reference_ticks,
    } = order;
    let sdk_side = match side {
        QuoteSide::Sell => px::Side::Ask,
        QuoteSide::Buy => px::Side::Bid,
    };
    let packet = px::OrderPacket::immediate_or_cancel(
        sdk_side,
        None,
        lots,
        None,
        0,
        0,
        px::SelfTradeBehavior::Abort,
        None,
        [0u8; 16],
        None,
        px::OrderFlags::None,
        false,
    );
    let view: Instruction = px::create_hawkeye_view_order_quote_ix(
        px::HawkeyeOrderQuoteAccounts {
            market: keys.bbo_accounts(),
            trader: *trader,
            scratch: *scratch,
        },
        &packet,
        reference_ticks,
    )
    .into();
    wire(
        &[
            compute_unit_limit(QUOTE_CU_LIMIT),
            create_scratch(payer, scratch, scratch_bytes),
            view,
        ],
        payer,
    )
}

/// Hawkeye's typed answer, if the simulation returned one from Hawkeye.
pub fn hawkeye_answer(sim: &Simulation) -> Option<px::HawkeyeReturnData> {
    let (program, data) = sim.return_data.as_ref()?;
    if *program != HAWKEYE_PROGRAM_ID {
        return None;
    }
    px::decode_hawkeye_return_data(data).ok()
}

/// Base lots worth `usd` at `price_ticks`: a base lot costs
/// `ticks * tick_size` quote lots (micro-USD). Rounded down; at least one.
pub fn lots_for_usd(usd: u64, price_ticks: u64, tick_size: u64) -> Option<u64> {
    let micro_usd_per_lot = u128::from(price_ticks).checked_mul(u128::from(tick_size))?;
    if micro_usd_per_lot == 0 {
        return None;
    }
    let lots = u128::from(usd) * 1_000_000 / micro_usd_per_lot;
    u64::try_from(lots.max(1)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lots_match_the_night_run() {
        // NVDA at 15,678 ticks, tick size 10: the night run's $1k and $100k sells.
        assert_eq!(lots_for_usd(1_000, 15_678, 10), Some(6_378));
        assert_eq!(lots_for_usd(100_000, 15_678, 10), Some(637_836));
        assert_eq!(lots_for_usd(1_000, 0, 10), None);
    }

    #[test]
    fn a_quote_transaction_has_two_zero_signatures_and_the_payer_first() {
        let lists = TraderLists {
            global_trader_index: vec![GLOBAL_TRADER_INDEX_HEADER],
            active_trader_buffer: vec![ACTIVE_TRADER_BUFFER_HEADER],
        };
        let market = Pubkey::new_unique();
        let keys = MarketKeys {
            lists: &lists,
            spline: spline_collection(&market),
            market,
            asset_id: 39,
        };
        let (payer, trader) = (Pubkey::new_unique(), Pubkey::new_unique());
        let scratch = scratch_address(&market, QuoteSide::Buy, 10, 1);
        let order = QuoteOrder {
            side: QuoteSide::Buy,
            lots: 10,
            reference_ticks: 0,
        };
        let bytes = quote_tx(&keys, &trader, &payer, order, &scratch, 4_000_000);
        assert_eq!(bytes[0], 2, "payer and scratch sign");
        assert!(
            bytes[1..129].iter().all(|b| *b == 0),
            "signatures are zeroed"
        );
        let message = &bytes[129..];
        assert_eq!(message[0], 2, "two required signatures");
        assert_eq!(
            &message[4..36],
            payer.as_ref(),
            "payer is the first account"
        );
        assert!(bytes.len() <= 1_232, "fits a packet: {} bytes", bytes.len());
        assert_ne!(scratch, scratch_address(&market, QuoteSide::Sell, 10, 1));
    }
}
