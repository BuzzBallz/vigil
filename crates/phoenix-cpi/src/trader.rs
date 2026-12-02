//! Trader account: PDA derivation and the fixed header.
//!
//! Only the fields `link_phoenix` needs are decoded. Offsets come from the
//! SDK's `#[repr(C)] TraderHeader` (224 bytes) and are pinned against it in
//! `tests/pin_against_sdk.rs`.
//!
//! ```text
//!   0..8    discriminant            sha256("account:trader")[..8]
//!   8..24   sequence number         (u64 sequence, u64 last update slot)
//!  24..56   key
//!  56..88   authority
//!  88..96   quote_lot_collateral    i64
//!  96..100  capability flags        u32
//! 100..104  (padding, position sequence, fee multipliers)
//! 104..112  padding
//! 112..116  max_positions           u32
//! 116..120  trader_preference_bits  u32
//! 120..152  position_authority
//! 152..154  num_markets_with_splines u16
//! 154       trader_pda_index        u8
//! 155       trader_subaccount_index u8
//! 156..188  funding_key
//! 188..192  padding
//! 192..200  last_deposit_slot       u64
//! 200..224  conditional_order_bits
//! ```

use solana_pubkey::Pubkey;

use crate::ids::{PHOENIX_PROGRAM_ID, TRADER_SEED};

/// Length of the fixed trader header.
pub const TRADER_HEADER_LEN: usize = 224;
/// `sha256("account:trader")[..8]`.
pub const TRADER_ACCOUNT_DISCRIMINANT: [u8; 8] = [0x29, 0x61, 0x49, 0x69, 0x6e, 0xd6, 0x70, 0x09];

/// HOT participation bit in the global trader index.
pub const CAPABILITY_HOT: u32 = 1 << 0;
/// Resting limit orders.
pub const CAPABILITY_CAN_PLACE_LIMIT: u32 = 1 << 1;
/// Market orders and risk-reducing flows.
pub const CAPABILITY_CAN_PLACE_MARKET: u32 = 1 << 2;
/// Risk-increasing trades.
pub const CAPABILITY_CAN_RISK_INCREASE: u32 = 1 << 3;
/// Collateral deposits.
pub const CAPABILITY_CAN_DEPOSIT: u32 = 1 << 4;
/// Collateral withdrawals.
pub const CAPABILITY_CAN_WITHDRAW: u32 = 1 << 5;

/// Preference bit 0: no permissionless child-to-parent sweep.
pub const PREFERENCE_DISABLE_COLLATERAL_SWEEP: u32 = 1 << 0;
/// Preference bit 1: swaps signed by the position authority are refused
/// (Phoenix error 4097). Set by Phoenix at registration; only the authority
/// can clear it.
pub const PREFERENCE_DISABLE_POSITION_AUTHORITY_SWAP: u32 = 1 << 1;

const OFFSET_KEY: usize = 24;
const OFFSET_AUTHORITY: usize = 56;
const OFFSET_COLLATERAL: usize = 88;
const OFFSET_FLAGS: usize = 96;
const OFFSET_MAX_POSITIONS: usize = 112;
const OFFSET_PREFERENCE_BITS: usize = 116;
const OFFSET_POSITION_AUTHORITY: usize = 120;
const OFFSET_PDA_INDEX: usize = 154;
const OFFSET_SUBACCOUNT_INDEX: usize = 155;
const OFFSET_LAST_DEPOSIT_SLOT: usize = 192;

/// Why a byte slice is not a trader account header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraderHeaderError {
    /// Fewer than [`TRADER_HEADER_LEN`] bytes.
    TooShort,
    /// The first eight bytes are not the trader discriminant.
    WrongDiscriminant,
    /// The position map's length exceeds its capacity, or its active
    /// entries run past the end of the data.
    PositionMapInvalid,
}

/// Position map after the header: `len` (u64) at 224, `capacity` (u64) at
/// 232, then `capacity` entries of 40 bytes from 240, the first `len` active.
///
/// ```text
/// entry  0..8   asset key   u64; low 32 bits = perp asset id when below 0xFF00_0000
///                           (higher values: spot collateral, locked deposit)
///        8..16  base lots   i64; negative = short
///       16..24  virtual quote lots i64 (read by `trader_position`)
///       24..40  funding snapshot, sequence, funding (not read)
/// ```
pub const TRADER_POSITION_MAP_OFFSET: usize = TRADER_HEADER_LEN;
/// First position entry.
pub const TRADER_POSITION_ENTRIES_START: usize = TRADER_HEADER_LEN + 16;
/// Length of one position entry.
pub const TRADER_POSITION_ENTRY_LEN: usize = 40;
/// Asset keys at or above this are not perp positions.
pub const TRADER_POSITION_ASSET_BOUND: u32 = 0xFF00_0000;

/// Signed base lots of the trader's position on perp `asset_id`; 0 when it
/// has none. Reads only the active entries (`len`); the header is checked
/// as in [`decode_trader_header`]. The caller checks the owner.
pub fn trader_base_lots(data: &[u8], asset_id: u32) -> Result<i64, TraderHeaderError> {
    trader_position(data, asset_id).map(|(base, _)| base)
}

/// `(base lots, virtual quote lots)` of the trader's position on perp
/// `asset_id` (entry bytes 8..16 and 16..24, both i64); `(0, 0)` when it has
/// none. Same checks as [`trader_base_lots`].
pub fn trader_position(data: &[u8], asset_id: u32) -> Result<(i64, i64), TraderHeaderError> {
    Ok(trader_perp_entry(data, asset_id)?.unwrap_or((0, 0)))
}

/// The active entries of the position map (header checked as in
/// [`decode_trader_header`]), 40 bytes each.
fn position_entries(data: &[u8]) -> Result<&[u8], TraderHeaderError> {
    decode_trader_header(data)?;
    let map = data
        .get(TRADER_POSITION_MAP_OFFSET..TRADER_POSITION_ENTRIES_START)
        .ok_or(TraderHeaderError::TooShort)?;
    let len = u64::from_le_bytes(read_array(map, 0));
    let capacity = u64::from_le_bytes(read_array(map, 8));
    if len > capacity {
        return Err(TraderHeaderError::PositionMapInvalid);
    }
    let end = usize::try_from(len)
        .ok()
        .and_then(|n| n.checked_mul(TRADER_POSITION_ENTRY_LEN))
        .and_then(|n| n.checked_add(TRADER_POSITION_ENTRIES_START))
        .ok_or(TraderHeaderError::PositionMapInvalid)?;
    data.get(TRADER_POSITION_ENTRIES_START..end)
        .ok_or(TraderHeaderError::PositionMapInvalid)
}

/// Perp entries of the position map as `(asset id, base lots, virtual quote lots)`.
fn perp_entries(
    data: &[u8],
) -> Result<impl Iterator<Item = (u32, i64, i64)> + '_, TraderHeaderError> {
    // `as_chunks` would need a newer toolchain than the SBF one.
    #[allow(clippy::chunks_exact_to_as_chunks)]
    let entries = position_entries(data)?
        .chunks_exact(TRADER_POSITION_ENTRY_LEN)
        .filter_map(|entry| {
            // Truncation to the low 32 bits is the SDK's own reading of the key.
            let key = u64::from_le_bytes(read_array(entry, 0)) as u32;
            (key < TRADER_POSITION_ASSET_BOUND).then(|| {
                (
                    key,
                    i64::from_le_bytes(read_array(entry, 8)),
                    i64::from_le_bytes(read_array(entry, 16)),
                )
            })
        });
    Ok(entries)
}

/// `Some((base lots, virtual quote lots))` when the position map holds an
/// entry for perp `asset_id`, even at zero base lots (Phoenix keeps one
/// while the trader has resting orders on that market, executed on the
/// mainnet binary, `tests/recovery.rs`); `None` when it holds none.
pub fn trader_perp_entry(
    data: &[u8],
    asset_id: u32,
) -> Result<Option<(i64, i64)>, TraderHeaderError> {
    Ok(perp_entries(data)?
        .find(|(key, _, _)| *key == asset_id)
        .map(|(_, base, quote)| (base, quote)))
}

/// `(perp entries, perp entries with a non-zero position)` of the position
/// map. A trader with no perp entry and the HOT capability clear holds no
/// position and no resting order (Phoenix keeps an entry per market with
/// resting orders and sets HOT while any order rests).
pub fn trader_perp_activity(data: &[u8]) -> Result<(u32, u32), TraderHeaderError> {
    let mut entries = 0u32;
    let mut open = 0u32;
    for (_, base, _) in perp_entries(data)? {
        entries = entries.saturating_add(1);
        if base != 0 {
            open = open.saturating_add(1);
        }
    }
    Ok((entries, open))
}

/// The header fields Vigil reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TraderHeader {
    /// The `key` field of the header (the trader account's own address).
    pub key: Pubkey,
    /// The authority (wallet or PDA) that owns the account.
    pub authority: Pubkey,
    /// Cash collateral, in quote lots (PhUSD atoms).
    pub quote_lot_collateral: i64,
    /// Capability flags (`CAPABILITY_*`).
    pub capability_flags: u32,
    /// Capacity of the position map.
    pub max_positions: u32,
    /// Preference bits (`PREFERENCE_*`).
    pub preference_bits: u32,
    /// The delegate allowed to trade. Equal to `authority` when none is set.
    pub position_authority: Pubkey,
    /// `pda_index` used in the account's PDA seeds.
    pub pda_index: u8,
    /// `subaccount_index` used in the account's PDA seeds (0 = cross account).
    pub subaccount_index: u8,
    /// Slot of the last deposit (drives the deposit cooldown).
    pub last_deposit_slot: u64,
}

impl TraderHeader {
    /// True when every bit of `mask` is set in the capability flags.
    pub const fn has_capabilities(&self, mask: u32) -> bool {
        self.capability_flags & mask == mask
    }

    /// True when Phoenix refuses swaps signed by the position authority.
    pub const fn position_authority_swap_disabled(&self) -> bool {
        self.preference_bits & PREFERENCE_DISABLE_POSITION_AUTHORITY_SWAP != 0
    }

    /// True when a delegate distinct from the authority is set.
    pub fn is_delegated(&self) -> bool {
        self.position_authority != self.authority
    }
}

/// The trader account of `authority`: PDA `["trader", authority, [pda_index, subaccount_index]]`.
pub fn find_trader_account(
    authority: &Pubkey,
    pda_index: u8,
    subaccount_index: u8,
) -> (Pubkey, u8) {
    Pubkey::find_program_address(
        &[
            TRADER_SEED,
            authority.as_ref(),
            &[pda_index, subaccount_index],
        ],
        &PHOENIX_PROGRAM_ID,
    )
}

/// Decode the fixed header of a trader account from its raw data.
///
/// The caller must check separately that the account is owned by
/// [`PHOENIX_PROGRAM_ID`]: the discriminant alone proves nothing about who
/// wrote the bytes.
pub fn decode_trader_header(data: &[u8]) -> Result<TraderHeader, TraderHeaderError> {
    if data.len() < TRADER_HEADER_LEN {
        return Err(TraderHeaderError::TooShort);
    }
    if data[..8] != TRADER_ACCOUNT_DISCRIMINANT {
        return Err(TraderHeaderError::WrongDiscriminant);
    }
    Ok(TraderHeader {
        key: read_pubkey(data, OFFSET_KEY),
        authority: read_pubkey(data, OFFSET_AUTHORITY),
        quote_lot_collateral: i64::from_le_bytes(read_array(data, OFFSET_COLLATERAL)),
        capability_flags: u32::from_le_bytes(read_array(data, OFFSET_FLAGS)),
        max_positions: u32::from_le_bytes(read_array(data, OFFSET_MAX_POSITIONS)),
        preference_bits: u32::from_le_bytes(read_array(data, OFFSET_PREFERENCE_BITS)),
        position_authority: read_pubkey(data, OFFSET_POSITION_AUTHORITY),
        pda_index: data[OFFSET_PDA_INDEX],
        subaccount_index: data[OFFSET_SUBACCOUNT_INDEX],
        last_deposit_slot: u64::from_le_bytes(read_array(data, OFFSET_LAST_DEPOSIT_SLOT)),
    })
}

/// Copy `N` bytes starting at `offset`. Callers stay below
/// [`TRADER_HEADER_LEN`], whose length was checked first.
fn read_array<const N: usize>(data: &[u8], offset: usize) -> [u8; N] {
    let mut out = [0u8; N];
    out.copy_from_slice(&data[offset..offset + N]);
    out
}

fn read_pubkey(data: &[u8], offset: usize) -> Pubkey {
    Pubkey::new_from_array(read_array(data, offset))
}
