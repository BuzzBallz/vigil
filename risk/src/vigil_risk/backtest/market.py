"""Inputs of the backtest: the daily grid of each underlying, its calendar rows and hours, the frictions.

Everything is read from the cached tables (risk/out/prepared_*.parquet, moves_z.parquet, written by
scripts/regenerate.py) and the committed inputs (risk/inputs/*.csv); nothing is fetched. Every frame is validated
after loading.
"""
from __future__ import annotations

import logging
from dataclasses import dataclass
from datetime import date, datetime, time, timedelta
from pathlib import Path

import numpy as np
import polars as pl

from .. import calibrate as C
from .. import exit_costs as EC
from .. import sessions as S
from ..fetch_yahoo import RISK_ROOT
from .engine import (
    N_ROWS,
    ROW_EVENT,
    ROW_EVENT_WEEKEND,
    ROW_WEEKDAY,
    ROW_WEEKEND,
    AssetCosts,
    AssetPath,
    BacktestError,
)

log = logging.getLogger("vigil_risk.backtest.market")

OUT = RISK_ROOT / "out"
TOKENS: dict[str, str] = {"NVDAx": "NVDA", "TSLAx": "TSLA", "AAPLx": "AAPL", "GOOGLx": "GOOGL", "METAx": "META",
                          "MU-BP": "MU", "SPYx": "SPY", "QQQx": "QQQ"}
SINGLE_NAMES: tuple[str, ...] = ("NVDAx", "TSLAx", "AAPLx", "GOOGLx", "METAx", "MU-BP")
ETFS: tuple[str, ...] = ("SPYx", "QQQx")
PAIRS: tuple[tuple[str, str], ...] = (("NVDAx", "SPYx"), ("TSLAx", "QQQx"), ("METAx", "GOOGLx"))
SCHEDULED_SOURCE = "sec_8k_2.02"
WEEKEND_START = time(20, 0)
WEEKEND_START_AFTER_EARLY = time(13, 0)
BASIS_REGIME = "open"


@dataclass
class Inputs:
    gz: pl.DataFrame
    moves_z: pl.DataFrame
    exits: pl.DataFrame
    basis: pl.DataFrame
    perp_markets: pl.DataFrame
    collateral: list[C.Collateral]
    groups: dict[str, str]
    input_files: dict[str, str]


GZ_COLS: dict[str, pl.DataType] = {"ticker": pl.Utf8, "date": pl.Date, "prev_date": pl.Date,
                                   "interval_type": pl.Utf8, "gap": pl.Float64, "ret_oc": pl.Float64,
                                   "ret_cc": pl.Float64, "earnings": pl.Boolean, "earnings_source": pl.Utf8,
                                   "group": pl.Utf8, "sigma60": pl.Float64, "z_gap": pl.Float64,
                                   "z_oc": pl.Float64}


def load_inputs(out_dir: Path = OUT) -> Inputs:
    gz_path, mv_path = out_dir / "prepared_gaps_z.parquet", out_dir / "moves_z.parquet"
    for p in (gz_path, mv_path):
        if not p.exists():
            raise FileNotFoundError(f"{p}: run scripts/regenerate.py first (it writes the prepared tables)")
    gz = pl.read_parquet(gz_path)
    for col, dt in GZ_COLS.items():
        if col not in gz.columns or gz.schema[col] != dt:
            raise BacktestError(f"{gz_path.name}: column {col} missing or not {dt}")
    if gz.select(pl.struct("ticker", "date").is_duplicated().any()).item():
        raise BacktestError(f"{gz_path.name}: duplicate (ticker, date)")
    for tk in TOKENS.values():
        g = gz.filter(pl.col("ticker") == tk).sort("date")
        if g.height < 1000:
            raise BacktestError(f"{tk}: only {g.height} gap rows")
        holes = g.filter(pl.col("prev_date") != pl.col("date").shift(1)).height   # null on the first row: not counted
        if holes:
            raise BacktestError(f"{tk}: {holes} rows whose previous row is not the previous trading day")
        if g.filter(~pl.col("gap").is_finite() | ~pl.col("ret_oc").is_finite()).height:
            raise BacktestError(f"{tk}: non-finite returns")
    mv = pl.read_parquet(mv_path)
    for col in ("ticker", "z", "group", "source", "phase", "horizon_min", "ts_utc"):
        if col not in mv.columns:
            raise BacktestError(f"{mv_path.name}: column {col} missing")
    exits = EC.load_exit_costs()
    basis = C.load_basis()
    pmk = C.load_perp_markets()
    coll = [c for c in C.load_collateral() if c.token in TOKENS]
    if {c.token for c in coll} != set(TOKENS):
        raise BacktestError(f"collateral.csv lacks {set(TOKENS) - {c.token for c in coll}}")
    groups = {t: g for t, g in gz.select("ticker", "group").unique().iter_rows()}
    files = {f"risk/out/{p.name}": C.file_sha256(p) for p in (gz_path, mv_path)}
    files.update({f"risk/inputs/{p.name}": C.file_sha256(p) for p in sorted(EC.INPUTS.glob("*.csv"))})
    return Inputs(gz, mv, exits, basis, pmk, coll, groups, files)


# ===================================================================================================== frictions

def _net_basis(row: dict[str, float], col: str) -> float:
    return (1 + row[col] / 1e4) / row["unit_factor_k"] - 1


def basis_knots(basis: pl.DataFrame, token: str) -> tuple[tuple[tuple[float, float], ...], str]:
    """Inverse-CDF knots of the net basis in the `open` regime; tails extended by one inter-quantile width [A].
    Tokens without a measurement take the measured token with the lowest net p1 [D]."""
    b = basis.filter(pl.col("regime") == BASIS_REGIME)
    rows = {r["token"]: r for r in b.iter_rows(named=True)}
    if token in rows:
        r, rule = rows[token], f"own {BASIS_REGIME} basis (n = {rows[token]['n']})"
    else:
        worst = min(rows.values(), key=lambda r: _net_basis(r, "p1_bps"))
        r, rule = worst, f"not measured: {worst['token']}'s {BASIS_REGIME} basis (lowest p1)"
    p1, p50, p99 = (_net_basis(r, c) for c in ("p1_bps", "p50_bps", "p99_bps"))
    if not p1 <= p50 <= p99:
        raise BacktestError(f"{token}: basis quantiles not ordered")
    return ((0.0, p1 - (p50 - p1)), (0.01, p1), (0.5, p50), (0.99, p99), (1.0, p99 + (p99 - p50))), rule


def asset_costs(token: str, res: C.AssetResult, model: C.Model, basis: pl.DataFrame) -> tuple[AssetCosts, str]:
    ex = model.exits
    tok = tuple((float(x), ex.token(token, "OPEN", x).bps / 1e4) for x in EC.SIZES_USD)
    perp = {}
    for s in ("OPEN", "EXTENDED"):
        pts = [(float(x), ex.perp(res.coll.perp, s, x).bps / 1e4) for x in (1_000, 10_000, 100_000)]
        perp[s] = tuple(pts)
    knots, rule = basis_knots(basis, token)
    return AssetCosts(token=token, liq_bonus=res.liq_bonus_bps / 1e4, fee=model.fee_bps(res.coll.perp) / 1e4,
                      mm_short=res.mm_short, token_curve=tok, perp_curves=perp, basis_knots=knots), rule


def risk_params_liq_bonus(path: Path | None = None) -> dict[str, int]:
    """liq_bonus_bps per listed token, read from risk/out/risk-params.json (read only)."""
    import json
    doc = json.loads((path or OUT / "risk-params.json").read_text())
    return {a["token"]: int(a["liq_bonus_bps"]) for a in doc["hashed"]["assets"]
            if a.get("liq_bonus_bps") is not None}


# ===================================================================================================== calendar

def _hours(a: datetime, b: datetime) -> float:
    """Elapsed hours. Converted to UTC first: Python subtracts two datetimes sharing one tzinfo as wall-clock
    times, which would ignore a daylight-saving change."""
    return max((b.astimezone(S.UTC) - a.astimezone(S.UTC)).total_seconds() / 3600.0, 0.0)


def dark_hours(prev: date, d: date, closed: bool, event: bool) -> np.ndarray:
    """Hours of the interval close(prev) -> open(d) on each row, on the program's hour clock (spec 4.5)."""
    h = np.zeros(N_ROWS)
    c, o = S.close_dt(prev), S.open_dt(d)
    total = _hours(c, o)
    if event:
        h[ROW_EVENT_WEEKEND if closed else ROW_EVENT] = total
        return h
    if not closed:
        h[ROW_WEEKDAY] = total
        return h
    start_t = WEEKEND_START_AFTER_EARLY if prev in S.early_closes(prev.year) else WEEKEND_START
    ws = datetime.combine(prev, start_t, S.ET)
    we = datetime.combine(d - timedelta(days=1), WEEKEND_START, S.ET)
    h[ROW_WEEKEND] = _hours(max(ws, c), min(we, o))
    h[ROW_WEEKDAY] = total - h[ROW_WEEKEND]
    return h


@dataclass(frozen=True)
class Grid:
    """Daily grid of one underlying (no weights yet)."""
    ticker: str
    frame: pl.DataFrame          # date, gap, ret_oc, sigma60, interval_type, scheduled, z_gap
    dark_row: np.ndarray
    days: np.ndarray
    dark_hrs: np.ndarray         # hours of the interval ending at open t
    day_hours: np.ndarray        # [t, row]: session t + the interval after close t, by row (capacity weights)


def build_grid(gz: pl.DataFrame, ticker: str, first: date) -> Grid:
    g = (gz.filter((pl.col("ticker") == ticker) & (pl.col("date") >= first)).sort("date")
         .with_columns((pl.col("earnings_source") == SCHEDULED_SOURCE).fill_null(False).alias("scheduled")))
    if g.filter(pl.col("sigma60").is_null()).height:
        raise BacktestError(f"{ticker}: sigma60 missing after {first}")
    dates = g["date"].to_list()
    prevs = g["prev_date"].to_list()
    closed = (g["interval_type"] != "overnight").to_numpy()
    sched = g["scheduled"].to_numpy()
    row = np.where(sched, np.where(closed, ROW_EVENT_WEEKEND, ROW_EVENT),
                   np.where(closed, ROW_WEEKEND, ROW_WEEKDAY)).astype(np.int64)
    days = np.array([(d - p).days for d, p in zip(dates, prevs, strict=True)], dtype=float)
    hrs = np.array([dark_hours(p, d, bool(cl), bool(ev)) for p, d, cl, ev
                    in zip(prevs, dates, closed, sched, strict=True)])
    day_hours = np.zeros((len(dates), N_ROWS))
    for t, d in enumerate(dates):
        day_hours[t, ROW_WEEKDAY] += _hours(S.open_dt(d), S.close_dt(d))
        if t + 1 < len(dates):
            day_hours[t] += hrs[t + 1]
    return Grid(ticker, g.select("date", "gap", "ret_oc", "sigma60", "interval_type", "scheduled", "z_gap"),
                row, days, hrs.sum(axis=1), day_hours)


def basis_uniforms(seed: int, token: str, n: int) -> np.ndarray:
    rng = np.random.default_rng([seed, int.from_bytes(token.encode()[:8].ljust(8, b"\0"), "little"), 3])
    return rng.random((n, 2))


def make_path(token: str, grid: Grid, W: np.ndarray, WH: np.ndarray, HM: np.ndarray, costs: AssetCosts,
              seed: int, sl: slice | None = None, HMM: np.ndarray | None = None) -> AssetPath:
    f = grid.frame
    idx = np.arange(f.height) if sl is None else np.arange(f.height)[sl]
    u = basis_uniforms(seed, token, f.height)
    return AssetPath(token, tuple(f["date"].to_list()[i] for i in idx), f["gap"].to_numpy()[idx],
                     f["ret_oc"].to_numpy()[idx], grid.dark_row[idx], grid.days[idx], grid.dark_hrs[idx],
                     W[idx], WH[idx], HM[idx], u[idx], costs, HMM=None if HMM is None else HMM[idx])


def align(paths: list[AssetPath]) -> list[AssetPath]:
    """Restrict paths to their common dates (a two-asset account needs both prices every day)."""
    common = sorted(set.intersection(*(set(p.dates) for p in paths)))
    out = []
    for p in paths:
        pos = {d: i for i, d in enumerate(p.dates)}
        idx = np.array([pos[d] for d in common])
        assert p.HMM is not None
        out.append(AssetPath(p.token, tuple(common), p.gap[idx], p.ret_oc[idx], p.dark_row[idx], p.days[idx],
                             p.dark_hours[idx], p.W[idx], p.WH[idx], p.HM[idx], p.basis_u[idx], p.costs,
                             HMM=p.HMM[idx]))
    # a gap that skips a missing day would be wrong: the grids come from one calendar, so they must coincide
    if any(len(p.dates) != len(paths[0].dates) for p in paths) or len(common) != len(paths[0].dates):
        raise BacktestError("pair paths do not share one calendar")
    return out
