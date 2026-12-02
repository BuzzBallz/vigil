"""Gap computation on a small fixture that contains a 10-for-1 split and a dividend, parsed from a Yahoo-shaped
JSON file (tests/fixtures/raw/1d/FIXT.json: unadjusted NVDA-like prices around 2024-06-10, rounded)."""
from __future__ import annotations

from datetime import date
from pathlib import Path

import numpy as np
import polars as pl
import pytest

from vigil_risk import fetch_yahoo as FY
from vigil_risk import gaps as G
from vigil_risk import tails as T

FIX = Path(__file__).parent / "fixtures" / "raw"


@pytest.fixture()
def fixt() -> FY.ChartData:
    return FY.load("FIXT", "1d", raw_dir=FIX, fetch=False)


def test_fixture_parses_with_schema(fixt: FY.ChartData) -> None:
    assert dict(fixt.bars.schema) == FY.DAILY_SCHEMA
    assert fixt.bars.height == 5
    assert fixt.events.filter(pl.col("kind") == "split")["amount"].to_list() == [10.0]


def test_unadjusted_split_is_detected_and_adjusted(fixt: FY.ChartData) -> None:
    daily = G.daily_with_dates(fixt.bars)
    adj, events, audit = G.ensure_split_adjusted(daily, fixt.events, "FIXT")
    assert audit[0]["status"] == "was unadjusted, adjusted here"
    assert adj.filter(pl.col("date") == date(2024, 6, 7))["close"][0] == pytest.approx(120.888)
    assert adj.filter(pl.col("date") == date(2024, 6, 10))["close"][0] == pytest.approx(121.79)
    # Second pass on adjusted data: nothing changes.
    again, _, audit2 = G.ensure_split_adjusted(adj, events, "FIXT")
    assert audit2[0]["status"] == "already adjusted"
    assert again.equals(adj)


def test_gaps_across_split_weekend_and_dividend(fixt: FY.ChartData) -> None:
    daily = G.daily_with_dates(fixt.bars)
    adj, events, _ = G.ensure_split_adjusted(daily, fixt.events, "FIXT")
    g = G.compute_gaps("FIXT", adj, events)
    assert g.height == 4
    by = {r["date"]: r for r in g.iter_rows(named=True)}
    split_day = by[date(2024, 6, 10)]
    assert split_day["interval_type"] == "weekend"          # Fri 2024-06-07 -> Mon 2024-06-10
    assert split_day["hours"] == pytest.approx(65.5)
    assert split_day["gap"] == pytest.approx(120.37 / 120.888 - 1)   # -0.43%, not -90%
    div_day = by[date(2024, 6, 11)]
    assert div_day["dividend"] == pytest.approx(0.01)
    assert div_day["gap"] == pytest.approx((121.77 + 0.01) / 121.79 - 1)
    assert div_day["gap_px"] == pytest.approx(121.77 / 121.79 - 1)
    assert by[date(2024, 6, 6)]["interval_type"] == "overnight"


def test_gap_without_adjustment_would_be_wrong(fixt: FY.ChartData) -> None:
    g = G.compute_gaps("FIXT", G.daily_with_dates(fixt.bars), fixt.events)
    assert g.filter(pl.col("date") == date(2024, 6, 10))["gap"][0] < -0.85  # the trap the adjustment avoids


def test_missing_day_is_dropped() -> None:
    d = pl.DataFrame({"date": [date(2026, 11, 23), date(2026, 11, 25), date(2026, 11, 27)],
                      "open": [10.0, 11.0, 12.0], "close": [10.5, 11.5, 12.5]})
    ev = pl.DataFrame(schema=FY.EVENT_SCHEMA)
    g = G.compute_gaps("X", d, ev)
    # 11-24 is missing from the data, so 11-25 has no valid previous bar; 11-25 -> 11-27 is the holiday interval.
    assert g["date"].to_list() == [date(2026, 11, 27)]
    assert g["interval_type"].to_list() == ["holiday"]


def test_horizon_returns_by_phase() -> None:
    from datetime import datetime
    from zoneinfo import ZoneInfo
    et = ZoneInfo("America/New_York")
    ts = [datetime(2026, 12, 1, 4, 0, tzinfo=et).timestamp() + 300 * i for i in range(12)]
    px = [100.0, 100.0, 101.0, 101.0, 102.0, 102.0, 103.0, None, 103.0, 104.0, 104.0, 105.0]
    bars = pl.DataFrame({"ts_utc": [datetime.fromtimestamp(t, ZoneInfo("UTC")) for t in ts],
                         "open": px, "high": px, "low": px, "close": px, "volume": [0.0] * 12},
                        schema=FY.BAR_SCHEMA)
    r = G.horizon_returns("X", bars, 5, (15,))
    assert set(r["phase"].to_list()) == {"pre"}
    assert r["interval_type"].unique().to_list() == ["overnight"]   # Mon 11-30 close -> Tue 12-01 open
    assert r["ret"].to_list() == pytest.approx([0.01, 103 / 101 - 1, 104 / 103 - 1])


def test_tails_on_student_t() -> None:
    rng = np.random.default_rng(7)
    r = 0.01 * rng.standard_t(3, size=20000)
    s = T.summarize(r, n_boot=50)
    assert s.n == 20000
    assert s.gpd_xi is not None and 0.15 < s.gpd_xi < 0.55     # theory: 1/3
    assert s.q99 is not None and s.gpd_q99 is not None
    assert s.gpd_q99 == pytest.approx(s.q99, rel=0.1)
    assert s.es99 is not None and s.es99 < s.q99
    assert s.gpd_q999_severe is not None and s.gpd_q999_mild is not None
    assert s.gpd_q999_severe <= s.gpd_q999 <= s.gpd_q999_mild
    small = T.summarize(r[:200], n_boot=0)
    assert small.q999 is None and small.gpd_xi is None        # 20 exceedances < 30: no fit


def test_drop_spikes_keeps_steps_removes_spikes() -> None:
    from datetime import datetime
    from zoneinfo import ZoneInfo
    et = ZoneInfo("America/New_York")
    px = [94.0, 94.4, 94.1, 93.9, 117.9, 100.0, 93.9, 93.9, 94.0, 93.9,   # BABA-like spike in post
          94.0, 93.8, 85.0, 85.2, 85.1, 85.3, 85.0]                      # then a real step that holds
    ts = [datetime(2026, 11, 13, 16, 30, tzinfo=et).timestamp() + 300 * i for i in range(len(px))]
    bars = pl.DataFrame({"ts_utc": [datetime.fromtimestamp(t, ZoneInfo("UTC")) for t in ts],
                         "open": px, "high": px, "low": px, "close": px, "volume": [0.0] * len(px)},
                        schema=FY.BAR_SCHEMA)
    clean, n = G.drop_spikes(G.tag_phases(bars))
    assert n == 2
    assert 117.9 not in clean["close"].to_list() and 100.0 not in clean["close"].to_list()
    assert 85.0 in clean["close"].to_list()
