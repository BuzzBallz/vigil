//! `fund_trade`: pool USDC -> Ember (PhUSD) -> Phoenix deposit into the trading account.
//!
//! Three CPIs, because of who must own which token account:
//! 1. Ember deposit signed by the pool PDA, between the pool's USDC account
//!    and the pool's PhUSD transit account. Ember refuses token accounts that
//!    its signer does not own (errors 6024 and 6025).
//! 2. SPL transfer of that PhUSD to the trade authority's PhUSD account.
//!    Phoenix refuses a source account its trader authority does not own
//!    (error 269).
//! 3. Phoenix `DepositFunds` signed by the trade authority PDA.

use anchor_lang::prelude::*;
use anchor_spl::token::{self, Mint, Token, TokenAccount, TransferChecked};
use phoenix_cpi::ix::TraderIndex;
use phoenix_cpi::{
    ACTIVE_TRADER_BUFFER_HEADER, EMBER_PROGRAM_ID, EMBER_STATE, EMBER_VAULT,
    GLOBAL_TRADER_INDEX_HEADER, PHOENIX_GLOBAL_CONFIG, PHOENIX_LOG_AUTHORITY, PHOENIX_PROGRAM_ID,
};

use crate::constants::{MARGIN_SEED, POOL_SEED, TRADE_SEED};
use crate::error::VigilError;
use crate::events::TradeFunded;
use crate::phoenix::invoke_with_seeds;
use crate::state::{MarginAccount, Pool};

#[derive(Accounts)]
pub struct FundTrade<'info> {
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

    /// CHECK: the address recorded at `init_pool`, where it was checked to be
    /// Phoenix's vault PDA for the collateral mint.
    #[account(mut, address = pool.phoenix_global_vault @ VigilError::PoolAccountMismatch)]
    pub phoenix_global_vault: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(mut, address = GLOBAL_TRADER_INDEX_HEADER)]
    pub global_trader_index: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(mut, address = ACTIVE_TRADER_BUFFER_HEADER)]
    pub active_trader_buffer: UncheckedAccount<'info>,

    pub token_program: Program<'info, Token>,
}

pub fn handle_fund_trade(ctx: Context<FundTrade>, amount: u64) -> Result<()> {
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

    let phusd_transit = accounts.phusd_transit.to_account_info();
    let trade_phusd = accounts.trade_phusd.to_account_info();
    let transit_before = token::accessor::amount(&phusd_transit)?;
    let trade_phusd_before = token::accessor::amount(&trade_phusd)?;

    // 1. USDC -> PhUSD, pool PDA as Ember's owner.
    let ember = phoenix_cpi::ix::ember_deposit(
        &pool_key,
        &usdc_mint,
        &phusd_mint,
        &accounts.usdc_vault.key(),
        phusd_transit.key,
        amount,
    );
    invoke_with_seeds(
        &ember,
        &[
            accounts.pool.to_account_info(),
            accounts.ember_state.to_account_info(),
            accounts.usdc_mint.to_account_info(),
            accounts.phusd_mint.to_account_info(),
            accounts.usdc_vault.to_account_info(),
            phusd_transit.clone(),
            accounts.ember_vault.to_account_info(),
            accounts.token_program.to_account_info(),
            accounts.ember_program.to_account_info(),
        ],
        &[pool_seeds],
    )?;
    let minted = token::accessor::amount(&phusd_transit)?
        .checked_sub(transit_before)
        .ok_or(VigilError::MathOverflow)?;
    require_eq!(minted, amount, VigilError::UnexpectedEmberAmount);

    // 2. PhUSD to the trade authority's own token account.
    token::transfer_checked(
        CpiContext::new_with_signer(
            accounts.token_program.key(),
            TransferChecked {
                from: phusd_transit.clone(),
                mint: accounts.phusd_mint.to_account_info(),
                to: trade_phusd.clone(),
                authority: accounts.pool.to_account_info(),
            },
            &[pool_seeds],
        ),
        amount,
        accounts.phusd_mint.decimals,
    )?;

    // 3. Deposit into the trading account, trade authority PDA as signer.
    let deposit = phoenix_cpi::ix::deposit_funds(
        &trade_authority,
        trade_phusd.key,
        accounts.trade_trader.key,
        accounts.phoenix_global_vault.key,
        TraderIndex::HEADERS_ONLY,
        None,
        amount,
    );
    invoke_with_seeds(
        &deposit,
        &[
            accounts.phoenix_program.to_account_info(),
            accounts.phoenix_log_authority.to_account_info(),
            accounts.phoenix_global_config.to_account_info(),
            accounts.trade_authority.to_account_info(),
            trade_phusd.clone(),
            accounts.trade_trader.to_account_info(),
            accounts.phoenix_global_vault.to_account_info(),
            accounts.token_program.to_account_info(),
            accounts.global_trader_index.to_account_info(),
            accounts.active_trader_buffer.to_account_info(),
        ],
        &[trade_seeds],
    )?;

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
    pool.usdc_funded = pool
        .usdc_funded
        .checked_add(amount)
        .ok_or(VigilError::MathOverflow)?;
    let margin = &mut ctx.accounts.margin_account;
    margin.usdc_funded = margin
        .usdc_funded
        .checked_add(amount)
        .ok_or(VigilError::MathOverflow)?;

    emit!(TradeFunded {
        margin_account: margin_key,
        usdc_amount: amount,
    });
    Ok(())
}
