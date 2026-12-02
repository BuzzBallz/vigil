//! `defund`: Phoenix withdraw from the trading account -> Ember -> pool USDC.
//!
//! The mirror of `fund_trade`. Phoenix charges a withdrawal fee on mainnet
//! ($0.50 on 2026-12-01), so the handler never assumes that `amount` is what
//! arrives: it measures the PhUSD that reached the trade authority's account
//! and unwraps exactly that.

use anchor_lang::prelude::*;
use anchor_spl::token::{self, Mint, Token, TokenAccount, TransferChecked};
use phoenix_cpi::ix::TraderIndex;
use phoenix_cpi::{
    ACTIVE_TRADER_BUFFER_HEADER, EMBER_PROGRAM_ID, EMBER_STATE, EMBER_VAULT,
    GLOBAL_TRADER_INDEX_HEADER, PHOENIX_GLOBAL_CONFIG, PHOENIX_LOG_AUTHORITY, PHOENIX_PROGRAM_ID,
};

use crate::constants::{MARGIN_SEED, POOL_SEED, TRADE_SEED};
use crate::error::VigilError;
use crate::events::TradeDefunded;
use crate::phoenix::invoke_with_seeds;
use crate::state::{MarginAccount, Pool};

#[derive(Accounts)]
pub struct Defund<'info> {
    pub admin: Signer<'info>,

    #[account(
        mut,
        seeds = [POOL_SEED, pool.usdc_mint.as_ref()],
        bump = pool.bump,
        has_one = admin @ VigilError::NotPoolAdmin,
    )]
    pub pool: Box<Account<'info, Pool>>,

    #[account(
        mut,
        seeds = [MARGIN_SEED, pool.key().as_ref(), margin_account.owner.as_ref()],
        bump = margin_account.bump,
        has_one = pool @ VigilError::MarginAccountMismatch,
    )]
    pub margin_account: Box<Account<'info, MarginAccount>>,

    /// CHECK: program-derived signer, checked by its seeds.
    #[account(
        seeds = [TRADE_SEED, pool.key().as_ref(), margin_account.owner.as_ref()],
        bump = margin_account.trade_bump,
    )]
    pub trade_authority: UncheckedAccount<'info>,

    #[account(address = pool.usdc_mint @ VigilError::PoolAccountMismatch)]
    pub usdc_mint: Box<Account<'info, Mint>>,

    #[account(mut, address = pool.phusd_mint @ VigilError::PoolAccountMismatch)]
    pub phusd_mint: Box<Account<'info, Mint>>,

    #[account(mut, address = pool.usdc_vault @ VigilError::PoolAccountMismatch)]
    pub usdc_vault: Box<Account<'info, TokenAccount>>,

    #[account(mut, address = pool.phusd_transit @ VigilError::PoolAccountMismatch)]
    pub phusd_transit: Box<Account<'info, TokenAccount>>,

    #[account(mut, address = margin_account.trade_phusd @ VigilError::MarginAccountMismatch)]
    pub trade_phusd: Box<Account<'info, TokenAccount>>,

    /// CHECK: the linked trading account; its address was verified by `link_phoenix`.
    #[account(mut, address = margin_account.trade_trader @ VigilError::MarginAccountMismatch)]
    pub trade_trader: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(address = EMBER_PROGRAM_ID)]
    pub ember_program: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(address = EMBER_STATE)]
    pub ember_state: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(mut, address = EMBER_VAULT)]
    pub ember_vault: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(address = PHOENIX_PROGRAM_ID)]
    pub phoenix_program: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(address = PHOENIX_LOG_AUTHORITY)]
    pub phoenix_log_authority: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(mut, address = PHOENIX_GLOBAL_CONFIG)]
    pub phoenix_global_config: UncheckedAccount<'info>,

    /// CHECK: the address recorded at `init_pool`.
    #[account(mut, address = pool.perp_asset_map @ VigilError::PoolAccountMismatch)]
    pub perp_asset_map: UncheckedAccount<'info>,

    /// CHECK: the address recorded at `init_pool`.
    #[account(mut, address = pool.phoenix_global_vault @ VigilError::PoolAccountMismatch)]
    pub phoenix_global_vault: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(mut, address = GLOBAL_TRADER_INDEX_HEADER)]
    pub global_trader_index: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(mut, address = ACTIVE_TRADER_BUFFER_HEADER)]
    pub active_trader_buffer: UncheckedAccount<'info>,

    /// CHECK: the address recorded at `init_pool`.
    #[account(mut, address = pool.withdraw_queue @ VigilError::PoolAccountMismatch)]
    pub withdraw_queue: UncheckedAccount<'info>,

    pub token_program: Program<'info, Token>,
}

pub fn handle_defund(ctx: Context<Defund>, amount: u64) -> Result<()> {
    require!(amount > 0, VigilError::ZeroAmount);
    require!(ctx.accounts.margin_account.linked, VigilError::NotLinked);

    let accounts = &ctx.accounts;
    let pool_key = accounts.pool.key();
    let owner = accounts.margin_account.owner;
    let usdc_mint = accounts.pool.usdc_mint;
    let phusd_mint = accounts.pool.phusd_mint;
    let trade_authority = accounts.trade_authority.key();
    let pool_bump = [accounts.pool.bump];
    let trade_bump = [accounts.margin_account.trade_bump];
    let pool_seeds: &[&[u8]] = &[POOL_SEED, usdc_mint.as_ref(), &pool_bump];
    let trade_seeds: &[&[u8]] = &[TRADE_SEED, pool_key.as_ref(), owner.as_ref(), &trade_bump];

    let usdc_vault = accounts.usdc_vault.to_account_info();
    let phusd_transit = accounts.phusd_transit.to_account_info();
    let trade_phusd = accounts.trade_phusd.to_account_info();
    let usdc_before = token::accessor::amount(&usdc_vault)?;
    let transit_before = token::accessor::amount(&phusd_transit)?;
    let trade_phusd_before = token::accessor::amount(&trade_phusd)?;

    // 1. Withdraw PhUSD from the trading account, trade authority PDA as signer.
    let withdraw = phoenix_cpi::ix::withdraw_funds(
        &trade_authority,
        accounts.trade_trader.key,
        accounts.perp_asset_map.key,
        accounts.phoenix_global_vault.key,
        trade_phusd.key,
        TraderIndex::HEADERS_ONLY,
        accounts.withdraw_queue.key,
        amount,
    );
    invoke_with_seeds(
        &withdraw,
        &[
            accounts.phoenix_program.to_account_info(),
            accounts.phoenix_log_authority.to_account_info(),
            accounts.phoenix_global_config.to_account_info(),
            accounts.trade_authority.to_account_info(),
            accounts.trade_trader.to_account_info(),
            accounts.perp_asset_map.to_account_info(),
            accounts.phoenix_global_vault.to_account_info(),
            trade_phusd.clone(),
            accounts.token_program.to_account_info(),
            accounts.global_trader_index.to_account_info(),
            accounts.active_trader_buffer.to_account_info(),
            accounts.withdraw_queue.to_account_info(),
        ],
        &[trade_seeds],
    )?;
    let received = token::accessor::amount(&trade_phusd)?
        .checked_sub(trade_phusd_before)
        .ok_or(VigilError::MathOverflow)?;
    // Zero means Phoenix queued the withdrawal instead of paying it. Nothing
    // in gate G0 can collect a queued payout, so refuse rather than strand it.
    require!(received > 0, VigilError::NothingWithdrawn);

    // 2. PhUSD back to the pool's transit account.
    token::transfer_checked(
        CpiContext::new_with_signer(
            accounts.token_program.key(),
            TransferChecked {
                from: trade_phusd.clone(),
                mint: accounts.phusd_mint.to_account_info(),
                to: phusd_transit.clone(),
                authority: accounts.trade_authority.to_account_info(),
            },
            &[trade_seeds],
        ),
        received,
        accounts.phusd_mint.decimals,
    )?;

    // 3. PhUSD -> USDC, pool PDA as Ember's owner.
    let ember = phoenix_cpi::ix::ember_withdraw(
        &pool_key,
        &usdc_mint,
        &phusd_mint,
        usdc_vault.key,
        phusd_transit.key,
        Some(received),
    );
    invoke_with_seeds(
        &ember,
        &[
            accounts.pool.to_account_info(),
            accounts.ember_state.to_account_info(),
            accounts.usdc_mint.to_account_info(),
            accounts.phusd_mint.to_account_info(),
            usdc_vault.clone(),
            phusd_transit.clone(),
            accounts.ember_vault.to_account_info(),
            accounts.token_program.to_account_info(),
            accounts.ember_program.to_account_info(),
        ],
        &[pool_seeds],
    )?;
    let usdc_received = token::accessor::amount(&usdc_vault)?
        .checked_sub(usdc_before)
        .ok_or(VigilError::MathOverflow)?;
    require_eq!(usdc_received, received, VigilError::UnexpectedEmberAmount);

    // Nothing may be left in transit.
    require_eq!(
        token::accessor::amount(&phusd_transit)?,
        transit_before,
        VigilError::TransitBalanceNotRestored
    );
    require_eq!(
        token::accessor::amount(&trade_phusd)?,
        trade_phusd_before,
        VigilError::TransitBalanceNotRestored
    );

    let margin_key = ctx.accounts.margin_account.key();
    let pool = &mut ctx.accounts.pool;
    pool.usdc_defunded = pool
        .usdc_defunded
        .checked_add(usdc_received)
        .ok_or(VigilError::MathOverflow)?;
    let margin = &mut ctx.accounts.margin_account;
    margin.usdc_defunded = margin
        .usdc_defunded
        .checked_add(usdc_received)
        .ok_or(VigilError::MathOverflow)?;

    emit!(TradeDefunded {
        margin_account: margin_key,
        requested: amount,
        usdc_received,
    });
    Ok(())
}
