//! The PerpAssetMap decoder of `crates/phoenix-cpi` on real bytes.
//!
//! 1. Mainnet, fetched once at slot 476,510,927 (2026-12-02 09:02:33 UTC,
//!    04:02 ET, the first minutes of the pre-market), nine markets against
//!    Phoenix's API answers recorded in the same run.
//! 2. Every active perp entry of the same bytes against the SDK's own
//!    decoder (rise-public 930d600): this is what pins the offsets.
//! 3. The fixture exchange's map the LiteSVM tests run on, against the SDK.

use phoenix_cpi::{
    decode_perp_entry, perp_asset_map_slots_used, PerpAssetMapError, PerpPriceEntry,
};
use phoenix_rise_accounts::perp_asset_map::PerpAssetMap;
use vigil_tests::harness::World;
use vigil_tests::pam::{load_mainnet_pam, PamFixture, MARKETS};

/// Tolerance on |decoded mark - API mark|, in bps of the API mark.
///
/// The API's mark-price answers came 19 to 41 slots after the account read
/// (`api_mark_price[*].markPrice.slot` against `slot`), so the two differ by
/// whatever the mark moved in between. The cadence logs of our read-only mainnet
/// measurements of 1 to 2 Dec 2026 (the night run and the on-chain price run,
/// 18,801 pairs of polls 15 to 45 slots apart on NVDA, TSLA and SPY in cash,
/// post-market and overnight sessions) measure that move: p50 0.24 bps, p99
/// 10.3 bps, p99.9 12.14 bps, max 31.7 bps. The tolerance is the p99.9
/// rounded up. Those measurements' own decode-versus-API comparison found identical marks, or 2 to 3 ticks apart at 18 to 26 slots of lag.
const MARK_TOLERANCE_BPS: f64 = 13.0;

/// Every field the decoder returns, against the SDK's decode of the same entry.
fn assert_same_as_sdk(
    label: &str,
    mine: &PerpPriceEntry,
    sdk: &phoenix_rise_accounts::perp_asset_map::PerpAssetMetadataEntry,
) {
    let m = &sdk.metadata;
    let mark = &m.oracle_price().mark_price;
    assert_eq!(mine.symbol_str(), sdk.symbol.as_bytes(), "{label}: symbol");
    assert_eq!(mine.mark.slot, mark.price.slot, "{label}: mark slot");
    assert_eq!(
        mine.mark.ticks,
        mark.price.ticks.as_inner(),
        "{label}: mark ticks"
    );
    for (i, spot) in mark
        .spot_price_component
        .last_exchange_spot_price
        .iter()
        .enumerate()
    {
        assert_eq!(mine.spot[i].slot, spot.slot, "{label}: spot {i} slot");
        assert_eq!(
            mine.spot[i].ticks,
            spot.ticks.as_inner(),
            "{label}: spot {i} ticks"
        );
    }
    assert_eq!(
        mine.spot_stale_threshold, mark.spot_price_component.stale_threshold,
        "{label}: stale threshold"
    );
    let market = m.static_market_params();
    assert_eq!(
        mine.market_account.to_bytes(),
        market.market_account,
        "{label}: market"
    );
    assert_eq!(
        mine.tick_size,
        market.tick_size.as_inner(),
        "{label}: tick size"
    );
    assert_eq!(mine.asset_id, market.asset_id(), "{label}: asset id");
    assert_eq!(
        mine.base_lot_decimals, market.base_lot_decimals,
        "{label}: bld"
    );
    assert_eq!(mine.asset_flags, m.asset_flags().bits, "{label}: flags");
    assert_eq!(
        mine.is_internal(),
        m.asset_flags().is_commodities_after_hours,
        "{label}: after hours"
    );
    assert_eq!(
        mine.is_reopen(),
        m.asset_flags().is_commodities_reopen,
        "{label}: reopen"
    );
    assert_eq!(
        mine.after_hours_radius_ticks,
        m.commodities_after_hours_radius().as_inner(),
        "{label}: radius"
    );
    assert_eq!(
        mine.last_known_index_ticks,
        m.last_known_index_price().map_or(0, |t| t.as_inner()),
        "{label}: last known index"
    );
    assert_eq!(
        mine.last_index_expiry_timestamp,
        m.last_index_expiry_timestamp(),
        "{label}: expiry"
    );
    assert_eq!(
        mine.after_hours_radius_bps,
        m.commodities_after_hours_radius_bps().as_inner(),
        "{label}: radius bps"
    );
}

/// Compare every active perp entry of `data` with the SDK, in account order.
/// Returns the number of entries compared.
fn pin_all_entries(label: &str, data: &[u8]) -> usize {
    let sdk = PerpAssetMap::try_from_account_bytes(data).expect("SDK decodes the map");
    let used = perp_asset_map_slots_used(data).expect("header");
    assert_eq!(used, sdk.slots_used(), "{label}: slots used");
    let mut mine = Vec::new();
    let mut skipped = 0;
    for index in 0..used {
        match decode_perp_entry(data, index) {
            Ok(entry) => mine.push(entry),
            Err(PerpAssetMapError::NotPerp | PerpAssetMapError::Tombstoned) => skipped += 1,
            Err(error) => panic!("{label}: entry {index}: {error:?}"),
        }
    }
    let theirs: Vec<_> = sdk.iter().map(|e| e.expect("SDK entry")).collect();
    assert_eq!(
        mine.len(),
        theirs.len(),
        "{label}: number of active perp entries"
    );
    for (m, s) in mine.iter().zip(&theirs) {
        assert_same_as_sdk(&format!("{label} entry {}", m.index), m, s);
    }
    // Past the used slots: an error, never a panic, and never a read of an empty slot.
    assert_eq!(
        decode_perp_entry(data, used),
        Err(PerpAssetMapError::IndexOutOfRange)
    );
    println!(
        "PAM | {label} | {used} slots used | {} active perp entries pinned against the SDK | {skipped} skipped (spot collateral or tombstoned)",
        mine.len()
    );
    mine.len()
}

#[test]
fn every_mainnet_perp_entry_decodes_as_the_sdk_does() {
    let pam = load_mainnet_pam();
    assert_eq!(pam.address, phoenix_cpi::mainnet::PERP_ASSET_MAP);
    assert_eq!(pam.owner, phoenix_cpi::PHOENIX_PROGRAM_ID);
    assert_eq!(pam.data.len(), phoenix_cpi::PERP_ASSET_MAP_LEN);
    let n = pin_all_entries("mainnet", &pam.data);
    assert!(n >= 100, "mainnet lists more than 100 perps, decoded {n}");
    // Phoenix's asset id equals the entry index on every equity perp, but not
    // on every entry: some carry high bits (GOLD: 0x1_0014 at entry 20). The
    // asset id is therefore not an identity check; the orderbook is.
    let used = perp_asset_map_slots_used(&pam.data).unwrap();
    let mut differ = Vec::new();
    for index in 0..used {
        if let Ok(entry) = decode_perp_entry(&pam.data, index) {
            assert_eq!(entry.asset_id & 0xffff, index, "{:?}", entry.symbol_str());
            if entry.asset_id != index {
                differ.push(format!(
                    "{} (entry {index}, asset id {:#x})",
                    String::from_utf8_lossy(entry.symbol_str()),
                    entry.asset_id
                ));
            }
        }
    }
    println!(
        "PAM | asset id differs from the entry index on {} entries: {}",
        differ.len(),
        differ.join(", ")
    );
    for symbol in MARKETS {
        let id = pam.asset_id(symbol);
        assert_eq!(
            decode_perp_entry(&pam.data, id).unwrap().asset_id,
            id,
            "{symbol}"
        );
    }
    // A cut account is refused, not read past its end.
    let cut = &pam.data[..PamFixture::entry_range(39).end - 1];
    assert_eq!(decode_perp_entry(cut, 39), Err(PerpAssetMapError::TooShort));
    assert!(decode_perp_entry(cut, 38).is_ok(), "positive control");
}

#[test]
fn mainnet_decode_matches_phoenix_api_at_fetch_time() {
    let pam = load_mainnet_pam();
    println!(
        "PAM | mainnet slot {} | fetched {} | sha256 {}",
        pam.slot,
        pam.meta["fetched_at_utc"].as_str().unwrap(),
        pam.meta["sha256"].as_str().unwrap()
    );
    println!("PAM | market | entry | mark ticks (slot lag) | decoded USD | API USD (API slot lag) | diff bps | median of 5 spot | flags | band bps");
    for symbol in MARKETS {
        let id = pam.asset_id(symbol);
        let api = &pam.meta["api_market"][symbol];
        let entry =
            decode_perp_entry(&pam.data, id).unwrap_or_else(|error| panic!("{symbol}: {error:?}"));
        // Identity and scales: exact.
        assert_eq!(entry.symbol_str(), symbol.as_bytes());
        assert_eq!(entry.asset_id, id, "{symbol}: asset id");
        assert_eq!(
            entry.market_account,
            pam.market_pubkey(symbol),
            "{symbol}: orderbook"
        );
        assert_eq!(
            entry.tick_size,
            api["tickSize"].as_u64().unwrap(),
            "{symbol}"
        );
        assert_eq!(
            i64::from(entry.base_lot_decimals),
            api["baseLotsDecimals"].as_i64().unwrap(),
            "{symbol}"
        );
        // Regime: exact (the API mirrors the account's flags).
        let regime = &api["commodityMetadata"];
        assert_eq!(
            entry.is_internal(),
            regime["isAfterHours"].as_bool().unwrap(),
            "{symbol}"
        );
        assert_eq!(
            entry.is_reopen(),
            regime["isReopen"].as_bool().unwrap(),
            "{symbol}"
        );
        assert_eq!(
            entry.after_hours_radius_ticks,
            regime["afterHoursRadius"]["value"].as_u64().unwrap(),
            "{symbol}: after-hours radius"
        );
        // Mark: within the drift the API's later read allows.
        let (api_usd, api_slot) = pam.api_mark(symbol);
        assert!(
            api_slot >= pam.slot,
            "{symbol}: the API answered after the read"
        );
        let decoded_micro = entry.micro_usd_per_unit(entry.mark.ticks).unwrap();
        let decoded_usd = decoded_micro as f64 / 1e6;
        let diff_bps = (decoded_usd - api_usd) / api_usd * 1e4;
        println!(
            "PAM | {symbol} | {id} | {} ({}) | {decoded_usd:.4} | {api_usd} ({}) | {diff_bps:+.2} | {} | {} | {}",
            entry.mark.ticks,
            pam.slot - entry.mark.slot,
            api_slot - pam.slot,
            entry.median_spot_ticks(),
            entry.asset_flags,
            entry.after_hours_radius_bps,
        );
        assert!(
            diff_bps.abs() <= MARK_TOLERANCE_BPS,
            "{symbol}: decoded mark {decoded_usd} vs API {api_usd}: {diff_bps:.2} bps"
        );
        // Every equity perp reads external, with a stored band and 50-slot staleness.
        assert_eq!(
            entry.asset_flags,
            phoenix_cpi::ASSET_FLAG_COMMODITY,
            "{symbol}"
        );
        assert_eq!(entry.spot_stale_threshold, 50, "{symbol}");
        assert!(entry.after_hours_radius_bps > 0, "{symbol}");
    }
    // Bands read in our mainnet measurements of 1 to 2 Dec 2026: 500 bps on 20x names, 667 MU, 1,000 CRCL.
    for (symbol, bps) in [("NVDA", 500), ("SPY", 500), ("MU", 667), ("CRCL", 1_000)] {
        let entry = decode_perp_entry(&pam.data, pam.asset_id(symbol)).unwrap();
        assert_eq!(entry.after_hours_radius_bps, bps, "{symbol}");
    }
}

#[test]
fn the_fixture_exchange_map_decodes_as_the_sdk_does() {
    let world = World::phoenix_only();
    let account = world.account(&world.perp_asset_map).expect("fixture map");
    assert_eq!(account.owner, phoenix_cpi::PHOENIX_PROGRAM_ID);
    let n = pin_all_entries("fixture exchange", &account.data);
    assert!(n > 0);
    let used = perp_asset_map_slots_used(&account.data).unwrap();
    for index in 0..used {
        if let Ok(e) = decode_perp_entry(&account.data, index) {
            println!(
                "PAM | fixture | entry {index} | {} | asset id {} | mark {} | median {} | flags {} | tick {} bld {}",
                String::from_utf8_lossy(e.symbol_str()),
                e.asset_id,
                e.mark.ticks,
                e.median_spot_ticks(),
                e.asset_flags,
                e.tick_size,
                e.base_lot_decimals
            );
        }
    }
}
