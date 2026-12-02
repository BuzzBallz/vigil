//! Events, one per state change, for the keeper and the front end.

use anchor_lang::prelude::*;

#[event]
pub struct PoolInitialized {
    pub pool: Pubkey,
    pub admin: Pubkey,
    pub usdc_mint: Pubkey,
    pub phusd_mint: Pubkey,
}

#[event]
pub struct MarginAccountOpened {
    pub margin_account: Pubkey,
    pub pool: Pubkey,
    pub owner: Pubkey,
    pub trade_authority: Pubkey,
    pub hedge_authority: Pubkey,
}

#[event]
pub struct PhoenixLinked {
    pub margin_account: Pubkey,
    pub trade_trader: Pubkey,
    pub hedge_trader: Pubkey,
    pub position_authority: Pubkey,
}

#[event]
pub struct TradeFunded {
    pub margin_account: Pubkey,
    pub usdc_amount: u64,
}

#[event]
pub struct MovedToHedge {
    pub margin_account: Pubkey,
    pub amount: u64,
}

#[event]
pub struct MovedFromHedge {
    pub margin_account: Pubkey,
    pub amount: u64,
}

#[event]
pub struct HedgeOrderPlaced {
    pub margin_account: Pubkey,
    pub orderbook: Pubkey,
    pub is_ask: bool,
    pub base_lots: u64,
    pub limit_price_ticks: u64,
    pub reduce_only: bool,
}

#[event]
pub struct DelegateRevoked {
    pub margin_account: Pubkey,
    pub trade_trader: Pubkey,
}

#[event]
pub struct TradeDefunded {
    pub margin_account: Pubkey,
    /// Collateral removed from the Phoenix trading account, as requested.
    pub requested: u64,
    /// USDC that reached the pool. Lower than `requested` by Phoenix's withdrawal fee, if any.
    pub usdc_received: u64,
}
