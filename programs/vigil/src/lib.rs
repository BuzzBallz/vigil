//! Vigil: stock tokens as margin on Phoenix perps.
//!
//! This is the seed of the program, limited to what gate G0 has to prove:
//! that a program of ours, compiled to SBF, can own Phoenix trader accounts
//! through PDAs and operate them by CPI. There is no health engine and no
//! lending maths yet, so every instruction that moves pool funds or signs
//! for a PDA is restricted to the pool admin; the health checks that will
//! replace that restriction are plan items P07 to P10.
//!
//! PDAs:
//! - pool            `["pool", usdc_mint]`
//! - margin account  `["margin", pool, owner]`
//! - trade authority `["trade", pool, owner]`: authority of the user's trading
//!   Phoenix account; the owner's wallet is its position authority.
//! - hedge authority `["hedge", pool, owner]`: authority of the user's hedge
//!   Phoenix account; never delegated.

use anchor_lang::prelude::*;

pub mod constants;
pub mod error;
pub mod events;
pub mod instructions;
pub mod phoenix;
pub mod state;

pub use instructions::*;

// Public key of target/deploy/vigil-keypair.json, the keypair `cargo build-sbf`
// generated for this spike. Replace it together with the keypair before any
// real deployment.
declare_id!("BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY");

#[program]
pub mod vigil {
    use super::*;

    /// Create the pool for one USDC mint, with its USDC account and its PhUSD
    /// transit account, both owned by the pool PDA. Only the program's upgrade
    /// authority may call it; the signer becomes admin.
    pub fn init_pool(ctx: Context<InitPool>) -> Result<()> {
        instructions::init_pool::handle_init_pool(ctx)
    }

    /// Create the caller's margin account and the PhUSD account of its trade authority.
    pub fn open_margin_account(ctx: Context<OpenMarginAccount>) -> Result<()> {
        instructions::open_margin_account::handle_open_margin_account(ctx)
    }

    /// Verify the two Phoenix trader accounts registered for the caller's
    /// trade and hedge authorities, then make the caller the position
    /// authority of the trading account. One-shot.
    pub fn link_phoenix(ctx: Context<LinkPhoenix>) -> Result<()> {
        instructions::link_phoenix::handle_link_phoenix(ctx)
    }

    /// Admin: pool USDC -> Ember -> Phoenix deposit into the trading account.
    /// Remaining accounts: Phoenix GTI list then ATB list, headers first.
    pub fn fund_trade<'info>(ctx: Context<'info, FundTrade<'info>>, amount: u64) -> Result<()> {
        instructions::fund_trade::handle_fund_trade(ctx, amount)
    }

    /// Admin: move collateral from the trading account to the hedge account.
    /// Remaining accounts: Phoenix GTI list then ATB list, headers first.
    pub fn move_to_hedge<'info>(
        ctx: Context<'info, MoveToHedge<'info>>,
        amount: u64,
    ) -> Result<()> {
        instructions::move_to_hedge::handle_move_to_hedge(ctx, amount)
    }

    /// Admin: move collateral from the hedge account back to the trading account.
    /// Remaining accounts: Phoenix GTI list then ATB list, headers first.
    pub fn move_from_hedge<'info>(
        ctx: Context<'info, MoveFromHedge<'info>>,
        amount: u64,
    ) -> Result<()> {
        instructions::move_from_hedge::handle_move_from_hedge(ctx, amount)
    }

    /// Admin: an IOC order on the hedge account with a mandatory limit price.
    /// Remaining accounts: Phoenix GTI list then ATB list, headers first.
    pub fn hedge_order<'info>(
        ctx: Context<'info, HedgeOrder<'info>>,
        side: OrderSide,
        base_lots: u64,
        limit_price_ticks: u64,
        min_base_lots_to_fill: u64,
        reduce_only: bool,
    ) -> Result<()> {
        instructions::hedge_order::handle_hedge_order(
            ctx,
            side,
            base_lots,
            limit_price_ticks,
            min_base_lots_to_fill,
            reduce_only,
        )
    }

    /// Admin: remove the owner as position authority of the trading account.
    pub fn revoke_delegate(ctx: Context<RevokeDelegate>) -> Result<()> {
        instructions::revoke_delegate::handle_revoke_delegate(ctx)
    }

    /// Admin: Phoenix withdraw from the trading account -> Ember -> pool USDC.
    /// Remaining accounts: Phoenix GTI list then ATB list, headers first.
    pub fn defund<'info>(ctx: Context<'info, Defund<'info>>, amount: u64) -> Result<()> {
        instructions::defund::handle_defund(ctx, amount)
    }
}
