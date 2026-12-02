//! Valuation instructions (P05, P06): `refresh_asset` (anyone: records a
//! multiplier change and opens the `CORPORATE_ACTION` window) and
//! `view_collateral` (read-only: values every position of a margin account
//! and returns the result with `set_return_data`; emits nothing).
//!
//! The rules are in `crate::valuation`; these handlers only validate the
//! accounts, read the bytes and lay out the answer.

use anchor_lang::prelude::*;
use anchor_lang::solana_program::program::set_return_data;
use anchor_lang::AccountDeserialize;
use phoenix_cpi::{decode_perp_entry, PHOENIX_PROGRAM_ID};

use crate::constants::{ASSET_SEED, CALENDAR_SEED, MARGIN_LAYOUT_VERSION, MARGIN_SEED, POOL_SEED};
use crate::error::VigilError;
use crate::events::MultiplierRefreshed;
use crate::instructions::asset_admin::TOKEN_2022_ID;
use crate::sessions::{session_state, Session};
use crate::state::{Asset, Calendar, MarginAccount, Pool};
use crate::token_ext::parse_mint;
use crate::valuation::{assess_multiplier, flag, value_position, ClockInputs};

#[derive(Accounts)]
pub struct RefreshAsset<'info> {
    #[account(
        mut,
        seeds = [ASSET_SEED, asset.pool.as_ref(), asset.mint.as_ref()],
        bump = asset.bump,
        has_one = mint @ VigilError::AssetNotListed,
    )]
    pub asset: Box<Account<'info, Asset>>,

    /// CHECK: equal to `asset.mint` and owned by the asset's token program.
    #[account(owner = asset.token_program @ VigilError::MintNotOwnedByTokenProgram)]
    pub mint: UncheckedAccount<'info>,
}

/// Apply the corporate-action rule (`valuation::assess_multiplier`) to the
/// mint's current bytes and store the result. Anyone may call it.
pub fn handle_refresh_asset(ctx: Context<RefreshAsset>) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let asset = &mut ctx.accounts.asset;
    let info = {
        let data = ctx.accounts.mint.try_borrow_data()?;
        parse_mint(&data, asset.token_program == TOKEN_2022_ID)
            .map_err(|_| error!(VigilError::MintDataInvalid))?
    };
    let assessed = assess_multiplier(
        asset.multiplier_record(),
        info.scaled_ui_amount.as_ref(),
        now,
        asset.corporate_action_threshold_bps,
    )
    .map_err(|code| error!(code))?;
    asset.set_multiplier_record(&assessed.record);
    emit!(MultiplierRefreshed {
        asset: asset.key(),
        multiplier: assessed.record.last,
        corporate_action_until: assessed.record.until,
        corporate_action_multiplier: assessed.record.floor,
    });
    Ok(())
}

#[derive(Accounts)]
pub struct ViewCollateral<'info> {
    #[account(seeds = [POOL_SEED, pool.usdc_mint.as_ref()], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,

    #[account(
        seeds = [MARGIN_SEED, pool.key().as_ref(), margin_account.owner.as_ref()],
        bump = margin_account.bump,
        has_one = pool @ VigilError::PoolAccountMismatch,
    )]
    pub margin_account: Box<Account<'info, MarginAccount>>,

    #[account(
        seeds = [CALENDAR_SEED, pool.key().as_ref()],
        bump = calendar.bump,
        has_one = pool @ VigilError::PoolAccountMismatch,
    )]
    pub calendar: Box<Account<'info, Calendar>>,

    /// CHECK: the pool's recorded perp asset map, owned by Phoenix; the
    /// handler checks the discriminant and decodes one entry per position.
    #[account(
        address = pool.perp_asset_map @ VigilError::PerpAssetMapInvalid,
        owner = PHOENIX_PROGRAM_ID @ VigilError::PerpAssetMapInvalid,
    )]
    pub perp_asset_map: UncheckedAccount<'info>,
}

/// Layout version of the view's return data.
pub const VIEW_VERSION: u8 = 1;
/// Bytes before the first position.
pub const VIEW_HEADER_LEN: usize = 56;
/// Bytes per position.
pub const VIEW_POSITION_LEN: usize = 104;
/// `session` / `next_session` byte when the calendar does not cover now.
pub const VIEW_NO_SESSION: u8 = u8::MAX;

fn session_code(session: Session) -> u8 {
    match session {
        Session::Open => 0,
        Session::Extended => 1,
        Session::Night => 2,
        Session::Weekend => 3,
    }
}

/// Value every collateral position of the margin account and return the
/// result (layout in `docs/contracts/program-interface.md`). Remaining
/// accounts: one `(asset, mint)` pair per non-empty position, in slot order.
/// Hedged notional is 0 until the hedging slice reads the hedge account.
pub fn handle_view_collateral(ctx: Context<ViewCollateral>) -> Result<()> {
    let clock = Clock::get()?;
    let pool = &ctx.accounts.pool;
    let margin = &ctx.accounts.margin_account;
    require!(
        margin.layout_version == MARGIN_LAYOUT_VERSION,
        VigilError::MarginLayoutOutdated
    );
    let exit = session_state(&ctx.accounts.calendar.view(), clock.unix_timestamp);
    let inputs = ClockInputs {
        slot: clock.slot,
        now: clock.unix_timestamp,
        exit,
    };
    let map = ctx.accounts.perp_asset_map.try_borrow_data()?;
    let remaining = ctx.remaining_accounts;

    let positions = margin
        .positions
        .iter()
        .filter(|p| p.mint != Pubkey::default());
    let mut out = vec![0u8; VIEW_HEADER_LEN];
    let mut header_flags = 0u16;
    let mut totals = [0u64; 4];
    let mut count = 0usize;
    for position in positions {
        let pair = remaining
            .get(2 * count..2 * count + 2)
            .ok_or(error!(VigilError::ValuationAccountsMismatch))?;
        let (asset_info, mint_info) = (&pair[0], &pair[1]);
        require_keys_eq!(*asset_info.owner, crate::ID, VigilError::AssetNotListed);
        let asset = {
            let data = asset_info.try_borrow_data()?;
            Asset::try_deserialize(&mut &data[..])
                .map_err(|_| error!(VigilError::AssetNotListed))?
        };
        require!(
            asset.pool == pool.key() && asset.mint == position.mint,
            VigilError::AssetNotListed
        );
        require_keys_eq!(
            *mint_info.key,
            asset.mint,
            VigilError::ValuationAccountsMismatch
        );
        require_keys_eq!(
            *mint_info.owner,
            asset.token_program,
            VigilError::MintNotOwnedByTokenProgram
        );
        let entry = decode_perp_entry(&map, asset.perp.perp_asset_index).map_err(|e| match e {
            phoenix_cpi::PerpAssetMapError::TooShort
            | phoenix_cpi::PerpAssetMapError::WrongDiscriminant => {
                error!(VigilError::PerpAssetMapInvalid)
            }
            _ => error!(VigilError::PerpEntryInvalid),
        })?;
        let valued = {
            let mint_data = mint_info.try_borrow_data()?;
            value_position(
                &asset,
                &mint_data,
                asset.token_program == TOKEN_2022_ID,
                &entry,
                &inputs,
                position.amount,
                0,
            )
            .map_err(|code| error!(code))?
        };
        header_flags |= valued.flags;
        for (total, add) in totals.iter_mut().zip([
            valued.value,
            valued.value_init,
            valued.credit_init,
            valued.credit_maint,
        ]) {
            *total = total.checked_add(add).ok_or(VigilError::MathOverflow)?;
        }
        out.extend_from_slice(position.mint.as_ref());
        for field in [
            position.amount,
            valued.multiplier,
            valued.price_init,
            valued.price_maint,
            valued.value_init,
            valued.value,
            valued.credit_init,
            valued.credit_maint,
        ] {
            out.extend_from_slice(&field.to_le_bytes());
        }
        out.extend_from_slice(&valued.flags.to_le_bytes());
        out.extend_from_slice(&[0u8; 6]);
        count += 1;
    }
    require!(
        remaining.len() == 2 * count,
        VigilError::ValuationAccountsMismatch
    );
    if pool.borrowing_paused {
        header_flags |= flag::POOL_PAUSED | flag::BORROWING_FROZEN;
    }
    let (session, next_session) = match exit {
        Ok(state) => (
            session_code(state.session),
            session_code(state.next_session),
        ),
        Err(_) => (VIEW_NO_SESSION, VIEW_NO_SESSION),
    };
    out[0] = VIEW_VERSION;
    // At most MAX_COLLATERAL_POSITIONS (8).
    out[1] = count as u8;
    out[2..4].copy_from_slice(&header_flags.to_le_bytes());
    out[4] = session;
    out[5] = next_session;
    out[8..16].copy_from_slice(&clock.unix_timestamp.to_le_bytes());
    out[16..24].copy_from_slice(&clock.slot.to_le_bytes());
    for (i, total) in totals.iter().enumerate() {
        out[24 + 8 * i..32 + 8 * i].copy_from_slice(&total.to_le_bytes());
    }
    set_return_data(&out);
    Ok(())
}
