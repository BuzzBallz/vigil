//! The cash path between the pool and one of a margin account's two Phoenix
//! accounts, shared by `borrow`, `repay`, `withdraw_from_trade` (the trading
//! account) and `rebalance_hedge` (the hedge account's direct deposit and
//! margin return): one account struct, two plain functions, so the four
//! instructions cost one copy of the code.
//!
//! **In** ([`fund_phoenix`]), three CPIs, because of who must own which
//! token account (the first fact of the decisions of 2 Dec, `docs/g0-predeploy.md`):
//! 1. Ember deposit signed by the pool PDA, the pool's USDC account into the
//!    pool's PhUSD transit account (Ember refuses token accounts its signer
//!    does not own, errors 6024 and 6025).
//! 2. SPL transfer of that PhUSD to the authority's own PhUSD account
//!    (`trade_phusd` or `hedge_phusd`: Phoenix refuses a source its trader
//!    authority does not own, error 269).
//! 3. Phoenix `DepositFunds` signed by the authority PDA (trade or hedge).
//!
//! **Out** ([`pull_from_phoenix`]), the mirror: Phoenix `WithdrawFunds` signed
//! by the authority, SPL transfer to the pool's transit account, Ember
//! withdraw into the pool's USDC account. It returns the USDC that reached
//! the pool, never the amount asked: Phoenix keeps a withdrawal fee on
//! mainnet ($0.50 on 2026-12-01), and a queued withdrawal pays nothing now
//! (refused, `NothingWithdrawn`, so that nothing is stranded).
//!
//! Every recorded address is checked against the pool and the margin account
//! by [`CashPath::check`]; the transit accounts must end where they started.

use anchor_lang::prelude::*;
use anchor_spl::token::{self, Token, TransferChecked};
use phoenix_cpi::{
    EMBER_PROGRAM_ID, EMBER_STATE, EMBER_VAULT, PHOENIX_GLOBAL_CONFIG, PHOENIX_LOG_AUTHORITY,
    PHOENIX_PROGRAM_ID,
};

use crate::constants::{HEDGE_SEED, POOL_SEED, TRADE_SEED};
use crate::error::VigilError;
use crate::phoenix::{invoke_with_seeds, TraderIndexAccounts};
use crate::state::{MarginAccount, Pool};

/// Offset of `decimals` in an SPL mint.
const MINT_DECIMALS_OFFSET: usize = 44;

/// Accounts of the cash path. Addresses are checked by [`CashPath::check`].
#[derive(Accounts)]
pub struct CashPath<'info> {
    /// CHECK: `pool.usdc_mint`.
    pub usdc_mint: UncheckedAccount<'info>,

    /// CHECK: `pool.phusd_mint` (Ember mints and burns it).
    #[account(mut)]
    pub phusd_mint: UncheckedAccount<'info>,

    /// CHECK: `pool.usdc_vault`, the pool's USDC token account.
    #[account(mut)]
    pub usdc_vault: UncheckedAccount<'info>,

    /// CHECK: `pool.phusd_transit`, empty between instructions.
    #[account(mut)]
    pub phusd_transit: UncheckedAccount<'info>,

    /// CHECK: `margin_account.trade_phusd`, the trade authority's PhUSD account.
    #[account(mut)]
    pub trade_phusd: UncheckedAccount<'info>,

    /// CHECK: `margin_account.trade_trader`, verified by `link_phoenix`.
    #[account(mut)]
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

    /// CHECK: `pool.phoenix_global_vault`.
    #[account(mut)]
    pub phoenix_global_vault: UncheckedAccount<'info>,

    /// CHECK: `pool.perp_asset_map` (writable: Phoenix's withdraw takes it so).
    #[account(mut)]
    pub perp_asset_map: UncheckedAccount<'info>,

    /// CHECK: `pool.withdraw_queue`.
    #[account(mut)]
    pub withdraw_queue: UncheckedAccount<'info>,

    pub token_program: Program<'info, Token>,
}

impl<'info> CashPath<'info> {
    /// Every address recorded at `init_pool` and `link_phoenix`.
    pub fn check(&self, pool: &Pool, margin: &MarginAccount) -> Result<()> {
        require!(margin.linked, VigilError::NotLinked);
        for (given, recorded) in [
            (self.usdc_mint.key, &pool.usdc_mint),
            (self.phusd_mint.key, &pool.phusd_mint),
            (self.usdc_vault.key, &pool.usdc_vault),
            (self.phusd_transit.key, &pool.phusd_transit),
            (self.phoenix_global_vault.key, &pool.phoenix_global_vault),
            (self.perp_asset_map.key, &pool.perp_asset_map),
            (self.withdraw_queue.key, &pool.withdraw_queue),
        ] {
            require_keys_eq!(*given, *recorded, VigilError::PoolAccountMismatch);
        }
        for (given, recorded) in [
            (self.trade_phusd.key, &margin.trade_phusd),
            (self.trade_trader.key, &margin.trade_trader),
        ] {
            require_keys_eq!(*given, *recorded, VigilError::MarginAccountMismatch);
        }
        Ok(())
    }
}

/// Decimals of a mint, from its bytes (the token program checks them again).
pub fn mint_decimals(mint: &AccountInfo) -> Result<u8> {
    mint.try_borrow_data()?
        .get(MINT_DECIMALS_OFFSET)
        .copied()
        .ok_or_else(|| error!(VigilError::PoolAccountMismatch))
}

/// `transfer_checked` of `amount` atoms of `mint`, signed by `authority`
/// (with `seeds` when it is one of our PDAs).
pub fn transfer<'info>(
    token_program: &Program<'info, Token>,
    mint: &AccountInfo<'info>,
    from: &AccountInfo<'info>,
    to: &AccountInfo<'info>,
    authority: &AccountInfo<'info>,
    seeds: &[&[&[u8]]],
    amount: u64,
) -> Result<()> {
    token::transfer_checked(
        CpiContext::new_with_signer(
            token_program.key(),
            TransferChecked {
                from: from.clone(),
                mint: mint.clone(),
                to: to.clone(),
                authority: authority.clone(),
            },
            seeds,
        ),
        amount,
        mint_decimals(mint)?,
    )
}

/// The signer seeds of the pool PDA and of the trade and hedge authority PDAs.
pub struct Signers {
    usdc_mint: Pubkey,
    pool: Pubkey,
    owner: Pubkey,
    pool_bump: [u8; 1],
    trade_bump: [u8; 1],
    hedge_bump: [u8; 1],
}

impl Signers {
    pub fn new(pool_key: Pubkey, pool: &Pool, margin: &MarginAccount) -> Self {
        Self {
            usdc_mint: pool.usdc_mint,
            pool: pool_key,
            owner: margin.owner,
            pool_bump: [pool.bump],
            trade_bump: [margin.trade_bump],
            hedge_bump: [margin.hedge_bump],
        }
    }

    pub fn pool(&self) -> [&[u8]; 3] {
        [POOL_SEED, self.usdc_mint.as_ref(), &self.pool_bump]
    }

    pub fn trade(&self) -> [&[u8]; 4] {
        [
            TRADE_SEED,
            self.pool.as_ref(),
            self.owner.as_ref(),
            &self.trade_bump,
        ]
    }

    pub fn hedge(&self) -> [&[u8]; 4] {
        [
            HEDGE_SEED,
            self.pool.as_ref(),
            self.owner.as_ref(),
            &self.hedge_bump,
        ]
    }
}

/// One of the two Phoenix accounts of a margin account, with its authority
/// PDA (and seeds) and the authority's PhUSD token account.
pub struct PhoenixSide<'a, 'info> {
    pub authority: &'a AccountInfo<'info>,
    pub seeds: [&'a [u8]; 4],
    pub phusd: AccountInfo<'info>,
    pub trader: AccountInfo<'info>,
}

impl<'info> CashPath<'info> {
    /// The trading account's side of the cash path.
    pub fn trade_side<'a>(
        &self,
        authority: &'a AccountInfo<'info>,
        signers: &'a Signers,
    ) -> PhoenixSide<'a, 'info> {
        PhoenixSide {
            authority,
            seeds: signers.trade(),
            phusd: self.trade_phusd.to_account_info(),
            trader: self.trade_trader.to_account_info(),
        }
    }
}

/// Pool USDC → Ember → PhUSD → the Phoenix account of `side`, `amount`
/// atoms. The pool's books are the caller's (`add_debt` first).
pub fn fund_phoenix<'info>(
    cash: &CashPath<'info>,
    pool: &AccountInfo<'info>,
    signers: &Signers,
    side: &PhoenixSide<'_, 'info>,
    index: &TraderIndexAccounts<'_, 'info>,
    amount: u64,
) -> Result<()> {
    let pool_seeds = signers.pool();
    let side_seeds = side.seeds;
    let authority = side.authority;
    let transit = cash.phusd_transit.to_account_info();
    let phusd = side.phusd.clone();
    let transit_before = token::accessor::amount(&transit)?;
    let phusd_before = token::accessor::amount(&phusd)?;

    // 1. USDC -> PhUSD, pool PDA as Ember's owner.
    let ember = phoenix_cpi::ix::ember_deposit(
        pool.key,
        cash.usdc_mint.key,
        cash.phusd_mint.key,
        cash.usdc_vault.key,
        transit.key,
        amount,
    );
    invoke_with_seeds(
        &ember,
        &[
            pool.clone(),
            cash.ember_state.to_account_info(),
            cash.usdc_mint.to_account_info(),
            cash.phusd_mint.to_account_info(),
            cash.usdc_vault.to_account_info(),
            transit.clone(),
            cash.ember_vault.to_account_info(),
            cash.token_program.to_account_info(),
            cash.ember_program.to_account_info(),
        ],
        &[&pool_seeds],
    )?;
    let minted = token::accessor::amount(&transit)?
        .checked_sub(transit_before)
        .ok_or(VigilError::MathOverflow)?;
    require_eq!(minted, amount, VigilError::UnexpectedEmberAmount);

    // 2. PhUSD to the authority's own token account.
    transfer(
        &cash.token_program,
        &cash.phusd_mint.to_account_info(),
        &transit,
        &phusd,
        pool,
        &[&pool_seeds],
        amount,
    )?;

    // 3. Deposit, the authority PDA as signer.
    let deposit = phoenix_cpi::ix::deposit_funds(
        authority.key,
        phusd.key,
        side.trader.key,
        cash.phoenix_global_vault.key,
        index.index(),
        None,
        amount,
    );
    let mut infos = Vec::with_capacity(8usize.saturating_add(index.len()));
    infos.extend_from_slice(&[
        cash.phoenix_program.to_account_info(),
        cash.phoenix_log_authority.to_account_info(),
        cash.phoenix_global_config.to_account_info(),
        authority.clone(),
        phusd.clone(),
        side.trader.clone(),
        cash.phoenix_global_vault.to_account_info(),
        cash.token_program.to_account_info(),
    ]);
    index.extend_infos(&mut infos);
    invoke_with_seeds(&deposit, &infos, &[&side_seeds])?;

    require_eq!(
        token::accessor::amount(&transit)?,
        transit_before,
        VigilError::TransitBalanceNotRestored
    );
    require_eq!(
        token::accessor::amount(&phusd)?,
        phusd_before,
        VigilError::TransitBalanceNotRestored
    );
    Ok(())
}

/// The Phoenix account of `side` → Phoenix withdraw → Ember → the pool's
/// USDC account. Returns the USDC atoms that reached the pool's account (at
/// most `amount`; less by Phoenix's withdrawal fee). The books are the caller's.
pub fn pull_from_phoenix<'info>(
    cash: &CashPath<'info>,
    pool: &AccountInfo<'info>,
    signers: &Signers,
    side: &PhoenixSide<'_, 'info>,
    index: &TraderIndexAccounts<'_, 'info>,
    amount: u64,
) -> Result<u64> {
    let pool_seeds = signers.pool();
    let side_seeds = side.seeds;
    let authority = side.authority;
    let usdc_vault = cash.usdc_vault.to_account_info();
    let transit = cash.phusd_transit.to_account_info();
    let phusd = side.phusd.clone();
    let usdc_before = token::accessor::amount(&usdc_vault)?;
    let transit_before = token::accessor::amount(&transit)?;
    let phusd_before = token::accessor::amount(&phusd)?;

    // 1. Withdraw PhUSD, the authority PDA as signer.
    let withdraw = phoenix_cpi::ix::withdraw_funds(
        authority.key,
        side.trader.key,
        cash.perp_asset_map.key,
        cash.phoenix_global_vault.key,
        phusd.key,
        index.index(),
        cash.withdraw_queue.key,
        amount,
    );
    let mut infos = Vec::with_capacity(10usize.saturating_add(index.len()));
    infos.extend_from_slice(&[
        cash.phoenix_program.to_account_info(),
        cash.phoenix_log_authority.to_account_info(),
        cash.phoenix_global_config.to_account_info(),
        authority.clone(),
        side.trader.clone(),
        cash.perp_asset_map.to_account_info(),
        cash.phoenix_global_vault.to_account_info(),
        phusd.clone(),
        cash.token_program.to_account_info(),
    ]);
    index.extend_infos(&mut infos);
    infos.push(cash.withdraw_queue.to_account_info());
    invoke_with_seeds(&withdraw, &infos, &[&side_seeds])?;
    let received = token::accessor::amount(&phusd)?
        .checked_sub(phusd_before)
        .ok_or(VigilError::MathOverflow)?;
    // Zero means Phoenix queued the withdrawal instead of paying it: nothing
    // here can collect a queued payout, so refuse rather than strand it.
    require!(received > 0, VigilError::NothingWithdrawn);

    // 2. PhUSD back to the pool's transit account.
    transfer(
        &cash.token_program,
        &cash.phusd_mint.to_account_info(),
        &phusd,
        &transit,
        authority,
        &[&side_seeds],
        received,
    )?;

    // 3. PhUSD -> USDC, pool PDA as Ember's owner.
    let ember = phoenix_cpi::ix::ember_withdraw(
        pool.key,
        cash.usdc_mint.key,
        cash.phusd_mint.key,
        usdc_vault.key,
        transit.key,
        Some(received),
    );
    invoke_with_seeds(
        &ember,
        &[
            pool.clone(),
            cash.ember_state.to_account_info(),
            cash.usdc_mint.to_account_info(),
            cash.phusd_mint.to_account_info(),
            usdc_vault.clone(),
            transit.clone(),
            cash.ember_vault.to_account_info(),
            cash.token_program.to_account_info(),
            cash.ember_program.to_account_info(),
        ],
        &[&pool_seeds],
    )?;
    let usdc_received = token::accessor::amount(&usdc_vault)?
        .checked_sub(usdc_before)
        .ok_or(VigilError::MathOverflow)?;
    require_eq!(usdc_received, received, VigilError::UnexpectedEmberAmount);
    require_eq!(
        token::accessor::amount(&transit)?,
        transit_before,
        VigilError::TransitBalanceNotRestored
    );
    require_eq!(
        token::accessor::amount(&phusd)?,
        phusd_before,
        VigilError::TransitBalanceNotRestored
    );
    Ok(usdc_received)
}
