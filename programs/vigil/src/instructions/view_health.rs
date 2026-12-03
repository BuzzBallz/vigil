//! `view_health` (read-only, no signer, no writable account) and the two
//! account structs the health-checked instructions share: [`HealthAccounts`]
//! (calendar, hedge account, Hawkeye) and [`PhoenixRead`] (Phoenix's map,
//! global configuration and program, read-only).
//!
//! The return data (`set_return_data`, at most 1,024 bytes) is laid out in
//! `docs/contracts/program-interface.md`: a 64-byte header, then 120 bytes per
//! non-empty position in slot order (8 positions: exactly 1,024 bytes).
//! Since 3 Dec the initial-credit fields are the borrowing measure (hedge
//! relief capped at the owner's floor, `health` module doc); status bit 3
//! and each position's byte 114 bit 0 say that relief was capped.

use anchor_lang::prelude::*;
use anchor_lang::solana_program::program::set_return_data;
use phoenix_cpi::{HAWKEYE_PROGRAM_ID, PHOENIX_GLOBAL_CONFIG, PHOENIX_PROGRAM_ID};

use crate::constants::{MARGIN_SEED, POOL_SEED};
use crate::error::VigilError;
use crate::health::{
    evaluate, what_if_from_code, HealthAccountInfos, VIEW_HEALTH_HEADER_LEN,
    VIEW_HEALTH_POSITION_LEN, VIEW_HEALTH_VERSION,
};
use crate::sessions::Session;
use crate::state::{MarginAccount, Pool};

/// Calendar, hedge account and Hawkeye: what health reads beyond Phoenix's
/// shared accounts. Checked by `health::evaluate` against the pool and the
/// margin account.
#[derive(Accounts)]
pub struct HealthAccounts<'info> {
    /// CHECK: the pool's `Calendar` (owner, discriminator and `pool` checked).
    pub calendar: UncheckedAccount<'info>,

    /// CHECK: `margin_account.hedge_trader` once linked (any key before).
    pub hedge_trader: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(address = HAWKEYE_PROGRAM_ID)]
    pub hawkeye_program: UncheckedAccount<'info>,
}

/// Phoenix's perp asset map, global configuration and program, read-only.
#[derive(Accounts)]
pub struct PhoenixRead<'info> {
    /// CHECK: `pool.perp_asset_map`, owned by Phoenix (checked by `health::evaluate`).
    pub perp_asset_map: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(address = PHOENIX_GLOBAL_CONFIG)]
    pub phoenix_global_config: UncheckedAccount<'info>,

    /// CHECK: fixed address.
    #[account(address = PHOENIX_PROGRAM_ID)]
    pub phoenix_program: UncheckedAccount<'info>,
}

impl<'info> PhoenixRead<'info> {
    pub fn health_infos<'a>(
        &'a self,
        health: &'a HealthAccounts<'info>,
        remaining: &'a [AccountInfo<'info>],
    ) -> HealthAccountInfos<'a, 'info> {
        HealthAccountInfos {
            calendar: health.calendar.as_ref(),
            perp_asset_map: self.perp_asset_map.as_ref(),
            global_config: self.phoenix_global_config.as_ref(),
            phoenix_program: self.phoenix_program.as_ref(),
            hedge_trader: health.hedge_trader.as_ref(),
            hawkeye_program: health.hawkeye_program.as_ref(),
            remaining,
        }
    }
}

#[derive(Accounts)]
pub struct ViewHealth<'info> {
    #[account(seeds = [POOL_SEED, pool.usdc_mint.as_ref()], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,

    #[account(
        seeds = [MARGIN_SEED, pool.key().as_ref(), margin_account.owner.as_ref()],
        bump = margin_account.bump,
        has_one = pool @ VigilError::PoolAccountMismatch,
    )]
    pub margin_account: Box<Account<'info, MarginAccount>>,

    pub phoenix: PhoenixRead<'info>,

    pub health: HealthAccounts<'info>,
}

/// `session` / `next_session` byte when the calendar does not cover now,
/// and `override` byte when there is none.
pub const VIEW_HEALTH_NONE: u8 = u8::MAX;

fn session_code(session: Session) -> u8 {
    match session {
        Session::Open => 0,
        Session::Extended => 1,
        Session::Night => 2,
        Session::Weekend => 3,
    }
}

/// Health of a margin account now, or under `session_override` (0 `OPEN`,
/// 1 `EXTENDED`, 2 `NIGHT`, 3 `WEEKEND`, 4 `EVENT`). Remaining accounts: one
/// `(asset, mint)` pair per non-empty position in slot order, then (once
/// linked) Phoenix's GTI list then ATB list, all read-only.
pub fn handle_view_health<'info>(
    ctx: Context<'info, ViewHealth<'info>>,
    session_override: Option<u8>,
) -> Result<()> {
    let what_if = session_override
        .map(what_if_from_code)
        .transpose()
        .map_err(|code| error!(code))?;
    let clock = Clock::get()?;
    let pool = &ctx.accounts.pool;
    let margin = &ctx.accounts.margin_account;
    let debt = pool.debt_of(margin, clock.unix_timestamp)?;
    let debt = u64::try_from(debt).map_err(|_| error!(VigilError::MathOverflow))?;

    let mut out = vec![0u8; VIEW_HEALTH_HEADER_LEN];
    let infos = ctx
        .accounts
        .phoenix
        .health_infos(&ctx.accounts.health, ctx.remaining_accounts);
    let (health, state) = evaluate(
        pool,
        &pool.key(),
        margin,
        &infos,
        debt,
        what_if,
        Some(&mut out),
        None,
    )?;

    let count = (out.len() - VIEW_HEALTH_HEADER_LEN) / VIEW_HEALTH_POSITION_LEN;
    let (session, next_session) = match state {
        Some(state) => (
            session_code(state.session),
            session_code(state.next_session),
        ),
        None => (VIEW_HEALTH_NONE, VIEW_HEALTH_NONE),
    };
    // Bit 0 and the `C_init` / excess fields: the borrowing measure (buying
    // power); bit 3: some position's hedge relief was capped at its floor.
    let status = u8::from(health.initial_ok())
        | u8::from(health.healthy()) << 1
        | u8::from(margin.linked) << 2
        | u8::from(health.relief_capped) << 3;
    let excess = i64::try_from(health.initial_excess()).unwrap_or(if health.initial_excess() < 0 {
        i64::MIN
    } else {
        i64::MAX
    });
    out[0] = VIEW_HEALTH_VERSION;
    // At most MAX_COLLATERAL_POSITIONS (8).
    out[1] = count as u8;
    out[2..4].copy_from_slice(&health.flags.to_le_bytes());
    out[4] = session;
    out[5] = next_session;
    out[6] = session_override.unwrap_or(VIEW_HEALTH_NONE);
    out[7] = status;
    out[8..16].copy_from_slice(&clock.unix_timestamp.to_le_bytes());
    out[16..24].copy_from_slice(&clock.slot.to_le_bytes());
    out[24..32].copy_from_slice(&health.credit_init.to_le_bytes());
    out[32..40].copy_from_slice(&health.credit_maint.to_le_bytes());
    out[40..48].copy_from_slice(&health.equity.to_le_bytes());
    out[48..56].copy_from_slice(&health.debt.to_le_bytes());
    out[56..64].copy_from_slice(&excess.to_le_bytes());
    set_return_data(&out);
    Ok(())
}
