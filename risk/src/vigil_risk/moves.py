"""Short-horizon moves by exit session, on Phoenix's own candles and on the stock's own prints, z-scored.

Sources
  phoenix   1-minute mark closes of every Phoenix equity perp (`phoenix_candles`), Phoenix's own history only.
  yahoo     5-minute stock bars with pre- and post-market (gap dataset `intraday_5m.parquet`, 59 days).
  dark      last post-market print to first pre-market print (gap dataset `dark_1h.parquet`, 2 years): the whole
            20:00 to 04:00 window as the stock data sees it.

Phoenix moves
  Minutes are put on a regular 1-minute grid; a missing minute keeps the last mark for at most FFILL_LIMIT_MIN
  minutes, after which the series breaks. Each minute is labelled with the program's exit clock (`exit_clock`).
  A block is a run of consecutive minutes with the same session and sub-phase and no break. Inside a block,
  non-overlapping h-minute returns are taken from the block start: r = mark[t+h] / mark[t] - 1.
  `night_of` names the evening a NIGHT minute belongs to (the local date, minus one day before 04:00).

Standardisation (all sources)
  z = r / sigma, with sigma the standard deviation of the 60 daily close-to-close total returns up to and
  including the last regular close before the start of the move (at least 40 returns), from `gaps.parquet`.
  This is the trailing 60-day daily standard deviation of the risk model's design, without look-ahead.
"""
from __future__ import annotations

import logging
from datetime import date, timedelta

import numpy as np
import polars as pl

from . import exit_clock as XC
from . import sessions as S
from .phoenix_candles import MarketCandles, cached_symbols, load_market
from .stats import group_expr
from .tails import summarize

log = logging.getLogger("vigil_risk.moves")

FFILL_LIMIT_MIN = 5
HORIZONS_MIN: tuple[int, ...] = (5, 15, 60)
SIGMA_WINDOW = 60
SIGMA_MIN = 40
MIN_NIGHT_MINUTES = 60   # a night counts in the coverage when it has at least this many priced minutes

MOVE_SCHEMA: dict[str, pl.DataType] = {
    "ticker": pl.Utf8, "source": pl.Utf8, "session": pl.Utf8, "sub": pl.Utf8, "horizon_min": pl.Int32,
    "ts_utc": pl.Datetime("ms", "UTC"), "local_date": pl.Date, "night_of": pl.Date, "ret": pl.Float64,
}


class MovesError(ValueError):
    """Input data for the move tables is missing or malformed."""


# ------------------------------------------------------------------------------------------------- sigma

def sigma_table(gaps: pl.DataFrame) -> pl.DataFrame:
    """(ticker, date, close_ts_utc, sigma): sd of the 60 daily total returns ending at `date` (inclusive)."""
    need = {"ticker", "date", "ret_cc"}
    if not need <= set(gaps.columns):
        raise MovesError(f"gaps frame lacks {need - set(gaps.columns)}")
    g = (gaps.select("ticker", "date", "ret_cc").sort("ticker", "date")
         .with_columns(pl.col("ret_cc").rolling_std(SIGMA_WINDOW, min_samples=SIGMA_MIN).over("ticker")
                       .alias("sigma")))
    closes = [S.close_dt(d).astimezone(S.UTC) for d in g["date"].to_list()]
    return (g.with_columns(pl.Series("close_ts_utc", closes).cast(pl.Datetime("ms", "UTC")))
            .select("ticker", "date", "close_ts_utc", "sigma").sort("close_ts_utc"))


def sigma_asof(sig: pl.DataFrame, calib_date: date) -> pl.DataFrame:
    """(ticker, sigma, n_returns, sigma_date): each ticker's sigma at `calib_date` and how many returns it has."""
    s = sig.filter(pl.col("date") <= calib_date).sort("ticker", "date")
    last = s.group_by("ticker").agg(pl.col("sigma").last(), pl.col("date").last().alias("sigma_date"),
                                    pl.len().alias("n_returns"))
    return last.sort("ticker")


def attach_z(moves: pl.DataFrame, sig: pl.DataFrame) -> pl.DataFrame:
    """Add sigma (as of the last close at or before ts_utc) and z = ret / sigma."""
    m = moves.sort("ts_utc")
    # Both sides are sorted by time above (sigma_table sorts by close_ts_utc); polars cannot verify it with `by`.
    out = m.join_asof(sig.select("ticker", "close_ts_utc", "sigma"), left_on="ts_utc", right_on="close_ts_utc",
                      by="ticker", strategy="backward", check_sortedness=False)
    return out.with_columns((pl.col("ret") / pl.col("sigma")).alias("z")).drop("close_ts_utc")


# ------------------------------------------------------------------------------------------------- phoenix

def phoenix_moves(mc: MarketCandles, horizons: tuple[int, ...] = HORIZONS_MIN) -> pl.DataFrame:
    """Non-overlapping h-minute mark returns inside each session block of one market."""
    b = mc.bars.select("ts_utc", "mark_close")
    t0, t1 = b["ts_utc"].min(), b["ts_utc"].max()
    grid = pl.DataFrame({"ts_utc": pl.datetime_range(t0, t1, interval="1m", eager=True)})  # type: ignore[arg-type]
    grid = grid.with_columns(pl.col("ts_utc").cast(pl.Datetime("ms", "UTC")))
    g = grid.join(b, on="ts_utc", how="left").with_columns(
        pl.col("mark_close").forward_fill(limit=FFILL_LIMIT_MIN).alias("px"))
    g = XC.label_frame(g)
    key = pl.col("session") + pl.col("sub").fill_null("")
    brk = pl.col("px").is_null() | (key != key.shift(1)) | pl.col("px").shift(1).is_null()
    g = (g.with_columns(brk.fill_null(True).cum_sum().alias("block"))
         .filter(pl.col("px").is_not_null())
         .with_columns(pl.int_range(pl.len()).over("block").alias("i")))
    night_of = (pl.when(pl.col("minute") < XC.EXTENDED_START_MIN)
                .then(pl.col("local_date") - pl.duration(days=1)).otherwise(pl.col("local_date")))
    g = g.with_columns(pl.when(pl.col("session") == "NIGHT").then(night_of).otherwise(None).alias("night_of"))
    frames = []
    for h in horizons:
        s = g.filter(pl.col("i") % h == 0).with_columns(pl.col("px").shift(-1).over("block").alias("px_next"),
                                                         pl.col("i").shift(-1).over("block").alias("i_next"))
        s = s.filter(pl.col("i_next") == pl.col("i") + h)
        frames.append(s.select(pl.lit(mc.symbol).alias("ticker"), pl.lit("phoenix").alias("source"), "session",
                               "sub", pl.lit(h, pl.Int32).alias("horizon_min"), "ts_utc", "local_date",
                               "night_of", (pl.col("px_next") / pl.col("px") - 1).alias("ret")))
    out = pl.concat(frames).cast(MOVE_SCHEMA)  # type: ignore[arg-type]
    return pl.concat([out, _whole_blocks(mc.symbol, g)]).filter(pl.col("ret").is_finite())


# Nominal length (minutes) of each session window whose whole-interval move is measured, and the share of it a
# block must cover to count. OPEN 09:30-16:00, EXTENDED pre 04:00-09:30 (the longer extended window), NIGHT
# 20:00-04:00. Blocks cut by a data gap, or the 13:00 early-close OPEN, fall below the share and are left out.
WHOLE_WINDOWS: dict[tuple[str, str], int] = {("OPEN", ""): 390, ("EXTENDED", "pre"): 330, ("NIGHT", ""): 480}
WHOLE_MIN_SHARE = 0.9


def _whole_blocks(symbol: str, g: pl.DataFrame) -> pl.DataFrame:
    """Move from the first to the last priced minute of each OPEN, pre-market and NIGHT block (horizon_min = 0)."""
    blocks = (g.group_by("block").agg(pl.col("session").first(), pl.col("sub").first(),
                                      pl.col("ts_utc").first(), pl.col("local_date").first(),
                                      pl.col("night_of").first(), pl.col("px").first().alias("p0"),
                                      pl.col("px").last().alias("p1"), pl.len().alias("n")))
    keep = pl.lit(False)
    for (sess, sub), minutes in WHOLE_WINDOWS.items():
        cond = (pl.col("session") == sess) & (pl.col("sub").fill_null("") == sub)
        keep = keep | (cond & (pl.col("n") >= int(WHOLE_MIN_SHARE * minutes)))
    b = blocks.filter(keep).sort("ts_utc")
    return b.select(pl.lit(symbol).alias("ticker"), pl.lit("phoenix_whole").alias("source"), "session", "sub",
                    pl.lit(0, pl.Int32).alias("horizon_min"), "ts_utc", "local_date", "night_of",
                    (pl.col("p1") / pl.col("p0") - 1).alias("ret")).cast(MOVE_SCHEMA)  # type: ignore[arg-type]


def phoenix_coverage(mc: MarketCandles) -> dict[str, object]:
    g = XC.label_frame(mc.bars.select("ts_utc"))
    nights = (g.filter(pl.col("session") == "NIGHT")
              .with_columns(pl.when(pl.col("minute") < XC.EXTENDED_START_MIN)
                            .then(pl.col("local_date") - pl.duration(days=1)).otherwise(pl.col("local_date"))
                            .alias("night_of"))
              .group_by("night_of").len().filter(pl.col("len") >= MIN_NIGHT_MINUTES))
    first, last = nights["night_of"].min(), nights["night_of"].max()
    return {"ticker": mc.symbol, "n_minutes": mc.bars.height,
            "first_minute_utc": str(mc.bars["ts_utc"].min()), "last_minute_utc": str(mc.bars["ts_utc"].max()),
            "n_nights": nights.height, "first_night": first, "last_night": last}


def all_phoenix_moves(symbols: list[str] | None = None) -> tuple[pl.DataFrame, pl.DataFrame]:
    """Moves and coverage for every cached market."""
    syms = symbols if symbols is not None else cached_symbols()
    if not syms:
        raise MovesError("no Phoenix candles cached: run scripts/fetch_phoenix.py")
    moves, cov = [], []
    for sym in syms:
        mc = load_market(sym)
        moves.append(phoenix_moves(mc))
        cov.append(phoenix_coverage(mc))
    return pl.concat(moves), pl.DataFrame(cov, infer_schema_length=None).sort("ticker")


# ------------------------------------------------------------------------------------------------- yahoo

def yahoo_moves(intraday_5m: pl.DataFrame) -> pl.DataFrame:
    """Gap dataset 5-minute horizon returns relabelled to the exit clock (pre/post -> EXTENDED, regular -> OPEN)."""
    need = {"ticker", "date", "phase", "horizon_min", "start_minute", "ret"}
    if not need <= set(intraday_5m.columns):
        raise MovesError(f"intraday frame lacks {need - set(intraday_5m.columns)}")
    r = intraday_5m.filter(pl.col("horizon_min").is_in(list(HORIZONS_MIN)))
    local = (pl.col("date").cast(pl.Datetime("ms")) + pl.duration(minutes=pl.col("start_minute")))
    r = r.with_columns(local.dt.replace_time_zone("America/New_York", ambiguous="earliest",
                                                  non_existent="null").dt.convert_time_zone("UTC")
                       .alias("ts_utc"))
    r = r.filter(pl.col("ts_utc").is_not_null())
    session = (pl.when(pl.col("phase") == "regular").then(pl.lit("OPEN")).otherwise(pl.lit("EXTENDED")))
    sub = pl.when(pl.col("phase") == "regular").then(pl.lit(None, pl.Utf8)).otherwise(pl.col("phase"))
    out = r.select("ticker", pl.lit("yahoo").alias("source"), session.alias("session"), sub.alias("sub"),
                   pl.col("horizon_min").cast(pl.Int32), "ts_utc", pl.col("date").alias("local_date"),
                   pl.lit(None, pl.Date).alias("night_of"), "ret")
    return out.cast(MOVE_SCHEMA)  # type: ignore[arg-type]


YAHOO_PRE_HOURS = 5   # hourly pre-market bars start 04:00 to 08:00: the move from 04:00 to 09:00


def yahoo_pre_whole(intraday_1h: pl.DataFrame) -> pl.DataFrame:
    """Whole pre-market move of the stock from its hourly bars (04:00 to 09:00 ET, days with all 5 hours)."""
    need = {"ticker", "date", "phase", "horizon_min", "start_minute", "ret"}
    if not need <= set(intraday_1h.columns):
        raise MovesError(f"hourly frame lacks {need - set(intraday_1h.columns)}")
    pre = intraday_1h.filter((pl.col("phase") == "pre") & (pl.col("horizon_min") == 60))
    d = (pre.group_by("ticker", "date").agg(((pl.col("ret") + 1).product() - 1).alias("ret"), pl.len().alias("n"),
                                             pl.col("start_minute").min().alias("m0"))
         .filter((pl.col("n") == YAHOO_PRE_HOURS) & (pl.col("m0") == 240)))
    local = pl.col("date").cast(pl.Datetime("ms")) + pl.duration(minutes=240)
    d = d.with_columns(local.dt.replace_time_zone("America/New_York", ambiguous="earliest", non_existent="null")
                       .dt.convert_time_zone("UTC").alias("ts_utc")).filter(pl.col("ts_utc").is_not_null())
    out = d.select("ticker", pl.lit("yahoo1h_whole").alias("source"), pl.lit("EXTENDED").alias("session"),
                   pl.lit("pre").alias("sub"), pl.lit(0, pl.Int32).alias("horizon_min"), "ts_utc",
                   pl.col("date").alias("local_date"), pl.lit(None, pl.Date).alias("night_of"), "ret")
    return out.cast(MOVE_SCHEMA).sort("ticker", "ts_utc")  # type: ignore[arg-type]


def dark_moves(dark_1h: pl.DataFrame) -> pl.DataFrame:
    """Whole-window dark returns of weekday nights, stamped at the previous trading day's close (for sigma)."""
    d = dark_1h.filter(pl.col("interval_type") == "overnight")
    prev = [S.close_dt(S.prev_trading_day(x)).astimezone(S.UTC) for x in d["date"].to_list()]
    out = d.with_columns(pl.Series("ts_utc", prev).cast(pl.Datetime("ms", "UTC")))
    out = out.select("ticker", pl.lit("dark").alias("source"), pl.lit("NIGHT").alias("session"),
                     pl.lit("whole_window").alias("sub"), pl.lit(0, pl.Int32).alias("horizon_min"), "ts_utc",
                     pl.col("date").alias("local_date"),
                     pl.col("date").map_elements(S.prev_trading_day, return_dtype=pl.Date).alias("night_of"), "ret")
    return out.cast(MOVE_SCHEMA)  # type: ignore[arg-type]


# ------------------------------------------------------------------------------------------------- tables

def _row(keys: dict[str, object], r: np.ndarray, z: np.ndarray) -> dict[str, object]:
    out: dict[str, object] = dict(keys)
    for name, x in (("raw", r), ("z", z)):
        x = x[np.isfinite(x)]
        dn = summarize(x, n_boot=0)
        up = summarize(-x, n_boot=0)
        out[f"{name}_n"] = dn.n
        for k in ("q99", "q999", "es99", "worst", "gpd_xi", "gpd_q999"):
            out[f"{name}_down_{k}"] = getattr(dn, k)
            v = getattr(up, k)
            out[f"{name}_up_{k}"] = (None if v is None else (v if k == "gpd_xi" else -v))
    return out


def summary_table(m: pl.DataFrame, by: list[str]) -> pl.DataFrame:
    """Down and up tails of raw and z moves grouped by `by` (columns of `m`)."""
    rows = []
    for keys, d in m.group_by(by, maintain_order=True):
        rows.append(_row(dict(zip(by, keys, strict=True)), d["ret"].to_numpy(),
                         d["z"].to_numpy() if "z" in d.columns else np.array([])))
    return pl.DataFrame(rows, infer_schema_length=None).sort(by)


def phase_label() -> pl.Expr:
    """'OPEN', 'EXTENDED_pre', 'EXTENDED_post', 'NIGHT', 'WEEKEND', or 'NIGHT_whole_window'."""
    return (pl.when(pl.col("sub").is_not_null()).then(pl.col("session") + "_" + pl.col("sub"))
            .otherwise(pl.col("session"))).alias("phase")


def matched_night_dates(pm: pl.DataFrame) -> pl.DataFrame:
    """(ticker, night_of) where Phoenix has the post-market before, the night, and the pre-market after.

    The pre-market after the night of D is on the next calendar day (NIGHT only runs before a trading day).
    """
    night = pm.filter(pl.col("session") == "NIGHT").select("ticker", "night_of").unique()
    post = (pm.filter(pl.col("sub") == "post").select("ticker", pl.col("local_date").alias("night_of")).unique())
    pre = (pm.filter(pl.col("sub") == "pre")
           .select("ticker", (pl.col("local_date") - pl.duration(days=1)).cast(pl.Date).alias("night_of")).unique())
    return night.join(post, on=["ticker", "night_of"]).join(pre, on=["ticker", "night_of"]).sort("ticker", "night_of")


def same_dates_frame(pm: pl.DataFrame, md: pl.DataFrame | None = None) -> pl.DataFrame:
    """Moves of the post-market, night and pre-market around each matched night only.

    `md` defaults to the matched nights of `pm` itself; pass Phoenix's matched nights to restrict another
    source (the stock's own pre/post-market prints) to the same dates.
    """
    md = matched_night_dates(pm) if md is None else md
    night = pm.filter(pl.col("session") == "NIGHT").join(md, on=["ticker", "night_of"])
    post = (pm.filter(pl.col("sub") == "post").drop("night_of")
            .join(md, left_on=["ticker", "local_date"], right_on=["ticker", "night_of"])
            .with_columns(pl.col("local_date").alias("night_of")))
    pre = (pm.filter(pl.col("sub") == "pre").drop("night_of")
           .with_columns((pl.col("local_date") - pl.duration(days=1)).cast(pl.Date).alias("night_of"))
           .join(md, on=["ticker", "night_of"]))
    cols = list(MOVE_SCHEMA) + [c for c in ("sigma", "z") if c in pm.columns]
    return pl.concat([night.select(cols), post.select(cols), pre.select(cols)])


def with_group(df: pl.DataFrame) -> pl.DataFrame:
    return df.with_columns(group_expr())


def next_day(d: date) -> date:
    return d + timedelta(days=1)
