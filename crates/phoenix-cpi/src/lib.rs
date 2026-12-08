//! Hand-pinned Phoenix (Eternal) and Ember layouts for CPI from Vigil.
//!
//! Nothing here depends on the Phoenix SDK at run time. Every constant, every
//! data layout and every account list is copied from the notes of our
//! read-only control tests on mainnet (1 Dec 2026) and pinned by a host test in
//! `tests/pin_against_sdk.rs` that compares it, byte for byte and meta for
//! meta, with what the SDK builders (rise-public 930d600, Rust v0.14.0)
//! produce. An SDK release that changes a layout breaks that test, not the
//! program build.
//!
//! Layout notation used in the docs below: `w` writable, `s` signer.

pub mod hawkeye;
pub mod ids;
pub mod ix;
pub mod perp_asset_map;
pub mod trader;

pub use hawkeye::{
    decode_view_margin, HawkeyeReturnError, ViewMargin, DISC_VIEW_MARGIN, VIEW_MARGIN_RETURN_LEN,
    VIEW_MARGIN_RETURN_MAGIC,
};
pub use ids::*;
pub use ix::{IocOrder, SelfTradeBehavior, Side, TraderIndex};
pub use perp_asset_map::{
    decode_perp_entry, perp_asset_map_slots_used, PerpAssetMapError, PerpPriceEntry, TicksAtSlot,
    ASSET_FLAG_AFTER_HOURS, ASSET_FLAG_COMMODITY, ASSET_FLAG_REOPEN, PERP_ASSET_MAP_DISCRIMINANT,
    PERP_ASSET_MAP_ENTRY_LEN, PERP_ASSET_MAP_HEADER_LEN, PERP_ASSET_MAP_LEN,
};
pub use trader::{
    decode_trader_header, find_trader_account, trader_base_lots, trader_perp_activity,
    trader_perp_entry, trader_position, TraderHeader, TraderHeaderError, CAPABILITY_CAN_DEPOSIT,
    CAPABILITY_CAN_PLACE_LIMIT, CAPABILITY_CAN_PLACE_MARKET, CAPABILITY_CAN_RISK_INCREASE,
    CAPABILITY_CAN_WITHDRAW, CAPABILITY_HOT, PREFERENCE_DISABLE_COLLATERAL_SWEEP,
    PREFERENCE_DISABLE_POSITION_AUTHORITY_SWAP, TRADER_ACCOUNT_DISCRIMINANT, TRADER_HEADER_LEN,
    TRADER_POSITION_ENTRIES_START, TRADER_POSITION_ENTRY_LEN,
};
