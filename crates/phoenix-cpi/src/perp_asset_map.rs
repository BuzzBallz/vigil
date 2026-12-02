//! Zero-copy read of one entry of Phoenix's `PerpAssetMap` account.
//!
//! The account (mainnet `2nHGAaEw3D5dd4hVueaUNoygkQFmoeKqRQWnSPqSMFUC`, owned
//! by Phoenix, 1,622,064 bytes) is a 48-byte header followed by up to 1,024
//! entries of 1,584 bytes. Offsets come from the SDK's `#[repr(C)]` layouts
//! (rise-public 930d600, `rust/accounts/src/perp_asset_map/{mod,price,metadata}.rs`)
//! and are pinned against the SDK's decoder on the real mainnet bytes in
//! `tests/perp_asset_map.rs`. Only the fields valuation needs are read; each
//! read is bounds-checked, so a short account or an index past the used slots
//! is an error, never a panic.
//!
//! ```text
//! header   0..8     discriminant              8e3673df7cef6c26
//!          32..36   slots_used                u32
//!          40..48   capacity                  u64
//! entry i starts at 48 + 1584 * i:
//!          0..16    symbol                    [u8; 16], NUL padded
//!          32 / 40  mark price slot / ticks   u64 / u64
//!          48..128  spot oracle prices[5]     (slot u64, ticks u64); the index is their median
//!          136      spot stale threshold      u64 slots (50 on every equity perp)
//!          920..952 market account (orderbook)
//!          952      tick size                 u64 quote lots per base lot per tick
//!          960      asset id, low 16 bits     u16
//!          962      base lot decimals         i8
//!          964      asset id, high 16 bits    u16
//!          1466     is_tombstoned             u8
//!          1472     asset_flags               u8: bit 1 reopen, bit 2 after hours (internal pricing)
//!          1480     after-hours radius        u64 ticks (0 outside internal periods)
//!          1488     last known index price    u64 ticks (0 = none)
//!          1496     last index expiry         u64 unix seconds
//!          1504     after-hours radius bps    u64 (the band around the last known index)
//!          1583     asset map variant         u8: 0 perp, 1 spot collateral
//! ```
//!
//! Prices are in ticks. One tick is `tick_size` quote lots per base lot; a
//! quote lot is one PhUSD atom (10^-6 USD) and a base lot is 10^-bld units of
//! the underlying, so a price in micro-USD per share is
//! `ticks * tick_size * 10^bld` (see [`PerpPriceEntry::micro_usd_per_unit`]).

use solana_pubkey::Pubkey;

/// `PerpAssetMap` discriminant (first eight bytes of the account).
pub const PERP_ASSET_MAP_DISCRIMINANT: [u8; 8] = [0x8e, 0x36, 0x73, 0xdf, 0x7c, 0xef, 0x6c, 0x26];
/// Header length.
pub const PERP_ASSET_MAP_HEADER_LEN: usize = 48;
/// Length of one entry.
pub const PERP_ASSET_MAP_ENTRY_LEN: usize = 1_584;
/// Entries the account can hold.
pub const PERP_ASSET_MAP_CAPACITY: usize = 1_024;
/// Full account length: 1,622,064 bytes.
pub const PERP_ASSET_MAP_LEN: usize =
    PERP_ASSET_MAP_HEADER_LEN + PERP_ASSET_MAP_CAPACITY * PERP_ASSET_MAP_ENTRY_LEN;
/// Oracle spot prices per entry.
pub const MAX_ORACLES: usize = 5;

/// `asset_flags` bit 0: commodity (equity) market.
pub const ASSET_FLAG_COMMODITY: u8 = 1 << 0;
/// `asset_flags` bit 1: reopen (seconds after an internal period ends).
pub const ASSET_FLAG_REOPEN: u8 = 1 << 1;
/// `asset_flags` bit 2: after hours, Phoenix prices internally inside a band.
pub const ASSET_FLAG_AFTER_HOURS: u8 = 1 << 2;

const HEADER_SLOTS_USED: usize = 32;
const HEADER_CAPACITY: usize = 40;

const ENTRY_MARK: usize = 32;
const ENTRY_SPOT: usize = 48;
const ENTRY_SPOT_STALE_THRESHOLD: usize = 136;
const ENTRY_MARKET_ACCOUNT: usize = 920;
const ENTRY_TICK_SIZE: usize = 952;
const ENTRY_ASSET_ID_LOW: usize = 960;
const ENTRY_BASE_LOT_DECIMALS: usize = 962;
const ENTRY_ASSET_ID_HIGH: usize = 964;
const ENTRY_TOMBSTONED: usize = 1_466;
const ENTRY_ASSET_FLAGS: usize = 1_472;
const ENTRY_AFTER_HOURS_RADIUS: usize = 1_480;
const ENTRY_LAST_KNOWN_INDEX: usize = 1_488;
const ENTRY_LAST_INDEX_EXPIRY: usize = 1_496;
const ENTRY_AFTER_HOURS_RADIUS_BPS: usize = 1_504;
const ENTRY_VARIANT: usize = 1_583;

/// Why bytes are not a usable `PerpAssetMap` entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PerpAssetMapError {
    /// Shorter than the header, or than the end of the requested entry.
    TooShort,
    /// The first eight bytes are not the `PerpAssetMap` discriminant.
    WrongDiscriminant,
    /// The index is not below the header's `slots_used` (or its capacity).
    IndexOutOfRange,
    /// The slot holds a spot collateral collection, not a perp market.
    NotPerp,
    /// The slot was removed.
    Tombstoned,
}

/// A price and the slot it was written at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TicksAtSlot {
    pub slot: u64,
    pub ticks: u64,
}

/// The fields of one perp entry that valuation reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PerpPriceEntry {
    /// Entry index in the map (`48 + 1584 * index`).
    pub index: u32,
    pub symbol: [u8; 16],
    pub mark: TicksAtSlot,
    /// The five external (or, in internal periods, Phoenix-internal) oracle spot prices.
    pub spot: [TicksAtSlot; MAX_ORACLES],
    pub spot_stale_threshold: u64,
    /// The orderbook (market account) of this perp.
    pub market_account: Pubkey,
    pub tick_size: u64,
    /// Phoenix's asset id: the entry index in its low 16 bits; equal to it on
    /// every equity perp, with high bits set on some entries (GOLD `0x1_0014`).
    pub asset_id: u32,
    pub base_lot_decimals: i8,
    pub asset_flags: u8,
    pub after_hours_radius_ticks: u64,
    pub last_known_index_ticks: u64,
    pub last_index_expiry_timestamp: u64,
    pub after_hours_radius_bps: u64,
}

fn read_u64(data: &[u8], offset: usize) -> Result<u64, PerpAssetMapError> {
    let bytes: [u8; 8] = data
        .get(offset..offset + 8)
        .and_then(|s| s.try_into().ok())
        .ok_or(PerpAssetMapError::TooShort)?;
    Ok(u64::from_le_bytes(bytes))
}

fn read_u16(data: &[u8], offset: usize) -> Result<u16, PerpAssetMapError> {
    let bytes: [u8; 2] = data
        .get(offset..offset + 2)
        .and_then(|s| s.try_into().ok())
        .ok_or(PerpAssetMapError::TooShort)?;
    Ok(u16::from_le_bytes(bytes))
}

fn read_u8(data: &[u8], offset: usize) -> Result<u8, PerpAssetMapError> {
    data.get(offset).copied().ok_or(PerpAssetMapError::TooShort)
}

/// Number of used slots in the map (entries `0..slots_used` may be read).
pub fn perp_asset_map_slots_used(data: &[u8]) -> Result<u32, PerpAssetMapError> {
    if data.len() < PERP_ASSET_MAP_HEADER_LEN {
        return Err(PerpAssetMapError::TooShort);
    }
    if data[..8] != PERP_ASSET_MAP_DISCRIMINANT {
        return Err(PerpAssetMapError::WrongDiscriminant);
    }
    let used = u32::from_le_bytes(
        data[HEADER_SLOTS_USED..HEADER_SLOTS_USED + 4]
            .try_into()
            .map_err(|_| PerpAssetMapError::TooShort)?,
    );
    let capacity = read_u64(data, HEADER_CAPACITY)?;
    // `slots_used` above the capacity (or above the 1,024 entries the
    // account is sized for) is not a map Phoenix wrote.
    if u64::from(used) > capacity || used as usize > PERP_ASSET_MAP_CAPACITY {
        return Err(PerpAssetMapError::IndexOutOfRange);
    }
    Ok(used)
}

/// Decode entry `index` of a `PerpAssetMap`'s raw data.
///
/// Checks the discriminant, that `index < slots_used`, that the entry lies
/// inside `data`, that the slot is a perp and is not tombstoned. The caller
/// checks that the account is owned by Phoenix and is the expected address:
/// bytes alone prove nothing about who wrote them.
pub fn decode_perp_entry(data: &[u8], index: u32) -> Result<PerpPriceEntry, PerpAssetMapError> {
    let used = perp_asset_map_slots_used(data)?;
    if index >= used {
        return Err(PerpAssetMapError::IndexOutOfRange);
    }
    let start = (index as usize)
        .checked_mul(PERP_ASSET_MAP_ENTRY_LEN)
        .and_then(|offset| offset.checked_add(PERP_ASSET_MAP_HEADER_LEN))
        .ok_or(PerpAssetMapError::IndexOutOfRange)?;
    let entry = data
        .get(start..start + PERP_ASSET_MAP_ENTRY_LEN)
        .ok_or(PerpAssetMapError::TooShort)?;
    if read_u8(entry, ENTRY_VARIANT)? != 0 {
        return Err(PerpAssetMapError::NotPerp);
    }
    if read_u8(entry, ENTRY_TOMBSTONED)? != 0 {
        return Err(PerpAssetMapError::Tombstoned);
    }
    let pair = |offset: usize| -> Result<TicksAtSlot, PerpAssetMapError> {
        Ok(TicksAtSlot {
            slot: read_u64(entry, offset)?,
            ticks: read_u64(entry, offset + 8)?,
        })
    };
    let mut spot = [TicksAtSlot::default(); MAX_ORACLES];
    for (i, price) in spot.iter_mut().enumerate() {
        *price = pair(ENTRY_SPOT + 16 * i)?;
    }
    let mut symbol = [0u8; 16];
    symbol.copy_from_slice(&entry[..16]);
    let market: [u8; 32] = entry[ENTRY_MARKET_ACCOUNT..ENTRY_MARKET_ACCOUNT + 32]
        .try_into()
        .map_err(|_| PerpAssetMapError::TooShort)?;
    Ok(PerpPriceEntry {
        index,
        symbol,
        mark: pair(ENTRY_MARK)?,
        spot,
        spot_stale_threshold: read_u64(entry, ENTRY_SPOT_STALE_THRESHOLD)?,
        market_account: Pubkey::new_from_array(market),
        tick_size: read_u64(entry, ENTRY_TICK_SIZE)?,
        asset_id: u32::from(read_u16(entry, ENTRY_ASSET_ID_LOW)?)
            | u32::from(read_u16(entry, ENTRY_ASSET_ID_HIGH)?) << 16,
        base_lot_decimals: read_u8(entry, ENTRY_BASE_LOT_DECIMALS)? as i8,
        asset_flags: read_u8(entry, ENTRY_ASSET_FLAGS)?,
        after_hours_radius_ticks: read_u64(entry, ENTRY_AFTER_HOURS_RADIUS)?,
        last_known_index_ticks: read_u64(entry, ENTRY_LAST_KNOWN_INDEX)?,
        last_index_expiry_timestamp: read_u64(entry, ENTRY_LAST_INDEX_EXPIRY)?,
        after_hours_radius_bps: read_u64(entry, ENTRY_AFTER_HOURS_RADIUS_BPS)?,
    })
}

impl PerpPriceEntry {
    /// True while Phoenix prices this perp internally (after hours, inside a band).
    pub const fn is_internal(&self) -> bool {
        self.asset_flags & ASSET_FLAG_AFTER_HOURS != 0
    }

    /// True during the reopen state that follows an internal period.
    pub const fn is_reopen(&self) -> bool {
        self.asset_flags & ASSET_FLAG_REOPEN != 0
    }

    /// The symbol without its NUL padding.
    pub fn symbol_str(&self) -> &[u8] {
        let end = self.symbol.iter().position(|&b| b == 0).unwrap_or(16);
        &self.symbol[..end]
    }

    /// Median of the five oracle spot prices, whatever their age: the index
    /// Phoenix's Hawkeye view reports when all five are live. Valuation
    /// does not use it directly (it filters stale writes first).
    pub fn median_spot_ticks(&self) -> u64 {
        let mut ticks = [0u64; MAX_ORACLES];
        for (out, price) in ticks.iter_mut().zip(self.spot.iter()) {
            *out = price.ticks;
        }
        ticks.sort_unstable();
        ticks[MAX_ORACLES / 2]
    }

    /// A price in ticks as micro-USD per unit of the underlying (one share),
    /// `ticks * tick_size * 10^base_lot_decimals`, rounded down when the
    /// decimals are negative. `None` on overflow of a u64.
    pub fn micro_usd_per_unit(&self, ticks: u64) -> Option<u64> {
        let quote_lots_per_base_lot = u128::from(ticks).checked_mul(u128::from(self.tick_size))?;
        let exponent = u32::from(self.base_lot_decimals.unsigned_abs());
        let scale = 10u128.checked_pow(exponent)?;
        let value = if self.base_lot_decimals >= 0 {
            quote_lots_per_base_lot.checked_mul(scale)?
        } else {
            quote_lots_per_base_lot / scale
        };
        u64::try_from(value).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map with `used` slots and `len` bytes, entry `i` holding symbol "S{i}".
    fn map(used: u32, len: usize) -> Vec<u8> {
        let mut data = vec![0u8; len];
        data[..8].copy_from_slice(&PERP_ASSET_MAP_DISCRIMINANT);
        data[32..36].copy_from_slice(&used.to_le_bytes());
        data[40..48].copy_from_slice(&(PERP_ASSET_MAP_CAPACITY as u64).to_le_bytes());
        data
    }

    fn entry_mut(data: &mut [u8], index: usize) -> &mut [u8] {
        let start = PERP_ASSET_MAP_HEADER_LEN + index * PERP_ASSET_MAP_ENTRY_LEN;
        &mut data[start..start + PERP_ASSET_MAP_ENTRY_LEN]
    }

    #[test]
    fn fields_are_read_at_their_offsets() {
        let len = PERP_ASSET_MAP_HEADER_LEN + 3 * PERP_ASSET_MAP_ENTRY_LEN;
        let mut data = map(3, len);
        let e = entry_mut(&mut data, 2);
        e[..4].copy_from_slice(b"NVDA");
        e[32..40].copy_from_slice(&100u64.to_le_bytes());
        e[40..48].copy_from_slice(&15_292u64.to_le_bytes());
        for i in 0..5 {
            e[48 + 16 * i..56 + 16 * i].copy_from_slice(&(90 + i as u64).to_le_bytes());
            e[56 + 16 * i..64 + 16 * i].copy_from_slice(&(15_290 + i as u64).to_le_bytes());
        }
        e[136..144].copy_from_slice(&50u64.to_le_bytes());
        e[920..952].copy_from_slice(&[9u8; 32]);
        e[952..960].copy_from_slice(&10u64.to_le_bytes());
        e[960..962].copy_from_slice(&0x0027u16.to_le_bytes());
        e[962] = 3;
        e[964..966].copy_from_slice(&0x0001u16.to_le_bytes());
        e[1472] = ASSET_FLAG_COMMODITY | ASSET_FLAG_AFTER_HOURS;
        e[1480..1488].copy_from_slice(&7u64.to_le_bytes());
        e[1488..1496].copy_from_slice(&15_048u64.to_le_bytes());
        e[1496..1504].copy_from_slice(&1_796_000_700u64.to_le_bytes());
        e[1504..1512].copy_from_slice(&500u64.to_le_bytes());
        let got = decode_perp_entry(&data, 2).unwrap();
        assert_eq!(got.symbol_str(), b"NVDA");
        assert_eq!(
            got.mark,
            TicksAtSlot {
                slot: 100,
                ticks: 15_292
            }
        );
        assert_eq!(
            got.spot[4],
            TicksAtSlot {
                slot: 94,
                ticks: 15_294
            }
        );
        assert_eq!(got.median_spot_ticks(), 15_292);
        assert_eq!(got.spot_stale_threshold, 50);
        assert_eq!(got.market_account, Pubkey::new_from_array([9; 32]));
        assert_eq!(
            (got.tick_size, got.asset_id, got.base_lot_decimals),
            (10, 0x1_0027, 3)
        );
        assert!(got.is_internal() && !got.is_reopen());
        assert_eq!(
            (
                got.after_hours_radius_ticks,
                got.last_known_index_ticks,
                got.last_index_expiry_timestamp,
                got.after_hours_radius_bps
            ),
            (7, 15_048, 1_796_000_700, 500)
        );
        // $152.92 = 152,920,000 micro-USD per share.
        assert_eq!(got.micro_usd_per_unit(15_292), Some(152_920_000));
    }

    #[test]
    fn every_malformed_input_is_an_error_never_a_panic() {
        let len = PERP_ASSET_MAP_HEADER_LEN + 2 * PERP_ASSET_MAP_ENTRY_LEN;
        let good = map(2, len);
        assert!(decode_perp_entry(&good, 1).is_ok(), "positive control");
        assert_eq!(
            decode_perp_entry(&good, 2),
            Err(PerpAssetMapError::IndexOutOfRange)
        );
        assert_eq!(
            decode_perp_entry(&good, u32::MAX),
            Err(PerpAssetMapError::IndexOutOfRange)
        );
        // Entry 1 cut by one byte.
        assert_eq!(
            decode_perp_entry(&good[..len - 1], 1),
            Err(PerpAssetMapError::TooShort)
        );
        assert!(decode_perp_entry(&good[..len - 1], 0).is_ok());
        for cut in [0, 7, 8, 47] {
            assert_eq!(
                decode_perp_entry(&good[..cut], 0),
                Err(PerpAssetMapError::TooShort)
            );
        }
        let mut wrong = good.clone();
        wrong[0] ^= 1;
        assert_eq!(
            decode_perp_entry(&wrong, 0),
            Err(PerpAssetMapError::WrongDiscriminant)
        );
        // slots_used above capacity.
        let mut over = good.clone();
        over[40..48].copy_from_slice(&1u64.to_le_bytes());
        assert_eq!(
            decode_perp_entry(&over, 0),
            Err(PerpAssetMapError::IndexOutOfRange)
        );
        let mut over = good.clone();
        over[32..36].copy_from_slice(&1_025u32.to_le_bytes());
        over[40..48].copy_from_slice(&u64::MAX.to_le_bytes());
        assert_eq!(
            decode_perp_entry(&over, 0),
            Err(PerpAssetMapError::IndexOutOfRange)
        );
        let mut spot = good.clone();
        entry_mut(&mut spot, 1)[1583] = 1;
        assert_eq!(decode_perp_entry(&spot, 1), Err(PerpAssetMapError::NotPerp));
        let mut tomb = good.clone();
        entry_mut(&mut tomb, 0)[1466] = 1;
        assert_eq!(
            decode_perp_entry(&tomb, 0),
            Err(PerpAssetMapError::Tombstoned)
        );
    }

    #[test]
    fn price_scaling_rounds_down_and_refuses_overflow() {
        let mut data = map(1, PERP_ASSET_MAP_HEADER_LEN + PERP_ASSET_MAP_ENTRY_LEN);
        let e = entry_mut(&mut data, 0);
        e[952..960].copy_from_slice(&7u64.to_le_bytes());
        e[962] = (-2i8) as u8;
        let entry = decode_perp_entry(&data, 0).unwrap();
        // 1,234 * 7 / 100 = 86.38 -> 86.
        assert_eq!(entry.micro_usd_per_unit(1_234), Some(86));
        let mut big = entry;
        big.base_lot_decimals = 30;
        assert_eq!(big.micro_usd_per_unit(1), None);
        big.base_lot_decimals = 12;
        big.tick_size = 10_000;
        assert_eq!(big.micro_usd_per_unit(u64::from(u32::MAX)), None);
        big.base_lot_decimals = -128;
        assert_eq!(big.micro_usd_per_unit(1), None, "10^128 overflows u128");
    }
}
