"""US equity exchange calendar (NYSE/Nasdaq) in America/New_York, and the session taxonomy of the program's exit clock.

Calendar rules (NYSE Rule 7.2 holidays, as applied since 2012):
  New Year's Day   Jan 1; Sunday -> Monday Jan 2; Saturday -> NOT observed (NYSE does not close Fri Dec 31)
  MLK Day          3rd Monday of January
  Washington's Bd  3rd Monday of February
  Good Friday      Easter Sunday - 2 days
  Memorial Day     last Monday of May
  Juneteenth       June 19 from 2022; Saturday -> Friday, Sunday -> Monday
  Independence     July 4; Saturday -> Friday July 3, Sunday -> Monday July 5
  Labor Day        1st Monday of September
  Thanksgiving     4th Thursday of November
  Christmas        Dec 25; Saturday -> Friday Dec 24, Sunday -> Monday Dec 26
Unscheduled closures: 2012-10-29 and 2012-10-30 (Hurricane Sandy), 2018-12-05 (G.H.W. Bush), 2025-01-09 (Carter).
Early closes at 13:00 ET: the Friday after Thanksgiving; July 3 when it is a weekday trading day; Dec 24 when it is a
weekday trading day. `audit_against_trading_days` checks the whole calendar against observed daily bars.

Session taxonomy (the program's exit clock, `programs/vigil/src/sessions.rs`):
  OPEN       09:30 to the close (16:00, or 13:00 on an early-close day) on a trading day
  PRE_CLOSE  overlay: the last 15 minutes of OPEN (closed-hours weights apply)
  OVERNIGHT  closed time whose surrounding close-to-open interval is a plain weekday night
  WEEKEND    closed time whose surrounding interval spans a weekend or an exchange holiday
Close-to-open interval types (finer than the session, used for the gap dataset):
  overnight  the next trading day is the next calendar day
  weekend    the interval spans Saturday/Sunday and no weekday holiday
  holiday    the interval contains at least one weekday on which the exchange was closed
Extended-hours phase of an intraday bar: pre (04:00 to the open), regular, post (close to 20:00; to 17:00 after an
early close), closed (anything else).

All instants are converted with zoneinfo, so DST changes are handled by the tz database, never by fixed offsets.
"""
from __future__ import annotations

import logging
from dataclasses import dataclass
from datetime import date, datetime, time, timedelta
from enum import StrEnum
from functools import lru_cache
from zoneinfo import ZoneInfo

import polars as pl

log = logging.getLogger("vigil_risk.sessions")

ET = ZoneInfo("America/New_York")
UTC = ZoneInfo("UTC")
REGULAR_OPEN = time(9, 30)
REGULAR_CLOSE = time(16, 0)
EARLY_CLOSE = time(13, 0)
PRE_OPEN = time(4, 0)
POST_CLOSE = time(20, 0)
POST_CLOSE_AFTER_EARLY = time(17, 0)
PRE_CLOSE_MINUTES = 15
CALENDAR_YEARS = range(2011, 2028)

SPECIAL_CLOSURES: dict[date, str] = {
    date(2012, 10, 29): "Hurricane Sandy",
    date(2012, 10, 30): "Hurricane Sandy",
    date(2018, 12, 5): "National Day of Mourning, G.H.W. Bush",
    date(2025, 1, 9): "National Day of Mourning, J. Carter",
}


class Session(StrEnum):
    OPEN = "OPEN"
    OVERNIGHT = "OVERNIGHT"
    WEEKEND = "WEEKEND"


class IntervalType(StrEnum):
    OVERNIGHT = "overnight"
    WEEKEND = "weekend"
    HOLIDAY = "holiday"


class Phase(StrEnum):
    PRE = "pre"
    REGULAR = "regular"
    POST = "post"
    CLOSED = "closed"


def _nth_weekday(year: int, month: int, weekday: int, n: int) -> date:
    d = date(year, month, 1)
    d += timedelta(days=(weekday - d.weekday()) % 7)
    return d + timedelta(weeks=n - 1)


def _last_weekday(year: int, month: int, weekday: int) -> date:
    nxt = date(year + (month == 12), month % 12 + 1, 1)
    d = nxt - timedelta(days=1)
    return d - timedelta(days=(d.weekday() - weekday) % 7)


def easter_sunday(year: int) -> date:
    """Anonymous Gregorian algorithm (Meeus/Jones/Butcher)."""
    a = year % 19
    b, c = divmod(year, 100)
    d, e = divmod(b, 4)
    f = (b + 8) // 25
    g = (b - f + 1) // 3
    h = (19 * a + b - d - g + 15) % 30
    i, k = divmod(c, 4)
    ll = (32 + 2 * e + 2 * i - h - k) % 7
    m = (a + 11 * h + 22 * ll) // 451
    month, day = divmod(h + ll - 7 * m + 114, 31)
    return date(year, month, day + 1)


def _observed_sat_fri_sun_mon(d: date) -> date:
    if d.weekday() == 5:
        return d - timedelta(days=1)
    if d.weekday() == 6:
        return d + timedelta(days=1)
    return d


@lru_cache(maxsize=None)
def holidays(year: int) -> dict[date, str]:
    """Full-day exchange closures in `year` (scheduled holidays and the listed special closures)."""
    out: dict[date, str] = {}
    ny = date(year, 1, 1)
    if ny.weekday() == 6:
        out[ny + timedelta(days=1)] = "New Year's Day (observed)"
    elif ny.weekday() != 5:
        out[ny] = "New Year's Day"
    out[_nth_weekday(year, 1, 0, 3)] = "Martin Luther King Jr. Day"
    out[_nth_weekday(year, 2, 0, 3)] = "Washington's Birthday"
    out[easter_sunday(year) - timedelta(days=2)] = "Good Friday"
    out[_last_weekday(year, 5, 0)] = "Memorial Day"
    if year >= 2022:
        out[_observed_sat_fri_sun_mon(date(year, 6, 19))] = "Juneteenth"
    out[_observed_sat_fri_sun_mon(date(year, 7, 4))] = "Independence Day"
    out[_nth_weekday(year, 9, 0, 1)] = "Labor Day"
    out[_nth_weekday(year, 11, 3, 4)] = "Thanksgiving Day"
    out[_observed_sat_fri_sun_mon(date(year, 12, 25))] = "Christmas Day"
    for d, why in SPECIAL_CLOSURES.items():
        if d.year == year:
            out[d] = why
    return out


def is_trading_day(d: date) -> bool:
    return d.weekday() < 5 and d not in holidays(d.year)


@lru_cache(maxsize=None)
def early_closes(year: int) -> dict[date, str]:
    out: dict[date, str] = {}
    candidates = {
        _nth_weekday(year, 11, 3, 4) + timedelta(days=1): "Day after Thanksgiving",
        date(year, 7, 3): "Independence Day eve",
        date(year, 12, 24): "Christmas Eve",
    }
    for d, why in candidates.items():
        if is_trading_day(d):
            out[d] = why
    return out


def close_time(d: date) -> time:
    if not is_trading_day(d):
        raise ValueError(f"{d} is not a trading day")
    return EARLY_CLOSE if d in early_closes(d.year) else REGULAR_CLOSE


def open_dt(d: date) -> datetime:
    """Regular open of trading day d as an aware ET datetime."""
    if not is_trading_day(d):
        raise ValueError(f"{d} is not a trading day")
    return datetime.combine(d, REGULAR_OPEN, ET)


def close_dt(d: date) -> datetime:
    return datetime.combine(d, close_time(d), ET)


def next_trading_day(d: date) -> date:
    n = d + timedelta(days=1)
    while not is_trading_day(n):
        n += timedelta(days=1)
    return n


def prev_trading_day(d: date) -> date:
    p = d - timedelta(days=1)
    while not is_trading_day(p):
        p -= timedelta(days=1)
    return p


def trading_days(start: date, end: date) -> list[date]:
    out: list[date] = []
    d = start
    while d <= end:
        if is_trading_day(d):
            out.append(d)
        d += timedelta(days=1)
    return out


@dataclass(frozen=True)
class CloseToOpen:
    prev_day: date
    next_day: date
    interval_type: IntervalType
    hours: float
    prev_early_close: bool
    holidays_inside: tuple[str, ...]

    @property
    def session(self) -> Session:
        return Session.OVERNIGHT if self.interval_type is IntervalType.OVERNIGHT else Session.WEEKEND


def classify_interval(prev_day: date, next_day: date) -> CloseToOpen:
    """Classify the closed interval between the close of prev_day and the open of next_day (consecutive sessions)."""
    if not (is_trading_day(prev_day) and is_trading_day(next_day)):
        raise ValueError(f"{prev_day} -> {next_day}: both ends must be trading days")
    if next_trading_day(prev_day) != next_day:
        raise ValueError(f"{prev_day} -> {next_day}: not consecutive trading days")
    inside = [prev_day + timedelta(days=i) for i in range(1, (next_day - prev_day).days)]
    hol = tuple(holidays(d.year)[d] for d in inside if d.weekday() < 5)
    if hol:
        kind = IntervalType.HOLIDAY
    elif inside:
        kind = IntervalType.WEEKEND
    else:
        kind = IntervalType.OVERNIGHT
    # Subtract in UTC: Python subtracts two datetimes sharing one tzinfo as wall-clock times, which would
    # ignore the DST hour (a test on 2026-03-08 and 2026-11-01 caught exactly that).
    hours = (open_dt(next_day).astimezone(UTC) - close_dt(prev_day).astimezone(UTC)).total_seconds() / 3600.0
    return CloseToOpen(prev_day, next_day, kind, hours, prev_day in early_closes(prev_day.year), hol)


@dataclass(frozen=True)
class SessionState:
    session: Session
    pre_close: bool
    interval: CloseToOpen | None   # the surrounding closed interval when not OPEN


def _to_et(ts: datetime) -> datetime:
    if ts.tzinfo is None:
        raise ValueError("timestamps must be timezone-aware")
    return ts.astimezone(ET)


def session_at(ts: datetime) -> SessionState:
    """Exit-clock session for an instant (aware datetime)."""
    t = _to_et(ts)
    d = t.date()
    if is_trading_day(d):
        # Compare and subtract in UTC (see classify_interval).
        tu, o, c = t.astimezone(UTC), open_dt(d).astimezone(UTC), close_dt(d).astimezone(UTC)
        if o <= tu < c:
            return SessionState(Session.OPEN, tu >= c - timedelta(minutes=PRE_CLOSE_MINUTES), None)
        iv = classify_interval(prev_trading_day(d), d) if tu < o else classify_interval(d, next_trading_day(d))
    else:
        iv = classify_interval(prev_trading_day(d), next_trading_day(d))
    return SessionState(iv.session, False, iv)


def phase_at(ts: datetime) -> Phase:
    """Extended-hours phase of an instant: pre, regular, post or closed."""
    t = _to_et(ts)
    d = t.date()
    if not is_trading_day(d):
        return Phase.CLOSED
    tt = t.timetz().replace(tzinfo=None)
    c = close_time(d)
    post_end = POST_CLOSE_AFTER_EARLY if c == EARLY_CLOSE else POST_CLOSE
    if PRE_OPEN <= tt < REGULAR_OPEN:
        return Phase.PRE
    if REGULAR_OPEN <= tt < c:
        return Phase.REGULAR
    if c <= tt < post_end:
        return Phase.POST
    return Phase.CLOSED


def interval_frame(start: date, end: date) -> pl.DataFrame:
    """One row per close-to-open interval whose next_day lies in [start, end]."""
    days = trading_days(prev_trading_day(start), end)
    rows = []
    for a, b in zip(days[:-1], days[1:], strict=True):
        iv = classify_interval(a, b)
        rows.append({"prev_date": a, "date": b, "interval_type": iv.interval_type.value,
                     "session": iv.session.value, "hours": iv.hours, "prev_early_close": iv.prev_early_close,
                     "holiday_names": "; ".join(iv.holidays_inside)})
    df = pl.DataFrame(rows, schema={"prev_date": pl.Date, "date": pl.Date, "interval_type": pl.Utf8,
                                    "session": pl.Utf8, "hours": pl.Float64, "prev_early_close": pl.Boolean,
                                    "holiday_names": pl.Utf8})
    return df.filter(pl.col("date") >= start)


def audit_against_trading_days(observed: list[date], start: date, end: date) -> dict[str, list[date]]:
    """Compare the calendar with dates that actually printed a daily bar (e.g. SPY).

    Returns {'calendar_only': trading days with no bar, 'observed_only': bars on days the calendar says closed}.
    """
    obs = {d for d in observed if start <= d <= end}
    cal = set(trading_days(start, end))
    return {"calendar_only": sorted(cal - obs), "observed_only": sorted(obs - cal)}
