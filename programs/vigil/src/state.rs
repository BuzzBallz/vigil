//! Program-owned accounts.

use anchor_lang::prelude::*;

/// The USDC lender pool and the Phoenix-side addresses it was bound to at creation.
///
/// Gate G0 holds no lending maths yet: no shares, no interest index, no caps.
/// The two counters only make the pool's flows to Phoenix reconcilable.
#[account]
#[derive(InitSpace)]
pub struct Pool {
    /// May fund, defund, hedge and revoke until the health engine replaces it.
    pub admin: Pubkey,
    pub usdc_mint: Pubkey,
    /// Phoenix's collateral mint (Ember's output mint).
    pub phusd_mint: Pubkey,
    /// The pool's USDC token account, `["pool_usdc", pool]`.
    pub usdc_vault: Pubkey,
    /// The pool's PhUSD transit token account, `["pool_phusd", pool]`. Empty between instructions.
    pub phusd_transit: Pubkey,
    /// Phoenix's global vault for `phusd_mint`, PDA `["vault", phusd_mint]` under Phoenix.
    pub phoenix_global_vault: Pubkey,
    /// Phoenix's perp asset map (a keypair account, so it is recorded, not derived).
    pub perp_asset_map: Pubkey,
    /// Phoenix's withdraw queue (a keypair account, so it is recorded, not derived).
    pub withdraw_queue: Pubkey,
    /// Cumulative USDC sent to Phoenix trading accounts.
    pub usdc_funded: u64,
    /// Cumulative USDC returned from Phoenix trading accounts.
    pub usdc_defunded: u64,
    pub bump: u8,
    pub usdc_vault_bump: u8,
    pub phusd_transit_bump: u8,
}

/// One per (pool, owner): the user's two Phoenix accounts and what was advanced to them.
#[account]
#[derive(InitSpace)]
pub struct MarginAccount {
    pub pool: Pubkey,
    pub owner: Pubkey,
    /// PhUSD transit token account owned by the trade authority, `["trade_phusd", margin_account]`.
    pub trade_phusd: Pubkey,
    /// Phoenix trader account of the trade authority. Default until linked.
    pub trade_trader: Pubkey,
    /// Phoenix trader account of the hedge authority. Default until linked.
    pub hedge_trader: Pubkey,
    /// Cumulative USDC advanced to the trading account.
    pub usdc_funded: u64,
    /// Cumulative USDC returned from the trading account.
    pub usdc_defunded: u64,
    /// Set once by `link_phoenix`; never cleared, so a revoked delegate cannot re-link itself.
    pub linked: bool,
    pub bump: u8,
    pub trade_bump: u8,
    pub hedge_bump: u8,
    pub trade_phusd_bump: u8,
}
