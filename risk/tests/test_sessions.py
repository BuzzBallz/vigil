"""Session classification on known dates: Thanksgiving 2026, the 13:00 early close, both 2026 DST changes,
Monday holidays, observed-holiday edge cases."""
from __future__ import annotations

from datetime import date, datetime

import pytest

from vigil_risk import sessions as S

ET = S.ET
UTC = S.UTC


def et(*args: int) -> datetime:
    return datetime(*args, tzinfo=ET)


def utc(*args: int) -> datetime:
    return datetime(*args, tzinfo=UTC)


# ------------------------------------------------------------------ Thanksgiving 2026 and the early close

def test_thanksgiving_2026_is_a_holiday() -> None:
    assert date(2026, 11, 26) in S.holidays(2026)
    assert not S.is_trading_day(date(2026, 11, 26))


def test_thanksgiving_day_is_weekend_session_in_holiday_interval() -> None:
    st = S.session_at(et(2026, 11, 26, 12, 0))
    assert st.session is S.Session.WEEKEND
    assert st.interval is not None
    assert st.interval.interval_type is S.IntervalType.HOLIDAY
    assert (st.interval.prev_day, st.interval.next_day) == (date(2026, 11, 25), date(2026, 11, 27))


def test_wednesday_before_thanksgiving_interval() -> None:
    iv = S.classify_interval(date(2026, 11, 25), date(2026, 11, 27))
    assert iv.interval_type is S.IntervalType.HOLIDAY
    assert iv.holidays_inside == ("Thanksgiving Day",)
    assert iv.hours == pytest.approx(41.5)  # Wed 16:00 -> Fri 09:30
    # The evening before the holiday is already in the holiday interval, hence WEEKEND weights.
    assert S.session_at(et(2026, 11, 25, 20, 0)).session is S.Session.WEEKEND


def test_early_close_2026_11_27() -> None:
    d = date(2026, 11, 27)
    assert d in S.early_closes(2026)
    assert S.close_dt(d) == et(2026, 11, 27, 13, 0)
    assert S.close_dt(d).astimezone(UTC) == utc(2026, 11, 27, 18, 0)
    assert S.session_at(et(2026, 11, 27, 12, 30)) == S.SessionState(S.Session.OPEN, False, None)
    assert S.session_at(et(2026, 11, 27, 12, 45)).pre_close is True
    assert S.session_at(et(2026, 11, 27, 12, 59)).pre_close is True
    after = S.session_at(et(2026, 11, 27, 13, 0))
    assert after.session is S.Session.WEEKEND
    assert after.interval is not None and after.interval.prev_early_close
    assert after.interval.hours == pytest.approx(68.5)  # Fri 13:00 -> Mon 09:30
    assert S.phase_at(et(2026, 11, 27, 13, 30)) is S.Phase.POST
    assert S.phase_at(et(2026, 11, 27, 8, 0)) is S.Phase.PRE


def test_no_early_close_on_2026_07_02() -> None:
    # July 4 2026 is a Saturday: the holiday is observed Fri July 3, and Thu July 2 closes at 16:00
    # (checked against Yahoo tradingPeriods for SPY, 2026-12-01).
    assert date(2026, 7, 3) in S.holidays(2026)
    assert date(2026, 7, 2) not in S.early_closes(2026)
    assert S.close_dt(date(2026, 7, 2)) == et(2026, 7, 2, 16, 0)


# ------------------------------------------------------------------ DST

def test_spring_forward_2026() -> None:
    # Clocks change Sun 2026-03-08. Friday open is 14:30 UTC (EST), Monday open 13:30 UTC (EDT).
    assert S.open_dt(date(2026, 3, 6)).astimezone(UTC) == utc(2026, 3, 6, 14, 30)
    assert S.open_dt(date(2026, 3, 9)).astimezone(UTC) == utc(2026, 3, 9, 13, 30)
    iv = S.classify_interval(date(2026, 3, 6), date(2026, 3, 9))
    assert iv.interval_type is S.IntervalType.WEEKEND
    assert iv.hours == pytest.approx(64.5)  # 65.5 wall-clock hours minus the lost hour
    assert S.session_at(utc(2026, 3, 9, 13, 29)).session is S.Session.WEEKEND
    assert S.session_at(utc(2026, 3, 9, 13, 30)).session is S.Session.OPEN
    assert S.session_at(utc(2026, 3, 6, 14, 29)).session is S.Session.OVERNIGHT
    assert S.session_at(utc(2026, 3, 6, 14, 30)).session is S.Session.OPEN


def test_fall_back_2026() -> None:
    # Clocks change Sun 2026-11-01. Friday close is 20:00 UTC (EDT), Monday open 14:30 UTC (EST).
    assert S.close_dt(date(2026, 10, 30)).astimezone(UTC) == utc(2026, 10, 30, 20, 0)
    assert S.open_dt(date(2026, 11, 2)).astimezone(UTC) == utc(2026, 11, 2, 14, 30)
    iv = S.classify_interval(date(2026, 10, 30), date(2026, 11, 2))
    assert iv.hours == pytest.approx(66.5)
    assert S.session_at(utc(2026, 11, 2, 14, 0)).session is S.Session.WEEKEND
    assert S.session_at(utc(2026, 11, 2, 14, 30)).session is S.Session.OPEN
    assert S.session_at(utc(2026, 11, 2, 20, 59)).session is S.Session.OPEN
    assert S.session_at(utc(2026, 11, 2, 21, 0)).session is S.Session.OVERNIGHT
    assert S.session_at(utc(2026, 11, 2, 20, 50)).pre_close is True


# ------------------------------------------------------------------ Monday holidays

@pytest.mark.parametrize(("fri", "mon", "tue", "name"), [
    (date(2026, 1, 16), date(2026, 1, 19), date(2026, 1, 20), "Martin Luther King Jr. Day"),
    (date(2026, 2, 13), date(2026, 2, 16), date(2026, 2, 17), "Washington's Birthday"),
    (date(2026, 5, 22), date(2026, 5, 25), date(2026, 5, 26), "Memorial Day"),
    (date(2026, 9, 4), date(2026, 9, 7), date(2026, 9, 8), "Labor Day"),
])
def test_monday_holiday(fri: date, mon: date, tue: date, name: str) -> None:
    assert S.holidays(mon.year)[mon] == name
    iv = S.classify_interval(fri, tue)
    assert iv.interval_type is S.IntervalType.HOLIDAY
    assert iv.hours == pytest.approx(89.5)
    st = S.session_at(et(mon.year, mon.month, mon.day, 11, 0))
    assert st.session is S.Session.WEEKEND and st.interval == iv
    assert S.next_trading_day(fri) == tue


def test_weekday_overnight() -> None:
    iv = S.classify_interval(date(2026, 12, 1), date(2026, 12, 2))
    assert iv.interval_type is S.IntervalType.OVERNIGHT
    assert iv.hours == pytest.approx(17.5)
    assert S.session_at(et(2026, 12, 1, 20, 0)).session is S.Session.OVERNIGHT
    assert S.session_at(et(2026, 12, 2, 3, 0)).session is S.Session.OVERNIGHT
    with pytest.raises(ValueError):
        S.classify_interval(date(2026, 12, 1), date(2026, 12, 3))


# ------------------------------------------------------------------ observed-holiday edge cases

def test_observed_rules() -> None:
    assert S.is_trading_day(date(2021, 12, 31))          # New Year 2022 on Saturday: not observed
    assert not S.is_trading_day(date(2021, 12, 24))      # Christmas 2021 on Saturday: Friday observed
    assert not S.is_trading_day(date(2022, 12, 26))      # Christmas 2022 on Sunday: Monday observed
    assert not S.is_trading_day(date(2026, 6, 19))       # Juneteenth
    assert S.is_trading_day(date(2021, 6, 18))           # Juneteenth starts in 2022
    assert not S.is_trading_day(date(2026, 4, 3))        # Good Friday 2026 (Easter April 5)
    assert S.easter_sunday(2026) == date(2026, 4, 5)
    assert not S.is_trading_day(date(2025, 1, 9))        # Carter day of mourning
    assert not S.is_trading_day(date(2012, 10, 30))      # Sandy
    iv = S.classify_interval(date(2012, 10, 26), date(2012, 10, 31))
    assert iv.interval_type is S.IntervalType.HOLIDAY and len(iv.holidays_inside) == 2


def test_naive_timestamp_rejected() -> None:
    with pytest.raises(ValueError):
        S.session_at(datetime(2026, 12, 1, 12, 0))


def test_calendar_matches_observed_trading_days() -> None:
    """Audit against SPY daily bars 2012-2026 when the cache is present (skipped otherwise)."""
    from vigil_risk import fetch_yahoo as FY
    from vigil_risk.gaps import daily_with_dates
    if not (FY.RAW_DIR / "1d" / "SPY.json").exists():
        pytest.skip("SPY daily cache not present")
    d = daily_with_dates(FY.load("SPY", "1d", fetch=False).bars)["date"].to_list()
    audit = S.audit_against_trading_days(d, date(2012, 1, 3), date(2026, 11, 30))
    assert audit == {"calendar_only": [], "observed_only": []}
