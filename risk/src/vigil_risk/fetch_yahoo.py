"""Yahoo Finance v8 chart fetcher with a raw-JSON cache.

Endpoint (public, no key): https://query1.finance.yahoo.com/v8/finance/chart/{TICKER}
  daily : interval=1d, period1=2012-01-01, events=div,split, includeAdjustedClose=true
  hourly: interval=1h, includePrePost=true, as far back as Yahoo serves (730 days at most, probed downward)
  5 min : interval=5m, includePrePost=true, last 60 days (59 requested, the limit is exclusive)

Yahoo's daily OHLC in this endpoint is split-adjusted and NOT dividend-adjusted; `adjclose` is both.
`gaps.ensure_split_adjusted` checks that claim on every split event instead of trusting it.
Raw responses are cached under risk/data/raw/yahoo/<interval>/<TICKER>.json with the request and fetch time.
"""
from __future__ import annotations

import json
import logging
from dataclasses import dataclass
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any

import polars as pl

from .http import FetchError, get_json

log = logging.getLogger("vigil_risk.fetch_yahoo")

CHART_URL = "https://query1.finance.yahoo.com/v8/finance/chart/{ticker}"
RISK_ROOT = Path(__file__).resolve().parents[2]
RAW_DIR = RISK_ROOT / "data" / "raw" / "yahoo"
DAILY_START = date(2012, 1, 1)

BAR_SCHEMA: dict[str, pl.DataType] = {
    "ts_utc": pl.Datetime("us", "UTC"),
    "open": pl.Float64,
    "high": pl.Float64,
    "low": pl.Float64,
    "close": pl.Float64,
    "volume": pl.Float64,
}
DAILY_SCHEMA: dict[str, pl.DataType] = {**BAR_SCHEMA, "adjclose": pl.Float64}
EVENT_SCHEMA: dict[str, pl.DataType] = {
    "ts_utc": pl.Datetime("us", "UTC"),
    "kind": pl.Utf8,
    "amount": pl.Float64,  # dividend per share (split-adjusted by Yahoo) or split factor numerator/denominator
}


class SchemaError(ValueError):
    """A loaded frame does not have the expected columns, dtypes or ordering."""


@dataclass(frozen=True)
class ChartData:
    ticker: str
    interval: str
    bars: pl.DataFrame
    events: pl.DataFrame
    meta: dict[str, Any]
    fetched_at: str
    cache_path: Path


def _epoch(d: datetime) -> int:
    return int(d.timestamp())


def _cache_path(ticker: str, interval: str, raw_dir: Path) -> Path:
    return raw_dir / interval / f"{ticker.upper()}.json"


def _request(ticker: str, params: dict[str, str | int]) -> dict[str, Any]:
    body = get_json(CHART_URL.format(ticker=ticker), params=params)
    chart = body.get("chart", {}) if isinstance(body, dict) else {}
    if chart.get("error"):
        raise FetchError(f"Yahoo chart error for {ticker}: {chart['error']}")
    result = chart.get("result") or []
    if not result:
        raise FetchError(f"Yahoo chart returned no result for {ticker} params={params}")
    return body


def fetch_raw(
    ticker: str,
    interval: str,
    *,
    now: datetime | None = None,
    raw_dir: Path = RAW_DIR,
    refresh: bool = False,
) -> Path:
    """Fetch one ticker/interval into the cache (unless cached and refresh is False). Returns the cache path."""
    path = _cache_path(ticker, interval, raw_dir)
    if path.exists() and not refresh:
        log.debug("cache hit %s", path)
        return path
    now = now or datetime.now(UTC)
    path.parent.mkdir(parents=True, exist_ok=True)
    if interval == "1d":
        params: dict[str, str | int] = {
            "period1": _epoch(datetime(DAILY_START.year, DAILY_START.month, DAILY_START.day, tzinfo=UTC)),
            "period2": _epoch(now),
            "interval": "1d",
            "events": "div,split",
            "includeAdjustedClose": "true",
        }
        body = _request(ticker, params)
    elif interval in ("1h", "5m"):
        # Probe downward from the documented maximum until Yahoo accepts the range.
        lookbacks = (729, 700, 600, 365) if interval == "1h" else (59, 55, 30)
        body = {}
        last_exc: Exception | None = None
        for days in lookbacks:
            params = {
                "period1": _epoch(now - timedelta(days=days)),
                "period2": _epoch(now),
                "interval": interval,
                "includePrePost": "true",
                "events": "div,split",
            }
            try:
                body = _request(ticker, params)
                break
            except FetchError as exc:
                last_exc = exc
                log.info("%s %s lookback %dd refused: %s", ticker, interval, days, str(exc)[:160])
        if not body:
            raise FetchError(f"{ticker} {interval}: every lookback refused") from last_exc
    else:
        raise ValueError(f"unsupported interval {interval!r}")
    wrapper = {"fetched_at": now.isoformat(), "url": CHART_URL.format(ticker=ticker), "params": params, "body": body}
    path.write_text(json.dumps(wrapper))
    log.info("fetched %s %s -> %s", ticker, interval, path.name)
    return path


def _bars_from_result(res: dict[str, Any], interval: str) -> pl.DataFrame:
    ts = res.get("timestamp") or []
    quote = (res.get("indicators", {}).get("quote") or [{}])[0]
    cols: dict[str, list[Any]] = {
        "ts_utc": [datetime.fromtimestamp(t, UTC) for t in ts],
        "open": quote.get("open") or [None] * len(ts),
        "high": quote.get("high") or [None] * len(ts),
        "low": quote.get("low") or [None] * len(ts),
        "close": quote.get("close") or [None] * len(ts),
        "volume": [float(v) if v is not None else None for v in (quote.get("volume") or [None] * len(ts))],
    }
    schema = dict(BAR_SCHEMA)
    if interval == "1d":
        adj = (res.get("indicators", {}).get("adjclose") or [{}])[0].get("adjclose") or [None] * len(ts)
        cols["adjclose"] = adj
        schema = dict(DAILY_SCHEMA)
    df = pl.DataFrame(cols, schema=schema, strict=False)
    return df


def _events_from_result(res: dict[str, Any]) -> pl.DataFrame:
    ev = res.get("events") or {}
    rows: list[dict[str, Any]] = []
    for item in (ev.get("dividends") or {}).values():
        rows.append({"ts_utc": datetime.fromtimestamp(int(item["date"]), UTC), "kind": "dividend",
                     "amount": float(item["amount"])})
    for item in (ev.get("splits") or {}).values():
        num, den = float(item["numerator"]), float(item["denominator"])
        rows.append({"ts_utc": datetime.fromtimestamp(int(item["date"]), UTC), "kind": "split",
                     "amount": num / den})
    if not rows:
        return pl.DataFrame(schema=EVENT_SCHEMA)
    return pl.DataFrame(rows, schema=EVENT_SCHEMA).sort("ts_utc")


def validate_bars(df: pl.DataFrame, interval: str, ticker: str = "?") -> pl.DataFrame:
    """Check columns and dtypes, sort, drop duplicate timestamps, and check price sanity. Returns the clean frame."""
    expected = DAILY_SCHEMA if interval == "1d" else BAR_SCHEMA
    for col, dtype in expected.items():
        if col not in df.columns:
            raise SchemaError(f"{ticker} {interval}: missing column {col}")
        if df.schema[col] != dtype:
            raise SchemaError(f"{ticker} {interval}: column {col} has {df.schema[col]}, expected {dtype}")
    n0 = df.height
    df = df.unique(subset="ts_utc", keep="last").sort("ts_utc")
    if df.height != n0:
        log.info("%s %s: dropped %d duplicate timestamps", ticker, interval, n0 - df.height)
    priced = df.filter(pl.col("close").is_not_null())
    bad = priced.filter((pl.col("close") <= 0) | (pl.col("high") < pl.col("low")))
    if bad.height:
        log.warning("%s %s: %d bars with non-positive close or high<low; nulling them", ticker, interval, bad.height)
        mask = (pl.col("close") <= 0) | (pl.col("high") < pl.col("low"))
        df = df.with_columns([pl.when(mask).then(None).otherwise(pl.col(c)).alias(c)
                              for c in ("open", "high", "low", "close")])
    if not df["ts_utc"].is_sorted():
        raise SchemaError(f"{ticker} {interval}: timestamps not sorted after cleaning")
    return df


def load(ticker: str, interval: str, *, raw_dir: Path = RAW_DIR, fetch: bool = True,
         refresh: bool = False) -> ChartData:
    """Load (fetching if needed) one ticker/interval as validated polars frames."""
    path = _cache_path(ticker, interval, raw_dir)
    if fetch:
        path = fetch_raw(ticker, interval, raw_dir=raw_dir, refresh=refresh)
    if not path.exists():
        raise FileNotFoundError(path)
    wrapper = json.loads(path.read_text())
    res = wrapper["body"]["chart"]["result"][0]
    bars = validate_bars(_bars_from_result(res, interval), interval, ticker)
    events = _events_from_result(res)
    if events.schema != EVENT_SCHEMA:
        raise SchemaError(f"{ticker}: events schema {events.schema}")
    return ChartData(ticker=ticker.upper(), interval=interval, bars=bars, events=events,
                     meta=res.get("meta", {}), fetched_at=wrapper["fetched_at"], cache_path=path)


def fetch_universe(tickers: list[str], intervals: tuple[str, ...] = ("1d", "1h", "5m"),
                   refresh: bool = False) -> dict[str, list[str]]:
    """Fetch every ticker and interval into the cache. Returns {ticker: [errors]} for what failed."""
    failures: dict[str, list[str]] = {}
    for t in tickers:
        for iv in intervals:
            try:
                fetch_raw(t, iv, refresh=refresh)
            except FetchError as exc:
                log.error("%s %s failed: %s", t, iv, exc)
                failures.setdefault(t, []).append(f"{iv}: {exc}")
    return failures
