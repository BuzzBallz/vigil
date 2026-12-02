"""The program's hourly exit clock (spec 4.5, `programs/vigil/src/sessions.rs`) in Python, for labelling minutes.

`vigil_risk.sessions` labels whole close-to-open intervals (OVERNIGHT, WEEKEND), which is what a gap is measured
on, and its behaviour is pinned by the exported session vectors; it is not changed. This module re-states the
program's four-session clock on top of the same exchange calendar (`sessions.holidays`, `sessions.early_closes`):

| Session    | When (America/New_York) |
|------------|-------------------------|
| `OPEN`     | 09:30 to the close (16:00, or 13:00 on an early-close day), trading days |
| `EXTENDED` | 04:00 to 09:30 on trading days; 16:00 to 20:00 after a regular close |
| `NIGHT`    | 20:00 to 04:00 when the next calendar day is a trading day |
| `WEEKEND`  | from 20:00 (13:00 after an early close) before one or more closed days to 20:00 on the eve of the next trading day |

Rule for an instant on local day d at local time t (as `session_at_local` in the program):
- d closed: WEEKEND before 20:00, then the evening rule;
- d trading: NIGHT before 04:00, EXTENDED to 09:30, OPEN to the close, then EXTENDED to 20:00 (WEEKEND after an
  early close), then the evening rule;
- evening rule (after 20:00): WEEKEND if d+1 is closed, else NIGHT.
`EXTENDED` is split here into `pre` (before the open) and `post` (after the close) for the statistics only.
"""
from __future__ import annotations

import logging
from datetime import date, datetime, timedelta
from enum import StrEnum

import polars as pl

from . import sessions as S

log = logging.getLogger("vigil_risk.exit_clock")

EXTENDED_START_MIN = 4 * 60
OPEN_MIN = 9 * 60 + 30
EARLY_CLOSE_MIN = 13 * 60
CLOSE_MIN = 16 * 60
EXTENDED_END_MIN = 20 * 60


class ExitSession(StrEnum):
    OPEN = "OPEN"
    EXTENDED = "EXTENDED"
    NIGHT = "NIGHT"
    WEEKEND = "WEEKEND"


def day_kind(d: date) -> str:
    """'closed', 'early' or 'trading'."""
    if not S.is_trading_day(d):
        return "closed"
    return "early" if d in S.early_closes(d.year) else "trading"


def session_at_local(d: date, minute: int) -> tuple[ExitSession, str | None]:
    """(session, extended sub-phase 'pre'/'post' or None) at local minute-of-day `minute` of local day `d`."""
    kind = day_kind(d)
    evening = ExitSession.WEEKEND if day_kind(d + timedelta(days=1)) == "closed" else ExitSession.NIGHT
    if kind == "closed":
        return (ExitSession.WEEKEND, None) if minute < EXTENDED_END_MIN else (evening, None)
    close = EARLY_CLOSE_MIN if kind == "early" else CLOSE_MIN
    if minute < EXTENDED_START_MIN:
        return ExitSession.NIGHT, None
    if minute < OPEN_MIN:
        return ExitSession.EXTENDED, "pre"
    if minute < close:
        return ExitSession.OPEN, None
    if minute < EXTENDED_END_MIN:
        return (ExitSession.WEEKEND, None) if kind == "early" else (ExitSession.EXTENDED, "post")
    return evening, None


def session_at(ts: datetime) -> ExitSession:
    if ts.tzinfo is None:
        raise ValueError("timestamps must be timezone-aware")
    t = ts.astimezone(S.ET)
    return session_at_local(t.date(), t.hour * 60 + t.minute)[0]


def _day_table(first: date, last: date) -> pl.DataFrame:
    rows = []
    d = first
    while d <= last:
        rows.append({"local_date": d, "kind": day_kind(d), "next_kind": day_kind(d + timedelta(days=1))})
        d += timedelta(days=1)
    return pl.DataFrame(rows, schema={"local_date": pl.Date, "kind": pl.Utf8, "next_kind": pl.Utf8})


def label_frame(df: pl.DataFrame, ts_col: str = "ts_utc") -> pl.DataFrame:
    """Add local_date, minute, session and sub (pre/post) to a frame of UTC instants (vectorised)."""
    et = pl.col(ts_col).dt.convert_time_zone("America/New_York")
    out = df.with_columns(et.dt.date().alias("local_date"),
                          (et.dt.hour().cast(pl.Int32) * 60 + et.dt.minute().cast(pl.Int32)).alias("minute"))
    if out.height == 0:
        return out.with_columns(pl.lit(None, pl.Utf8).alias("session"), pl.lit(None, pl.Utf8).alias("sub"))
    first, last = out["local_date"].min(), out["local_date"].max()
    assert isinstance(first, date) and isinstance(last, date)
    out = out.join(_day_table(first, last), on="local_date", how="left")
    m = pl.col("minute")
    evening = pl.when(pl.col("next_kind") == "closed").then(pl.lit("WEEKEND")).otherwise(pl.lit("NIGHT"))
    close = pl.when(pl.col("kind") == "early").then(pl.lit(EARLY_CLOSE_MIN)).otherwise(pl.lit(CLOSE_MIN))
    session = (pl.when(pl.col("kind") == "closed")
               .then(pl.when(m < EXTENDED_END_MIN).then(pl.lit("WEEKEND")).otherwise(evening))
               .when(m < EXTENDED_START_MIN).then(pl.lit("NIGHT"))
               .when(m < OPEN_MIN).then(pl.lit("EXTENDED"))
               .when(m < close).then(pl.lit("OPEN"))
               .when(m < EXTENDED_END_MIN)
               .then(pl.when(pl.col("kind") == "early").then(pl.lit("WEEKEND")).otherwise(pl.lit("EXTENDED")))
               .otherwise(evening))
    sub = (pl.when((session == "EXTENDED") & (m < OPEN_MIN)).then(pl.lit("pre"))
           .when(session == "EXTENDED").then(pl.lit("post")).otherwise(pl.lit(None, pl.Utf8)))
    return out.with_columns(session.alias("session"), sub.alias("sub")).drop("kind", "next_kind")
