//! Seeds and the acceptance rules for Phoenix trader accounts.

use phoenix_cpi::{
    CAPABILITY_CAN_DEPOSIT, CAPABILITY_CAN_PLACE_MARKET, CAPABILITY_CAN_RISK_INCREASE,
    CAPABILITY_CAN_WITHDRAW,
};

/// `Pool` PDA: `["pool", usdc_mint]`.
pub const POOL_SEED: &[u8] = b"pool";
/// The pool's USDC token account: `["pool_usdc", pool]`, owned by the pool PDA.
pub const POOL_USDC_SEED: &[u8] = b"pool_usdc";
/// The pool's PhUSD transit token account: `["pool_phusd", pool]`, owned by the pool PDA.
pub const POOL_PHUSD_SEED: &[u8] = b"pool_phusd";
/// `MarginAccount` PDA: `["margin", pool, owner]`.
pub const MARGIN_SEED: &[u8] = b"margin";
/// Authority of the user's trading Phoenix account: `["trade", pool, owner]`.
pub const TRADE_SEED: &[u8] = b"trade";
/// Authority of the user's hedge Phoenix account: `["hedge", pool, owner]`.
pub const HEDGE_SEED: &[u8] = b"hedge";
/// PhUSD transit token account of the trade authority: `["trade_phusd", margin_account]`.
pub const TRADE_PHUSD_SEED: &[u8] = b"trade_phusd";

/// Vigil only uses the cross account of each authority: `pda_index = 0`,
/// `subaccount_index = 0`. Phoenix activates no other `pda_index` while the
/// exchange is gated.
pub const TRADER_PDA_INDEX: u8 = 0;
pub const TRADER_SUBACCOUNT_INDEX: u8 = 0;

/// Capabilities both Phoenix accounts must hold before they are linked.
///
/// An account registered on mainnet but not activated by Phoenix's onboarder
/// has flags `0x6` (limit and market only): it can neither receive a deposit
/// nor return one, so linking it would strand the pool's USDC.
pub const REQUIRED_TRADER_CAPABILITIES: u32 = CAPABILITY_CAN_PLACE_MARKET
    | CAPABILITY_CAN_RISK_INCREASE
    | CAPABILITY_CAN_DEPOSIT
    | CAPABILITY_CAN_WITHDRAW;

/// Accepted `max_positions` of a linked cross account.
///
/// Registration is permissionless, so a stranger can pre-create our PDA's
/// account with a capacity of its choosing. The bounds are the ones Phoenix's
/// own onboarding API enforces (`docs.phoenix.trade`, sdk/register: "between
/// 32 and 128"); the spec says "in range" without giving the range.
pub const MIN_TRADER_MAX_POSITIONS: u32 = 32;
pub const MAX_TRADER_MAX_POSITIONS: u32 = 128;
