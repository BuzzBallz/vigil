"""Tier 2 study (R07): pure functions of vigil_risk.tier2 and the cost logic of scripts/tier2_study.py.

Offline, synthetic inputs only. Every negative claim (something is dropped, refused or not counted) has a positive
control next to it showing the same code path accepts the case one step away.
"""
from __future__ import annotations

import importlib.util
import math
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from zoneinfo import ZoneInfo

import numpy as np
import polars as pl
import pytest

from vigil_risk import calibrate as C
from vigil_risk import tier2 as T2

NY = ZoneInfo("America/New_York")
SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "tier2_study.py"

CME = {
    "weekly_schedule": {
        **{d: {"active_hours": [{"start": "00:00:00", "end": "17:00:00"}, {"start": "18:00:00", "end": "00:00:00"}]}
           for d in ("Mon", "Tue", "Wed", "Thu")},
        "Fri": {"active_hours": [{"start": "00:00:00", "end": "17:00:00"}]},
        "Sat": {"active_hours": []},
        "Sun": {"active_hours": [{"start": "18:00:00", "end": "00:00:00"}]},
    },
    "date_overrides": {"2026-12-24": {"active_hours": [{"start": "00:00:00", "end": "13:45:00"}]}},
}


def ny(y: int, m: int, d: int, hh: int, mm: int) -> datetime:
    return datetime(y, m, d, hh, mm, tzinfo=NY).astimezone(UTC)


def ts_series(dts: list[datetime]) -> pl.Series:
    return pl.Series("ts_utc", dts).cast(pl.Datetime("ms", "UTC"))


def bars_from(start: datetime, prices: list[float | None]) -> pl.DataFrame:
    """One bar per minute from `start`; a None price means no bar that minute."""
    rows = [(start + timedelta(minutes=i), p) for i, p in enumerate(prices) if p is not None]
    return pl.DataFrame({"ts_utc": [r[0] for r in rows], "mark_close": [r[1] for r in rows]}).with_columns(
        pl.col("ts_utc").cast(pl.Datetime("ms", "UTC")))


# ===================================================================================================== calendar

def test_active_mask_cme_hours_and_override() -> None:
    cases = [
        (ny(2026, 12, 6, 17, 59), False),   # Sunday before the open
        (ny(2026, 12, 6, 18, 0), True),     # Sunday open
        (ny(2026, 12, 7, 16, 59), True),    # Monday before the break
        (ny(2026, 12, 7, 17, 0), False),    # daily break
        (ny(2026, 12, 7, 17, 59), False),
        (ny(2026, 12, 7, 18, 0), True),     # after the break
        (ny(2026, 12, 11, 16, 59), True),   # Friday last active minute
        (ny(2026, 12, 11, 17, 0), False),   # Friday close
        (ny(2026, 12, 12, 12, 0), False),   # Saturday
        (ny(2026, 12, 24, 13, 44), True),   # override: early close at 13:45
        (ny(2026, 12, 24, 13, 45), False),
        (ny(2026, 12, 24, 18, 30), False),  # the override has no evening session
        (ny(2026, 7, 6, 16, 59), True),     # summer time (EDT) on the same rule
        (ny(2026, 7, 6, 17, 0), False),
    ]
    got = T2.active_mask(ts_series([c[0] for c in cases]), CME)
    assert got.tolist() == [c[1] for c in cases]


def test_active_mask_none_is_always_active() -> None:
    s = ts_series([ny(2026, 12, 12, 12, 0), ny(2026, 12, 7, 17, 30)])
    assert T2.active_mask(s, None).tolist() == [True, True]
    assert T2.active_mask(s, CME).tolist() == [False, False]   # positive control: the calendar does exclude them


def test_day_intervals_rejects_backward_interval() -> None:
    bad = {"weekly_schedule": {"Mon": {"active_hours": [{"start": "18:00:00", "end": "17:00:00"}]}}}
    with pytest.raises(T2.Tier2Error):
        T2.day_intervals(bad, date(2026, 12, 7))
    ok = {"weekly_schedule": {"Mon": {"active_hours": [{"start": "18:00:00", "end": "00:00:00"}]}}}
    assert T2.day_intervals(ok, date(2026, 12, 7)) == [(18 * 60, 1440)]


# ===================================================================================================== moves

def test_block_returns_values_and_count() -> None:
    start = ny(2026, 12, 8, 10, 0)
    prices = [100 * 1.001 ** i for i in range(60)]
    g = T2.minute_grid(bars_from(start, prices), None)
    r15 = T2.block_returns(g, 15)
    assert r15.height == 3                              # starts at 0, 15, 30; 45 + 15 = 60 is past the data
    assert np.allclose(r15["ret"].to_numpy(), 1.001 ** 15 - 1)
    r60 = T2.block_returns(g, 60)
    assert r60.height == 0                              # 60 minutes of bars give no complete 60-minute move
    g61 = T2.minute_grid(bars_from(start, [100 * 1.001 ** i for i in range(61)]), None)
    assert T2.block_returns(g61, 60).height == 1        # positive control: one more minute gives one


def test_data_hole_longer_than_ffill_breaks_the_block() -> None:
    start = ny(2026, 12, 8, 10, 0)
    hole = T2.FFILL_LIMIT_MIN + 1
    long_hole = [100.0] * 20 + [None] * hole + [101.0] * 20
    short_hole = [100.0] * 20 + [None] * (T2.FFILL_LIMIT_MIN - 1) + [101.0] * 20
    g_long = T2.minute_grid(bars_from(start, long_hole), None)
    g_short = T2.minute_grid(bars_from(start, short_hole), None)
    assert g_long.filter(pl.col("ok"))["block"].n_unique() == 2
    assert g_short.filter(pl.col("ok"))["block"].n_unique() == 1        # positive control
    # across the short hole the stale mark is carried, so a 15-minute move spans the jump
    r_short = T2.block_returns(g_short, 15)["ret"].to_numpy()
    assert np.isclose(r_short, 0.01).any()
    r_long = T2.block_returns(g_long, 15)["ret"].to_numpy()
    assert np.allclose(r_long, 0.0)                                   # no move spans the broken series


def test_inactive_minutes_are_excluded_and_cut_blocks() -> None:
    start = ny(2026, 12, 7, 16, 30)          # Monday: 16:30 to 18:29, the break 17:00 to 18:00 in between
    prices = [100.0] * 30 + [150.0] * 60 + [102.0] * 30
    g = T2.minute_grid(bars_from(start, prices), CME)
    assert int(g["ok"].sum()) == 60
    assert g.filter(pl.col("ok"))["block"].n_unique() == 2
    assert not (T2.block_returns(g, 15)["ret"].abs() > 0).any()       # the 150 prints of the break never enter
    g_all = T2.minute_grid(bars_from(start, prices), None)
    assert (T2.block_returns(g_all, 15)["ret"].abs() > 0).any()       # positive control: 24/7 sees them


def test_minute_closure_gaps_kind_and_return() -> None:
    start = ny(2026, 12, 7, 16, 30)
    prices = [100.0] * 30 + [150.0] * 60 + [102.0] * 30
    cg = T2.minute_closure_gaps(T2.minute_grid(bars_from(start, prices), CME))
    assert cg.height == 1
    row = cg.row(0, named=True)
    assert row["kind"] == "daily" and row["minutes"] == 61
    assert math.isclose(row["ret"], 0.02)
    # a data hole inside active hours is not a closure (negative), and the same hole over the break is (above)
    hole = [100.0] * 20 + [None] * 10 + [102.0] * 20
    assert T2.minute_closure_gaps(T2.minute_grid(bars_from(ny(2026, 12, 8, 10, 0), hole), CME)).height == 0


def test_minute_closure_gaps_weekend_is_long() -> None:
    fri = ny(2026, 12, 11, 16, 50)
    n = int((ny(2026, 12, 13, 18, 10) - fri).total_seconds() // 60)
    prices = [100.0 if i < 10 else (None if i < n - 10 else 97.0) for i in range(n)]
    cg = T2.minute_closure_gaps(T2.minute_grid(bars_from(fri, prices), CME))
    assert cg["kind"].to_list() == ["long"]
    assert math.isclose(cg["ret"][0], -0.03)


def test_daily_closure_gaps() -> None:
    def bar(d: date, o: float | None, c: float | None, hour: int = 0) -> dict:
        return {"ts_utc": datetime(d.year, d.month, d.day, hour, 0, tzinfo=NY).astimezone(UTC), "open": o,
                "close": c}
    rows = [bar(date(2026, 11, 2) + timedelta(days=k), 100.0 + k, 100.5 + k) for k in range(5)]   # Mon to Fri
    rows += [bar(date(2026, 11, 9), 110.0, 111.0),                     # Monday after the weekend
             bar(date(2026, 11, 10), 111.0, None),                     # no close: dropped
             bar(date(2026, 11, 13), 120.0, 121.0),                    # Friday; Tue to Fri is 3 days through
             bar(date(2026, 11, 14), 130.0, 131.0, hour=19)]          # live intraday bar: dropped
    df = pl.DataFrame(rows).with_columns(pl.col("ts_utc").cast(pl.Datetime("us", "UTC")))
    g = T2.daily_closure_gaps(df)
    # Fri 6 Nov (close 104.5) -> Mon 9 Nov (open 110); Mon 9 (close 111) -> Fri 13 (open 120), the Tuesday bar
    # having been dropped
    assert g["date_after"].to_list() == [date(2026, 11, 9), date(2026, 11, 13)]
    assert math.isclose(g["ret"][0], 110.0 / 104.5 - 1)
    assert g["days"].to_list() == [3, 4]
    assert date(2026, 11, 14) not in g["date_after"].to_list()
    # positive control for the live-bar filter: stamped at midnight it would be kept (one day after: no closure,
    # so check the frame of kept bars through min_days=1)
    df2 = pl.DataFrame(rows[:-1] + [bar(date(2026, 11, 14), 130.0, 131.0)]).with_columns(
        pl.col("ts_utc").cast(pl.Datetime("us", "UTC")))
    assert date(2026, 11, 14) in T2.daily_closure_gaps(df2, min_days=1)["date_after"].to_list()
    assert date(2026, 11, 14) not in T2.daily_closure_gaps(df, min_days=1)["date_after"].to_list()


# ===================================================================================================== quantiles

def test_quantile_raises_when_unsupported_and_works_when_supported() -> None:
    with pytest.raises(T2.Tier2Error):
        T2.quantile(np.linspace(-0.01, 0.01, 20), 0.999, "down", "tiny")
    x = np.linspace(-0.05, 0.05, 20_001)
    q = T2.quantile(x, 0.99, "down", "big")
    assert q.method == "empirical" and math.isclose(q.value, 0.049, rel_tol=1e-3)


def test_continuous_row_floor_binds_only_when_larger() -> None:
    rng = np.random.default_rng(1)
    react = rng.normal(0, 0.001, 50_000)
    big_floor = rng.normal(0, 0.01, 20_000)
    small_floor = rng.normal(0, 0.0001, 20_000)
    bound = T2.continuous_row(react, big_floor, "r", "f")
    free = T2.continuous_row(react, small_floor, "r", "f")
    for lvl in C.LEVELS:
        assert bound.R["floor"][lvl] == bound.detail[f"R.floor.{lvl}"].value > bound.R["model"][lvl]
        assert free.R["floor"][lvl] == free.R["model"][lvl] == free.detail[f"R.reaction.{lvl}"].value
    assert set(bound.floor_bound) == {"R.maintenance", "R.initial", "U.maintenance", "U.initial"}
    assert free.floor_bound == []
    # the floor uses the whole-interval level (q95 / q99), the reaction the row level (q99 / q99.9)
    assert bound.detail["R.floor.maintenance"].p == C.WHOLE_LEVELS["maintenance"]
    assert bound.detail["R.reaction.initial"].p == C.LEVELS["initial"]


def test_continuous_row_sides() -> None:
    react = np.concatenate([np.full(500, -0.02), np.zeros(49_000), np.full(500, 0.005)])
    rm = T2.continuous_row(react, np.zeros(10_000), "r", "f")
    assert math.isclose(rm.R["model"]["initial"], 0.02)
    assert math.isclose(rm.U["model"]["initial"], 0.005)


def _flat(r: float, u: float) -> T2.RowMoves:
    return T2.RowMoves({"model": {"maintenance": r, "initial": r}, "floor": {"maintenance": r, "initial": r}},
                       {"model": {"maintenance": u, "initial": u}, "floor": {"maintenance": u, "initial": u}})


def test_assemble_monotonicity_rules() -> None:
    rows = {row: _flat(0.01, 0.01) for row in C.ROWS}
    rows["EXTENDED"] = _flat(0.03, 0.02)
    rows["OPEN"] = T2.RowMoves({"model": {"maintenance": 0.05, "initial": 0.02},
                                "floor": {"maintenance": 0.05, "initial": 0.02}},
                               {"model": {"maintenance": 0.01, "initial": 0.01},
                                "floor": {"maintenance": 0.01, "initial": 0.01}})
    R, U = T2.assemble(rows)
    assert R["floor"]["NIGHT"]["maintenance"] == 0.03 and U["floor"]["NIGHT"]["initial"] == 0.02
    assert R["floor"]["OPEN"]["initial"] == 0.05                    # raised to maintenance
    assert R["floor"]["WEEKEND"]["maintenance"] == 0.01              # untouched rows stay
    assert R["final"] is R["floor"] and R["kappa"] is R["floor"]
    with pytest.raises(T2.Tier2Error):
        T2.assemble({row: _flat(0.01, 0.01) for row in C.ROWS if row != "EVENT"})


# ===================================================================================================== exits

def test_perp_lambdas_is_calibrates_rule_with_negative_costs_floored() -> None:
    costs = {1_000: -1.8, 10_000: 6.5, 100_000: 11.2, 1_000_000: 53.5}
    lam, raw = T2.perp_lambdas(costs, 3.5)
    ref, _ = C.perp_tier_lambdas({1_000: 0.0, 10_000: 6.5, 100_000: 11.2}, 3.5)
    assert lam == ref
    assert math.isclose(raw[0] * C.BPS, 6.5)                         # max(c(1k) floored at 0, c(10k)), no fee
    assert math.isclose(lam[2] * C.BPS, 112.0 + 3.5)                # tier 2 = 10 x the $100k cost + fee
    with pytest.raises(T2.Tier2Error):
        T2.perp_lambdas({1_000: 1.0, 10_000: 2.0}, 3.5)


def test_round_trip_liq_bonus_and_listing() -> None:
    assert math.isclose(T2.round_trip(4.7, 3.5) * C.BPS, 16.4)
    assert math.isclose(T2.round_trip(-2.0, 3.5) * C.BPS, 7.0)
    assert T2.liq_bonus_bps(3.3) == 54
    assert T2.liq_bonus_bps(-5.0) == 50
    assert T2.liq_bonus_bps(2165.6) == 300
    assert T2.listing(250.0)[0] is True
    assert T2.listing(250.1)[0] is False
    assert T2.listing(None)[0] is False


def test_sale_cost_and_mid() -> None:
    assert math.isclose(T2.sale_cost_bps(2.0, 198.0, 100.0), 100.0)
    assert math.isclose(T2.sale_cost_bps(1.0, 101.0, 100.0), -100.0)
    assert T2.mid_price(99.0, 101.0) == 100.0
    with pytest.raises(T2.Tier2Error):
        T2.sale_cost_bps(0.0, 1.0, 1.0)
    with pytest.raises(T2.Tier2Error):
        T2.mid_price(0.0, 1.0)


def test_max_size_within() -> None:
    lim = T2.max_size_within([(10_000, 50.0), (100_000, 1_850.0), (1_000, 10.0)], 250.0)
    assert math.isclose(lim.size_usd, 10_000 + 200.0 / 1_800.0 * 90_000)
    assert lim.bracket == ((10_000.0, 50.0), (100_000.0, 1_850.0))
    exact = T2.max_size_within([(1_000, 100.0), (2_000, 250.0), (3_000, 400.0)], 250.0)
    assert exact.size_usd == 2_000                                   # at the limit counts as within
    none = T2.max_size_within([(1_000, 300.0), (2_000, 100.0)], 250.0)
    assert none.size_usd is None                                     # the first point already crosses
    dip = T2.max_size_within([(1_000, 10.0), (2_000, 300.0), (3_000, 100.0)], 250.0)
    assert dip.size_usd < 2_000                                      # a later cheaper point is ignored
    flat = T2.max_size_within([(1_000, 10.0), (2_000, 20.0)], 250.0)
    assert flat.size_usd == 2_000 and flat.bracket is None and "not extrapolated" in flat.method
    with pytest.raises(T2.Tier2Error):
        T2.max_size_within([(1_000, 1.0), (1_000, 2.0)], 250.0)


# ===================================================================================================== tables

def _moves(r_week: float, r_wk: float, u: float) -> tuple[T2.Moves, T2.Moves]:
    rows = {row: _flat(r_week, u) for row in C.ROWS}
    rows["WEEKEND"] = _flat(r_wk, u)
    return T2.assemble(rows)


def test_build_tables_hand_computed_cells_and_band_only_on_weekend() -> None:
    R, U = _moves(0.01, 0.03, 0.02)
    lam = [0.001, 0.002, 0.01]
    ex = T2.ExitInputs({row: lam for row in C.ROWS}, lam_rt=0.003, beta=0.005, T=0.0054,
                       band={"WEEKEND": 0.04}, mm_short=0.02)
    t = T2.build_tables(R, U, ex)
    rows = {r["row"]: r for r in t.tables["final"]["rows"]}
    h = 0.01 + 0.002 + 0.005 + 0.0054 + C.KAPPA_U["initial"]
    assert rows["OPEN"]["tiers"][1]["initial"] == C.risk_to_weight(h)
    h0 = 0.005 + 0.003 + 0.0054 + C.KAPPA_H["maintenance"]
    assert rows["NIGHT"]["hedged"]["maintenance"] == C.risk_to_weight(C.hedged_haircut(h0, 0.02)[0])
    assert rows["WEEKEND"]["hedged"]["maintenance"] == C.risk_to_weight(C.hedged_haircut(h0, 0.06)[0])
    comp = t.components["kappa"]
    assert math.isclose(comp["WEEKEND"]["initial"]["hedge_margin"], (0.02 + 0.04 + 0.02) * C.BPS)
    assert math.isclose(comp["OPEN"]["initial"]["hedge_margin"], (0.02 + 0.02) * C.BPS)
    # the model layer has no kappa, the kappa layer has it
    m = {r["row"]: r for r in t.tables["model"]["rows"]}
    h_model = 0.01 + 0.001 + 0.005 + 0.0054
    assert m["OPEN"]["tiers"][0]["initial"] == C.risk_to_weight(h_model)
    assert rows["OPEN"]["tiers"][0]["initial"] == C.risk_to_weight(h_model + C.KAPPA_U["initial"])
    assert m["OPEN"]["tiers"][0]["initial"] > rows["OPEN"]["tiers"][0]["initial"]
    C.validate_weight_table(t.tables["final"])
    assert t.tables["final"]["size_thresholds_usd"] == [10_000 * C.MICRO, 100_000 * C.MICRO]


def test_build_tables_refuses_a_table_the_program_would_refuse() -> None:
    R, U = _moves(0.01, 0.03, 0.02)
    good = T2.ExitInputs({row: [0.001, 0.002, 0.01] for row in C.ROWS}, 0.003, 0.005, 0.0054, {}, 0.02)
    T2.build_tables(R, U, good)                                      # positive control: accepted
    bad = T2.ExitInputs({row: [0.01, 0.002, 0.001] for row in C.ROWS}, 0.003, 0.005, 0.0054, {}, 0.02)
    with pytest.raises(C.RiskParamsInvariantError):                  # weights rising with the tier
        T2.build_tables(R, U, bad)


def test_float_components_rounds_and_keeps_shape() -> None:
    R, U = _moves(0.01, 0.03, 0.02)
    ex = T2.ExitInputs({row: [0.001, 0.002, 0.01] for row in C.ROWS}, 0.003, 0.005, 0.0054, {}, 0.02)
    fc = T2.float_components(T2.build_tables(R, U, ex))
    assert set(fc) == set(C.ROWS) and set(fc["OPEN"]) == set(C.LEVELS)
    assert fc["OPEN"]["initial"]["R"] == 100.0 and len(fc["OPEN"]["initial"]["lambda_perp"]) == 3


# ===================================================================================================== script costs

def _script():
    spec = importlib.util.spec_from_file_location("tier2_study", SCRIPT)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def _q(usd: int, inp: int, out: int) -> dict:
    return {"usd_target": usd, "ts_utc": "2026-12-03T00:00:00+00:00",
            "request": {"params": {"amount": inp}}, "response": {"inAmount": str(inp), "outAmount": str(out)}}


def test_script_cost_uses_the_higher_of_mid_and_mark() -> None:
    s = _script()
    # 6 decimals; buy $1,000 -> 0.25 token (price 4000); $1k sale 0.25 -> $990 (3960); mid 3980
    t = {"decimals": 6, "buy": {"ts_utc": "x", "response": {"outAmount": "250000"}},
         "sells": [_q(1_000, 250_000, 990_000_000), _q(10_000, 2_500_000, 9_800_000_000)], "refine": []}
    no_mark = s.quote_rows("TOK", t)
    sell10 = next(r for r in no_mark if r["usd_target"] == 10_000)
    assert math.isclose(sell10["cost_bps"], (1 - 9_800 / (2.5 * 3_980)) * C.BPS)
    assert sell10["cost_vs_mark_bps"] is None
    t_mark = {**t, "mark": {"mark_close": 4_100.0}, "mark_after": {"mark_close": 4_050.0}}
    with_mark = s.quote_rows("TOK", t_mark)
    sell10m = next(r for r in with_mark if r["usd_target"] == 10_000)
    assert math.isclose(sell10m["cost_vs_mark_bps"], (1 - 9_800 / (2.5 * 4_050)) * C.BPS)   # the lower mark
    assert sell10m["cost_bps"] == sell10m["cost_vs_mark_bps"] > sell10m["cost_vs_mid_bps"]
    t_low = {**t, "mark": {"mark_close": 3_000.0}}
    sell10l = next(r for r in s.quote_rows("TOK", t_low) if r["usd_target"] == 10_000)
    assert sell10l["cost_bps"] == sell10l["cost_vs_mid_bps"]          # the mid binds when the mark is lower


def test_script_failed_quote_has_no_cost_and_a_short_error() -> None:
    s = _script()
    t = {"decimals": 6, "buy": {"ts_utc": "x", "response": {"outAmount": "250000"}},
         "sells": [_q(1_000, 250_000, 990_000_000),
                   {"usd_target": 1_000_000, "ts_utc": "x", "request": {"params": {"amount": 250_000_000}},
                    "error": 'GET u params={} -> HTTP 400: {"error":"No routes found","errorCode":"NO_ROUTES_FOUND"}'}],
         "refine": []}
    rows = s.quote_rows("TOK", t)
    failed = next(r for r in rows if r["usd_target"] == 1_000_000)
    assert failed["cost_bps"] is None and failed["usdc"] is None
    assert s.short_error(failed["error"]) == "HTTP 400: No routes found (NO_ROUTES_FOUND)"
    ok = next(r for r in rows if r["usd_target"] == 1_000 and r["side"] == "sell")
    assert ok["cost_bps"] is not None                                   # positive control
