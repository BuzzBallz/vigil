//! Registry (P02): list an asset, set its status and cap, its weight table,
//! its event and corporate-action windows. All admin only, except pruning
//! expired event windows, which anyone may do.

use anchor_lang::prelude::*;

use crate::constants::{
    ASSET_SEED, BPS, DEFAULT_BAND_MARGIN_BPS, DEFAULT_CORPORATE_ACTION_THRESHOLD_BPS,
    DEFAULT_DEVIATION_LIMIT_BPS, MAX_EVENT_WINDOWS, POOL_SEED,
};
use crate::error::VigilError;
use crate::events::{
    AssetConfigSet, AssetListed, CorporateActionWindowSet, EventWindowsPruned, EventWindowsSet,
    RiskParamsUpdated, ValuationGuardsSet, WeightTableSet,
};
use crate::hedge::validate_hedge_params;
use crate::registry::{
    prune_expired, validate_corporate_action, validate_event_windows, validate_weight_table,
};
use crate::state::{
    Asset, AssetClass, AssetStatus, HedgeParams, PerpLink, Pool, TimeWindow, ValuationKind,
    WeightTable,
};
use crate::token_ext::{effective_multiplier, parse_mint};

/// Legacy SPL Token and Token-2022, the two programs an asset may use.
pub const SPL_TOKEN_ID: Pubkey = anchor_spl::token::ID;
pub const TOKEN_2022_ID: Pubkey = anchor_spl::token_2022::ID;

/// Arguments of `list_asset`.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug)]
pub struct ListAssetParams {
    pub class: AssetClass,
    pub issuer_id: u16,
    pub valuation: ValuationKind,
    pub perp: PerpLink,
    pub cap_raw: u64,
}

#[derive(Accounts)]
pub struct ListAsset<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,

    #[account(
        seeds = [POOL_SEED, pool.usdc_mint.as_ref()],
        bump = pool.bump,
        has_one = admin @ VigilError::NotPoolAdmin,
    )]
    pub pool: Box<Account<'info, Pool>>,

    /// CHECK: owner must be SPL Token or Token-2022; the handler parses it.
    pub mint: UncheckedAccount<'info>,

    #[account(
        init,
        payer = admin,
        space = 8 + Asset::INIT_SPACE,
        seeds = [ASSET_SEED, pool.key().as_ref(), mint.key().as_ref()],
        bump,
    )]
    pub asset: Box<Account<'info, Asset>>,

    pub system_program: Program<'info, System>,
}

pub fn handle_list_asset(ctx: Context<ListAsset>, params: ListAssetParams) -> Result<()> {
    let mint = &ctx.accounts.mint;
    let token_program = *mint.owner;
    require!(
        token_program == SPL_TOKEN_ID || token_program == TOKEN_2022_ID,
        VigilError::MintNotOwnedByTokenProgram
    );
    let info = {
        let data = mint.try_borrow_data()?;
        parse_mint(&data, token_program == TOKEN_2022_ID)
            .map_err(|_| error!(VigilError::MintDataInvalid))?
    };
    require!(
        info.transfer_hook_program.is_none(),
        VigilError::TransferHookSet
    );
    require!(
        matches!(params.valuation, ValuationKind::PhoenixIndex { .. }),
        VigilError::ValuationNotSupported
    );

    let pool_key = ctx.accounts.pool.key();
    let asset_key = ctx.accounts.asset.key();
    let asset = &mut ctx.accounts.asset;
    asset.pool = pool_key;
    asset.mint = mint.key();
    asset.token_program = token_program;
    asset.decimals = info.decimals;
    asset.class = params.class;
    asset.issuer_id = params.issuer_id;
    asset.valuation = params.valuation;
    asset.perp = params.perp;
    asset.status = AssetStatus::default();
    asset.cap_raw = params.cap_raw;
    asset.total_escrowed_raw = 0;
    asset.params_version = 0;
    asset.weights = WeightTable::default();
    asset.event_windows = [TimeWindow::default(); MAX_EVENT_WINDOWS];
    asset.event_window_count = 0;
    asset.corporate_action = TimeWindow::default();
    asset.bump = ctx.bumps.asset;
    // Baseline of the corporate-action rule: the multiplier in force at listing.
    let now = Clock::get()?.unix_timestamp;
    asset.last_multiplier = effective_multiplier(info.scaled_ui_amount.as_ref(), now)
        .ok_or(error!(VigilError::InvalidMultiplier))?;
    asset.corporate_action_until = 0;
    asset.corporate_action_multiplier = 0;
    asset.deviation_limit_bps = DEFAULT_DEVIATION_LIMIT_BPS;
    asset.band_margin_bps = DEFAULT_BAND_MARGIN_BPS;
    asset.corporate_action_threshold_bps = DEFAULT_CORPORATE_ACTION_THRESHOLD_BPS;
    asset.hedge = HedgeParams::default();

    emit!(AssetListed {
        pool: pool_key,
        asset: asset_key,
        mint: asset.mint,
        token_program,
        decimals: info.decimals,
    });
    Ok(())
}

/// Accounts of every admin write to an existing asset.
#[derive(Accounts)]
pub struct AdminAsset<'info> {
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
        seeds = [ASSET_SEED, pool.key().as_ref(), asset.mint.as_ref()],
        bump = asset.bump,
        has_one = pool @ VigilError::PoolAccountMismatch,
    )]
    pub asset: Box<Account<'info, Asset>>,
}

pub fn handle_set_asset_config(
    ctx: Context<AdminAsset>,
    status: AssetStatus,
    cap_raw: u64,
) -> Result<()> {
    let asset_key = ctx.accounts.asset.key();
    let asset = &mut ctx.accounts.asset;
    asset.status = status;
    asset.cap_raw = cap_raw;
    emit!(AssetConfigSet {
        asset: asset_key,
        deposits_paused: status.deposits_paused,
        borrowing_frozen: status.borrowing_frozen,
        delisted: status.delisted,
        cap_raw,
    });
    Ok(())
}

/// Write an asset's weight table and hedge parameters under the published
/// `risk-params.json` identified by `(risk_params_version, risk_params_hash)`.
///
/// The version may not go below the pool's. A higher version replaces the
/// pool's hash (`RiskParamsUpdated`); the same version must come with the same hash.
pub fn handle_set_weight_table(
    ctx: Context<AdminAsset>,
    table: WeightTable,
    risk_params_version: u32,
    risk_params_hash: [u8; 32],
    hedge: HedgeParams,
) -> Result<()> {
    validate_weight_table(&table).map_err(|code| error!(code))?;
    validate_hedge_params(&hedge).map_err(|code| error!(code))?;
    let pool_key = ctx.accounts.pool.key();
    let pool = &mut ctx.accounts.pool;
    require!(
        risk_params_version >= 1 && risk_params_version >= pool.risk_params_version,
        VigilError::RiskParamsVersionRegressed
    );
    if risk_params_version > pool.risk_params_version {
        pool.risk_params_version = risk_params_version;
        pool.risk_params_hash = risk_params_hash;
        emit!(RiskParamsUpdated {
            pool: pool_key,
            risk_params_version,
            risk_params_hash,
        });
    } else {
        require!(
            pool.risk_params_hash == risk_params_hash,
            VigilError::RiskParamsHashMismatch
        );
    }
    let asset_key = ctx.accounts.asset.key();
    let asset = &mut ctx.accounts.asset;
    asset.weights = table;
    asset.params_version = risk_params_version;
    asset.hedge = hedge;
    emit!(WeightTableSet {
        asset: asset_key,
        risk_params_version,
        risk_params_hash,
    });
    Ok(())
}

pub fn handle_set_event_windows(ctx: Context<AdminAsset>, windows: Vec<TimeWindow>) -> Result<()> {
    validate_event_windows(&windows).map_err(|code| error!(code))?;
    let asset_key = ctx.accounts.asset.key();
    let asset = &mut ctx.accounts.asset;
    asset.event_windows = [TimeWindow::default(); MAX_EVENT_WINDOWS];
    asset.event_windows[..windows.len()].copy_from_slice(&windows);
    // At most MAX_EVENT_WINDOWS (8), checked above.
    asset.event_window_count =
        u8::try_from(windows.len()).map_err(|_| error!(VigilError::TooManyEventWindows))?;
    emit!(EventWindowsSet {
        asset: asset_key,
        count: asset.event_window_count,
    });
    Ok(())
}

pub fn handle_set_corporate_action_window(
    ctx: Context<AdminAsset>,
    window: TimeWindow,
) -> Result<()> {
    validate_corporate_action(&window).map_err(|code| error!(code))?;
    let asset_key = ctx.accounts.asset.key();
    ctx.accounts.asset.corporate_action = window;
    emit!(CorporateActionWindowSet {
        asset: asset_key,
        start: window.start,
        end: window.end,
    });
    Ok(())
}

/// Set the asset's valuation guards: mark-to-index deviation limit, band
/// margin, corporate-action threshold, each in bps and at most 10,000.
pub fn handle_set_valuation_guards(
    ctx: Context<AdminAsset>,
    deviation_limit_bps: u16,
    band_margin_bps: u16,
    corporate_action_threshold_bps: u16,
) -> Result<()> {
    require!(
        deviation_limit_bps <= BPS
            && band_margin_bps <= BPS
            && corporate_action_threshold_bps <= BPS,
        VigilError::InvalidValuationGuard
    );
    let asset_key = ctx.accounts.asset.key();
    let asset = &mut ctx.accounts.asset;
    asset.deviation_limit_bps = deviation_limit_bps;
    asset.band_margin_bps = band_margin_bps;
    asset.corporate_action_threshold_bps = corporate_action_threshold_bps;
    emit!(ValuationGuardsSet {
        asset: asset_key,
        deviation_limit_bps,
        band_margin_bps,
        corporate_action_threshold_bps,
    });
    Ok(())
}

#[derive(Accounts)]
pub struct PruneEventWindows<'info> {
    #[account(
        mut,
        seeds = [ASSET_SEED, asset.pool.as_ref(), asset.mint.as_ref()],
        bump = asset.bump,
    )]
    pub asset: Box<Account<'info, Asset>>,
}

/// Remove the event windows that have ended. Anyone may call it.
pub fn handle_prune_event_windows(ctx: Context<PruneEventWindows>) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let asset_key = ctx.accounts.asset.key();
    let asset = &mut ctx.accounts.asset;
    let mut count = asset.event_window_count;
    let removed = prune_expired(&mut asset.event_windows, &mut count, now);
    asset.event_window_count = count;
    emit!(EventWindowsPruned {
        asset: asset_key,
        removed,
        remaining: count,
    });
    Ok(())
}
