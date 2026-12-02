//! Escrow (P04): `deposit_collateral` and `withdraw_collateral`, for legacy
//! SPL Token and Token-2022 mints alike.
//!
//! The escrow of one mint for one margin account is a token account at the
//! Vigil PDA `["escrow", margin_account, mint]` whose token authority is the
//! margin account PDA. It is created on the first deposit, sized by the token
//! program itself (`GetAccountDataSize`, so the account extensions a
//! Token-2022 mint requires are included), and never closed by this slice.
//!
//! The token CPIs are built by hand (`TransferChecked` = 12,
//! `InitializeAccount3` = 18, `GetAccountDataSize` = 21): the instruction
//! layouts are the same in both programs and no token crate is linked for them.

use anchor_lang::prelude::*;
use anchor_lang::solana_program::instruction::{AccountMeta, Instruction};
use anchor_lang::solana_program::program::{get_return_data, invoke, invoke_signed};
use anchor_lang::system_program::{self, Allocate, Assign, CreateAccount, Transfer};

use crate::constants::{
    ALLOWED_SEED, ASSET_SEED, ESCROW_SEED, MARGIN_LAYOUT_VERSION, MARGIN_SEED, POOL_SEED,
};
use crate::error::VigilError;
use crate::events::{CollateralDeposited, CollateralWithdrawn};
use crate::health::evaluate;
use crate::instructions::asset_admin::TOKEN_2022_ID;
use crate::instructions::pool_admin::require_allowlisted;
// Glob: Anchor's derive for a struct that nests `PhoenixRead` and
// `HealthAccounts` needs their generated client modules in scope.
use crate::instructions::view_health::*;
use crate::state::{Asset, CollateralPosition, MarginAccount, Pool, RecoveryState};
use crate::token_ext::{parse_mint, parse_token_account, ACCOUNT_STATE_FROZEN};
use crate::valuation::assess_multiplier;

const IX_TRANSFER_CHECKED: u8 = 12;
const IX_INITIALIZE_ACCOUNT3: u8 = 18;
const IX_GET_ACCOUNT_DATA_SIZE: u8 = 21;

#[derive(Accounts)]
pub struct DepositCollateral<'info> {
    /// Owner of the margin account and of `source`; pays the escrow's rent on first deposit.
    #[account(mut)]
    pub owner: Signer<'info>,

    #[account(seeds = [POOL_SEED, pool.usdc_mint.as_ref()], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,

    #[account(
        mut,
        seeds = [MARGIN_SEED, pool.key().as_ref(), owner.key().as_ref()],
        bump = margin_account.bump,
    )]
    pub margin_account: Box<Account<'info, MarginAccount>>,

    /// CHECK: the owner's allowlist PDA. Read only while `pool.guarded`; it
    /// may not exist.
    #[account(seeds = [ALLOWED_SEED, pool.key().as_ref(), owner.key().as_ref()], bump)]
    pub allowed: UncheckedAccount<'info>,

    /// CHECK: the asset PDA of `mint`. Refused with `AssetNotListed` when it
    /// does not exist; read and written by the handler.
    #[account(mut, seeds = [ASSET_SEED, pool.key().as_ref(), mint.key().as_ref()], bump)]
    pub asset: UncheckedAccount<'info>,

    /// CHECK: owner and extensions checked against the asset by the handler.
    pub mint: UncheckedAccount<'info>,

    /// CHECK: the owner's token account; the token program checks it.
    #[account(mut)]
    pub source: UncheckedAccount<'info>,

    /// CHECK: created on first deposit, then checked by the handler.
    #[account(
        mut,
        seeds = [ESCROW_SEED, margin_account.key().as_ref(), mint.key().as_ref()],
        bump,
    )]
    pub escrow: UncheckedAccount<'info>,

    /// CHECK: must equal `asset.token_program`.
    pub token_program: UncheckedAccount<'info>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct WithdrawCollateral<'info> {
    pub owner: Signer<'info>,

    #[account(seeds = [POOL_SEED, pool.usdc_mint.as_ref()], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,

    #[account(
        mut,
        seeds = [MARGIN_SEED, pool.key().as_ref(), owner.key().as_ref()],
        bump = margin_account.bump,
    )]
    pub margin_account: Box<Account<'info, MarginAccount>>,

    #[account(
        mut,
        seeds = [ASSET_SEED, pool.key().as_ref(), asset.mint.as_ref()],
        bump = asset.bump,
        has_one = pool @ VigilError::PoolAccountMismatch,
        has_one = mint @ VigilError::AssetNotListed,
    )]
    pub asset: Box<Account<'info, Asset>>,

    /// CHECK: equal to `asset.mint`.
    pub mint: UncheckedAccount<'info>,

    /// CHECK: the handler requires a token account of `mint` owned by `owner`.
    #[account(mut)]
    pub destination: UncheckedAccount<'info>,

    /// CHECK: the escrow PDA; the handler checks its contents.
    #[account(
        mut,
        seeds = [ESCROW_SEED, margin_account.key().as_ref(), mint.key().as_ref()],
        bump,
    )]
    pub escrow: UncheckedAccount<'info>,

    /// CHECK: must equal `asset.token_program`.
    #[account(address = asset.token_program @ VigilError::TokenProgramMismatch)]
    pub token_program: UncheckedAccount<'info>,

    /// Read only while the account owes debt (health after the withdrawal).
    pub phoenix: PhoenixRead<'info>,

    /// Read only while the account owes debt.
    pub health: HealthAccounts<'info>,
}

/// `TransferChecked` of either token program.
#[allow(clippy::too_many_arguments)]
pub(crate) fn transfer_checked<'info>(
    token_program: &AccountInfo<'info>,
    source: &AccountInfo<'info>,
    mint: &AccountInfo<'info>,
    destination: &AccountInfo<'info>,
    authority: &AccountInfo<'info>,
    amount: u64,
    decimals: u8,
    signer_seeds: &[&[&[u8]]],
) -> Result<()> {
    let mut data = Vec::with_capacity(10);
    data.push(IX_TRANSFER_CHECKED);
    data.extend_from_slice(&amount.to_le_bytes());
    data.push(decimals);
    let ix = Instruction {
        program_id: *token_program.key,
        accounts: vec![
            AccountMeta::new(*source.key, false),
            AccountMeta::new_readonly(*mint.key, false),
            AccountMeta::new(*destination.key, false),
            AccountMeta::new_readonly(*authority.key, true),
        ],
        data,
    };
    invoke_signed(
        &ix,
        &[
            source.clone(),
            mint.clone(),
            destination.clone(),
            authority.clone(),
            token_program.clone(),
        ],
        signer_seeds,
    )
    .map_err(Into::into)
}

/// Create a token account at a Vigil PDA (`escrow_seeds`), owned by
/// `token_program`, with `authority` as token owner: the escrows here, the
/// hedge authority's PhUSD account in `rebalance_hedge`. Lamports already
/// sent to the address (by anyone) do not block the creation.
pub(crate) fn create_escrow<'info>(
    payer: &AccountInfo<'info>,
    escrow: &AccountInfo<'info>,
    mint: &AccountInfo<'info>,
    token_program: &AccountInfo<'info>,
    authority: &Pubkey,
    escrow_seeds: &[&[u8]],
) -> Result<()> {
    // The size the token program requires for an account of this mint.
    let size_ix = Instruction {
        program_id: *token_program.key,
        accounts: vec![AccountMeta::new_readonly(*mint.key, false)],
        data: vec![IX_GET_ACCOUNT_DATA_SIZE],
    };
    invoke(&size_ix, &[mint.clone(), token_program.clone()])?;
    let space = match get_return_data() {
        Some((program, data)) if program == *token_program.key => data
            .get(..8)
            .and_then(|bytes| bytes.try_into().ok())
            .map(u64::from_le_bytes)
            .ok_or(VigilError::EscrowInvalid)?,
        _ => return err!(VigilError::EscrowInvalid),
    };
    let rent = Rent::get()?
        .minimum_balance(usize::try_from(space).map_err(|_| error!(VigilError::EscrowInvalid))?);
    let signer: &[&[&[u8]]] = &[escrow_seeds];
    let current = escrow.lamports();
    if current == 0 {
        system_program::create_account(
            CpiContext::new_with_signer(
                system_program::ID,
                CreateAccount {
                    from: payer.clone(),
                    to: escrow.clone(),
                },
                signer,
            ),
            rent,
            space,
            token_program.key,
        )?;
    } else {
        if current < rent {
            system_program::transfer(
                CpiContext::new(
                    system_program::ID,
                    Transfer {
                        from: payer.clone(),
                        to: escrow.clone(),
                    },
                ),
                rent.saturating_sub(current),
            )?;
        }
        system_program::allocate(
            CpiContext::new_with_signer(
                system_program::ID,
                Allocate {
                    account_to_allocate: escrow.clone(),
                },
                signer,
            ),
            space,
        )?;
        system_program::assign(
            CpiContext::new_with_signer(
                system_program::ID,
                Assign {
                    account_to_assign: escrow.clone(),
                },
                signer,
            ),
            token_program.key,
        )?;
    }

    let mut data = Vec::with_capacity(33);
    data.push(IX_INITIALIZE_ACCOUNT3);
    data.extend_from_slice(authority.as_ref());
    let init_ix = Instruction {
        program_id: *token_program.key,
        accounts: vec![
            AccountMeta::new(*escrow.key, false),
            AccountMeta::new_readonly(*mint.key, false),
        ],
        data,
    };
    invoke(
        &init_ix,
        &[escrow.clone(), mint.clone(), token_program.clone()],
    )
    .map_err(Into::into)
}

/// Balance of an existing escrow, after checking that it is the margin
/// account's token account of `mint` under `token_program` and not frozen.
pub(crate) fn escrow_balance(
    escrow: &AccountInfo,
    token_program: &Pubkey,
    mint: &Pubkey,
    margin: &Pubkey,
) -> Result<u64> {
    require_keys_eq!(*escrow.owner, *token_program, VigilError::EscrowInvalid);
    let data = escrow.try_borrow_data()?;
    let info = parse_token_account(&data).map_err(|_| error!(VigilError::EscrowInvalid))?;
    require!(
        info.mint == *mint && info.owner == *margin,
        VigilError::EscrowInvalid
    );
    require!(info.state != ACCOUNT_STATE_FROZEN, VigilError::EscrowFrozen);
    Ok(info.amount)
}

/// Index of the position of `mint`, or of the first empty slot.
fn position_slot(positions: &[CollateralPosition], mint: &Pubkey) -> Result<usize> {
    if let Some(i) = positions.iter().position(|p| p.mint == *mint) {
        return Ok(i);
    }
    positions
        .iter()
        .position(|p| p.mint == Pubkey::default())
        .ok_or_else(|| error!(VigilError::TooManyCollateralPositions))
}

pub fn handle_deposit_collateral(ctx: Context<DepositCollateral>, amount: u64) -> Result<()> {
    require!(amount > 0, VigilError::ZeroAmount);
    let accounts = &ctx.accounts;
    require!(
        !accounts.pool.deposits_paused,
        VigilError::PoolDepositsPaused
    );
    require_allowlisted(&accounts.pool, &accounts.allowed)?;
    require!(
        accounts.margin_account.layout_version == MARGIN_LAYOUT_VERSION,
        VigilError::MarginLayoutOutdated
    );

    // The asset: listed, open to deposits, under its cap.
    let asset_info = accounts.asset.to_account_info();
    require!(
        asset_info.owner == &crate::ID && !asset_info.data_is_empty(),
        VigilError::AssetNotListed
    );
    let mut asset = Box::new(Asset::try_deserialize(
        &mut &asset_info.try_borrow_data()?[..],
    )?);
    require!(!asset.status.delisted, VigilError::AssetDelisted);
    require!(
        !asset.status.deposits_paused,
        VigilError::AssetDepositsPaused
    );
    let new_total = asset
        .total_escrowed_raw
        .checked_add(amount)
        .ok_or(VigilError::MathOverflow)?;
    require!(new_total <= asset.cap_raw, VigilError::CapExceeded);

    // The mint: the asset's token program, no hook, not paused.
    let mint = &accounts.mint;
    require_keys_eq!(
        accounts.token_program.key(),
        asset.token_program,
        VigilError::TokenProgramMismatch
    );
    require_keys_eq!(
        *mint.owner,
        asset.token_program,
        VigilError::MintNotOwnedByTokenProgram
    );
    let mint_state = {
        let data = mint.try_borrow_data()?;
        parse_mint(&data, asset.token_program == TOKEN_2022_ID)
            .map_err(|_| error!(VigilError::MintDataInvalid))?
    };
    require!(
        mint_state.transfer_hook_program.is_none(),
        VigilError::TransferHookSet
    );
    require!(!mint_state.paused, VigilError::MintPaused);

    let mint_key = mint.key();
    let margin_key = accounts.margin_account.key();
    let slot = position_slot(&accounts.margin_account.positions, &mint_key)?;

    // The escrow: created on first deposit, then checked.
    let escrow = accounts.escrow.to_account_info();
    let token_program = accounts.token_program.to_account_info();
    if escrow.owner == &system_program::ID && escrow.data_is_empty() {
        let bump = [ctx.bumps.escrow];
        let seeds: &[&[u8]] = &[ESCROW_SEED, margin_key.as_ref(), mint_key.as_ref(), &bump];
        create_escrow(
            &accounts.owner.to_account_info(),
            &escrow,
            &mint.to_account_info(),
            &token_program,
            &margin_key,
            seeds,
        )?;
    }
    let before = escrow_balance(&escrow, &asset.token_program, &mint_key, &margin_key)?;

    transfer_checked(
        &token_program,
        &accounts.source.to_account_info(),
        &mint.to_account_info(),
        &escrow,
        &accounts.owner.to_account_info(),
        amount,
        asset.decimals,
        &[],
    )?;
    // Record what arrived (a transfer fee would make it less than `amount`).
    let received = escrow_balance(&escrow, &asset.token_program, &mint_key, &margin_key)?
        .checked_sub(before)
        .ok_or(VigilError::MathOverflow)?;

    asset.total_escrowed_raw = asset
        .total_escrowed_raw
        .checked_add(received)
        .ok_or(VigilError::MathOverflow)?;
    {
        let mut data = asset_info.try_borrow_mut_data()?;
        let mut writer: &mut [u8] = &mut data;
        asset.try_serialize(&mut writer)?;
    }

    let margin = &mut ctx.accounts.margin_account;
    if margin.positions[slot].mint != mint_key {
        // A new position starts with no carry floor.
        margin.hedge_floor_bps[slot] = 0;
    }
    let position = &mut margin.positions[slot];
    position.mint = mint_key;
    position.amount = position
        .amount
        .checked_add(received)
        .ok_or(VigilError::MathOverflow)?;
    emit!(CollateralDeposited {
        margin_account: margin_key,
        mint: mint_key,
        amount,
        received,
        position: position.amount,
    });
    Ok(())
}

/// True when a corporate-action window of the asset is open now: the admin's
/// window, or the one detected from the mint's multiplier (the same rule as
/// valuation, applied to the mint's bytes as they are now).
fn corporate_action_open(asset: &Asset, mint: &AccountInfo, now: i64) -> Result<bool> {
    if asset.corporate_action_active(now) {
        return Ok(true);
    }
    let data = mint.try_borrow_data()?;
    let parsed = parse_mint(&data, asset.token_program == TOKEN_2022_ID)
        .map_err(|_| error!(VigilError::MintDataInvalid))?;
    let assessed = assess_multiplier(
        asset.multiplier_record(),
        parsed.scaled_ui_amount.as_ref(),
        now,
        asset.corporate_action_threshold_bps,
    )
    .map_err(|code| error!(code))?;
    Ok(assessed.active)
}

/// Collateral leaves the escrow under the initial check (spec 4.3, rules of
/// 2 Dec): with debt owed, the asset must be outside any corporate-action
/// window and `C_init + E ≥ D` must hold **after** the withdrawal. With no
/// debt it always succeeds. Never paused; works after revocation and
/// delisting. With debt, refused while the account is being swept or swept
/// (`AccountInRecovery`, until `restore_delegate`). Remaining accounts (read only with debt): one `(asset, mint)`
/// pair per non-empty position **after** the withdrawal, in slot order, then
/// Phoenix's GTI list then ATB list.
pub fn handle_withdraw_collateral<'info>(
    ctx: Context<'info, WithdrawCollateral<'info>>,
    amount: u64,
) -> Result<()> {
    require!(amount > 0, VigilError::ZeroAmount);
    let accounts = &ctx.accounts;
    let margin = &accounts.margin_account;
    require!(
        margin.layout_version == MARGIN_LAYOUT_VERSION,
        VigilError::MarginLayoutOutdated
    );

    let mint_key = accounts.asset.mint;
    let slot = margin
        .positions
        .iter()
        .position(|p| p.mint == mint_key && p.amount > 0)
        .ok_or(VigilError::InsufficientCollateral)?;
    let remaining = margin.positions[slot]
        .amount
        .checked_sub(amount)
        .ok_or(VigilError::InsufficientCollateral)?;

    let destination = accounts.destination.to_account_info();
    {
        require_keys_eq!(
            *destination.owner,
            accounts.asset.token_program,
            VigilError::TokenAccountMismatch
        );
        let data = destination.try_borrow_data()?;
        let info =
            parse_token_account(&data).map_err(|_| error!(VigilError::TokenAccountMismatch))?;
        require!(
            info.mint == mint_key && info.owner == accounts.owner.key(),
            VigilError::TokenAccountMismatch
        );
    }

    let escrow = accounts.escrow.to_account_info();
    let margin_key = margin.key();
    escrow_balance(
        &escrow,
        &accounts.asset.token_program,
        &mint_key,
        &margin_key,
    )?;

    let pool_key = accounts.pool.key();
    let owner_key = accounts.owner.key();
    let bump = [margin.bump];
    let margin_seeds: &[&[u8]] = &[MARGIN_SEED, pool_key.as_ref(), owner_key.as_ref(), &bump];
    transfer_checked(
        &accounts.token_program.to_account_info(),
        &escrow,
        &accounts.mint.to_account_info(),
        &destination,
        &margin.to_account_info(),
        amount,
        accounts.asset.decimals,
        &[margin_seeds],
    )?;

    let asset = &mut ctx.accounts.asset;
    asset.total_escrowed_raw = asset
        .total_escrowed_raw
        .checked_sub(amount)
        .ok_or(VigilError::MathOverflow)?;
    let margin = &mut ctx.accounts.margin_account;
    if remaining == 0 {
        margin.hedge_floor_bps[slot] = 0;
    }
    margin.positions[slot] = if remaining == 0 {
        CollateralPosition::default()
    } else {
        CollateralPosition {
            mint: mint_key,
            amount: remaining,
        }
    };

    let accounts = &ctx.accounts;
    let now = Clock::get()?.unix_timestamp;
    let debt = accounts.pool.debt_of(&accounts.margin_account, now)?;
    if debt > 0 {
        require!(
            accounts.margin_account.recovery == RecoveryState::Active,
            VigilError::AccountInRecovery
        );
        require!(
            !corporate_action_open(&accounts.asset, accounts.mint.as_ref(), now)?,
            VigilError::CorporateActionWithdrawalBlocked
        );
        let debt = u64::try_from(debt).map_err(|_| error!(VigilError::MathOverflow))?;
        let infos = accounts
            .phoenix
            .health_infos(&accounts.health, ctx.remaining_accounts);
        let (health, _) = evaluate(
            &accounts.pool,
            &accounts.pool.key(),
            &accounts.margin_account,
            &infos,
            debt,
            None,
            None,
            None,
        )?;
        require!(health.initial_ok(), VigilError::InitialHealthViolated);
    }
    emit!(CollateralWithdrawn {
        margin_account: margin_key,
        mint: mint_key,
        amount,
        position: remaining,
    });
    Ok(())
}
