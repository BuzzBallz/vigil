//! The pool's exit-clock calendar (P06): NYSE full closures and 13:00 early
//! closes, admin-written. Dates are day numbers (days since 1970-01-01) of
//! ET calendar days; weekdays in `[first_day, last_day]` that are not listed
//! are trading days. Validation: `registry::validate_calendar`.

use anchor_lang::prelude::*;

use crate::constants::{
    CALENDAR_SEED, MAX_CALENDAR_CLOSURES, MAX_CALENDAR_EARLY_CLOSES, POOL_SEED,
};
use crate::error::VigilError;
use crate::events::CalendarUpdated;
use crate::state::{Calendar, Pool};

#[derive(Accounts)]
pub struct InitCalendar<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,

    #[account(
        seeds = [POOL_SEED, pool.usdc_mint.as_ref()],
        bump = pool.bump,
        has_one = admin @ VigilError::NotPoolAdmin,
    )]
    pub pool: Box<Account<'info, Pool>>,

    #[account(
        init,
        payer = admin,
        space = 8 + Calendar::INIT_SPACE,
        seeds = [CALENDAR_SEED, pool.key().as_ref()],
        bump,
    )]
    pub calendar: Box<Account<'info, Calendar>>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct UpdateCalendar<'info> {
    pub admin: Signer<'info>,

    #[account(
        seeds = [POOL_SEED, pool.usdc_mint.as_ref()],
        bump = pool.bump,
        has_one = admin @ VigilError::NotPoolAdmin,
    )]
    pub pool: Box<Account<'info, Pool>>,

    #[account(
        mut,
        seeds = [CALENDAR_SEED, pool.key().as_ref()],
        bump = calendar.bump,
        has_one = pool @ VigilError::PoolAccountMismatch,
    )]
    pub calendar: Box<Account<'info, Calendar>>,
}

fn emit_updated(key: Pubkey, calendar: &Calendar) {
    emit!(CalendarUpdated {
        calendar: key,
        first_day: calendar.first_day,
        last_day: calendar.last_day,
        closures: calendar.closure_count,
        early_closes: calendar.early_close_count,
        revision: calendar.revision,
    });
}

pub fn handle_init_calendar(
    ctx: Context<InitCalendar>,
    first_day: u32,
    last_day: u32,
    closures: Vec<u32>,
    early_closes: Vec<u32>,
) -> Result<()> {
    let key = ctx.accounts.calendar.key();
    let calendar = &mut ctx.accounts.calendar;
    calendar.pool = ctx.accounts.pool.key();
    calendar.bump = ctx.bumps.calendar;
    calendar.revision = 0;
    calendar.closures = [0; MAX_CALENDAR_CLOSURES];
    calendar.early_closes = [0; MAX_CALENDAR_EARLY_CLOSES];
    calendar
        .write_dates(first_day, last_day, &closures, &early_closes)
        .map_err(|code| error!(code))?;
    emit_updated(key, calendar);
    Ok(())
}

/// Replace the whole calendar (coverage and both lists).
pub fn handle_replace_calendar(
    ctx: Context<UpdateCalendar>,
    first_day: u32,
    last_day: u32,
    closures: Vec<u32>,
    early_closes: Vec<u32>,
) -> Result<()> {
    let key = ctx.accounts.calendar.key();
    let calendar = &mut ctx.accounts.calendar;
    calendar
        .write_dates(first_day, last_day, &closures, &early_closes)
        .map_err(|code| error!(code))?;
    emit_updated(key, calendar);
    Ok(())
}

/// Extend the coverage to `new_last_day`, adding dates after the old coverage.
pub fn handle_append_calendar(
    ctx: Context<UpdateCalendar>,
    new_last_day: u32,
    closures: Vec<u32>,
    early_closes: Vec<u32>,
) -> Result<()> {
    let key = ctx.accounts.calendar.key();
    let calendar = &mut ctx.accounts.calendar;
    calendar
        .append_dates(new_last_day, &closures, &early_closes)
        .map_err(|code| error!(code))?;
    emit_updated(key, calendar);
    Ok(())
}
