//! The exit clock of spec 4.5: unix time to New York local time, to the
//! session in which the collateral token can be sold, to the next boundary.
//!
//! Pure functions with no account access and no floating point. The only
//! input besides the timestamp is a [`CalendarView`] (the `Calendar`
//! account's dates), so the same code runs on chain and in host tests.
//!
//! Sessions (spec 4.5, ET):
//!
//! | Session    | When |
//! |------------|------|
//! | `Open`     | 09:30 to the close (16:00, or 13:00 on an early-close day), trading days |
//! | `Extended` | 04:00 to 09:30 on trading days; 16:00 to 20:00 after a regular close |
//! | `Night`    | 20:00 to 04:00 when the next calendar day is a trading day (Sunday to Thursday nights) |
//! | `Weekend`  | from 20:00 (or 13:00 after an early close) on the last trading day before one or more closed days, to 20:00 on the eve of the next trading day |
//!
//! The `Weekend` row generalises "Friday 20:00 to Sunday 20:00, holidays, and
//! after 13:00 on early closes": a weekday holiday is a closed day like a
//! Saturday, so the evening before it (from 20:00) and the holiday itself
//! until 20:00 are `Weekend`, and the night after it is `Night`. Phoenix's
//! calendar does the same for 2026-12-24/25 (internal from 13:00 on the 24th,
//! all day on the 25th). The session at an instant depends only on its local
//! day, the kind of that day and, after 20:00, the kind of the next day.
//!
//! Midnight is never a boundary; boundaries fall at 04:00, 09:30, 13:00 (early
//! closes), 16:00 and 20:00 local, none of them inside the 01:00 to 03:00 hour
//! that a daylight-saving change skips or repeats.
//!
//! The second clock (Phoenix's own price regime, read from `PerpAssetMap`) is
//! not read here: see `registry::RowSet`, the seam where the valuation slice
//! combines it with this one.

use crate::constants::PRE_WINDOW_SECONDS;

pub const SECONDS_PER_DAY: i64 = 86_400;
const HOUR: i64 = 3_600;
/// Local second-of-day of each potential boundary.
pub const EXTENDED_START: i64 = 4 * HOUR;
pub const REGULAR_OPEN: i64 = 9 * HOUR + 30 * 60;
pub const EARLY_CLOSE: i64 = 13 * HOUR;
pub const REGULAR_CLOSE: i64 = 16 * HOUR;
pub const EXTENDED_END: i64 = 20 * HOUR;
const BOUNDARY_TIMES: [i64; 5] = [
    EXTENDED_START,
    REGULAR_OPEN,
    EARLY_CLOSE,
    REGULAR_CLOSE,
    EXTENDED_END,
];
/// Eastern standard and daylight offsets from UTC.
const EST_OFFSET: i64 = -5 * HOUR;
const EDT_OFFSET: i64 = -4 * HOUR;
/// How far `next_boundary` looks ahead. The longest closure on record is four
/// days (a weekend joined to two weekday closures), so any calendar that
/// needs more than this is refused rather than searched forever.
const MAX_LOOKAHEAD_DAYS: i64 = 14;

/// Exit session of spec 4.5.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    Open,
    Extended,
    Night,
    Weekend,
}

/// Why a session could not be computed. Never defaulted to `Open`: a caller
/// that gets an error must freeze borrowing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionError {
    /// A weekday outside the calendar's coverage had to be classified.
    CalendarNotCovered,
    /// The timestamp is outside the range the conversion supports
    /// (years 1970 to 9999).
    TimestampOutOfRange,
}

/// The exit clock at one instant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionState {
    /// The instant (unix seconds) this state describes.
    pub ts: i64,
    pub session: Session,
    /// First instant (unix seconds) after `ts` at which the session changes.
    pub next_boundary: i64,
    /// Session from `next_boundary` on.
    pub next_session: Session,
    /// `next_boundary - ts <= 15 minutes`: the lower of the current and the
    /// next session's weights applies.
    pub pre: bool,
}

/// Kind of a local (ET) calendar day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DayKind {
    Trading,
    /// Trading day whose regular session ends at 13:00.
    EarlyClose,
    /// Saturday, Sunday or a full-closure day.
    Closed,
}

/// The dates of a `Calendar` account, as day numbers (days since 1970-01-01).
///
/// Weekdays in `[first_day, last_day]` are trading days unless listed;
/// Saturdays and Sundays are closed whatever the coverage. Lists are sorted
/// and validated on write (`validate_calendar`).
#[derive(Clone, Copy, Debug)]
pub struct CalendarView<'a> {
    pub first_day: u32,
    pub last_day: u32,
    pub closures: &'a [u32],
    pub early_closes: &'a [u32],
}

impl CalendarView<'_> {
    pub fn day_kind(&self, day: i64) -> Result<DayKind, SessionError> {
        if is_weekend(day) {
            return Ok(DayKind::Closed);
        }
        if day < i64::from(self.first_day) || day > i64::from(self.last_day) {
            return Err(SessionError::CalendarNotCovered);
        }
        let key = u32::try_from(day).map_err(|_| SessionError::CalendarNotCovered)?;
        if self.closures.binary_search(&key).is_ok() {
            Ok(DayKind::Closed)
        } else if self.early_closes.binary_search(&key).is_ok() {
            Ok(DayKind::EarlyClose)
        } else {
            Ok(DayKind::Trading)
        }
    }
}

// ---------------------------------------------------------------------------
// Civil time
// ---------------------------------------------------------------------------

/// Days since 1970-01-01 of a proleptic Gregorian date (H. Hinnant's algorithm).
pub const fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = month as i64;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inverse of [`days_from_civil`]: `(year, month, day)`.
pub const fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// ISO weekday of a day number: Monday = 0 ... Sunday = 6 (1970-01-01 was a Thursday).
pub const fn weekday(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

pub const fn is_weekend(day: i64) -> bool {
    weekday(day) >= 5
}

/// Day number of the `n`-th (1-based) Sunday of a month.
const fn nth_sunday(year: i64, month: u32, n: i64) -> i64 {
    let first = days_from_civil(year, month, 1);
    let to_sunday = (6 - weekday(first)).rem_euclid(7);
    first + to_sunday + 7 * (n - 1)
}

/// US daylight-saving time (Energy Policy Act of 2005): from 02:00 EST on the
/// second Sunday of March (07:00 UTC) to 02:00 EDT on the first Sunday of
/// November (06:00 UTC). Returns `[start, end)` in unix seconds.
pub const fn dst_interval_utc(year: i64) -> (i64, i64) {
    let start = nth_sunday(year, 3, 2) * SECONDS_PER_DAY + 7 * HOUR;
    let end = nth_sunday(year, 11, 1) * SECONDS_PER_DAY + 6 * HOUR;
    (start, end)
}

/// Smallest and largest timestamps the conversion accepts: 1970-01-01 and
/// the end of 9999. Outside them `civil_from_days` stays exact, but nothing
/// here needs it and refusing keeps every product far from overflow.
const MIN_TS: i64 = 0;
const MAX_TS: i64 = days_from_civil(10_000, 1, 1) * SECONDS_PER_DAY - 1;

/// New York's offset from UTC at instant `ts`, in seconds (-18,000 or -14,400).
pub fn utc_offset(ts: i64) -> Result<i64, SessionError> {
    if !(MIN_TS..=MAX_TS).contains(&ts) {
        return Err(SessionError::TimestampOutOfRange);
    }
    let (year, _, _) = civil_from_days(ts.div_euclid(SECONDS_PER_DAY));
    let (start, end) = dst_interval_utc(year);
    Ok(if start <= ts && ts < end {
        EDT_OFFSET
    } else {
        EST_OFFSET
    })
}

/// Local (ET) day number and second of day of instant `ts`.
pub fn to_local(ts: i64) -> Result<(i64, i64), SessionError> {
    let local = ts + utc_offset(ts)?;
    Ok((
        local.div_euclid(SECONDS_PER_DAY),
        local.rem_euclid(SECONDS_PER_DAY),
    ))
}

/// The instant of local time `second_of_day` on local day `day`.
///
/// Exact for every local time that exists once. A time skipped by the spring
/// change maps to the instant one hour later on the wall clock; a repeated
/// time maps to its first (daylight) occurrence. Boundaries never fall there.
pub fn from_local(day: i64, second_of_day: i64) -> Result<i64, SessionError> {
    let wall = day
        .checked_mul(SECONDS_PER_DAY)
        .and_then(|d| d.checked_add(second_of_day))
        .ok_or(SessionError::TimestampOutOfRange)?;
    let as_daylight = wall - EDT_OFFSET;
    if utc_offset(as_daylight)? == EDT_OFFSET {
        Ok(as_daylight)
    } else {
        Ok(wall - EST_OFFSET)
    }
}

// ---------------------------------------------------------------------------
// Sessions
// ---------------------------------------------------------------------------

/// After 20:00 on `day`: `Weekend` when the next day is closed, else `Night`.
fn evening(calendar: &CalendarView, day: i64) -> Result<Session, SessionError> {
    Ok(match calendar.day_kind(day + 1)? {
        DayKind::Closed => Session::Weekend,
        DayKind::Trading | DayKind::EarlyClose => Session::Night,
    })
}

/// Session at local `second_of_day` of local `day`.
pub fn session_at_local(
    calendar: &CalendarView,
    day: i64,
    second_of_day: i64,
) -> Result<Session, SessionError> {
    let t = second_of_day;
    let kind = calendar.day_kind(day)?;
    let close = match kind {
        DayKind::Closed => {
            return if t < EXTENDED_END {
                Ok(Session::Weekend)
            } else {
                evening(calendar, day)
            };
        }
        DayKind::Trading => REGULAR_CLOSE,
        DayKind::EarlyClose => EARLY_CLOSE,
    };
    if t < EXTENDED_START {
        Ok(Session::Night)
    } else if t < REGULAR_OPEN {
        Ok(Session::Extended)
    } else if t < close {
        Ok(Session::Open)
    } else if t < EXTENDED_END {
        Ok(if kind == DayKind::EarlyClose {
            Session::Weekend
        } else {
            Session::Extended
        })
    } else {
        evening(calendar, day)
    }
}

/// Session at instant `ts`.
pub fn session_at(calendar: &CalendarView, ts: i64) -> Result<Session, SessionError> {
    let (day, second_of_day) = to_local(ts)?;
    session_at_local(calendar, day, second_of_day)
}

/// First instant after `ts` at which the session differs from the one at
/// `ts`, and the session from then on.
pub fn next_boundary(calendar: &CalendarView, ts: i64) -> Result<(i64, Session), SessionError> {
    let (day0, second_of_day) = to_local(ts)?;
    let current = session_at_local(calendar, day0, second_of_day)?;
    for offset in 0..=MAX_LOOKAHEAD_DAYS {
        let day = day0 + offset;
        for &t in BOUNDARY_TIMES.iter() {
            if offset == 0 && t <= second_of_day {
                continue;
            }
            let session = session_at_local(calendar, day, t)?;
            if session != current {
                return Ok((from_local(day, t)?, session));
            }
        }
    }
    Err(SessionError::CalendarNotCovered)
}

/// The exit clock at `ts`: session, next boundary and session, `PRE` flag.
pub fn session_state(calendar: &CalendarView, ts: i64) -> Result<SessionState, SessionError> {
    let session = session_at(calendar, ts)?;
    let (next_boundary, next_session) = next_boundary(calendar, ts)?;
    Ok(SessionState {
        ts,
        session,
        next_boundary,
        next_session,
        pre: next_boundary - ts <= PRE_WINDOW_SECONDS,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i64, m: u32, d: u32) -> u32 {
        days_from_civil(y, m, d) as u32
    }

    /// Instant of an ET wall-clock time (exists once).
    fn et(y: i64, m: u32, d: u32, h: i64, min: i64) -> i64 {
        from_local(days_from_civil(y, m, d), h * HOUR + min * 60).unwrap()
    }

    fn utc(y: i64, m: u32, d: u32, h: i64, min: i64) -> i64 {
        days_from_civil(y, m, d) * SECONDS_PER_DAY + h * HOUR + min * 60
    }

    struct Cal {
        closures: Vec<u32>,
        early: Vec<u32>,
    }

    /// NYSE 2026, as `vigil_risk.sessions` computes it; coverage 2026 only.
    fn cal_2026() -> Cal {
        Cal {
            closures: vec![
                day(2026, 1, 1),
                day(2026, 1, 19),
                day(2026, 2, 16),
                day(2026, 4, 3),
                day(2026, 5, 25),
                day(2026, 6, 19),
                day(2026, 7, 3),
                day(2026, 9, 7),
                day(2026, 11, 26),
                day(2026, 12, 25),
            ],
            early: vec![day(2026, 11, 27), day(2026, 12, 24)],
        }
    }

    fn view(cal: &Cal) -> CalendarView<'_> {
        CalendarView {
            first_day: day(2026, 1, 1),
            last_day: day(2026, 12, 31),
            closures: &cal.closures,
            early_closes: &cal.early,
        }
    }

    #[test]
    fn civil_conversions_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(civil_from_days(11_017), (2000, 3, 1));
        for z in (-800_000..800_000).step_by(37) {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y, m, d), z);
        }
        // 2026-12-02 is a Wednesday.
        assert_eq!(weekday(days_from_civil(2026, 12, 2)), 2);
    }

    #[test]
    fn dst_dates_2026_and_2027() {
        assert_eq!(
            dst_interval_utc(2026),
            (utc(2026, 3, 8, 7, 0), utc(2026, 11, 1, 6, 0))
        );
        assert_eq!(
            dst_interval_utc(2027),
            (utc(2027, 3, 14, 7, 0), utc(2027, 11, 7, 6, 0))
        );
        assert_eq!(utc_offset(utc(2026, 3, 8, 6, 59)), Ok(-5 * HOUR));
        assert_eq!(utc_offset(utc(2026, 3, 8, 7, 0)), Ok(-4 * HOUR));
        assert_eq!(utc_offset(utc(2026, 11, 1, 5, 59)), Ok(-4 * HOUR));
        assert_eq!(utc_offset(utc(2026, 11, 1, 6, 0)), Ok(-5 * HOUR));
        assert_eq!(
            utc_offset(-1),
            Err(SessionError::TimestampOutOfRange),
            "before 1970"
        );
    }

    #[test]
    fn local_conversion_handles_both_changes() {
        // Spring: 01:59:59 EST is followed by 03:00:00 EDT.
        let before = utc(2026, 3, 8, 6, 59) + 59;
        assert_eq!(
            to_local(before),
            Ok((days_from_civil(2026, 3, 8), HOUR + 59 * 60 + 59))
        );
        assert_eq!(
            to_local(before + 1),
            Ok((days_from_civil(2026, 3, 8), 3 * HOUR))
        );
        // A skipped time maps one wall-clock hour later.
        assert_eq!(
            from_local(days_from_civil(2026, 3, 8), 2 * HOUR + 30 * 60),
            Ok(utc(2026, 3, 8, 7, 30))
        );
        // Autumn: 01:30 happens twice; the first (EDT) occurrence is returned.
        assert_eq!(
            from_local(days_from_civil(2026, 11, 1), HOUR + 30 * 60),
            Ok(utc(2026, 11, 1, 5, 30))
        );
        assert_eq!(et(2026, 11, 2, 9, 30), utc(2026, 11, 2, 14, 30));
        assert_eq!(et(2026, 10, 30, 16, 0), utc(2026, 10, 30, 20, 0));
    }

    #[test]
    fn a_plain_weekday() {
        let cal = cal_2026();
        let v = view(&cal);
        let s = |h, m| session_at(&v, et(2026, 12, 2, h, m)).unwrap();
        assert_eq!(s(3, 59), Session::Night);
        assert_eq!(s(4, 0), Session::Extended);
        assert_eq!(s(9, 29), Session::Extended);
        assert_eq!(s(9, 30), Session::Open);
        assert_eq!(s(15, 59), Session::Open);
        assert_eq!(s(16, 0), Session::Extended);
        assert_eq!(s(19, 59), Session::Extended);
        assert_eq!(s(20, 0), Session::Night);
        assert_eq!(s(23, 59), Session::Night);
    }

    #[test]
    fn the_weekend_runs_friday_20_to_sunday_20() {
        let cal = cal_2026();
        let v = view(&cal);
        assert_eq!(
            session_at(&v, et(2026, 12, 4, 19, 59)),
            Ok(Session::Extended)
        );
        assert_eq!(session_at(&v, et(2026, 12, 4, 20, 0)), Ok(Session::Weekend));
        assert_eq!(
            session_at(&v, et(2026, 12, 6, 19, 59)),
            Ok(Session::Weekend)
        );
        assert_eq!(session_at(&v, et(2026, 12, 6, 20, 0)), Ok(Session::Night));
        let st = session_state(&v, et(2026, 12, 4, 19, 50)).unwrap();
        assert_eq!(st.next_boundary, et(2026, 12, 4, 20, 0));
        assert_eq!(st.next_session, Session::Weekend);
        assert!(st.pre);
        let st = session_state(&v, et(2026, 12, 4, 19, 44)).unwrap();
        assert!(!st.pre, "16 minutes before is not PRE");
        let st = session_state(&v, et(2026, 12, 5, 12, 0)).unwrap();
        assert_eq!(
            (st.next_boundary, st.next_session),
            (et(2026, 12, 6, 20, 0), Session::Night)
        );
    }

    #[test]
    fn thanksgiving_and_the_early_close() {
        let cal = cal_2026();
        let v = view(&cal);
        // Wednesday before: post-market, then the holiday's evening from 20:00.
        assert_eq!(
            session_at(&v, et(2026, 11, 25, 19, 59)),
            Ok(Session::Extended)
        );
        assert_eq!(
            session_at(&v, et(2026, 11, 25, 20, 0)),
            Ok(Session::Weekend)
        );
        assert_eq!(
            session_at(&v, et(2026, 11, 26, 12, 0)),
            Ok(Session::Weekend)
        );
        assert_eq!(session_at(&v, et(2026, 11, 26, 20, 0)), Ok(Session::Night));
        assert_eq!(
            session_at(&v, et(2026, 11, 27, 4, 0)),
            Ok(Session::Extended)
        );
        assert_eq!(session_at(&v, et(2026, 11, 27, 12, 59)), Ok(Session::Open));
        assert_eq!(
            session_at(&v, et(2026, 11, 27, 13, 0)),
            Ok(Session::Weekend)
        );
        let st = session_state(&v, et(2026, 11, 27, 12, 45)).unwrap();
        assert_eq!(
            (st.next_boundary, st.next_session, st.pre),
            (et(2026, 11, 27, 13, 0), Session::Weekend, true)
        );
        // The weekend after the early close ends Sunday 20:00.
        let st = session_state(&v, et(2026, 11, 27, 13, 0)).unwrap();
        assert_eq!(
            (st.next_boundary, st.next_session),
            (et(2026, 11, 29, 20, 0), Session::Night)
        );
    }

    #[test]
    fn christmas_2026_from_the_early_close_to_sunday_night() {
        let cal = cal_2026();
        let v = view(&cal);
        let st = session_state(&v, et(2026, 12, 24, 13, 0)).unwrap();
        assert_eq!(st.session, Session::Weekend);
        assert_eq!(
            (st.next_boundary, st.next_session),
            (et(2026, 12, 27, 20, 0), Session::Night)
        );
    }

    #[test]
    fn a_monday_holiday_extends_the_weekend_to_monday_20() {
        let cal = cal_2026();
        let v = view(&cal);
        let st = session_state(&v, et(2026, 1, 16, 20, 0)).unwrap();
        assert_eq!(st.session, Session::Weekend);
        assert_eq!(
            (st.next_boundary, st.next_session),
            (et(2026, 1, 19, 20, 0), Session::Night)
        );
    }

    #[test]
    fn boundaries_across_both_dst_changes() {
        let cal = cal_2026();
        let v = view(&cal);
        // Sunday 2026-03-08: the weekend ends at 20:00 EDT = 00:00 UTC Monday.
        let st = session_state(&v, utc(2026, 3, 8, 6, 59)).unwrap();
        assert_eq!(st.next_boundary, utc(2026, 3, 9, 0, 0));
        assert_eq!(
            session_at(&v, utc(2026, 3, 9, 13, 29)),
            Ok(Session::Extended)
        );
        assert_eq!(session_at(&v, utc(2026, 3, 9, 13, 30)), Ok(Session::Open));
        // Sunday 2026-11-01: 20:00 EST = 01:00 UTC Monday.
        let st = session_state(&v, utc(2026, 11, 1, 5, 59)).unwrap();
        assert_eq!(st.next_boundary, utc(2026, 11, 2, 1, 0));
        assert_eq!(session_at(&v, utc(2026, 11, 2, 14, 30)), Ok(Session::Open));
        assert_eq!(
            session_at(&v, utc(2026, 11, 2, 21, 0)),
            Ok(Session::Extended)
        );
    }

    #[test]
    fn outside_the_coverage_is_an_error_never_open() {
        let cal = cal_2026();
        let v = view(&cal);
        // A weekday after the coverage.
        assert_eq!(
            session_at(&v, et(2027, 1, 4, 12, 0)),
            Err(SessionError::CalendarNotCovered)
        );
        // A Saturday after the coverage is still a closed day.
        assert_eq!(session_at(&v, et(2027, 1, 2, 12, 0)), Ok(Session::Weekend));
        // ... but where the weekend ends depends on an uncovered Monday.
        assert_eq!(
            next_boundary(&v, et(2027, 1, 2, 12, 0)),
            Err(SessionError::CalendarNotCovered)
        );
        // Thursday 2026-12-31 20:00 needs Friday 2027-01-01.
        assert_eq!(
            session_at(&v, et(2026, 12, 31, 19, 59)),
            Ok(Session::Extended)
        );
        assert_eq!(
            session_at(&v, et(2026, 12, 31, 20, 0)),
            Err(SessionError::CalendarNotCovered)
        );
        // An empty calendar classifies weekdays as nothing.
        let empty = CalendarView {
            first_day: 1,
            last_day: 0,
            closures: &[],
            early_closes: &[],
        };
        assert_eq!(
            session_at(&empty, et(2026, 12, 2, 12, 0)),
            Err(SessionError::CalendarNotCovered)
        );
    }
}
