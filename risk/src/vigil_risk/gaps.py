"""Close-to-open gaps on split-adjusted daily prices, and short-interval returns by extended-hours phase.

Definitions
  gap      = (open_t + D_t) / close_{t-1} - 1, where D_t is the cash dividend whose ex-date is t (0 otherwise).
             This is the total-return gap: the scaled-UI multiplier of the stock tokens (spec 4.3) carries the
             dividend, so a holder of the token does not lose it at the ex-date open.
  gap_px   = open_t / close_{t-1} - 1, price only (kept for comparison).
  The interval (t-1 close -> t open) is classified by sessions.classify_interval.
Short-interval returns
  Bars are tagged with their phase (pre, regular, post) from the bar start time. Inside one (date, phase) block
  the close is forward-filled on a regular grid (a bar with no trade keeps the last price, which is what a
  margin engine would see), then non-overlapping h-minute returns are taken. `dark` returns run from the last
  post-market price of one trading day to the first pre-market price of the next: no Yahoo venue prints there.
"""
from __future__ import annotations

import logging
from datetime import date, timedelta

import numpy as np
import polars as pl

from . import sessions as S

log = logging.getLogger("vigil_risk.gaps")

GAP_SCHEMA: dict[str, pl.DataType] = {
    "ticker": pl.Utf8,
    "date": pl.Date,
    "prev_date": pl.Date,
    "interval_type": pl.Utf8,
    "session": pl.Utf8,
    "hours": pl.Float64,
    "prev_early_close": pl.Boolean,
    "prev_close": pl.Float64,
    "open": pl.Float64,
    "close": pl.Float64,
    "dividend": pl.Float64,
    "gap": pl.Float64,
    "gap_px": pl.Float64,
    "ret_oc": pl.Float64,
    "ret_cc": pl.Float64,
}


def daily_with_dates(bars: pl.DataFrame) -> pl.DataFrame:
    """Add the ET trading date of each daily bar and drop rows without open or close."""
    out = (bars.with_columns(pl.col("ts_utc").dt.convert_time_zone("America/New_York").dt.date().alias("date"))
           .filter(pl.col("open").is_not_null() & pl.col("close").is_not_null() & (pl.col("open") > 0))
           .unique(subset="date", keep="last").sort("date"))
    return out


def ensure_split_adjusted(daily: pl.DataFrame, events: pl.DataFrame, ticker: str = "?",
                          tol_log: float = 0.25) -> tuple[pl.DataFrame, pl.DataFrame, list[dict[str, object]]]:
    """Make OHLC split-adjusted, whatever the source did, and report what was found per split.

    For each split of factor f (new shares per old share) with ex-date d, compare r = open_d / close_{d-1}:
    an unadjusted series shows r close to 1/f, an adjusted one shows r close to 1. If unadjusted, every price
    (and dividend) before d is divided by f and volume multiplied by f. Requires `date` (see daily_with_dates).
    Returns (daily, events, audit rows).
    """
    if "date" not in daily.columns:
        raise ValueError("daily frame needs a 'date' column")
    splits = events.filter(pl.col("kind") == "split").with_columns(
        pl.col("ts_utc").dt.convert_time_zone("America/New_York").dt.date().alias("date"))
    audit: list[dict[str, object]] = []
    for d, f in zip(splits["date"].to_list(), splits["amount"].to_list(), strict=True):
        if f <= 0 or abs(np.log(f)) < 1e-9:
            continue
        on = daily.filter(pl.col("date") >= d).head(1)
        before = daily.filter(pl.col("date") < d).tail(1)
        if on.height == 0 or before.height == 0:
            audit.append({"ticker": ticker, "split_date": d, "factor": f, "status": "outside data"})
            continue
        lr = float(np.log(on["open"][0] / before["close"][0]))
        dist_adj, dist_raw = abs(lr), abs(lr + np.log(f))
        if dist_raw < dist_adj and dist_raw < tol_log:
            status = "was unadjusted, adjusted here"
            price_cols = ["open", "high", "low", "close"]
            daily = daily.with_columns(
                [pl.when(pl.col("date") < d).then(pl.col(c) / f).otherwise(pl.col(c)).alias(c) for c in price_cols]
                + [pl.when(pl.col("date") < d).then(pl.col("volume") * f).otherwise(pl.col("volume"))
                   .alias("volume")])
            ev_date = pl.col("ts_utc").dt.convert_time_zone("America/New_York").dt.date()
            events = events.with_columns(
                pl.when((pl.col("kind") == "dividend") & (ev_date < d)).then(pl.col("amount") / f)
                .otherwise(pl.col("amount")).alias("amount"))
        elif dist_adj < tol_log:
            status = "already adjusted"
        else:
            status = "ambiguous (large move on split date)"
            log.warning("%s split %s f=%.4f: open/prev close log ratio %.3f is neither 0 nor -log f", ticker, d, f, lr)
        audit.append({"ticker": ticker, "split_date": d, "factor": f, "log_open_over_prev_close": lr,
                      "status": status})
    return daily, events, audit


def compute_gaps(ticker: str, daily: pl.DataFrame, events: pl.DataFrame) -> pl.DataFrame:
    """One row per trading day with a previous trading day in the data. `daily` must be split-adjusted."""
    if daily.height < 2:
        return pl.DataFrame(schema=GAP_SCHEMA)
    divs = (events.filter(pl.col("kind") == "dividend")
            .with_columns(pl.col("ts_utc").dt.convert_time_zone("America/New_York").dt.date().alias("date"))
            .group_by("date").agg(pl.col("amount").sum().alias("dividend")))
    first, last = daily["date"].min(), daily["date"].max()
    assert isinstance(first, date) and isinstance(last, date)
    cal = S.interval_frame(first + timedelta(days=1), last)
    d = (daily.select("date", "open", "close")
         .with_columns(pl.col("date").shift(1).alias("data_prev_date"), pl.col("close").shift(1).alias("prev_close"))
         .join(cal, on="date", how="inner")
         .join(divs, on="date", how="left")
         .with_columns(pl.col("dividend").fill_null(0.0)))
    mismatch = d.filter(pl.col("data_prev_date") != pl.col("prev_date"))
    if mismatch.height:
        log.warning("%s: %d rows whose previous bar is not the previous trading day (missing days); dropped",
                    ticker, mismatch.height)
    d = d.filter(pl.col("data_prev_date") == pl.col("prev_date"))
    out = d.select(
        pl.lit(ticker).alias("ticker"), "date", "prev_date", "interval_type", "session", "hours", "prev_early_close",
        "prev_close", "open", "close", "dividend",
        ((pl.col("open") + pl.col("dividend")) / pl.col("prev_close") - 1).alias("gap"),
        (pl.col("open") / pl.col("prev_close") - 1).alias("gap_px"),
        (pl.col("close") / pl.col("open") - 1).alias("ret_oc"),
        ((pl.col("close") + pl.col("dividend")) / pl.col("prev_close") - 1).alias("ret_cc"),
    ).cast(GAP_SCHEMA)  # type: ignore[arg-type]
    validate_gaps(out)
    return out


def validate_gaps(df: pl.DataFrame) -> None:
    if dict(df.schema) != GAP_SCHEMA:
        raise ValueError(f"gap frame schema mismatch: {df.schema}")
    if df.filter(pl.col("prev_close") <= 0).height:
        raise ValueError("non-positive previous close in gap frame")
    if df.height and not df["date"].is_sorted():
        raise ValueError("gap frame not sorted by date")
    bad = set(df["interval_type"].unique().to_list()) - {t.value for t in S.IntervalType}
    if bad:
        raise ValueError(f"unknown interval types {bad}")


# ----------------------------------------------------------------------------------------------- intraday

def _day_table(dates: list[date]) -> pl.DataFrame:
    rows = []
    for d in sorted(set(dates)):
        trading = S.is_trading_day(d)
        close_min = (S.close_time(d).hour * 60 + S.close_time(d).minute) if trading else None
        rows.append({"date": d, "trading": trading, "close_min": close_min})
    return pl.DataFrame(rows, schema={"date": pl.Date, "trading": pl.Boolean, "close_min": pl.Int32})


def tag_phases(bars: pl.DataFrame) -> pl.DataFrame:
    """Add et, date, minute-of-day and phase (pre / regular / post / closed) to intraday bars.

    Post-market is taken to run to 20:00 ET on every trading day, early closes included: Yahoo's
    tradingPeriods give 13:00 to 20:00 for the post session of 2024-12-24, 2025-07-03, 2025-11-28, 2026-11-27.
    """
    b = bars.with_columns(pl.col("ts_utc").dt.convert_time_zone("America/New_York").alias("et"))
    b = b.with_columns(pl.col("et").dt.date().alias("date"),
                       (pl.col("et").dt.hour().cast(pl.Int32) * 60 + pl.col("et").dt.minute().cast(pl.Int32))
                       .alias("minute"))
    days = _day_table(b["date"].to_list())
    b = b.join(days, on="date", how="left")
    phase = (pl.when(~pl.col("trading")).then(pl.lit("closed"))
             .when((pl.col("minute") >= 240) & (pl.col("minute") < 570)).then(pl.lit("pre"))
             .when((pl.col("minute") >= 570) & (pl.col("minute") < pl.col("close_min"))).then(pl.lit("regular"))
             .when((pl.col("minute") >= pl.col("close_min")) & (pl.col("minute") < 1200)).then(pl.lit("post"))
             .otherwise(pl.lit("closed")))
    return b.with_columns(phase.alias("phase")).drop("trading")


SPIKE_FLOOR = 0.015
SPIKE_MAD_MULT = 10.0
SPIKE_SIDE = 3


def drop_spikes(tagged: pl.DataFrame, floor: float = SPIKE_FLOOR, mad_mult: float = SPIKE_MAD_MULT,
                side: int = SPIKE_SIDE) -> tuple[pl.DataFrame, int]:
    """Remove isolated bad prints (spike-and-revert) from tagged intraday bars.

    Inside each day (pre, regular and post as one sequence), a print is dropped when (a) the median of the `side` prices before it and the
    median of the `side` prices after it agree within thr/2 (the level did not move: a spike, not a step), and
    (b) the print is more than thr away from the mean of those two medians, in log terms.
    thr = max(floor, mad_mult x the median absolute bar-to-bar log return of the series). At least two neighbours
    are required on each side. A real jump that holds (a step) is never removed; a real move that fully reverts
    within `side` bars is, which is the price of cleaning Yahoo's extended-hours prints (e.g. BABA 2026-11-13
    16:50 ET printed 117.88 between 93.86 and 93.90).
    """
    t = tagged.filter(pl.col("close").is_not_null()).sort("ts_utc")
    lp_all = np.log(t["close"].to_numpy())
    step = np.abs(np.diff(lp_all))
    thr = max(floor, mad_mult * float(np.median(step[step > 0])) if (step > 0).any() else floor)
    keep = np.ones(t.height, dtype=bool)
    keys = t["date"].to_list()  # one sequence per trading day, 04:00 to 20:00, so edge bars of a phase have neighbours
    start = 0
    for i in range(1, t.height + 1):
        if i == t.height or keys[i] != keys[start]:
            lp = lp_all[start:i]
            for j in range(len(lp)):
                before, after = lp[max(0, j - side):j], lp[j + 1:j + 1 + side]
                if len(before) < 2 or len(after) < 2:
                    continue
                mb, ma = float(np.median(before)), float(np.median(after))
                if abs(mb - ma) < thr / 2 and abs(lp[j] - (mb + ma) / 2) > thr:
                    keep[start + j] = False
            start = i
    return t.filter(pl.Series(keep)), int((~keep).sum())


def _prev_interval_type(d: date) -> str:
    return S.classify_interval(S.prev_trading_day(d), d).interval_type.value


def _next_interval_type(d: date) -> str:
    return S.classify_interval(d, S.next_trading_day(d)).interval_type.value


def horizon_returns(ticker: str, bars: pl.DataFrame, bar_minutes: int, horizons_min: tuple[int, ...]) -> pl.DataFrame:
    """Non-overlapping h-minute returns inside each (date, phase) block of pre, regular and post bars.

    Each block is put on a regular grid of `bar_minutes` with the close forward-filled. `interval_type` gives the
    close-to-open interval the bar belongs to: for pre bars the one ending at that day's open, for post bars the
    one starting at that day's close, null for regular bars.
    """
    t = bars if "phase" in bars.columns else tag_phases(bars)
    t = t.filter(pl.col("phase").is_in(["pre", "regular", "post"]) & pl.col("close").is_not_null())
    out_frames: list[pl.DataFrame] = []
    for (d, ph), blk in t.group_by(["date", "phase"], maintain_order=True):
        assert isinstance(d, date)
        blk = blk.sort("minute")
        m0, m1 = int(blk["minute"].min()), int(blk["minute"].max())  # type: ignore[arg-type]
        grid = pl.DataFrame({"minute": np.arange(m0, m1 + 1, bar_minutes, dtype=np.int32)})
        g = grid.join(blk.select("minute", "close"), on="minute", how="left").with_columns(
            pl.col("close").forward_fill())
        px = g["close"].to_numpy()
        if ph == "pre":
            ivt = _prev_interval_type(d)
        elif ph == "post":
            ivt = _next_interval_type(d)
        else:
            ivt = None
        for h in horizons_min:
            k = h // bar_minutes
            if k < 1 or len(px) <= k:
                continue
            idx = np.arange(0, len(px) - k, k)
            r = px[idx + k] / px[idx] - 1.0
            out_frames.append(pl.DataFrame({
                "ticker": ticker, "date": d, "phase": ph, "interval_type": ivt, "horizon_min": h,
                "start_minute": g["minute"].to_numpy()[idx], "ret": r},
                schema={"ticker": pl.Utf8, "date": pl.Date, "phase": pl.Utf8, "interval_type": pl.Utf8,
                        "horizon_min": pl.Int32, "start_minute": pl.Int32, "ret": pl.Float64}))
    if not out_frames:
        return pl.DataFrame(schema={"ticker": pl.Utf8, "date": pl.Date, "phase": pl.Utf8, "interval_type": pl.Utf8,
                                    "horizon_min": pl.Int32, "start_minute": pl.Int32, "ret": pl.Float64})
    return pl.concat(out_frames).filter(pl.col("ret").is_finite())


def dark_returns(ticker: str, bars: pl.DataFrame) -> pl.DataFrame:
    """Return from the last post-market price of trading day t-1 to the first pre-market price of day t."""
    t = (bars if "phase" in bars.columns else tag_phases(bars)).filter(pl.col("close").is_not_null())
    last_post = (t.filter(pl.col("phase") == "post").group_by("date").agg(pl.col("close").sort_by("minute").last()
                                                                           .alias("post_last")))
    first_pre = (t.filter(pl.col("phase") == "pre").group_by("date").agg(pl.col("close").sort_by("minute").first()
                                                                          .alias("pre_first")))
    rows = []
    post_map = dict(zip(last_post["date"].to_list(), last_post["post_last"].to_list(), strict=True))
    for d, p in zip(first_pre["date"].to_list(), first_pre["pre_first"].to_list(), strict=True):
        prev = S.prev_trading_day(d)
        if prev in post_map:
            rows.append({"ticker": ticker, "date": d, "interval_type": _prev_interval_type(d),
                         "ret": p / post_map[prev] - 1.0})
    return pl.DataFrame(rows, schema={"ticker": pl.Utf8, "date": pl.Date, "interval_type": pl.Utf8,
                                      "ret": pl.Float64}).sort("date")
