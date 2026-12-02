"""Second, shorter experiment: weekday nights on Phoenix's own minute marks (June to December 2026). IN SAMPLE: the
calibration used these candles.

Question: the daily grid treats a weekday night as dark (the whole close-to-open move hits at once, nobody acts).
On the session-aware clock the perp is externally priced all night, so the program can act in reaction time. How
much does the daily grid's simplification cost, i.e. is it conservative?

For every weekday night (close of D to open of D+1, the next calendar day a trading day) of the eight linked perps
with at least 90% of the minutes priced (a missing minute keeps the last mark for at most 5 minutes), an account
sits exactly at the weekday initial limit at the close (debt / value = the effective initial weight at $50k). On the
minute path of the mark, relative to the mark at the close:
  daily-grid view   only the open counts: a maintenance breach if P(open) < w_init / w_maint, a loss to the pool
                    (before bonus and costs) if P(open) < w_init;
  path view         the first minute the account is below maintenance; the keeper hedges the whole position
                    REACTION_MIN minutes later at that minute's mark (afterwards the account is protected); a loss if
                    the mark then is below w_init. The largest adverse move over the reaction window is reported.
"""
from __future__ import annotations

import logging
from datetime import date, timedelta
from typing import Any

import numpy as np
import polars as pl

from .. import sessions as S
from ..phoenix_candles import cached_symbols, load_market
from .engine import INIT, MAINT, ROW_WEEKDAY, bracket_credit

log = logging.getLogger("vigil_risk.backtest.intraday")

REACTION_MIN = 15
FFILL_MIN = 5
MIN_COVERAGE = 0.9
V_REF = 50_000.0


def _night_paths(sym: str) -> list[tuple[date, np.ndarray]]:
    mc = load_market(sym)
    b = mc.bars.select("ts_utc", "mark_close").sort("ts_utc")
    t0, t1 = b["ts_utc"].min(), b["ts_utc"].max()
    grid = pl.DataFrame({"ts_utc": pl.datetime_range(t0, t1, interval="1m", eager=True)}).with_columns(  # type: ignore[arg-type]
        pl.col("ts_utc").cast(pl.Datetime("ms", "UTC")))
    g = grid.join(b, on="ts_utc", how="left").with_columns(pl.col("mark_close").forward_fill(limit=FFILL_MIN))
    ts = g["ts_utc"].to_numpy()
    px = g["mark_close"].to_numpy()
    first, last = g["ts_utc"].min().date(), g["ts_utc"].max().date()  # type: ignore[union-attr]
    out = []
    d = first
    while d < last:
        if S.is_trading_day(d) and S.is_trading_day(d + timedelta(days=1)):
            c = np.datetime64(S.close_dt(d).astimezone(S.UTC).replace(tzinfo=None), "ms")
            o = np.datetime64(S.open_dt(d + timedelta(days=1)).astimezone(S.UTC).replace(tzinfo=None), "ms")
            i0, i1 = np.searchsorted(ts, c), np.searchsorted(ts, o)
            seg = px[i0:i1 + 1]
            n_exp = int((o - c) / np.timedelta64(1, "m")) + 1
            if seg.size == n_exp and np.isfinite(seg).mean() >= MIN_COVERAGE and np.isfinite(seg[0]) \
                    and np.isfinite(seg[-1]):
                seg = pl.Series(seg).forward_fill().to_numpy()
                out.append((d, seg / seg[0]))
        d += timedelta(days=1)
    return out


def run_experiment(world: Any) -> dict[str, pl.DataFrame]:
    """world: a runner.World (for the weekday weights of each date). Returns per-night rows and a summary."""
    from . import market as MK
    syms = set(cached_symbols())
    rows: list[dict[str, Any]] = []
    for tok, und in MK.TOKENS.items():
        perp = und                                   # the eight tokens are linked to the perp of their underlying
        if perp not in syms:
            continue
        g = world.grids[tok].frame
        pos = {d: i for i, d in enumerate(g["date"].to_list())}
        for d, path in _night_paths(perp):
            if d not in pos:
                continue
            W = world.W[tok][pos[d], ROW_WEEKDAY]
            wi = bracket_credit(tuple(W[:, INIT]), V_REF) / V_REF        # type: ignore[arg-type]
            wm = bracket_credit(tuple(W[:, MAINT]), V_REF) / V_REF       # type: ignore[arg-type]
            p_open = float(path[-1])
            breach = np.nonzero(path < wi / wm)[0]
            first = int(breach[0]) if breach.size else -1
            react_px = float(path[min(first + REACTION_MIN, path.size - 1)]) if first >= 0 else None
            worst_after = float(path[first:first + REACTION_MIN + 1].min() / path[first]) - 1 if first >= 0 else None
            rows.append({"token": tok, "night_of": d, "minutes": path.size, "w_init": wi, "w_maint": wm,
                         "open_move": p_open - 1, "path_min_move": float(path.min()) - 1,
                         "daily_breach": p_open < wi / wm, "daily_loss": max(wi - p_open, 0.0),
                         "path_breach": first >= 0, "breach_minute": first,
                         "reaction_move_after_breach": worst_after,
                         "path_loss": max(wi - react_px, 0.0) if react_px is not None else 0.0})
    nights = pl.DataFrame(rows)
    if nights.height == 0:
        return {"nights": nights, "summary": pl.DataFrame()}
    summary = nights.group_by("token").agg(
        pl.len().alias("nights"), pl.col("night_of").min().alias("first"), pl.col("night_of").max().alias("last"),
        pl.col("daily_breach").sum().alias("daily_grid_breaches"), pl.col("path_breach").sum().alias("path_breaches"),
        (pl.col("daily_loss") > 0).sum().alias("daily_grid_losses"), (pl.col("path_loss") > 0).sum().alias(
            "path_losses"),
        pl.col("open_move").min().alias("worst_open_move"), pl.col("path_min_move").min().alias("worst_path_move"),
        pl.col("reaction_move_after_breach").min().alias("worst_move_in_reaction_window")).sort("token")
    return {"nights": nights.sort("token", "night_of"), "summary": summary}
