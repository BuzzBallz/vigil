"""Up-gap tails, tabulated exactly like the down gaps of notebook 01 (per ticker x bucket, pooled raw, pooled z).

The margin of a short hedge must survive a rally, so the calibration needs the upper tail of the same
close-to-open gaps. Method: the down-tail machinery of `stats` and `tails` is applied to the negated gap
(-gap, -z_gap), and every quantile-like field is negated back, so `up_q99` is the 1% UPPER quantile of the gap
(a positive number) and `up_worst` the largest rally. `gpd_xi` is the shape of the upper tail.
"""
from __future__ import annotations

import logging

import polars as pl

from .stats import per_ticker_table, pooled_table

log = logging.getLogger("vigil_risk.upgaps")

SIGNED = ("q95", "q99", "q995", "q999", "es99", "worst", "gpd_threshold", "gpd_q99", "gpd_q99_mild",
          "gpd_q99_severe", "gpd_q999", "gpd_q999_mild", "gpd_q999_severe", "gpd_es99")
UNSIGNED = ("n", "median_abs", "gpd_n_exceed", "gpd_xi", "gpd_xi_lo", "gpd_xi_hi", "worst_date", "worst_ticker")


def _flip(df: pl.DataFrame) -> pl.DataFrame:
    exprs = [(-pl.col(c).cast(pl.Float64)).alias(f"up_{c}") for c in SIGNED if c in df.columns]
    exprs += [pl.col(c).alias(f"up_{c}") for c in UNSIGNED if c in df.columns]
    keep = [c for c in df.columns if c not in SIGNED and c not in UNSIGNED]
    return df.select(*keep, *exprs)


def negated(g: pl.DataFrame) -> pl.DataFrame:
    cols = [(-pl.col("gap")).alias("gap")]
    if "z_gap" in g.columns:
        cols.append((-pl.col("z_gap")).alias("z_gap"))
    return g.with_columns(cols)


def up_tables(g: pl.DataFrame, n_boot_ticker: int = 200, n_boot_pooled: int = 500) -> dict[str, pl.DataFrame]:
    """g: gaps with group and z_gap (stats.add_group_columns). Returns per_ticker, pooled_raw, pooled_z."""
    ng = negated(g)
    per = _flip(per_ticker_table(ng, n_boot=n_boot_ticker))
    raw = _flip(pooled_table(ng, "gap", n_boot=n_boot_pooled))
    z = _flip(pooled_table(ng.filter(pl.col("z_gap").is_not_null()), "z_gap", n_boot=n_boot_pooled))
    return {"per_ticker": per, "pooled_raw": raw, "pooled_z": z}
