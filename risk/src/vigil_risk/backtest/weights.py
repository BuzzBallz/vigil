"""Out-of-sample weight tables, flat tables, capacity and the equal-capacity match.

Yearly expanding window (docs/backtest.md 1.2): for year Y the z-samples of the gap rows and of the whole-session
OPEN move are rebuilt by `calibrate.build_samples` from the gaps strictly before 1 January Y; the calibration's
`Model.calibrate` runs at unit sigma, which gives every R and U in z units; each trading day the calibration's own
`Model._table` is evaluated with R and U scaled by that day's sigma (known before the open). Held fixed: costs,
basis, bonus, Phoenix parameters, kappa, and the OPEN reaction-time z (2026 data; `fixed_binds` records whether it
ever binds). Dropped: the EXTENDED and NIGHT rows (data from 2024 or 2026 only) and Phoenix's whole-session OPEN
blocks. The weekday level is the OPEN row of the `kappa` layer.
"""
from __future__ import annotations

import logging
from dataclasses import dataclass, replace
from datetime import date
from typing import Any

import numpy as np
import polars as pl

from .. import calibrate as C
from .engine import (
    INIT,
    MAINT,
    N_ROWS,
    ROW_EVENT,
    ROW_EVENT_WEEKEND,
    ROW_WEEKDAY,
    ROW_WEEKEND,
    bracket_credit,
)

log = logging.getLogger("vigil_risk.backtest.weights")

DROPPED_KEY_PARTS: tuple[str, ...] = ("|OPEN|phoenix_whole:OPEN",)


def fixed_move_samples(gz: pl.DataFrame, moves_z: pl.DataFrame) -> dict[str, np.ndarray]:
    """Reaction-time and EXTENDED / NIGHT whole-interval samples (fixed), without the Phoenix OPEN blocks."""
    s = C.build_samples(gz.head(0), moves_z).z
    return {k: v for k, v in s.items()
            if not k.startswith("gap|") and "gaps_oc" not in k and not any(p in k for p in DROPPED_KEY_PARTS)}


def unit_sigma_frame(tickers: list[str]) -> pl.DataFrame:
    n = len(tickers)
    return pl.DataFrame({"ticker": tickers, "sigma": [1.0] * n, "n_returns": [10_000] * n, "sd_all": [1.0] * n,
                         "sigma_drop_max": [1.0] * n},
                        schema={"ticker": pl.Utf8, "sigma": pl.Float64, "n_returns": pl.UInt32,
                                "sd_all": pl.Float64, "sigma_drop_max": pl.Float64})


@dataclass
class YearModel:
    year: int
    cutoff: date
    model: C.Model
    results: dict[str, C.AssetResult]      # unit sigma: R and U in z units
    fixed_binds: dict[str, list[str]]      # token -> cells where the fixed (2026) reaction sample binds
    n_gap_rows: int


def year_model(year: int, gz: pl.DataFrame, fixed: dict[str, np.ndarray], exits: pl.DataFrame,
               basis: pl.DataFrame, perp_markets: pl.DataFrame, collateral: list[C.Collateral],
               groups: dict[str, str], kappa_u: dict[str, float] | None = None,
               kappa_h: dict[str, float] | None = None) -> YearModel:
    cutoff = date(year, 1, 1)
    cut = gz.filter(pl.col("date") < cutoff)
    if cut.height == 0:
        raise C.CalibrationError(f"no gaps before {cutoff}")
    s = C.build_samples(cut, pl.DataFrame(schema={"ticker": pl.Utf8, "ts_utc": pl.Datetime("ms", "UTC"),
                                                  "z": pl.Float64, "group": pl.Utf8, "source": pl.Utf8,
                                                  "phase": pl.Utf8, "horizon_min": pl.Int32})).z
    samples = C.SampleSet({**fixed, **s})
    n_gaps = {t: int(n) for t, n in cut.group_by("ticker").len().iter_rows()}
    model = C.Model(samples, C.ExitBook(exits), basis, perp_markets, unit_sigma_frame(sorted(groups)), n_gaps,
                    groups, kappa_u=kappa_u, kappa_h=kappa_h)
    results, binds = {}, {}
    for c in collateral:
        res = model.calibrate(c)
        if not res.listed:
            raise C.CalibrationError(f"{c.token} is not listed: {res.listing_reason}")
        results[c.token] = res
        cells = [f"OPEN.R.{lvl}" for lvl in model.levels if f"OPEN.{lvl}" not in res.floor_bound]
        for lvl, p in model.levels.items():
            ru = C.reaction_z(samples, res.group, "OPEN", p, "up").z
            wu = C.whole_z(samples, res.group, "OPEN", model.whole_levels[lvl], "up").z
            if ru > wu:
                cells.append(f"OPEN.U.{lvl}")
        binds[c.token] = cells
    return YearModel(year, cutoff, model, results, binds, cut.height)


def _scaled(d: dict[str, dict[str, dict[str, float]]], s: float) -> dict[str, dict[str, dict[str, float]]]:
    return {layer: {row: {lvl: v * s for lvl, v in lv.items()} for row, lv in rows.items()} for layer, rows in d.items()}


def daily_table(ym: YearModel, token: str, sigma: float) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    """(W[4, 3, 2], WH[4, 2], HM[4]) as fractions, from `Model._table` at this sigma (kappa layer, OPEN row as the
    weekday level). Rows: weekday, WEEKEND, EVENT, EVENT+WEEKEND (cellwise min; margin: the max)."""
    W, WH, HM, _ = daily_table_full(ym, token, sigma)
    return W, WH, HM


def daily_table_full(ym: YearModel, token: str, sigma: float
                     ) -> tuple[np.ndarray, np.ndarray, np.ndarray, np.ndarray]:
    """daily_table plus HMM[4], the hedge margin at the maintenance level (the program's top-up trigger)."""
    if not (np.isfinite(sigma) and sigma > 0):
        raise C.CalibrationError(f"{token}: sigma {sigma}")
    res = ym.results[token]
    r2 = replace(res, R=_scaled(res.R, sigma), U=_scaled(res.U, sigma), sigma=sigma, paths={})
    table, rf = ym.model._table(r2, "kappa")
    rows = {r["row"]: r for r in table["rows"]}
    W = np.zeros((N_ROWS, 3, 2))
    WH = np.zeros((N_ROWS, 2))
    HM = np.zeros(N_ROWS)
    HMM = np.zeros(N_ROWS)
    for idx, name in ((ROW_WEEKDAY, "OPEN"), (ROW_WEEKEND, "WEEKEND"), (ROW_EVENT, "EVENT")):
        for k in range(3):
            W[idx, k, INIT] = rows[name]["tiers"][k]["initial"] / 1e4
            W[idx, k, MAINT] = rows[name]["tiers"][k]["maintenance"] / 1e4
        WH[idx, INIT] = rows[name]["hedged"]["initial"] / 1e4
        WH[idx, MAINT] = rows[name]["hedged"]["maintenance"] / 1e4
        HM[idx] = rf[name]["hedged"]["initial"]["hedge_margin"]
        HMM[idx] = rf[name]["hedged"]["maintenance"]["hedge_margin"]
    W[ROW_EVENT_WEEKEND] = np.minimum(W[ROW_WEEKEND], W[ROW_EVENT])
    WH[ROW_EVENT_WEEKEND] = np.minimum(WH[ROW_WEEKEND], WH[ROW_EVENT])
    HM[ROW_EVENT_WEEKEND] = max(HM[ROW_WEEKEND], HM[ROW_EVENT])
    HMM[ROW_EVENT_WEEKEND] = max(HMM[ROW_WEEKEND], HMM[ROW_EVENT])
    return W, WH, HM, HMM


def flat_tables(n: int, w: float, spread: float) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    """Regime A: one weight at all times; maintenance = w + spread (capped at 1); no hedge relief."""
    if not 0.0 <= w <= 1.0:
        raise ValueError(f"flat weight {w}")
    W = np.zeros((n, N_ROWS, 3, 2))
    W[..., INIT] = w
    W[..., MAINT] = min(w + spread, 1.0)
    return W, np.zeros((n, N_ROWS, 2)), np.zeros((n, N_ROWS))


def capacity_series(W: np.ndarray, hours: np.ndarray, v_ref: float) -> np.ndarray:
    """Initial credit per dollar at v_ref, per day, weighted by the hours spent on each row that day.

    hours[t, r]: hours of day t (its session and the dark interval after its close) spent on row r.
    """
    n = W.shape[0]
    cap = np.zeros(n)
    for t in range(n):
        h = hours[t]
        tot = h.sum()
        if tot <= 0:
            raise ValueError(f"day {t}: no hours")
        cap[t] = sum(h[r] * bracket_credit(tuple(W[t, r, :, INIT]), v_ref) / v_ref  # type: ignore[arg-type]
                     for r in range(N_ROWS) if h[r] > 0) / tot
    return cap


def time_average(cap: np.ndarray, hours: np.ndarray) -> float:
    tot = hours.sum(axis=1)
    return float((cap * tot).sum() / tot.sum())


def match_flat_weight(target_capacity: float) -> float:
    """The flat initial weight with the same average capacity: capacity of a flat table is w itself (every tier
    and row equal); rounded down to a whole bp so A never lends more than C on average."""
    if not 0.0 <= target_capacity <= 1.0:
        raise ValueError(f"capacity {target_capacity}")
    return float(np.floor(target_capacity * 1e4) / 1e4)


def summary_of_year_models(yms: dict[int, YearModel]) -> list[dict[str, Any]]:
    """z-quantiles per year and token (the out-of-sample calibration record)."""
    out = []
    for y, ym in sorted(yms.items()):
        for tok, r in sorted(ym.results.items()):
            row: dict[str, Any] = {"year": y, "token": tok, "n_gap_rows_before": ym.n_gap_rows,
                                   "fixed_sample_binds": ";".join(ym.fixed_binds[tok])}
            for rname in ("OPEN", "WEEKEND", "EVENT"):
                for lvl in ("maintenance", "initial"):
                    row[f"R_z_{rname}_{lvl}"] = r.R["kappa"][rname][lvl]
                    row[f"U_z_{rname}_{lvl}"] = r.U["kappa"][rname][lvl]
            row["samples_weekend_initial"] = r.choice["WEEKEND.gap.initial"].key
            row["method_weekend_initial"] = r.choice["WEEKEND.gap.initial"].method
            row["method_event_initial"] = r.choice["EVENT.gap.initial"].method
            out.append(row)
    return out
