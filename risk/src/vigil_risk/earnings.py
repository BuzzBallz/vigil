"""Earnings dates and the close-to-open interval each one lands in.

Source 1 (reported): SEC EDGAR, free and keyless.
  CIK      https://efts.sec.gov/LATEST/search-index?keysTyped={TICKER}  (exact match on the `tickers` field)
  filings  https://data.sec.gov/submissions/CIK{cik:010d}.json and its older pages (filings.files[])
  An earnings release is an 8-K whose items include 2.02 ("Results of Operations and Financial Condition").
  The EDGAR acceptance timestamp gives the timing: before 09:30 ET -> before the open (bmo), at or after the close
  -> after the close (amc), in between -> during market hours (dmh). The earnings night is the close-to-open
  interval that contains the acceptance instant; a dmh release has no earnings night (the move is intraday).
  Limits: 8-K 2.02 is also filed for pre-announcements and restatements (a few extra nights); an 8-K can be
  accepted minutes after the press release (same interval in practice). Foreign private issuers file 6-K with
  no item codes, so they get no reported dates.
Source 2 (inferred, labelled `inferred_volume`), for names with no 8-K 2.02 history:
  candidate earnings day D = a trading day whose volume is at least VOLUME_RATIO x the median volume of the
  previous 50 trading days, keeping greedily the highest ratios with at least MIN_SPACING trading days between
  picks; the earnings night is the interval ending at D's open. This rule selects on activity, which correlates
  with large moves, so inferred nights are biased toward large gaps and the rest toward small ones.
"""
from __future__ import annotations

import json
import logging
from datetime import UTC, date, datetime
from pathlib import Path
from typing import Any

import numpy as np
import polars as pl

from . import sessions as S
from .fetch_yahoo import RISK_ROOT
from .http import FetchError, get_json

log = logging.getLogger("vigil_risk.earnings")

RAW_SEC = RISK_ROOT / "data" / "raw" / "sec"
EFTS = "https://efts.sec.gov/LATEST/search-index"
SUBMISSIONS = "https://data.sec.gov/submissions/{name}"
VOLUME_RATIO = 3.0
MIN_SPACING = 40
EARNINGS_SCHEMA: dict[str, pl.DataType] = {
    "ticker": pl.Utf8,
    "accepted_et": pl.Datetime("us", "America/New_York"),
    "timing": pl.Utf8,          # bmo / amc / dmh / closed-day / inferred
    "night_date": pl.Date,      # the trading day whose OPEN ends the earnings interval (null for dmh)
    "source": pl.Utf8,          # sec_8k_2.02 / inferred_volume
}


def _cached_json(path: Path, url: str, params: dict[str, str | int] | None = None, refresh: bool = False) -> Any:
    if path.exists() and not refresh:
        return json.loads(path.read_text())
    body = get_json(url, params=params)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"fetched_at": datetime.now(UTC).isoformat(), "url": url, "params": params,
                                "body": body}))
    return {"body": body}


def resolve_cik(ticker: str, refresh: bool = False) -> int | None:
    doc = _cached_json(RAW_SEC / "cik" / f"{ticker}.json", EFTS, {"keysTyped": ticker}, refresh)
    body = doc["body"] if "body" in doc else doc
    for hit in body.get("hits", {}).get("hits", []):
        tick = [t.strip() for t in str(hit["_source"].get("tickers") or "").split(",")]
        if ticker.upper() in tick:
            return int(hit["_id"])
    log.warning("%s: no EDGAR entity with this exact ticker", ticker)
    return None


def _filings(cik: int, refresh: bool = False) -> pl.DataFrame:
    name = f"CIK{cik:010d}.json"
    doc = _cached_json(RAW_SEC / "submissions" / name, SUBMISSIONS.format(name=name), None, refresh)
    body = doc["body"] if "body" in doc else doc
    pages = [body["filings"]["recent"]]
    for f in body["filings"].get("files", []):
        if f.get("filingTo", "9999") >= "2011-06-01":
            sub = _cached_json(RAW_SEC / "submissions" / f["name"], SUBMISSIONS.format(name=f["name"]), None, refresh)
            pages.append(sub["body"] if "body" in sub else sub)
    rows: list[dict[str, str]] = []
    for p in pages:
        for form, items, acc in zip(p["form"], p["items"], p["acceptanceDateTime"], strict=True):
            rows.append({"form": form, "items": items or "", "accepted": acc})
    return pl.DataFrame(rows, schema={"form": pl.Utf8, "items": pl.Utf8, "accepted": pl.Utf8})


def classify_release(accepted_utc: datetime) -> tuple[str, date | None]:
    """Timing label and the trading day whose open ends the earnings interval."""
    t = accepted_utc.astimezone(S.ET)
    d = t.date()
    if S.is_trading_day(d):
        if t < S.open_dt(d):
            return "bmo", d
        if t < S.close_dt(d):
            return "dmh", None
        return "amc", S.next_trading_day(d)
    return "closed-day", S.next_trading_day(d)


def sec_earnings(ticker: str, refresh: bool = False) -> pl.DataFrame:
    try:
        cik = resolve_cik(ticker, refresh)
        if cik is None:
            return pl.DataFrame(schema=EARNINGS_SCHEMA)
        f = _filings(cik, refresh)
    except FetchError as exc:
        log.error("%s: EDGAR unreachable: %s", ticker, exc)
        return pl.DataFrame(schema=EARNINGS_SCHEMA)
    f = f.filter(pl.col("form").is_in(["8-K", "8-K/A"]) & pl.col("items").str.contains("2.02", literal=True)
                 & (pl.col("form") == "8-K"))
    rows = []
    for acc in f["accepted"].to_list():
        ts = datetime.fromisoformat(acc.replace("Z", "+00:00"))
        if ts.year < 2011:
            continue
        timing, night = classify_release(ts)
        rows.append({"ticker": ticker, "accepted_et": ts.astimezone(S.ET), "timing": timing, "night_date": night,
                     "source": "sec_8k_2.02"})
    out = pl.DataFrame(rows, schema=EARNINGS_SCHEMA) if rows else pl.DataFrame(schema=EARNINGS_SCHEMA)
    # One release per night: an amended or duplicate 8-K the same night counts once.
    return out.unique(subset=["night_date", "timing"], keep="first").sort("accepted_et")


def inferred_earnings(ticker: str, daily: pl.DataFrame, ratio: float = VOLUME_RATIO,
                      spacing: int = MIN_SPACING) -> pl.DataFrame:
    """Volume-spike candidate earnings nights. `daily` needs date and volume, sorted by date."""
    d = daily.select("date", "volume").sort("date").with_columns(
        (pl.col("volume") / pl.col("volume").shift(1).rolling_median(50, min_samples=30)).alias("vr"))
    vr = d["vr"].to_numpy()
    dates = d["date"].to_list()
    order = np.argsort(-np.nan_to_num(vr, nan=-1.0))
    picked: list[int] = []
    for i in order:
        if not np.isfinite(vr[i]) or vr[i] < ratio:
            break
        if all(abs(int(i) - j) >= spacing for j in picked):
            picked.append(int(i))
    rows = [{"ticker": ticker, "accepted_et": None, "timing": "inferred", "night_date": dates[i],
             "source": "inferred_volume"} for i in sorted(picked)]
    return pl.DataFrame(rows, schema=EARNINGS_SCHEMA) if rows else pl.DataFrame(schema=EARNINGS_SCHEMA)


def earnings_nights(ticker: str, kind: str, daily: pl.DataFrame, refresh: bool = False) -> pl.DataFrame:
    """Reported nights from EDGAR 8-K 2.02 from the first such filing on; the volume rule (labelled
    `inferred_volume`) for the part of the price history before it, or for all of it when the name files none
    (foreign private issuers). ETFs have no earnings and return an empty frame.
    """
    if kind == "etf":
        return pl.DataFrame(schema=EARNINGS_SCHEMA)
    rep = sec_earnings(ticker, refresh)
    inf = inferred_earnings(ticker, daily)
    if rep.height:
        first = rep["accepted_et"].min()
        assert isinstance(first, datetime)
        inf = inf.filter(pl.col("night_date") < first.date())
    if inf.height:
        log.info("%s: %d reported releases, %d inferred nights before the first one", ticker, rep.height, inf.height)
    return pl.concat([rep, inf]).sort("night_date")
