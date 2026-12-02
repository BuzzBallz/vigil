//! Hand-pinned Phoenix (Eternal) and Ember layouts for CPI from Vigil.
//!
//! Nothing here depends on the Phoenix SDK at run time. Every constant, every
//! data layout and every account list is copied from
//! `research/wave2/phoenix-control.md` section 9 and pinned by a host test in
//! `tests/pin_against_sdk.rs` that compares it, byte for byte and meta for
//! meta, with what the SDK builders (rise-public 930d600, Rust v0.14.0)
//! produce. An SDK release that changes a layout breaks that test, not the
//! program build.
//!
//! Layout notation used in the docs below: `w` writable, `s` signer.

pub mod ids;
pub mod ix;
pub mod trader;

pub use ids::*;
pub use ix::{IocOrder, SelfTradeBehavior, Side, TraderIndex};
pub use trader::{
    decode_trader_header, find_trader_account, TraderHeader, TraderHeaderError,
    CAPABILITY_CAN_DEPOSIT, CAPABILITY_CAN_PLACE_LIMIT, CAPABILITY_CAN_PLACE_MARKET,
    CAPABILITY_CAN_RISK_INCREASE, CAPABILITY_CAN_WITHDRAW, CAPABILITY_HOT,
    PREFERENCE_DISABLE_COLLATERAL_SWEEP, PREFERENCE_DISABLE_POSITION_AUTHORITY_SWAP,
    TRADER_ACCOUNT_DISCRIMINANT, TRADER_HEADER_LEN,
};
