"""Build the gap dataset for the whole universe: gaps, earnings nights, short-interval and dark returns.

Outputs (risk/out/): gaps.parquet, earnings.parquet, intraday_5m.parquet, intraday_1h.parquet, dark_5m.parquet,
dark_1h.parquet, split_audit.parquet, spike_audit.parquet, coverage.parquet.
"""
from __future__ import annotations

import logging
from datetime import datetime
from pathlib import Path

import polars as pl

from . import earnings as E
from . import fetch_yahoo as FY
from . import gaps as G
from .sessions import ET
from .universe import Underlying, load_universe

log = logging.getLogger("vigil_risk.dataset")

OUT = FY.RISK_ROOT / "out"
HORIZONS_5M: tuple[int, ...] = (5, 15, 30, 60)
HORIZONS_1H: tuple[int, ...] = (60,)


def build_one(u: Underlying, fetch: bool = False) -> dict[str, pl.DataFrame]:
    daily_c = FY.load(u.yahoo, "1d", fetch=fetch)
    daily = G.daily_with_dates(daily_c.bars)
    daily, events, audit = G.ensure_split_adjusted(daily, daily_c.events, u.symbol)
    gaps = G.compute_gaps(u.symbol, daily, events)
    # Drop the fetch day: Yahoo posts that day's dividend events late (SGOV's 2026-12-01 ex-date open showed a
    # -0.33% "gap" that is its monthly dividend), and its close is not final.
    fetch_day = datetime.fromisoformat(daily_c.fetched_at).astimezone(ET).date()
    gaps = gaps.filter(pl.col("date") < fetch_day)
    ern = E.earnings_nights(u.symbol, u.kind, daily)
    nights = (ern.filter(pl.col("night_date").is_not_null())
              .group_by("night_date").agg(pl.col("source").first().alias("earnings_source"),
                                          pl.col("timing").first().alias("earnings_timing"))
              .rename({"night_date": "date"}))
    gaps = (gaps.join(nights, on="date", how="left")
            .with_columns(pl.col("earnings_source").is_not_null().alias("earnings"),
                          pl.lit(u.kind).alias("kind")))
    out: dict[str, pl.DataFrame] = {"gaps": gaps, "earnings": ern,
                                    "split_audit": pl.DataFrame(audit) if audit else pl.DataFrame()}
    spikes: list[dict[str, object]] = []
    for iv, horizons, bar_min in (("5m", HORIZONS_5M, 5), ("1h", HORIZONS_1H, 60)):
        c = FY.load(u.yahoo, iv, fetch=fetch)
        clean, n_spikes = G.drop_spikes(G.tag_phases(c.bars))
        spikes.append({"ticker": u.symbol, "interval": iv, "n_bars": c.bars.height, "n_spikes_dropped": n_spikes})
        out[f"intraday_{iv}"] = G.horizon_returns(u.symbol, clean, bar_min, horizons).with_columns(
            pl.lit(u.kind).alias("kind"))
        out[f"dark_{iv}"] = G.dark_returns(u.symbol, clean).with_columns(pl.lit(u.kind).alias("kind"))
    out["spike_audit"] = pl.DataFrame(spikes)
    first = daily["date"].min()
    out["coverage"] = pl.DataFrame([{
        "ticker": u.symbol, "kind": u.kind, "on_phoenix": u.on_phoenix, "n_tokens": u.n_tokens,
        "first_date": first, "last_date": daily["date"].max(), "n_days": daily.height, "n_gaps": gaps.height,
        "n_earnings_reported": ern.filter(pl.col("source") == "sec_8k_2.02").height,
        "n_earnings_inferred": ern.filter(pl.col("source") == "inferred_volume").height,
        "fetched_at": daily_c.fetched_at}])
    return out


def build_all(out_dir: Path = OUT, fetch: bool = False) -> dict[str, pl.DataFrame]:
    out_dir.mkdir(parents=True, exist_ok=True)
    parts: dict[str, list[pl.DataFrame]] = {}
    for u in load_universe():
        log.info("building %s", u.symbol)
        for k, df in build_one(u, fetch=fetch).items():
            if df.height:
                parts.setdefault(k, []).append(df)
    res = {k: pl.concat(v, how="diagonal_relaxed") for k, v in parts.items()}
    for k, df in res.items():
        df.write_parquet(out_dir / f"{k}.parquet")
        log.info("wrote %s: %d rows", k, df.height)
    return res
