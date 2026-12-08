"""Group the gap dataset and summarize the down tail of each group (tables for the notebook and the report).

Groups of close-to-open intervals ("bucket"):
  overnight_ex_earn   weekday nights that are not earnings nights
  weekend_ex_earn     Friday-to-Monday intervals that are not earnings nights
  holiday_ex_earn     intervals containing a weekday exchange holiday, not earnings nights
  closed_long_ex_earn weekend + holiday (the exit clock's WEEKEND session), not earnings nights
  earnings            earnings nights (reported or inferred), whatever the interval type
  all                 every interval
Standardized gaps: gap / sigma_60, where sigma_60 is the standard deviation of the 60 previous daily
close-to-close total returns (strictly before the interval, so no look-ahead). This is the unit in which a
jump allowance J = k * sigma can be pooled across names.
"""
from __future__ import annotations

import logging

import numpy as np
import polars as pl

from .tails import summarize

log = logging.getLogger("vigil_risk.stats")

BUCKETS: dict[str, pl.Expr] = {
    "overnight_ex_earn": (pl.col("interval_type") == "overnight") & ~pl.col("earnings"),
    "weekend_ex_earn": (pl.col("interval_type") == "weekend") & ~pl.col("earnings"),
    "holiday_ex_earn": (pl.col("interval_type") == "holiday") & ~pl.col("earnings"),
    "closed_long_ex_earn": pl.col("interval_type").is_in(["weekend", "holiday"]) & ~pl.col("earnings"),
    "earnings": pl.col("earnings"),
    "all": pl.lit(True),
}
ETF_EQUITY = ("SPY", "QQQ")
ETF_LEVERAGED = ("SOXL",)
ETF_RATES_GOLD = ("TLT", "GLD", "SGOV", "BIL")


def group_expr() -> pl.Expr:
    """`group`: single_name / etf_equity / etf_leveraged / etf_rates_gold, from the ticker."""
    return (pl.when(pl.col("ticker").is_in(ETF_EQUITY)).then(pl.lit("etf_equity"))
           .when(pl.col("ticker").is_in(ETF_LEVERAGED)).then(pl.lit("etf_leveraged"))
           .when(pl.col("ticker").is_in(ETF_RATES_GOLD)).then(pl.lit("etf_rates_gold"))
           .otherwise(pl.lit("single_name"))).alias("group")


def add_group_columns(g: pl.DataFrame) -> pl.DataFrame:
    """Add `group` and the standardized gap z_gap = gap / sigma60."""
    g = g.sort(["ticker", "date"]).with_columns(group_expr())
    g = g.with_columns(pl.col("ret_cc").rolling_std(60, min_samples=40).shift(1).over("ticker").alias("sigma60"))
    return g.with_columns((pl.col("gap") / pl.col("sigma60")).alias("z_gap"))


def worst_row(df: pl.DataFrame, col: str = "gap") -> tuple[float | None, str | None, str | None]:
    if df.height == 0:
        return None, None, None
    r = df.sort(col).row(0, named=True)
    return float(r[col]), str(r["date"]), str(r["ticker"])


def summarize_frame(df: pl.DataFrame, col: str, n_boot: int) -> dict[str, object]:
    s = summarize(df[col].drop_nulls().to_numpy(), n_boot=n_boot).as_dict()
    w, wd, wt = worst_row(df.filter(pl.col(col).is_not_null()), col)
    s.update({"worst": w, "worst_date": wd, "worst_ticker": wt})
    return s


def per_ticker_table(g: pl.DataFrame, n_boot: int = 200, buckets: tuple[str, ...] | None = None) -> pl.DataFrame:
    rows: list[dict[str, object]] = []
    names = buckets or tuple(BUCKETS)
    for (ticker,), d in g.group_by(["ticker"], maintain_order=True):
        for b in names:
            sub = d.filter(BUCKETS[b])
            row = {"ticker": ticker, "group": d["group"][0], "bucket": b}
            row.update(summarize_frame(sub, "gap", n_boot))
            rows.append(row)
    return pl.DataFrame(rows, infer_schema_length=None)


def pooled_table(g: pl.DataFrame, col: str = "gap", n_boot: int = 500,
                 group_col: str = "group") -> pl.DataFrame:
    rows: list[dict[str, object]] = []
    for (grp,), d in g.group_by([group_col], maintain_order=True):
        for b, expr in BUCKETS.items():
            sub = d.filter(expr)
            row = {group_col: grp, "bucket": b, "metric": col}
            row.update(summarize_frame(sub, col, n_boot))
            rows.append(row)
    return pl.DataFrame(rows, infer_schema_length=None)


def intraday_table(r: pl.DataFrame, by: list[str], n_boot: int = 0) -> pl.DataFrame:
    """Down-tail summary of short-interval returns grouped by `by` (e.g. group, phase, horizon_min)."""
    rows: list[dict[str, object]] = []
    for keys, d in r.group_by(by, maintain_order=True):
        row: dict[str, object] = dict(zip(by, keys, strict=True))
        s = summarize(d["ret"].to_numpy(), n_boot=n_boot).as_dict()
        row.update({k: s[k] for k in ("n", "median_abs", "q95", "q99", "q995", "q999", "es99", "worst",
                                      "gpd_xi", "gpd_q999")})
        row["up_q999"] = float(np.quantile(d["ret"].to_numpy(), 0.999)) if d.height >= 1000 else None
        rows.append(row)
    return pl.DataFrame(rows, infer_schema_length=None).sort(by)
