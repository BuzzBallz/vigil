//! Valuation (P05, and the two clocks and `CORPORATE_ACTION` of P06): from an
//! escrowed position to a value and a credit value.
//!
//! Pure functions, no account access, no floating point. Inputs: the `Asset`,
//! the mint's raw bytes, the decoded `PerpAssetMap` entry of the linked perp
//! (`phoenix_cpi::decode_perp_entry`), the clock (slot, unix time, and the exit
//! clock's answer), the raw amount and the hedged notional.
//!
//! ## Units and rounding
//!
//! Prices are micro-USD per share (`u64`), values and credits micro-USD,
//! weights bps, multipliers `floor(m * 10^12)`. Every division rounds down
//! (toward zero), and every intermediate quantity that feeds a value is
//! itself rounded down, so **no rounding ever raises a value or a credit**.
//! Comparisons that decide a guard round toward the conservative side
//! (stated at each one).
//!
//! ## Price (spec 4.6)
//!
//! - External regime (`asset_flags` bit 2 clear): the index is the median of
//!   the oracle spot writes at most [`ORACLE_STALE_SLOTS`] old; with an even
//!   number of them the lower middle one. `P_init = min(mark, index)`,
//!   `P_maint = index`. Fewer than [`MIN_FRESH_ORACLES`] fresh writes, or a
//!   zero mark: **stale**.
//! - Internal regime (bit 2 set): `P_init = P_maint = min(mark, last known
//!   index)`. Stale when the last known index is 0 or its expiry has passed
//!   (`now >= expiry`: one second earlier than Phoenix's own `now > expiry`).
//! - **Stale value** (decision; the spec is silent): `P_init = P_maint =` the
//!   lowest non-zero price recorded in the entry: the mark, the five spot
//!   writes whatever their age, and the last known index; 0 when there is
//!   none. Never above any recent observation; borrowing is frozen.
//! - Deviation: `|mark - index| * 10_000 > limit_bps * index` with the fresh
//!   index, in either regime when that index exists: borrowing frozen.
//! - Band saturated: internal regime and `|mark - lki| + margin >= radius`,
//!   `radius` = the smaller of the stored radius in ticks (when non-zero) and
//!   `floor(lki * band_bps / 10_000)`, `margin = ceil(lki * margin_bps /
//!   10_000)`; also set when the last known index or the mark is 0. A flag
//!   only (the next slice withholds hedge relief on it).
//! - Reopen (`asset_flags` bit 1, seconds after an internal period): borrowing
//!   frozen (decision; research wave 2 §9).
//!
//! ## Two clocks (spec 4.5, 4.8)
//!
//! The calendar's internal-pricing hours are exactly the `WEEKEND` session.
//! The clocks agree when `internal == (session == WEEKEND)` and, while
//! internal, the last known index has not expired. On agreement the exit
//! clock's rows apply. On disagreement every session row (`OPEN`,
//! `EXTENDED`, `NIGHT`, `WEEKEND`) joins the candidate set, so the lowest of
//! them applies, and borrowing is frozen. When the calendar does not cover
//! the instant, the same full set applies with its own freeze reason.
//!
//! ## Corporate actions (spec 4.5, decision of 2 Dec)
//!
//! See [`assess_multiplier`].

use phoenix_cpi::PerpPriceEntry;

use crate::constants::{
    BPS, CORPORATE_ACTION_SECONDS, MIN_FRESH_ORACLES, MULTIPLIER_SCALE, ORACLE_STALE_SLOTS,
};
use crate::error::VigilError;
use crate::registry::{
    credit_for_rows, exit_clock_rows, hedged_weight_for_rows, Level, Row, RowSet,
};
use crate::sessions::{Session, SessionError, SessionState};
use crate::state::{Asset, ValuationKind, WeightTable};
use crate::token_ext::{effective_multiplier, f64_bits_to_fixed_floor, parse_mint, ScaledUiAmount};

/// Bits of a position's (and the view header's) `flags`.
pub mod flag {
    /// The price is stale (see the module doc); valued at the stale value.
    pub const STALE: u16 = 1 << 0;
    /// Mark-to-index deviation above the asset's limit.
    pub const DEVIATION: u16 = 1 << 1;
    /// The calendar and Phoenix's regime disagree, or the last known index expired.
    pub const TWO_CLOCK_DISAGREEMENT: u16 = 1 << 2;
    /// Internal regime and the mark at (or within the margin of) a band edge.
    pub const BAND_SATURATED: u16 = 1 << 3;
    /// One of the asset's event windows contains now (the `EVENT` row applies).
    pub const EVENT_ACTIVE: u16 = 1 << 4;
    /// A detected multiplier change window, or the admin window, contains now.
    pub const CORPORATE_ACTION: u16 = 1 << 5;
    /// Phoenix prices the perp internally (`asset_flags` bit 2).
    pub const INTERNAL_REGIME: u16 = 1 << 6;
    /// Phoenix's reopen state (`asset_flags` bit 1).
    pub const REOPEN: u16 = 1 << 7;
    /// The calendar does not cover now: no session.
    pub const CLOCK_UNAVAILABLE: u16 = 1 << 8;
    /// Within 15 minutes of a session boundary (the next session's row applies too).
    pub const PRE: u16 = 1 << 9;
    /// The asset's status freezes borrowing (`borrowing_frozen` or `delisted`).
    pub const ASSET_FROZEN: u16 = 1 << 10;
    /// View header only: the pool's `borrowing_paused` switch is on.
    pub const POOL_PAUSED: u16 = 1 << 11;
    /// Health only: the band is saturated and this position has a short in
    /// the hedge account, so the initial check gives it no hedge relief.
    pub const HEDGE_WITHHELD: u16 = 1 << 12;
    /// Health header only: no Phoenix accounts linked yet (`E` = 0, `H` = 0).
    pub const NOT_LINKED: u16 = 1 << 13;
    /// Health header only: the answer is a what-if (`view_health` session override).
    pub const SESSION_OVERRIDE: u16 = 1 << 14;
    /// New borrowing against this asset is frozen; the reasons are the other bits.
    pub const BORROWING_FROZEN: u16 = 1 << 15;

    /// The reasons that freeze borrowing.
    pub const FREEZING: u16 = STALE
        | DEVIATION
        | TWO_CLOCK_DISAGREEMENT
        | CORPORATE_ACTION
        | REOPEN
        | CLOCK_UNAVAILABLE
        | ASSET_FROZEN
        | POOL_PAUSED;
}

/// Per-asset guard parameters (from the `Asset`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PriceGuards {
    pub deviation_limit_bps: u16,
    pub band_margin_bps: u16,
}

/// The price rules' answer, in ticks of the perp.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PriceState {
    pub init_ticks: u64,
    pub maint_ticks: u64,
    /// Median of the fresh oracle writes; 0 when fewer than three are fresh.
    pub index_ticks: u64,
    /// Fresh oracle writes counted.
    pub fresh_oracles: u8,
    /// Internal regime and the last known index absent or expired.
    pub last_index_expired: bool,
    /// `STALE`, `DEVIATION`, `BAND_SATURATED`, `INTERNAL_REGIME`, `REOPEN`.
    pub flags: u16,
}

fn mul_div_floor(a: u64, b: u64, d: u64) -> u64 {
    // a, b < 2^64: the product fits in u128; the quotient is at most a when b <= d.
    u64::try_from(u128::from(a) * u128::from(b) / u128::from(d.max(1))).unwrap_or(u64::MAX)
}

fn mul_div_ceil(a: u64, b: u64, d: u64) -> u64 {
    let d = u128::from(d.max(1));
    let n = u128::from(a) * u128::from(b);
    u64::try_from(n.div_ceil(d)).unwrap_or(u64::MAX)
}

/// The price rules of spec 4.6 on one entry at (`slot`, `now`).
pub fn price_state(
    entry: &PerpPriceEntry,
    slot: u64,
    now: i64,
    guards: &PriceGuards,
) -> PriceState {
    let mut out = PriceState::default();
    let mark = entry.mark.ticks;
    let lki = entry.last_known_index_ticks;

    // Fresh writes: non-zero, not after the current slot, at most 50 slots old.
    let mut fresh = [0u64; 5];
    let mut n = 0usize;
    let mut lowest_recorded = mark;
    for price in entry.spot.iter() {
        if price.ticks == 0 {
            continue;
        }
        if lowest_recorded == 0 || price.ticks < lowest_recorded {
            lowest_recorded = price.ticks;
        }
        if price.slot <= slot && slot - price.slot <= ORACLE_STALE_SLOTS {
            fresh[n] = price.ticks;
            n += 1;
        }
    }
    if lki != 0 && (lowest_recorded == 0 || lki < lowest_recorded) {
        lowest_recorded = lki;
    }
    let fresh = &mut fresh[..n];
    fresh.sort_unstable();
    out.fresh_oracles = n as u8;
    if n >= MIN_FRESH_ORACLES {
        // Lower middle for an even count: never the higher of two candidates.
        out.index_ticks = fresh[(n - 1) / 2];
    }

    if entry.is_reopen() {
        out.flags |= flag::REOPEN;
    }

    let stale = if entry.is_internal() {
        out.flags |= flag::INTERNAL_REGIME;
        out.last_index_expired =
            lki == 0 || now < 0 || (now as u64) >= entry.last_index_expiry_timestamp;
        if !out.last_index_expired && mark != 0 {
            out.init_ticks = mark.min(lki);
            out.maint_ticks = out.init_ticks;
        }
        // Band: smaller of the stored radius and the bps-derived one (an earlier saturation).
        let from_bps = mul_div_floor(lki, entry.after_hours_radius_bps, u64::from(BPS));
        let radius = match (entry.after_hours_radius_ticks, from_bps) {
            (0, r) => r,
            (r, 0) => r,
            (a, b) => a.min(b),
        };
        let margin = mul_div_ceil(lki, u64::from(guards.band_margin_bps), u64::from(BPS));
        let distance = mark.abs_diff(lki);
        if lki == 0 || mark == 0 || distance.saturating_add(margin) >= radius {
            out.flags |= flag::BAND_SATURATED;
        }
        out.last_index_expired || mark == 0
    } else {
        if out.index_ticks != 0 && mark != 0 {
            out.init_ticks = mark.min(out.index_ticks);
            out.maint_ticks = out.index_ticks;
        }
        out.index_ticks == 0 || mark == 0
    };
    if stale {
        out.flags |= flag::STALE;
        out.init_ticks = lowest_recorded;
        out.maint_ticks = lowest_recorded;
    }

    // Deviation against the fresh index, whichever the regime. Strictly above the limit.
    if out.index_ticks != 0 && mark != 0 {
        let lhs = u128::from(mark.abs_diff(out.index_ticks)) * u128::from(BPS);
        let rhs = u128::from(guards.deviation_limit_bps) * u128::from(out.index_ticks);
        if lhs > rhs {
            out.flags |= flag::DEVIATION;
        }
    }
    out
}

/// The rows of the weight table that apply, from both clocks, and the
/// `TWO_CLOCK_DISAGREEMENT`, `CLOCK_UNAVAILABLE`, `PRE`, `EVENT_ACTIVE` flags.
///
/// Adding Phoenix's clock only adds rows to the exit clock's set, so it can
/// only lower a weight or a credit (tested).
pub fn combine_clocks(
    exit: Result<SessionState, SessionError>,
    event_active: bool,
    internal: bool,
    last_index_expired: bool,
) -> (RowSet, u16) {
    let all_sessions = RowSet::single(Row::Open)
        .with(Row::Extended)
        .with(Row::Night)
        .with(Row::Weekend);
    let mut flags = 0u16;
    if event_active {
        flags |= flag::EVENT_ACTIVE;
    }
    let rows = match exit {
        Ok(state) => {
            if state.pre {
                flags |= flag::PRE;
            }
            let rows = exit_clock_rows(&state, event_active);
            let calendar_internal = state.session == Session::Weekend;
            if internal != calendar_internal || (internal && last_index_expired) {
                flags |= flag::TWO_CLOCK_DISAGREEMENT;
                rows.union(all_sessions)
            } else {
                rows
            }
        }
        Err(_) => {
            flags |= flag::CLOCK_UNAVAILABLE;
            if event_active {
                all_sessions.with(Row::Event)
            } else {
                all_sessions
            }
        }
    };
    (rows, flags)
}

/// What the program remembers of an asset's multiplier (the three `Asset` fields).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MultiplierRecord {
    /// `Asset::last_multiplier` (0: never recorded).
    pub last: u64,
    /// `Asset::corporate_action_until` (0: none).
    pub until: i64,
    /// `Asset::corporate_action_multiplier`.
    pub floor: u64,
}

impl Asset {
    pub fn multiplier_record(&self) -> MultiplierRecord {
        MultiplierRecord {
            last: self.last_multiplier,
            until: self.corporate_action_until,
            floor: self.corporate_action_multiplier,
        }
    }

    pub fn set_multiplier_record(&mut self, record: &MultiplierRecord) {
        self.last_multiplier = record.last;
        self.corporate_action_until = record.until;
        self.corporate_action_multiplier = record.floor;
    }
}

/// The multiplier rule's answer at one instant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MultiplierAssessment {
    /// The record after this observation (what `refresh_asset` writes).
    pub record: MultiplierRecord,
    /// The mint's effective multiplier now.
    pub effective: u64,
    /// The multiplier positions are valued at: `min(effective, record.floor)`
    /// while the window is active, else `effective`.
    pub for_value: u64,
    /// `now < record.until`.
    pub active: bool,
}

/// `|new - old|` strictly above `threshold_bps` of `old`.
fn is_large_change(old: u64, new: u64, threshold_bps: u16) -> bool {
    u128::from(old.abs_diff(new)) * u128::from(BPS) > u128::from(threshold_bps) * u128::from(old)
}

/// Open (or widen) the window: an active window keeps the lower floor and
/// the later end; an expired one is replaced.
fn open_window(record: &mut MultiplierRecord, until: i64, floor: u64, now: i64) {
    if now < record.until {
        record.floor = record.floor.min(floor);
        record.until = record.until.max(until);
    } else {
        record.floor = floor;
        record.until = until;
    }
}

/// The `CORPORATE_ACTION` rule of spec 4.5 (decision of 2 Dec).
///
/// 1. First observation (`record.last == 0`): the effective multiplier
///    becomes the baseline, no window.
/// 2. **Observed change** against `record.last`, strictly above
///    `threshold_bps`: a window opens until 24 hours after the change took
///    effect, with floor `min(old, new)`. It took effect at the mint's
///    `new_multiplier_effective_timestamp` when that is non-zero and within
///    the last 24 hours and the new multiplier is the one now in force;
///    otherwise (a rewrite in place, a zero timestamp, an old timestamp)
///    "now", the first time the program sees it. `record.last` becomes the
///    new value. A change at or below the threshold only updates
///    `record.last`.
/// 3. **Pending change**: a `new_multiplier` with an effective time in the
///    future, strictly above the threshold from the multiplier in force:
///    the window opens now and runs to 24 hours after that time, with floor
///    `min(current, pending)`.
///
/// The value multiplier is `min(effective, floor)` while `now < until`.
/// `refresh_asset` writes the returned record; every valuation applies the
/// same function in memory to the stored record, so the rule holds without
/// the refresh having run. Without a refresh, a change seen with no usable
/// timestamp keeps its window open (it restarts at every valuation) until a
/// refresh records it: conservative, and a keeper is expected to refresh.
pub fn assess_multiplier(
    stored: MultiplierRecord,
    scaled: Option<&ScaledUiAmount>,
    now: i64,
    threshold_bps: u16,
) -> Result<MultiplierAssessment, VigilError> {
    let effective = effective_multiplier(scaled, now).ok_or(VigilError::InvalidMultiplier)?;
    let mut record = stored;
    if record.last == 0 {
        record.last = effective;
    } else if is_large_change(record.last, effective, threshold_bps) {
        let scheduled_at = scaled.and_then(|s| {
            let ts = s.new_multiplier_effective_timestamp;
            let in_force = f64_bits_to_fixed_floor(s.new_multiplier_bits, MULTIPLIER_SCALE);
            (ts != 0
                && ts <= now
                && now < ts.saturating_add(CORPORATE_ACTION_SECONDS)
                && in_force == Some(effective))
            .then_some(ts)
        });
        let effect = scheduled_at.unwrap_or(now);
        let floor = record.last.min(effective);
        open_window(
            &mut record,
            effect.saturating_add(CORPORATE_ACTION_SECONDS),
            floor,
            now,
        );
        record.last = effective;
    } else {
        record.last = effective;
    }
    if let Some(s) = scaled {
        let ts = s.new_multiplier_effective_timestamp;
        if ts > now {
            let pending = f64_bits_to_fixed_floor(s.new_multiplier_bits, MULTIPLIER_SCALE)
                .ok_or(VigilError::InvalidMultiplier)?;
            if is_large_change(effective, pending, threshold_bps) {
                open_window(
                    &mut record,
                    ts.saturating_add(CORPORATE_ACTION_SECONDS),
                    effective.min(pending),
                    now,
                );
            }
        }
    }
    let active = now < record.until;
    let for_value = if active {
        effective.min(record.floor)
    } else {
        effective
    };
    Ok(MultiplierAssessment {
        record,
        effective,
        for_value,
        active,
    })
}

/// `floor(amount * multiplier * price / (10^12 * 10^decimals))` in micro-USD:
/// the value of `amount` raw tokens at `price` micro-USD per share.
///
/// Exact floor when `amount * multiplier * price` fits in a u128 (any
/// realistic position: 10^6 shares of an 8-decimal token at $10,000); else
/// the multiplier is applied first and floored, then the price (both steps
/// round down, so the result is still never above the exact value).
pub fn token_value(
    amount: u64,
    multiplier: u64,
    price: u64,
    decimals: u8,
) -> Result<u64, VigilError> {
    let scaled = u128::from(amount) * u128::from(multiplier);
    let unit = 10u128
        .checked_pow(u32::from(decimals))
        .ok_or(VigilError::MathOverflow)?;
    let value = match scaled.checked_mul(u128::from(price)) {
        Some(n) => n / (u128::from(MULTIPLIER_SCALE) * unit),
        None => {
            (scaled / u128::from(MULTIPLIER_SCALE))
                .checked_mul(u128::from(price))
                .ok_or(VigilError::MathOverflow)?
                / unit
        }
    };
    u64::try_from(value).map_err(|_| VigilError::MathOverflow)
}

/// Everything about now that valuation needs.
#[derive(Clone, Copy, Debug)]
pub struct ClockInputs {
    pub slot: u64,
    pub now: i64,
    /// The exit clock at `now` (`sessions::session_state`), or the forced
    /// state of a what-if (see [`WhatIf`]).
    pub exit: Result<SessionState, SessionError>,
    /// `Some` only in `view_health`'s session override; never set by an
    /// instruction that changes state.
    pub what_if: Option<WhatIf>,
}

/// A what-if of `view_health`: "what would the credit be in this session,
/// at today's prices". The caller puts the forced session in
/// [`ClockInputs::exit`] (no `PRE`, the same next session). Phoenix's
/// regime at that hypothetical instant is not observable now, so the two
/// clocks are taken to agree (internal pricing iff `WEEKEND`); everything
/// else (prices, staleness, deviation, band, corporate actions, the asset's
/// switches) is read as it is now. `event` adds the `EVENT` row to every
/// asset (an earnings night).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WhatIf {
    pub session: Session,
    pub event: bool,
}

impl ClockInputs {
    /// The exit clock at `now`, as every state-changing instruction uses it.
    pub fn real(slot: u64, now: i64, exit: Result<SessionState, SessionError>) -> Self {
        Self {
            slot,
            now,
            exit,
            what_if: None,
        }
    }
}

/// One position's valuation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PositionValue {
    /// Multiplier the value uses, `floor(m * 10^12)`.
    pub multiplier: u64,
    /// `P_init` and `P_maint`, micro-USD per share.
    pub price_init: u64,
    pub price_maint: u64,
    /// Value at `P_init` and at `P_maint`, micro-USD.
    pub value_init: u64,
    pub value: u64,
    pub credit_init: u64,
    pub credit_maint: u64,
    pub flags: u16,
    /// The multiplier record after this observation (unchanged on chain by a view).
    pub record: MultiplierRecord,
}

/// The entry must be the asset's perp. The entry is located by
/// `perp.perp_asset_index` (which the valuation's index must equal); its
/// identity is proven by its market account (the perp's orderbook, a 32-byte
/// key Phoenix fixed at market creation), which must equal `perp.orderbook`.
/// Phoenix's `asset_id` is not used: it equals the entry index on every
/// equity perp but carries high bits on some entries (GOLD: `0x1_0014` at
/// entry 20, mainnet 2026-12-02).
pub fn check_perp_link(asset: &Asset, entry: &PerpPriceEntry) -> Result<(), VigilError> {
    let ValuationKind::PhoenixIndex { perp_asset_index } = asset.valuation else {
        return Err(VigilError::ValuationNotSupported);
    };
    if perp_asset_index != asset.perp.perp_asset_index
        || entry.index != perp_asset_index
        || entry.market_account != asset.perp.orderbook
    {
        return Err(VigilError::PerpLinkMismatch);
    }
    Ok(())
}

/// Credit of `value` with `hedged` micro-USD of it hedged: `w_hedged` on
/// `min(value, hedged)`, the brackets on the rest. Floors only.
pub fn credit_of(table: &WeightTable, rows: RowSet, value: u64, hedged: u64, level: Level) -> u64 {
    let covered = value.min(hedged);
    let w = hedged_weight_for_rows(table, rows, level).min(BPS);
    let hedged_credit = mul_div_floor(covered, u64::from(w), u64::from(BPS));
    let rest = credit_for_rows(table, rows, value - covered, level);
    // Each part is at most its slice, so the sum is at most `value`.
    hedged_credit.saturating_add(rest)
}

/// A position valued before its hedge is applied: prices, values, the rows
/// that apply and the flags ([`assess_position`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Assessed {
    /// Multiplier the value uses, `floor(m * 10^12)`.
    pub multiplier: u64,
    /// `P_init` and `P_maint` in ticks of the perp.
    pub init_ticks: u64,
    pub maint_ticks: u64,
    /// The same, micro-USD per share.
    pub price_init: u64,
    pub price_maint: u64,
    /// Value at `P_init` and at `P_maint`, micro-USD.
    pub value_init: u64,
    pub value: u64,
    pub rows: RowSet,
    pub flags: u16,
    pub record: MultiplierRecord,
}

impl Assessed {
    /// Spec 4.3 with `hedged_init` and `hedged_maint` micro-USD of hedge
    /// (the hedged notional at `P_init` and at `P_maint`).
    pub fn with_hedge(&self, asset: &Asset, hedged_init: u64, hedged_maint: u64) -> PositionValue {
        PositionValue {
            multiplier: self.multiplier,
            price_init: self.price_init,
            price_maint: self.price_maint,
            value_init: self.value_init,
            value: self.value,
            credit_init: credit_of(
                &asset.weights,
                self.rows,
                self.value_init,
                hedged_init,
                Level::Initial,
            ),
            credit_maint: credit_of(
                &asset.weights,
                self.rows,
                self.value,
                hedged_maint,
                Level::Maintenance,
            ),
            flags: self.flags,
            record: self.record,
        }
    }
}

/// Price, value, rows and flags of one position (spec 4.3 to 4.6):
/// `V = (q / 10^d) * m * P` at `P_init` and at `P_maint`.
///
/// Errors (the instruction fails): perp link mismatch, a mint that does not
/// parse or whose decimals differ from the asset's, an invalid multiplier,
/// a price or value that overflows. Every other condition is a flag.
pub fn assess_position(
    asset: &Asset,
    mint_data: &[u8],
    token_2022: bool,
    entry: &PerpPriceEntry,
    clock: &ClockInputs,
    amount: u64,
) -> Result<Assessed, VigilError> {
    check_perp_link(asset, entry)?;
    let mint = parse_mint(mint_data, token_2022).map_err(|_| VigilError::MintDataInvalid)?;
    if mint.decimals != asset.decimals {
        return Err(VigilError::MintDataInvalid);
    }
    let m = assess_multiplier(
        asset.multiplier_record(),
        mint.scaled_ui_amount.as_ref(),
        clock.now,
        asset.corporate_action_threshold_bps,
    )?;

    let guards = PriceGuards {
        deviation_limit_bps: asset.deviation_limit_bps,
        band_margin_bps: asset.band_margin_bps,
    };
    let prices = price_state(entry, clock.slot, clock.now, &guards);
    let price_init = entry
        .micro_usd_per_unit(prices.init_ticks)
        .ok_or(VigilError::MathOverflow)?;
    let price_maint = entry
        .micro_usd_per_unit(prices.maint_ticks)
        .ok_or(VigilError::MathOverflow)?;
    let value_init = token_value(amount, m.for_value, price_init, asset.decimals)?;
    let value = token_value(amount, m.for_value, price_maint, asset.decimals)?;

    let event_active = asset.event_active(clock.now);
    let (rows, clock_flags) = match clock.what_if {
        None => combine_clocks(
            clock.exit,
            event_active,
            entry.is_internal(),
            prices.last_index_expired,
        ),
        Some(what_if) => combine_clocks(
            clock.exit,
            event_active || what_if.event,
            what_if.session == Session::Weekend,
            false,
        ),
    };
    let mut flags = prices.flags | clock_flags;
    if m.active || asset.corporate_action_active(clock.now) {
        flags |= flag::CORPORATE_ACTION;
    }
    if asset.status.borrowing_frozen || asset.status.delisted {
        flags |= flag::ASSET_FROZEN;
    }
    if flags & flag::FREEZING != 0 {
        flags |= flag::BORROWING_FROZEN;
    }
    Ok(Assessed {
        multiplier: m.for_value,
        init_ticks: prices.init_ticks,
        maint_ticks: prices.maint_ticks,
        price_init,
        price_maint,
        value_init,
        value,
        rows,
        flags,
        record: m.record,
    })
}

/// Value one position (spec 4.3): `V = (q / 10^d) * m * P`,
/// `C = w_hedged * min(V, H) + brackets(max(V - H, 0))`, at `P_init` with
/// initial weights and at `P_maint` with maintenance weights, with the same
/// `hedged_usd` at both levels ([`assess_position`] then
/// [`Assessed::with_hedge`]; the health engine gives each level its own).
pub fn value_position(
    asset: &Asset,
    mint_data: &[u8],
    token_2022: bool,
    entry: &PerpPriceEntry,
    clock: &ClockInputs,
    amount: u64,
    hedged_usd: u64,
) -> Result<PositionValue, VigilError> {
    let assessed = assess_position(asset, mint_data, token_2022, entry, clock, amount)?;
    Ok(assessed.with_hedge(asset, hedged_usd, hedged_usd))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::MAX_EVENT_WINDOWS;
    use crate::state::{
        AssetClass, AssetStatus, PerpLink, TimeWindow, WeightPair, WeightRow, WeightTable,
    };
    use anchor_lang::prelude::Pubkey;
    use phoenix_cpi::{TicksAtSlot, ASSET_FLAG_AFTER_HOURS, ASSET_FLAG_REOPEN};

    const SLOT: u64 = 1_000;
    const NOW: i64 = 1_796_200_000;
    const ORDERBOOK: [u8; 32] = [7; 32];

    fn guards() -> PriceGuards {
        PriceGuards {
            deviation_limit_bps: 100,
            band_margin_bps: 50,
        }
    }

    /// NVDA-like entry: tick size 10, bld 3 (one tick = $0.01), all five oracles fresh.
    fn entry(mark: u64, spot: [u64; 5]) -> PerpPriceEntry {
        let mut prices = [TicksAtSlot::default(); 5];
        for (i, (p, t)) in prices.iter_mut().zip(spot).enumerate() {
            *p = TicksAtSlot {
                slot: SLOT - 2 * i as u64,
                ticks: t,
            };
        }
        PerpPriceEntry {
            index: 39,
            symbol: *b"NVDA\0\0\0\0\0\0\0\0\0\0\0\0",
            mark: TicksAtSlot {
                slot: SLOT,
                ticks: mark,
            },
            spot: prices,
            spot_stale_threshold: 50,
            market_account: Pubkey::new_from_array(ORDERBOOK),
            tick_size: 10,
            asset_id: 39,
            base_lot_decimals: 3,
            asset_flags: 1,
            after_hours_radius_ticks: 0,
            last_known_index_ticks: 0,
            last_index_expiry_timestamp: 0,
            after_hours_radius_bps: 500,
        }
    }

    fn internal(mut e: PerpPriceEntry, lki: u64, expiry: i64) -> PerpPriceEntry {
        e.asset_flags |= ASSET_FLAG_AFTER_HOURS;
        e.last_known_index_ticks = lki;
        e.last_index_expiry_timestamp = expiry as u64;
        e
    }

    #[test]
    fn external_regime_prices_and_staleness() {
        let p = price_state(
            &entry(15_300, [15_290, 15_295, 15_292, 15_291, 15_299]),
            SLOT,
            NOW,
            &guards(),
        );
        assert_eq!(
            (p.init_ticks, p.maint_ticks, p.index_ticks),
            (15_292, 15_292, 15_292)
        );
        assert_eq!(p.fresh_oracles, 5);
        assert_eq!(p.flags, 0);
        // Mark below the index: P_init is the mark.
        let p = price_state(&entry(15_280, [15_290; 5]), SLOT, NOW, &guards());
        assert_eq!((p.init_ticks, p.maint_ticks), (15_280, 15_290));

        // Two writes older than 50 slots: three fresh remain (positive control at the edge).
        let mut e = entry(15_300, [15_290, 15_295, 15_292, 15_100, 15_000]);
        e.spot[3].slot = SLOT - 50;
        e.spot[4].slot = SLOT - 51;
        let p = price_state(&e, SLOT, NOW, &guards());
        assert_eq!(
            (p.fresh_oracles, p.index_ticks, p.flags & flag::STALE),
            (4, 15_290, 0)
        );
        // An even count takes the lower middle: fresh 15_100, 15_290, 15_292, 15_295.
        // Three of five stale: stale, valued at the lowest recorded price.
        e.spot[2].slot = SLOT - 51;
        e.spot[3].slot = SLOT - 60;
        let p = price_state(&e, SLOT, NOW, &guards());
        assert_eq!(p.fresh_oracles, 2);
        assert_ne!(p.flags & flag::STALE, 0);
        assert_eq!(
            (p.init_ticks, p.maint_ticks, p.index_ticks),
            (15_000, 15_000, 0)
        );
        // A write from a future slot is not counted.
        let mut f = entry(15_300, [15_290; 5]);
        for s in f.spot.iter_mut().take(3) {
            s.slot = SLOT + 1;
        }
        assert_ne!(price_state(&f, SLOT, NOW, &guards()).flags & flag::STALE, 0);
        // Zero mark: stale; no price at all: valued at 0.
        assert_ne!(
            price_state(&entry(0, [15_290; 5]), SLOT, NOW, &guards()).flags & flag::STALE,
            0
        );
        let empty = price_state(&entry(0, [0; 5]), SLOT, NOW, &guards());
        assert_eq!((empty.init_ticks, empty.maint_ticks), (0, 0));
    }

    #[test]
    fn deviation_freezes_strictly_above_the_limit() {
        // Index 10_000 ticks; 100 bps = 100 ticks.
        let at = price_state(&entry(10_100, [10_000; 5]), SLOT, NOW, &guards());
        assert_eq!(at.flags & flag::DEVIATION, 0, "exactly at the limit");
        let above = price_state(&entry(10_101, [10_000; 5]), SLOT, NOW, &guards());
        assert_ne!(above.flags & flag::DEVIATION, 0);
        let below = price_state(&entry(9_899, [10_000; 5]), SLOT, NOW, &guards());
        assert_ne!(below.flags & flag::DEVIATION, 0);
        let tight = PriceGuards {
            deviation_limit_bps: 0,
            ..guards()
        };
        assert_ne!(
            price_state(&entry(10_001, [10_000; 5]), SLOT, NOW, &tight).flags & flag::DEVIATION,
            0
        );
    }

    #[test]
    fn internal_regime_band_and_expiry() {
        // lki 15_000, band 500 bps = 750 ticks, margin 50 bps = 75 ticks.
        let e = internal(entry(15_100, [15_100; 5]), 15_000, NOW + 3_600);
        let p = price_state(&e, SLOT, NOW, &guards());
        assert_eq!(
            (p.init_ticks, p.maint_ticks),
            (15_000, 15_000),
            "min(mark, lki)"
        );
        assert_ne!(p.flags & flag::INTERNAL_REGIME, 0);
        assert_eq!(p.flags & (flag::STALE | flag::BAND_SATURATED), 0);
        assert!(!p.last_index_expired);
        let mark_below = price_state(
            &internal(entry(14_900, [14_900; 5]), 15_000, NOW + 1),
            SLOT,
            NOW,
            &guards(),
        );
        assert_eq!(mark_below.init_ticks, 14_900);

        // Saturation: |mark - lki| + 75 >= 750 from 675 ticks on, either side.
        for (mark, saturated) in [
            (15_674, false),
            (15_675, true),
            (14_326, false),
            (14_325, true),
            (16_000, true),
        ] {
            let p = price_state(
                &internal(entry(mark, [mark; 5]), 15_000, NOW + 1),
                SLOT,
                NOW,
                &guards(),
            );
            assert_eq!(
                p.flags & flag::BAND_SATURATED != 0,
                saturated,
                "mark {mark}"
            );
        }
        // The stored radius, when smaller, wins.
        let mut narrow = internal(entry(15_400, [15_400; 5]), 15_000, NOW + 1);
        narrow.after_hours_radius_ticks = 450;
        assert_ne!(
            price_state(&narrow, SLOT, NOW, &guards()).flags & flag::BAND_SATURATED,
            0
        );
        narrow.after_hours_radius_ticks = 0;
        assert_eq!(
            price_state(&narrow, SLOT, NOW, &guards()).flags & flag::BAND_SATURATED,
            0
        );

        // Expiry passed (now >= expiry), or no last known index: stale at the lowest recorded price.
        let expired = price_state(
            &internal(entry(15_100, [15_200; 5]), 15_000, NOW),
            SLOT,
            NOW,
            &guards(),
        );
        assert!(expired.last_index_expired);
        assert_ne!(expired.flags & flag::STALE, 0);
        assert_eq!(expired.init_ticks, 15_000);
        let none = price_state(
            &internal(entry(15_100, [15_200; 5]), 0, NOW + 10),
            SLOT,
            NOW,
            &guards(),
        );
        assert!(none.last_index_expired);
        assert_ne!(none.flags & (flag::STALE | flag::BAND_SATURATED), 0);
        // Staleness inside the internal regime ignores the oracle ages.
        let mut old = internal(entry(15_100, [15_100; 5]), 15_000, NOW + 10);
        for s in old.spot.iter_mut() {
            s.slot = 0;
        }
        assert_eq!(
            price_state(&old, SLOT, NOW, &guards()).flags & flag::STALE,
            0
        );
        // Reopen flag.
        let mut reopen = entry(15_100, [15_100; 5]);
        reopen.asset_flags |= ASSET_FLAG_REOPEN;
        assert_ne!(
            price_state(&reopen, SLOT, NOW, &guards()).flags & flag::REOPEN,
            0
        );
    }

    fn state(session: Session, next: Session, pre: bool) -> SessionState {
        SessionState {
            ts: NOW,
            session,
            next_boundary: NOW + 100,
            next_session: next,
            pre,
        }
    }

    const SESSIONS: [Session; 4] = [
        Session::Open,
        Session::Extended,
        Session::Night,
        Session::Weekend,
    ];

    #[test]
    fn two_clocks_agree_or_take_every_session_row() {
        let (rows, flags) = combine_clocks(
            Ok(state(Session::Night, Session::Extended, false)),
            false,
            false,
            false,
        );
        assert_eq!(rows, RowSet::single(Row::Night));
        assert_eq!(flags, 0);
        let (rows, flags) = combine_clocks(
            Ok(state(Session::Weekend, Session::Night, false)),
            false,
            true,
            false,
        );
        assert_eq!(rows, RowSet::single(Row::Weekend));
        assert_eq!(flags, 0);
        // Calendar internal hours, flag clear; flag set outside them; expired index.
        for (session, internal, expired) in [
            (Session::Weekend, false, false),
            (Session::Open, true, false),
            (Session::Weekend, true, true),
        ] {
            let (rows, flags) =
                combine_clocks(Ok(state(session, session, false)), false, internal, expired);
            assert_ne!(flags & flag::TWO_CLOCK_DISAGREEMENT, 0);
            for s in SESSIONS {
                assert!(rows.contains(Row::of_session(s)));
            }
            assert!(!rows.contains(Row::Event));
        }
        // The expiry is irrelevant while external.
        let (_, flags) = combine_clocks(
            Ok(state(Session::Open, Session::Open, false)),
            false,
            false,
            true,
        );
        assert_eq!(flags, 0);
        let (rows, flags) =
            combine_clocks(Err(SessionError::CalendarNotCovered), true, false, false);
        assert_ne!(flags & flag::CLOCK_UNAVAILABLE, 0);
        assert!(
            rows.contains(Row::Event) && rows.contains(Row::Open) && rows.contains(Row::Weekend)
        );
        let (_, flags) = combine_clocks(
            Ok(state(Session::Open, Session::Extended, true)),
            true,
            false,
            false,
        );
        assert_eq!(flags, flag::PRE | flag::EVENT_ACTIVE);
    }

    fn rng(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    #[test]
    fn adding_phoenix_s_clock_never_raises_a_weight_or_a_credit() {
        let mut seed = 0xDEAD_BEEF_CAFE_F00Du64;
        for _ in 0..20_000 {
            // Any table, monotone across rows or not (validation does not order rows).
            let mut table = WeightTable {
                size_thresholds_usd: [1 + rng(&mut seed) % 1_000_000, 0],
                ..Default::default()
            };
            table.size_thresholds_usd[1] =
                table.size_thresholds_usd[0] + 1 + rng(&mut seed) % 1_000_000;
            for row in table.rows.iter_mut() {
                let mut w = (rng(&mut seed) % 10_001) as u16;
                for cell in row.tiers.iter_mut() {
                    *cell = WeightPair {
                        initial: w,
                        maintenance: w,
                    };
                    w = (rng(&mut seed) % (u64::from(w) + 1)) as u16;
                }
                let h = (rng(&mut seed) % 10_001) as u16;
                row.hedged = WeightPair {
                    initial: h,
                    maintenance: h,
                };
            }
            let session = SESSIONS[(rng(&mut seed) % 4) as usize];
            let next = SESSIONS[(rng(&mut seed) % 4) as usize];
            let s = state(session, next, rng(&mut seed).is_multiple_of(2));
            let event = rng(&mut seed).is_multiple_of(3);
            let internal = rng(&mut seed).is_multiple_of(2);
            let expired = rng(&mut seed).is_multiple_of(4);
            let exit_only = exit_clock_rows(&s, event);
            let (both, _) = combine_clocks(Ok(s), event, internal, expired);
            assert_eq!(
                both.union(exit_only),
                both,
                "a superset of the exit clock's rows"
            );
            let value = rng(&mut seed) % 5_000_000;
            for level in [Level::Initial, Level::Maintenance] {
                assert!(
                    credit_for_rows(&table, both, value, level)
                        <= credit_for_rows(&table, exit_only, value, level)
                );
                assert!(
                    hedged_weight_for_rows(&table, both, level)
                        <= hedged_weight_for_rows(&table, exit_only, level)
                );
            }
        }
    }

    const M1: u64 = MULTIPLIER_SCALE;

    fn scaled(m: f64, ts: i64, new: f64) -> ScaledUiAmount {
        ScaledUiAmount {
            multiplier_bits: m.to_bits(),
            new_multiplier_effective_timestamp: ts,
            new_multiplier_bits: new.to_bits(),
        }
    }

    fn record(last: u64) -> MultiplierRecord {
        MultiplierRecord {
            last,
            until: 0,
            floor: 0,
        }
    }

    const DAY: i64 = CORPORATE_ACTION_SECONDS;

    #[test]
    fn a_pending_split_opens_the_window_and_values_at_the_lower_multiplier() {
        let split = scaled(1.0, NOW + 3_600, 10.0);
        let before = assess_multiplier(record(M1), Some(&split), NOW, 100).unwrap();
        assert!(before.active);
        assert_eq!(
            before.record,
            MultiplierRecord {
                last: M1,
                until: NOW + 3_600 + DAY,
                floor: M1
            }
        );
        assert_eq!((before.effective, before.for_value), (M1, M1));
        // After it takes effect: the multiplier is 10, the value still uses 1, refreshed or not.
        for stored in [before.record, record(M1)] {
            let after = assess_multiplier(stored, Some(&split), NOW + 3_600, 100).unwrap();
            assert!(after.active);
            assert_eq!((after.effective, after.for_value), (10 * M1, M1));
            assert_eq!(after.record.until, NOW + 3_600 + DAY);
            assert_eq!(after.record.last, 10 * M1);
        }
        // 24 hours after it took effect: the new multiplier, window closed.
        let refreshed = assess_multiplier(before.record, Some(&split), NOW + 3_600, 100).unwrap();
        let later =
            assess_multiplier(refreshed.record, Some(&split), NOW + 3_600 + DAY, 100).unwrap();
        assert!(!later.active);
        assert_eq!(later.for_value, 10 * M1);
        // A reverse split: the lower (new) multiplier applies from the moment it is seen pending.
        let reverse = scaled(1.0, NOW + 60, 0.1);
        let r = assess_multiplier(record(M1), Some(&reverse), NOW, 100).unwrap();
        assert_eq!(r.for_value, M1 / 10);
    }

    #[test]
    fn an_in_place_rewrite_with_a_zero_timestamp_opens_the_window_when_first_seen() {
        let rewritten = scaled(2.0, 0, 2.0);
        let seen = assess_multiplier(record(M1), Some(&rewritten), NOW, 100).unwrap();
        assert!(seen.active);
        assert_eq!(
            seen.record,
            MultiplierRecord {
                last: 2 * M1,
                until: NOW + DAY,
                floor: M1
            }
        );
        assert_eq!(seen.for_value, M1);
        let still = assess_multiplier(seen.record, Some(&rewritten), NOW + DAY - 1, 100).unwrap();
        assert_eq!((still.active, still.for_value), (true, M1));
        let done = assess_multiplier(seen.record, Some(&rewritten), NOW + DAY, 100).unwrap();
        assert_eq!((done.active, done.for_value), (false, 2 * M1));
        // An old timestamp (a rewrite keeping last month's) is not trusted as the effect time.
        let old_ts = scaled(1.0, NOW - 40 * DAY, 2.0);
        let o = assess_multiplier(record(M1), Some(&old_ts), NOW, 100).unwrap();
        assert_eq!(o.record.until, NOW + DAY);
        // A recent scheduled activation is dated by its timestamp.
        let recent = scaled(1.0, NOW - 600, 2.0);
        let r = assess_multiplier(record(M1), Some(&recent), NOW, 100).unwrap();
        assert_eq!(r.record.until, NOW - 600 + DAY);
    }

    #[test]
    fn a_small_change_only_updates_the_stored_value() {
        // NVDAx-like dividend reinvestment: +0.11%.
        let small = scaled(1.0017, NOW - 600, 1.0028);
        let s = assess_multiplier(record(1_001_700_000_000), Some(&small), NOW, 100).unwrap();
        assert!(!s.active);
        assert_eq!(s.record.until, 0);
        assert_eq!(s.record.last, s.effective);
        assert_eq!(s.for_value, s.effective);
        // At exactly the threshold (1%): not above it.
        let edge = scaled(1.0, 0, 1.01);
        let e = assess_multiplier(record(M1), Some(&edge), NOW, 100).unwrap();
        assert!(!e.active, "1% is not strictly above 1%");
        let tighter = assess_multiplier(record(M1), Some(&edge), NOW, 99).unwrap();
        assert!(tighter.active);
        // First observation: baseline only. No extension: multiplier 1.
        let first = assess_multiplier(
            MultiplierRecord::default(),
            Some(&scaled(3.0, 0, 3.0)),
            NOW,
            100,
        )
        .unwrap();
        assert_eq!((first.record.last, first.active), (3 * M1, false));
        let legacy = assess_multiplier(record(M1), None, NOW, 100).unwrap();
        assert_eq!((legacy.for_value, legacy.active), (M1, false));
        // An invalid multiplier is an error.
        assert_eq!(
            assess_multiplier(record(M1), Some(&scaled(-1.0, 0, -1.0)), NOW, 100),
            Err(VigilError::InvalidMultiplier)
        );
    }

    #[test]
    fn token_values_round_down_and_never_overflow_silently() {
        // 2.5 NVDAx (8 decimals) at multiplier 1.0028 and $152.92: 383.370... -> floor.
        let m = 1_002_820_094_544u64;
        let v = token_value(250_000_000, m, 152_920_000, 8).unwrap();
        let exact = 250_000_000u128 * u128::from(m) * 152_920_000 / (u128::from(M1) * 100_000_000);
        assert_eq!(u128::from(v), exact);
        assert_eq!(v, 383_378_122);
        // The fallback path (product above u128) still floors and stays below the exact value.
        let big = token_value(u64::MAX, 2 * M1, 1_000_000_000_000, 0);
        assert_eq!(big, Err(VigilError::MathOverflow));
        let fallback = token_value(u64::MAX / 1_000, 1_000 * M1, 1 << 40, 18).unwrap();
        let exact = (u128::from(u64::MAX / 1_000) * 1_000 * (1u128 << 40)) / 10u128.pow(18);
        assert!(u128::from(fallback) <= exact && exact - u128::from(fallback) < 1 << 40);
        assert_eq!(token_value(1, M1, 1, 255), Err(VigilError::MathOverflow));
        assert_eq!(token_value(0, M1, 152_920_000, 8), Ok(0));
    }

    fn table() -> WeightTable {
        let mut rows = [WeightRow::default(); 5];
        for (r, row) in rows.iter_mut().enumerate() {
            for (t, cell) in row.tiers.iter_mut().enumerate() {
                let initial = 8000 - 1000 * r as u16 - 500 * t as u16;
                *cell = WeightPair {
                    initial,
                    maintenance: initial + 500,
                };
            }
            row.hedged = WeightPair {
                initial: 9500,
                maintenance: 9800,
            };
        }
        WeightTable {
            size_thresholds_usd: [100_000_000_000, 1_000_000_000_000],
            rows,
        }
    }

    fn asset() -> Asset {
        Asset {
            pool: Pubkey::default(),
            mint: Pubkey::default(),
            token_program: Pubkey::default(),
            decimals: 8,
            class: AssetClass::Stock,
            issuer_id: 0,
            valuation: ValuationKind::PhoenixIndex {
                perp_asset_index: 39,
            },
            perp: PerpLink {
                perp_asset_index: 39,
                orderbook: Pubkey::new_from_array(ORDERBOOK),
                spline_collection: Pubkey::default(),
            },
            status: AssetStatus::default(),
            cap_raw: 0,
            total_escrowed_raw: 0,
            params_version: 1,
            weights: table(),
            event_windows: [TimeWindow::default(); MAX_EVENT_WINDOWS],
            event_window_count: 0,
            corporate_action: TimeWindow::default(),
            bump: 0,
            last_multiplier: M1,
            corporate_action_until: 0,
            corporate_action_multiplier: 0,
            deviation_limit_bps: 100,
            band_margin_bps: 50,
            corporate_action_threshold_bps: 100,
            hedge: crate::state::HedgeParams::default(),
        }
    }

    /// A legacy SPL mint with 8 decimals (multiplier 1).
    fn mint() -> Vec<u8> {
        let mut data = vec![0u8; 82];
        data[44] = 8;
        data[45] = 1;
        data
    }

    fn clock(session: Session) -> ClockInputs {
        ClockInputs::real(SLOT, NOW, Ok(state(session, session, false)))
    }

    #[test]
    fn a_position_is_valued_with_both_prices_and_the_brackets() {
        let a = asset();
        // 1,000 shares at $153.00 index, mark $153.10.
        let e = entry(15_310, [15_300; 5]);
        let v = value_position(
            &a,
            &mint(),
            false,
            &e,
            &clock(Session::Open),
            100_000_000_000,
            0,
        )
        .unwrap();
        assert_eq!((v.price_init, v.price_maint), (153_000_000, 153_000_000));
        assert_eq!((v.value, v.value_init), (153_000_000_000, 153_000_000_000));
        // OPEN row: $100k at 80% + $53k at 75%; maintenance 85% / 80%.
        assert_eq!(v.credit_init, 80_000_000_000 + 39_750_000_000);
        assert_eq!(v.credit_maint, 85_000_000_000 + 42_400_000_000);
        assert_eq!(v.flags, 0);
        // A hedge of $50k: 95% / 98% on it, the brackets on the remaining $103k.
        let h = value_position(
            &a,
            &mint(),
            false,
            &e,
            &clock(Session::Open),
            100_000_000_000,
            50_000_000_000,
        )
        .unwrap();
        assert_eq!(
            h.credit_init,
            47_500_000_000 + 80_000_000_000 + 2_250_000_000
        );
        // The Phoenix clock disagreeing (internal on a weekday) takes the lowest session row and freezes.
        let ei = internal(e, 15_300, NOW + 60);
        let d = value_position(
            &a,
            &mint(),
            false,
            &ei,
            &clock(Session::Open),
            100_000_000_000,
            0,
        )
        .unwrap();
        assert_ne!(d.flags & flag::TWO_CLOCK_DISAGREEMENT, 0);
        assert_ne!(d.flags & flag::BORROWING_FROZEN, 0);
        assert_eq!(
            d.credit_init,
            50_000_000_000 + 23_850_000_000,
            "WEEKEND row: 50% then 45%"
        );
        let w = value_position(
            &a,
            &mint(),
            false,
            &ei,
            &clock(Session::Weekend),
            100_000_000_000,
            0,
        )
        .unwrap();
        assert_eq!(w.credit_init, d.credit_init);
        assert_eq!(w.flags & flag::BORROWING_FROZEN, 0);
        // Asset status freezes borrowing, not the value.
        let mut frozen = asset();
        frozen.status.borrowing_frozen = true;
        let f = value_position(
            &frozen,
            &mint(),
            false,
            &e,
            &clock(Session::Open),
            100_000_000_000,
            0,
        )
        .unwrap();
        assert_eq!(f.flags, flag::ASSET_FROZEN | flag::BORROWING_FROZEN);
        assert_eq!(f.credit_init, v.credit_init);
        // The admin window is a corporate action too.
        let mut announced = asset();
        announced.corporate_action = TimeWindow {
            start: NOW - 1,
            end: NOW + 1,
        };
        let c =
            value_position(&announced, &mint(), false, &e, &clock(Session::Open), 1, 0).unwrap();
        assert_ne!(c.flags & flag::CORPORATE_ACTION, 0);
    }

    #[test]
    fn the_perp_link_and_the_mint_are_checked() {
        let e = entry(15_310, [15_300; 5]);
        let mut wrong_book = asset();
        wrong_book.perp.orderbook = Pubkey::new_from_array([8; 32]);
        assert_eq!(
            value_position(&wrong_book, &mint(), false, &e, &clock(Session::Open), 1, 0),
            Err(VigilError::PerpLinkMismatch)
        );
        let mut wrong_index = asset();
        wrong_index.perp.perp_asset_index = 40;
        wrong_index.valuation = ValuationKind::PhoenixIndex {
            perp_asset_index: 40,
        };
        assert_eq!(
            value_position(
                &wrong_index,
                &mint(),
                false,
                &e,
                &clock(Session::Open),
                1,
                0
            ),
            Err(VigilError::PerpLinkMismatch)
        );
        let mut split_link = asset();
        split_link.valuation = ValuationKind::PhoenixIndex {
            perp_asset_index: 40,
        };
        assert_eq!(
            value_position(&split_link, &mint(), false, &e, &clock(Session::Open), 1, 0),
            Err(VigilError::PerpLinkMismatch)
        );
        let mut other_decimals = mint();
        other_decimals[44] = 6;
        assert_eq!(
            value_position(
                &asset(),
                &other_decimals,
                false,
                &e,
                &clock(Session::Open),
                1,
                0
            ),
            Err(VigilError::MintDataInvalid)
        );
        assert!(value_position(&asset(), &mint(), false, &e, &clock(Session::Open), 1, 0).is_ok());
    }
}
