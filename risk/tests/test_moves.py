"""The hourly exit clock, Phoenix minute moves, z-scoring and the up-gap flip."""
from __future__ import annotations

from datetime import date, datetime, timedelta
from pathlib import Path

import numpy as np
import polars as pl
import pytest

from vigil_risk import exit_clock as XC
from vigil_risk import moves as M
from vigil_risk import sessions as S
from vigil_risk import upgaps as UG
from vigil_risk.phoenix_candles import MarketCandles
from vigil_risk.stats import add_group_columns, pooled_table

VECTORS = Path(__file__).resolve().parents[2] / "tests" / "fixtures" / "sessions" / "python-session-vectors.csv"


def et(y: int, m: int, d: int, h: int, mi: int = 0) -> datetime:
    return datetime(y, m, d, h, mi, tzinfo=S.ET)


@pytest.mark.parametrize("ts, expected", [
    (et(2026, 12, 1, 3, 59), "NIGHT"), (et(2026, 12, 1, 4, 0), "EXTENDED"), (et(2026, 12, 1, 9, 30), "OPEN"),
    (et(2026, 12, 1, 16, 0), "EXTENDED"), (et(2026, 12, 1, 20, 0), "NIGHT"),
    (et(2026, 12, 4, 19, 59), "EXTENDED"), (et(2026, 12, 4, 20, 0), "WEEKEND"),     # Friday
    (et(2026, 12, 6, 19, 59), "WEEKEND"), (et(2026, 12, 6, 20, 0), "NIGHT"),        # Sunday
    (et(2026, 11, 26, 12, 0), "WEEKEND"),                                         # Thanksgiving
    (et(2026, 11, 25, 20, 0), "WEEKEND"),                                         # eve of a holiday
    (et(2026, 11, 27, 12, 59), "OPEN"), (et(2026, 11, 27, 13, 0), "WEEKEND"),     # early close
    (et(2027, 1, 18, 19, 59), "WEEKEND"), (et(2027, 1, 18, 20, 0), "NIGHT"),      # MLK Monday
])
def test_exit_clock_matches_the_program_rules(ts: datetime, expected: str) -> None:
    assert XC.session_at(ts).value == expected
    lab = XC.label_frame(pl.DataFrame({"ts_utc": [ts.astimezone(S.UTC)]}).with_columns(
        pl.col("ts_utc").cast(pl.Datetime("ms", "UTC"))))
    assert lab["session"][0] == expected                       # vectorised version agrees


def test_exit_clock_open_agrees_with_the_pinned_session_vectors() -> None:
    lines = VECTORS.read_text().splitlines()[1:]
    assert len(lines) > 15_000
    mismatch = 0
    for ln in lines:
        ts, session, phase, _pre, _kind = ln.split(",")
        t = datetime.fromtimestamp(int(ts), S.UTC)
        mine = XC.session_at(t).value
        if (session == "OPEN") != (mine == "OPEN"):
            mismatch += 1
        if phase in ("pre",) and mine != "EXTENDED":
            mismatch += 1
        if session == "WEEKEND" and phase == "closed" and S.is_trading_day(t.astimezone(S.ET).date()) is False:
            mismatch += mine != "WEEKEND" and t.astimezone(S.ET).hour < 20
    assert mismatch == 0


def _candles(minutes: list[int], px: list[float], start: datetime) -> MarketCandles:
    ts = [start + timedelta(minutes=m) for m in minutes]
    df = pl.DataFrame({"ts_utc": [t.astimezone(S.UTC) for t in ts], "close": px, "mark_open": px, "mark_high": px,
                       "mark_low": px, "mark_close": px, "volume_quote": [1.0] * len(px),
                       "trade_count": [1] * len(px)}).with_columns(pl.col("ts_utc").cast(pl.Datetime("ms", "UTC")))
    return MarketCandles("X", df, 0, 0, "", Path("x"))


def test_phoenix_moves_stay_inside_a_session_block() -> None:
    # Tue 2026-12-01 19:30 to 20:30 ET: 30 minutes of post-market then 30 of night, one price step per minute.
    start = et(2026, 12, 1, 19, 30)
    mins = list(range(60))
    px = [100.0 * (1.001 ** m) for m in mins]
    r = M.phoenix_moves(_candles(mins, px, start), horizons=(15,))
    assert set(r["session"].to_list()) == {"EXTENDED", "NIGHT"}
    assert r.height == 1 + 1               # each 30-minute block holds one full 15-minute window starting at 0
    assert all(abs(v - (1.001 ** 15 - 1)) < 1e-12 for v in r["ret"].to_list())
    assert r.filter(pl.col("session") == "NIGHT")["night_of"].to_list() == [date(2026, 12, 1)]


def test_phoenix_moves_break_on_a_long_gap_but_bridge_a_short_one() -> None:
    start = et(2026, 12, 1, 21, 0)
    mins = list(range(0, 20)) + list(range(23, 60))          # 3-minute hole: bridged (limit 5)
    r = M.phoenix_moves(_candles(mins, [100.0] * len(mins), start), horizons=(15,))
    assert r.height == 3                                      # 0, 15, 30 (45 + 15 = 60 is past the end)
    mins2 = list(range(0, 20)) + list(range(30, 60))         # 10-minute hole: breaks the block
    r2 = M.phoenix_moves(_candles(mins2, [100.0] * len(mins2), start), horizons=(15,))
    assert r2.height == 1 + 1                                  # block 1: start 0 only; block 2: start 30 only


def test_z_uses_sigma_as_of_the_last_close_before_the_move() -> None:
    days = S.trading_days(date(2026, 8, 1), date(2026, 11, 30))
    rng = np.random.default_rng(0)
    gaps = pl.DataFrame({"ticker": ["X"] * len(days), "date": days,
                         "ret_cc": np.r_[rng.normal(0, 0.01, len(days) - 1), 0.5]})   # last day: a huge move
    sig = M.sigma_table(gaps)
    mv = pl.DataFrame({"ticker": ["X", "X"], "ret": [0.01, 0.01],
                       "ts_utc": [et(2026, 11, 30, 15, 0).astimezone(S.UTC), et(2026, 11, 30, 21, 0).astimezone(S.UTC)]}
                      ).with_columns(pl.col("ts_utc").cast(pl.Datetime("ms", "UTC")))
    z = M.attach_z(mv, sig).sort("ts_utc")
    before, after = z["sigma"].to_list()
    assert before < 0.02 < after          # the 11-30 move enters sigma only after the 11-30 close


def test_up_tables_are_the_negated_down_machinery() -> None:
    rng = np.random.default_rng(2)
    n = 3000
    g = pl.DataFrame({"ticker": ["AAA"] * n, "date": [date(2012, 1, 3) + timedelta(days=i) for i in range(n)],
                      "interval_type": ["overnight"] * n, "earnings": [False] * n,
                      "gap": rng.standard_t(3, n) * 0.01, "ret_cc": rng.normal(0, 0.01, n)})
    g = add_group_columns(g)
    up = UG.up_tables(g, n_boot_ticker=0, n_boot_pooled=0)["pooled_raw"]
    row = up.filter(pl.col("bucket") == "overnight_ex_earn").row(0, named=True)
    assert row["up_q99"] == pytest.approx(float(np.quantile(g["gap"].to_numpy(), 0.99)))
    assert row["up_worst"] == pytest.approx(float(g["gap"].max()))
    down = pooled_table(g, "gap", n_boot=0).filter(pl.col("bucket") == "overnight_ex_earn").row(0, named=True)
    assert down["q99"] == pytest.approx(float(np.quantile(g["gap"].to_numpy(), 0.01)))   # control: down side
    assert row["up_q99"] > 0 > down["q99"]
