//! Health engine (P07): `C`, `D`, `E`, the initial and the maintenance
//! condition (spec 4.3), as plain functions, and [`evaluate`], the on-chain
//! assembly every health-checked instruction and `view_health` call.
//!
//! ```text
//! C_init  = Σ credit_init  of each position, 0 for a position whose borrowing is frozen
//! C_maint = Σ credit_maint of each position (frozen or not)
//! D       = pool.debt_of(account) after accrual, rounded up
//! E       = Phoenix's effective collateral of the HEDGE account (Hawkeye ViewMargin), signed
//! healthy                   ⇔ C_maint + E ≥ D
//! may add risk (initial ok) ⇔ C_init  + E ≥ D   after the action
//! ```
//!
//! **Units and rounding.** Micro-USD throughout, compared in i128, so no
//! sum can wrap. Credits round down (`crate::valuation`), the debt rounds up
//! (`crate::lending`), the hedged notional is an exact product of integers,
//! `E` is Phoenix's own figure. No rounding raises a borrower's health.
//!
//! **`E`.** `effective_collateral` of `ViewMargin`: cash collateral plus
//! Phoenix's *discounted* unrealized PnL plus unsettled funding, so a profit
//! counts at most at Phoenix's haircut. Negative equity counts as negative:
//! it lowers `C + E` by exactly its size (an underwater short is the cost
//! of the collateral's own gain, spec 4.4). Never above zero when Phoenix
//! says it is not; never invented when it is missing: an answer that is
//! absent, from another program, of another length, magic or version
//! fails the instruction (`HedgeEquityUnavailable`). An account that is not
//! linked has no hedge account: `E = 0`, `H = 0` and the header says so.
//!
//! **`H`.** The short of the hedge account on the asset's linked perp, read
//! from the trader account (`phoenix_cpi::trader_base_lots`), in micro-USD
//! at the price of each level: `|base lots| · ticks · tick_size` (a tick is
//! `tick_size` quote lots per base lot, a quote lot one micro-USD). A long
//! gives no relief; the trade account is never read. Two positions linked
//! to the same perp: the whole short goes to the first in slot order and
//! the later ones get none (never counted twice).
//!
//! **Band saturated (spec 4.6), "new" hedge relief.** Vigil keeps no record
//! of when a short was opened, so it cannot tell a short placed before the
//! band saturated from one placed inside it. With the data available, "new"
//! relief is relief used to take new risk: while the asset's band is
//! saturated, the initial check gives that position **no** hedge relief (its
//! whole value takes the unhedged rows, i.e. the `WEEKEND` row the two clocks
//! agree on in the internal regime), and the position is flagged
//! `HEDGE_WITHHELD`. Maintenance keeps the relief of the short in place: it
//! exists, it is the program's own (the user cannot trade the hedge
//! account), and withholding it would trigger de-risking against a hedge
//! that is working.
//!
//! **Frozen collateral (spec 4.3 rules of 2 Dec).** A position whose
//! `BORROWING_FROZEN` flag is set (stale price, deviation, two-clock
//! disagreement or no calendar, corporate action, reopen, the asset's
//! `borrowing_frozen` or `delisted`) and every position while the pool's
//! `borrowing_paused` is on count as zero in `C_init` and fully in `C_maint`.
//!
//! **Three measures (rule of 3 Dec).** A hedge the program placed to protect
//! an account must not give that account new borrowing power.
//!
//! ```text
//! maintenance  C_maint          full hedge relief, every position
//! restoring    credit_init_all  initial weights, full hedge relief, frozen counted:
//!                               what rebalance_hedge targets and the liquidation cap restores
//! borrowing    C_init           initial weights, frozen = 0, and per position the hedged
//!                               notional earning the hedged weight capped at the owner's
//!                               floor: min(H_init, floor(V_init · floor_bps / 10,000))
//! ```
//!
//! A hedge beyond the owner's floor (a keeper's, or what remains of one)
//! earns no relief in `C_init`; the position is flagged `relief_capped`.
//! Every action by which the owner adds risk (`borrow`,
//! `withdraw_from_trade`, `withdraw_collateral` with debt,
//! `restore_delegate`) is judged on `C_init`. The cap rounds down (against
//! the borrower): the up to one lot by which a floor's hedge exceeds the
//! floor (`hedge::floor_lots` rounds up) earns no borrowing relief either.

use anchor_lang::prelude::*;
use anchor_lang::solana_program::program::{get_return_data, invoke};
use anchor_lang::AccountDeserialize;
use phoenix_cpi::{
    decode_perp_entry, decode_view_margin, trader_base_lots, PerpAssetMapError, PerpPriceEntry,
    ViewMargin,
};
use phoenix_cpi::{HAWKEYE_PROGRAM_ID, PHOENIX_PROGRAM_ID};

use crate::constants::{BPS, MARGIN_LAYOUT_VERSION, MAX_COLLATERAL_POSITIONS};
use crate::error::VigilError;
use crate::hedge::{margin_for_rows, required_margin};
use crate::instructions::asset_admin::TOKEN_2022_ID;
use crate::phoenix::{read_trader, TraderIndexAccounts};
use crate::recovery::fully_hedged_credit;
use crate::registry::Level;
use crate::sessions::{session_state, Session, SessionState};
use crate::state::{Asset, Calendar, MarginAccount, Pool};
use crate::valuation::{
    assess_position, credit_of, flag, Assessed, ClockInputs, PositionValue, WhatIf,
};

/// `C_init`, `C_maint`, `E`, `D` of one margin account, and the OR of its flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Health {
    /// Initial credit for new risk (the borrowing measure), micro-USD: frozen
    /// collateral excluded, each position's hedge relief capped at its
    /// owner's floor (module doc).
    pub credit_init: u64,
    /// Maintenance credit, micro-USD: every position.
    pub credit_maint: u64,
    /// Equity of the hedge account, micro-USD, signed.
    pub equity: i64,
    /// Debt, USDC atoms (micro-USD), rounded up.
    pub debt: u64,
    pub flags: u16,
    /// Initial credit of every position, frozen or not, with full hedge
    /// relief (the restoring measure: a borrowing freeze and the floor cap
    /// are about new credit, not about how much risk a hedge must cover).
    pub credit_init_all: u64,
    /// Phoenix's withdrawable collateral of the hedge account (0 when not linked).
    pub withdrawable: u64,
    /// Maintenance credit with every position fully hedged (the sweep
    /// condition, `recovery::fully_hedged_credit`).
    pub credit_maint_hedged: u64,
    /// Some position is hedged beyond its owner's floor: that part of its
    /// hedge earned no relief in `credit_init`.
    pub relief_capped: bool,
}

impl Health {
    /// An account with no position yet: `E`, `D`, and the pool's pause.
    pub fn new(equity: i64, debt: u64, borrowing_paused: bool) -> Self {
        Self {
            equity,
            debt,
            flags: if borrowing_paused {
                flag::POOL_PAUSED | flag::BORROWING_FROZEN
            } else {
                0
            },
            ..Self::default()
        }
    }

    /// Add one valued position: its full initial credit to the restoring
    /// measure; its borrowing credit (relief capped at the floor) to
    /// `credit_init` only when neither it nor the pool freezes borrowing.
    pub fn add(&mut self, position: &HedgedPosition) -> core::result::Result<(), VigilError> {
        let value = &position.value;
        let frozen = (value.flags | self.flags) & flag::BORROWING_FROZEN != 0;
        self.credit_init_all = self
            .credit_init_all
            .checked_add(value.credit_init)
            .ok_or(VigilError::MathOverflow)?;
        if !frozen {
            self.credit_init = self
                .credit_init
                .checked_add(position.credit_borrow)
                .ok_or(VigilError::MathOverflow)?;
        }
        self.credit_maint = self
            .credit_maint
            .checked_add(value.credit_maint)
            .ok_or(VigilError::MathOverflow)?;
        self.flags |= value.flags;
        self.relief_capped |= position.relief_capped;
        Ok(())
    }

    /// `credit + E − D` in i128 (no overflow for any u64 credit, i64 equity, u64 debt).
    fn margin(&self, credit: u64) -> i128 {
        i128::from(credit) + i128::from(self.equity) - i128::from(self.debt)
    }

    /// `C_init + E − D` on the borrowing measure: the borrowing headroom
    /// (negative = below the initial level for new risk).
    pub fn initial_excess(&self) -> i128 {
        self.margin(self.credit_init)
    }

    /// `C_init + E ≥ D` on the borrowing measure: the owner may add risk.
    pub fn initial_ok(&self) -> bool {
        self.initial_excess() >= 0
    }

    /// `C_maint + E ≥ D`.
    pub fn healthy(&self) -> bool {
        self.margin(self.credit_maint) >= 0
    }

    /// `C_maint + E − D`.
    pub fn maint_margin(&self) -> i128 {
        self.margin(self.credit_maint)
    }

    /// `C_init + E − D` on the restoring measure (frozen collateral counted,
    /// full hedge relief): the initial condition a hedge restores.
    pub fn hedge_excess(&self) -> i128 {
        self.margin(self.credit_init_all)
    }
}

/// One position, as `rebalance_hedge` needs it, captured while health is
/// evaluated ([`evaluate`]'s `focus`).
#[derive(Clone, Copy, Debug)]
pub struct FocusPosition {
    pub assessed: Assessed,
    pub hedged: HedgedPosition,
    /// The short given to this position, base lots.
    pub short_lots: u64,
    pub entry: PerpPriceEntry,
}

/// Inputs (`mint`, `perp_index`) and what [`evaluate`] found about them.
#[derive(Clone, Copy, Debug)]
pub struct Focus {
    pub mint: Pubkey,
    pub perp_index: u32,
    /// Mint of the first position on the perp: the one its short is given to.
    pub perp_owner: Option<Pubkey>,
    /// The position of `mint`, when the account holds one.
    pub position: Option<FocusPosition>,
    /// Initial hedge margin of the shorts given to the other positions,
    /// micro-USD (`hedge::required_margin` at the index, each position's
    /// applicable rows): what `rebalance_hedge` keeps in the shared hedge
    /// account for them.
    pub other_margin: u64,
}

impl Focus {
    pub fn new(mint: Pubkey, perp_index: u32) -> Self {
        Self {
            mint,
            perp_index,
            perp_owner: None,
            position: None,
            other_margin: 0,
        }
    }
}

/// `|base lots| · ticks · tick_size`: a short of `short_lots` base lots at
/// `ticks`, in micro-USD (quote lots). Exact.
pub fn hedge_notional(
    short_lots: u64,
    ticks: u64,
    tick_size: u64,
) -> core::result::Result<u64, VigilError> {
    let quote_lots = u128::from(short_lots)
        .checked_mul(u128::from(ticks))
        .and_then(|n| n.checked_mul(u128::from(tick_size)))
        .ok_or(VigilError::MathOverflow)?;
    u64::try_from(quote_lots).map_err(|_| VigilError::MathOverflow)
}

/// A position with its hedge applied: the valuation (full relief: its
/// `credit_init` is the restoring measure's), the hedged notional each level
/// used, and the borrowing measure's credit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HedgedPosition {
    pub value: PositionValue,
    pub hedged_init: u64,
    pub hedged_maint: u64,
    /// Initial credit for new risk: `hedged_init` capped at [`floor_cap`].
    pub credit_borrow: u64,
    /// `hedged_init` exceeds the floor's cap.
    pub relief_capped: bool,
}

/// The hedged notional that earns borrowing relief at most:
/// `floor(value · floor_bps / 10,000)`, the owner's floor applied to the
/// position's value (`floor_bps` above 10,000 counts as 10,000).
pub fn floor_cap(value: u64, floor_bps: u16) -> u64 {
    let bps = u128::from(floor_bps.min(BPS));
    // At most `value`: fits.
    (u128::from(value) * bps / u128::from(BPS)) as u64
}

/// Apply a short of `short_lots` base lots on the asset's perp (tick size
/// `tick_size`) to an assessed position: `H` at `P_init` for the initial
/// credit and at `P_maint` for maintenance; under a saturated band the
/// initial level gets none; for the borrowing measure the initial `H` is
/// capped at the owner's floor `floor_bps` (module doc).
pub fn apply_hedge(
    assessed: &Assessed,
    asset: &Asset,
    short_lots: u64,
    tick_size: u64,
    floor_bps: u16,
) -> core::result::Result<HedgedPosition, VigilError> {
    let hedged_maint = hedge_notional(short_lots, assessed.maint_ticks, tick_size)?;
    let mut hedged_init = hedge_notional(short_lots, assessed.init_ticks, tick_size)?;
    let mut value_flags = assessed.flags;
    if assessed.flags & flag::BAND_SATURATED != 0 && short_lots > 0 {
        hedged_init = 0;
        value_flags |= flag::HEDGE_WITHHELD;
    }
    let mut value = assessed.with_hedge(asset, hedged_init, hedged_maint);
    value.flags = value_flags;
    let cap = floor_cap(assessed.value_init, floor_bps);
    let relief_capped = hedged_init > cap;
    let credit_borrow = if relief_capped {
        credit_of(
            &asset.weights,
            assessed.rows,
            assessed.value_init,
            cap,
            Level::Initial,
        )
    } else {
        value.credit_init
    };
    Ok(HedgedPosition {
        value,
        hedged_init,
        hedged_maint,
        credit_borrow,
        relief_capped,
    })
}

/// The session override of `view_health`: 0 `OPEN`, 1 `EXTENDED`, 2
/// `NIGHT`, 3 `WEEKEND`, 4 `EVENT` (an earnings night: `NIGHT` with every
/// asset's `EVENT` row added).
pub fn what_if_from_code(code: u8) -> core::result::Result<WhatIf, VigilError> {
    let (session, event) = match code {
        0 => (Session::Open, false),
        1 => (Session::Extended, false),
        2 => (Session::Night, false),
        3 => (Session::Weekend, false),
        4 => (Session::Night, true),
        _ => return Err(VigilError::InvalidSessionOverride),
    };
    Ok(WhatIf { session, event })
}

/// The clock valuation uses: the exit clock at `now`, or the forced
/// session of a what-if (no `PRE`, the same next session).
pub fn clock_inputs(
    calendar: &Calendar,
    slot: u64,
    now: i64,
    what_if: Option<WhatIf>,
) -> ClockInputs {
    match what_if {
        None => ClockInputs::real(slot, now, session_state(&calendar.view(), now)),
        Some(what_if) => ClockInputs {
            slot,
            now,
            exit: Ok(SessionState {
                ts: now,
                session: what_if.session,
                next_boundary: i64::MAX,
                next_session: what_if.session,
                pre: false,
            }),
            what_if: Some(what_if),
        },
    }
}

// ---------------------------------------------------------------------------
// On-chain assembly
// ---------------------------------------------------------------------------

/// Bytes of the `view_health` header.
pub const VIEW_HEALTH_HEADER_LEN: usize = 64;
/// Bytes per position record of `view_health`.
pub const VIEW_HEALTH_POSITION_LEN: usize = 120;
/// Layout version of `view_health`'s return data.
pub const VIEW_HEALTH_VERSION: u8 = 1;

/// The accounts health reads, beyond the pool and the margin account.
pub struct HealthAccountInfos<'a, 'info> {
    pub calendar: &'a AccountInfo<'info>,
    pub perp_asset_map: &'a AccountInfo<'info>,
    pub global_config: &'a AccountInfo<'info>,
    pub phoenix_program: &'a AccountInfo<'info>,
    pub hedge_trader: &'a AccountInfo<'info>,
    pub hawkeye_program: &'a AccountInfo<'info>,
    /// One `(asset, mint)` pair per non-empty position in slot order, then
    /// Phoenix's GTI list and ATB list (read for Hawkeye; read-only is enough).
    pub remaining: &'a [AccountInfo<'info>],
}

/// Non-empty positions of a margin account.
pub fn position_count(margin: &MarginAccount) -> usize {
    margin
        .positions
        .iter()
        .filter(|p| p.mint != Pubkey::default())
        .count()
}

/// Phoenix's margin view of the hedge account, by CPI to Hawkeye `ViewMargin`.
pub fn hedge_view<'info>(
    accounts: &HealthAccountInfos<'_, 'info>,
    index: &TraderIndexAccounts<'_, 'info>,
) -> Result<ViewMargin> {
    view_margin_of(accounts, accounts.hedge_trader, index)
}

/// Phoenix's margin view of `trader` (the hedge account, or the trading
/// account for `sweep`), by CPI to Hawkeye `ViewMargin`.
pub fn view_margin_of<'info>(
    accounts: &HealthAccountInfos<'_, 'info>,
    trader: &AccountInfo<'info>,
    index: &TraderIndexAccounts<'_, 'info>,
) -> Result<ViewMargin> {
    let instruction =
        phoenix_cpi::hawkeye::view_margin(accounts.perp_asset_map.key, trader.key, index.index());
    let mut infos = Vec::with_capacity(5usize.saturating_add(index.len()));
    infos.push(accounts.phoenix_program.clone());
    infos.push(accounts.global_config.clone());
    index.extend_infos(&mut infos);
    infos.push(accounts.perp_asset_map.clone());
    infos.push(trader.clone());
    infos.push(accounts.hawkeye_program.clone());
    invoke(&instruction, &infos)?;
    let (program, data) = get_return_data().ok_or(VigilError::HedgeEquityUnavailable)?;
    require_keys_eq!(
        program,
        HAWKEYE_PROGRAM_ID,
        VigilError::HedgeEquityUnavailable
    );
    decode_view_margin(&data).map_err(|_| error!(VigilError::HedgeEquityUnavailable))
}

/// `C_init`, `C_maint`, `E` of `margin`, with `debt` as `D`, now (or under
/// `what_if`), and the exit clock's state it used (`None`: the calendar
/// does not cover now). When `out` is given, one [`VIEW_HEALTH_POSITION_LEN`]-byte
/// record per position is appended to it (the `view_health` layout).
///
/// Checks: the margin layout; the calendar is this pool's; the perp asset
/// map is the pool's and Phoenix's; each `(asset, mint)` pair is the
/// position's, in slot order, and no pair is left over; when linked, the
/// hedge account is the one `link_phoenix` recorded and is Phoenix's, and
/// the GTI and ATB lists pass `phoenix::locate_trader_index`. With `focus`,
/// the position of `focus.mint` and the owner of its perp are captured.
#[allow(clippy::too_many_arguments)]
pub fn evaluate(
    pool: &Pool,
    pool_key: &Pubkey,
    margin: &MarginAccount,
    accounts: &HealthAccountInfos,
    debt: u64,
    what_if: Option<WhatIf>,
    mut out: Option<&mut Vec<u8>>,
    mut focus: Option<&mut Focus>,
) -> Result<(Health, Option<SessionState>)> {
    require!(
        margin.layout_version == MARGIN_LAYOUT_VERSION,
        VigilError::MarginLayoutOutdated
    );
    require_keys_eq!(
        *accounts.calendar.owner,
        crate::ID,
        VigilError::PoolAccountMismatch
    );
    let calendar = {
        let data = accounts.calendar.try_borrow_data()?;
        Calendar::try_deserialize(&mut &data[..])?
    };
    require_keys_eq!(calendar.pool, *pool_key, VigilError::PoolAccountMismatch);
    require!(
        *accounts.perp_asset_map.key == pool.perp_asset_map
            && *accounts.perp_asset_map.owner == PHOENIX_PROGRAM_ID,
        VigilError::PerpAssetMapInvalid
    );

    let count = position_count(margin);
    let pairs = accounts
        .remaining
        .get(..2 * count)
        .ok_or(VigilError::ValuationAccountsMismatch)?;

    // E first, before any account data is borrowed for the loop below.
    let view = if margin.linked {
        require_keys_eq!(
            *accounts.hedge_trader.key,
            margin.hedge_trader,
            VigilError::MarginAccountMismatch
        );
        read_trader(accounts.hedge_trader)?;
        let index = TraderIndexAccounts::from_remaining(&accounts.remaining[2 * count..], false)?;
        hedge_view(accounts, &index)?
    } else {
        ViewMargin::default()
    };
    let mut health = Health::new(view.effective_collateral, debt, pool.borrowing_paused);
    health.withdrawable = view.withdrawable_collateral;
    if !margin.linked {
        health.flags |= flag::NOT_LINKED;
    }

    let clock = Clock::get()?;
    let inputs = clock_inputs(&calendar, clock.slot, clock.unix_timestamp, what_if);
    let map = accounts.perp_asset_map.try_borrow_data()?;
    let hedge_data = if margin.linked {
        Some(accounts.hedge_trader.try_borrow_data()?)
    } else {
        None
    };
    let mut hedged_perps = [u32::MAX; MAX_COLLATERAL_POSITIONS];
    let positions = margin
        .positions
        .iter()
        .zip(margin.hedge_floor_bps)
        .filter(|(p, _)| p.mint != Pubkey::default());
    // `as_chunks` would need a newer toolchain than the SBF one.
    #[allow(clippy::chunks_exact_to_as_chunks)]
    for (i, ((position, floor_bps), pair)) in positions.zip(pairs.chunks_exact(2)).enumerate() {
        let (asset_info, mint_info) = (&pair[0], &pair[1]);
        require_keys_eq!(*asset_info.owner, crate::ID, VigilError::AssetNotListed);
        let asset = {
            let data = asset_info.try_borrow_data()?;
            Asset::try_deserialize(&mut &data[..])
                .map_err(|_| error!(VigilError::AssetNotListed))?
        };
        require!(
            asset.pool == *pool_key && asset.mint == position.mint,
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
            PerpAssetMapError::TooShort | PerpAssetMapError::WrongDiscriminant => {
                error!(VigilError::PerpAssetMapInvalid)
            }
            _ => error!(VigilError::PerpEntryInvalid),
        })?;
        let assessed = {
            let mint_data = mint_info.try_borrow_data()?;
            assess_position(
                &asset,
                &mint_data,
                asset.token_program == TOKEN_2022_ID,
                &entry,
                &inputs,
                position.amount,
            )
            .map_err(|code| error!(code))?
        };
        // The short on this perp, given once (to the first position on it).
        let short_lots = match &hedge_data {
            Some(data) if !hedged_perps.contains(&entry.asset_id) => {
                hedged_perps[i] = entry.asset_id;
                let lots = trader_base_lots(data, entry.asset_id)
                    .map_err(|_| error!(VigilError::TraderDataInvalid))?;
                if lots < 0 {
                    lots.unsigned_abs()
                } else {
                    0
                }
            }
            _ => 0,
        };
        let hedged = apply_hedge(&assessed, &asset, short_lots, entry.tick_size, floor_bps)
            .map_err(|code| error!(code))?;
        health.add(&hedged).map_err(|code| error!(code))?;
        health.credit_maint_hedged = health
            .credit_maint_hedged
            .checked_add(fully_hedged_credit(
                &asset.weights,
                assessed.rows,
                assessed.value,
            ))
            .ok_or(VigilError::MathOverflow)?;
        if let Some(f) = focus.as_deref_mut() {
            if asset.perp.perp_asset_index == f.perp_index && f.perp_owner.is_none() {
                f.perp_owner = Some(position.mint);
            }
            if position.mint == f.mint {
                f.position = Some(FocusPosition {
                    assessed,
                    hedged,
                    short_lots,
                    entry,
                });
            } else if short_lots > 0 {
                let need = required_margin(
                    short_lots,
                    assessed.maint_ticks.saturating_mul(entry.tick_size),
                    margin_for_rows(&asset.hedge, assessed.rows).initial,
                );
                f.other_margin = f
                    .other_margin
                    .checked_add(need)
                    .ok_or(VigilError::MathOverflow)?;
            }
        }
        if let Some(buffer) = out.as_deref_mut() {
            let v = &hedged.value;
            buffer.extend_from_slice(position.mint.as_ref());
            for field in [
                position.amount,
                v.multiplier,
                v.price_init,
                v.price_maint,
                v.value_init,
                v.value,
                hedged.credit_borrow,
                v.credit_maint,
                hedged.hedged_init,
                hedged.hedged_maint,
            ] {
                buffer.extend_from_slice(&field.to_le_bytes());
            }
            buffer.extend_from_slice(&v.flags.to_le_bytes());
            buffer.extend_from_slice(&[u8::from(hedged.relief_capped), 0, 0, 0, 0, 0]);
        }
    }
    // Every position had its pair (the zip stops at the shorter side).
    require!(
        pairs.len() == 2 * count,
        VigilError::ValuationAccountsMismatch
    );
    if what_if.is_some() {
        health.flags |= flag::SESSION_OVERRIDE;
    }
    Ok((health, inputs.exit.ok()))
}

#[cfg(test)]
mod tests;
