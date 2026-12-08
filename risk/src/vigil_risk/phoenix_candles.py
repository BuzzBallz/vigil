"""Phoenix's own 1-minute candles for every equity perp, cached raw, loaded as validated polars frames.

Endpoint (public, no key, read-only GET; documented at docs.phoenix.trade/api/exchange/get-candles-v2.md):
  markets  https://perp-api.phoenix.trade/v1/view/exchange/markets
  candles  https://perp-api.phoenix.trade/v1/candles_v2/{SYMBOL}?timeframe=1m&from=<ms>&to=<ms>&limit=10000
           (`from` inclusive, `to` exclusive, pages followed through `page.nextCursor`)

Granularity: 1m is the finest timeframe the history serves. On 2026-12-02 the 1s and 5s timeframes returned
no bars for any window probed (1 hour to 90 days back), on both `/v1/candles` and `/v1/candles_v2`.

History: the daily series of each market starts with bars tagged `externalSource` (e.g. "hyperliquid"), a
backfill from another venue; Phoenix's own bars start later (NVDA: 2026-06-10). Only Phoenix's own bars are
fetched at 1m and used: the start of each market's own history is read from its 1d series (first bar without
`externalSource`).

Price used downstream: `markClose`, Phoenix's mark (it stays within about 3 bps of the index in open and
post-market hours, and within 13 bps at night on NVDA [E, our night run of 1 to 2 Dec 2026,
`evidence/night-20261202`]). Trade prices (`close`) are kept.

Cache: risk/data/raw/phoenix/markets.json and risk/data/raw/phoenix/1m/<SYMBOL>.json.gz, each with the request
parameters and fetch time. The fetch end is one fixed instant per run (the start of the current UTC minute), so
every market covers the same right edge; bars not marked `isFinal` are dropped.
"""
from __future__ import annotations

import gzip
import json
import logging
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import polars as pl

from .fetch_yahoo import RISK_ROOT, SchemaError
from .http import get_json

log = logging.getLogger("vigil_risk.phoenix_candles")

API = "https://perp-api.phoenix.trade"
MARKETS_URL = f"{API}/v1/view/exchange/markets"
CANDLES_URL = API + "/v1/candles_v2/{symbol}"
RAW_DIR = RISK_ROOT / "data" / "raw" / "phoenix"
EQUITY_CLASS = "equities"
PAGE_LIMIT = 10_000
DAILY_FROM_MS = 1_700_000_000_000  # 2023-11-14, before any Phoenix equity market existed

CANDLE_SCHEMA: dict[str, pl.DataType] = {
    "ts_utc": pl.Datetime("ms", "UTC"),
    "close": pl.Float64,
    "mark_open": pl.Float64,
    "mark_high": pl.Float64,
    "mark_low": pl.Float64,
    "mark_close": pl.Float64,
    "volume_quote": pl.Float64,
    "trade_count": pl.Int64,
}


class PhoenixDataError(RuntimeError):
    """The Phoenix API answered with something this module cannot use."""


@dataclass(frozen=True)
class MarketCandles:
    symbol: str
    bars: pl.DataFrame
    native_start_ms: int
    fetch_end_ms: int
    fetched_at: str
    cache_path: Path


def fetch_markets(raw_dir: Path = RAW_DIR, refresh: bool = False) -> list[dict[str, Any]]:
    """The market list (cached). Returns the raw list of market objects."""
    path = raw_dir / "markets.json"
    if path.exists() and not refresh:
        body = json.loads(path.read_text())["body"]
    else:
        body = get_json(MARKETS_URL)
        raw_dir.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps({"fetched_at": datetime.now(UTC).isoformat(), "url": MARKETS_URL,
                                    "body": body}))
    if not isinstance(body, list) or not body:
        raise PhoenixDataError(f"{MARKETS_URL}: expected a non-empty list")
    return body


def equity_symbols(markets: list[dict[str, Any]]) -> list[str]:
    """Symbols whose metadata.assetClass is `equities` (single names and ETFs), sorted."""
    out = sorted(str(m["symbol"]) for m in markets if (m.get("metadata") or {}).get("assetClass") == EQUITY_CLASS)
    if not out:
        raise PhoenixDataError("no equity market in the market list")
    return out


def _bars(body: Any, url: str) -> list[dict[str, Any]]:
    if not isinstance(body, dict) or not isinstance(body.get("bars"), list):
        raise PhoenixDataError(f"{url}: no `bars` list in the response")
    return body["bars"]


def native_start_ms(symbol: str, end_ms: int) -> int:
    """Timestamp (ms) of the first daily bar without `externalSource`: where Phoenix's own history begins."""
    url = CANDLES_URL.format(symbol=symbol)
    body = get_json(url, params={"timeframe": "1d", "from": DAILY_FROM_MS, "to": end_ms, "limit": PAGE_LIMIT})
    native = [b for b in _bars(body, url) if not b.get("externalSource")]
    if not native:
        raise PhoenixDataError(f"{symbol}: no daily bar from Phoenix itself")
    return int(min(b["time"] for b in native))


def fetch_market(symbol: str, end_ms: int, raw_dir: Path = RAW_DIR, refresh: bool = False) -> Path:
    """Fetch every 1m bar of `symbol` from its native start to `end_ms` (exclusive). Returns the cache path."""
    path = raw_dir / "1m" / f"{symbol}.json.gz"
    if path.exists() and not refresh:
        return path
    start = native_start_ms(symbol, end_ms)
    url = CANDLES_URL.format(symbol=symbol)
    params: dict[str, str | int] = {"timeframe": "1m", "from": start, "to": end_ms, "limit": PAGE_LIMIT,
                                    "includePartial": "false"}
    bars: list[dict[str, Any]] = []
    pages = 0
    body = get_json(url, params=params)
    while True:
        pages += 1
        bars.extend(_bars(body, url))
        page = body.get("page") or {}
        if not page.get("hasMore"):
            break
        cursor = page.get("nextCursor")
        if not cursor:
            raise PhoenixDataError(f"{symbol}: hasMore without nextCursor after {pages} pages")
        body = get_json(url, params={"cursor": str(cursor)})
    path.parent.mkdir(parents=True, exist_ok=True)
    doc = {"fetched_at": datetime.now(UTC).isoformat(), "url": url, "params": params, "pages": pages,
           "native_start_ms": start, "fetch_end_ms": end_ms, "bars": bars}
    tmp = path.with_suffix(".tmp")
    with gzip.open(tmp, "wt", encoding="utf-8") as fh:
        json.dump(doc, fh)
    tmp.replace(path)
    log.info("%s: %d bars in %d pages from %s", symbol, len(bars), pages,
             datetime.fromtimestamp(start / 1000, UTC).date())
    return path


def fetch_all(refresh: bool = False, raw_dir: Path = RAW_DIR) -> dict[str, str]:
    """Fetch the market list and every equity market's 1m history. Returns {symbol: error} for failures."""
    markets = fetch_markets(raw_dir, refresh=refresh)
    end_ms = (int(datetime.now(UTC).timestamp()) // 60) * 60_000
    failures: dict[str, str] = {}
    for sym in equity_symbols(markets):
        try:
            fetch_market(sym, end_ms, raw_dir=raw_dir, refresh=refresh)
        except (PhoenixDataError, RuntimeError) as exc:
            log.error("%s failed: %s", sym, exc)
            failures[sym] = str(exc)
    return failures


def validate_candles(df: pl.DataFrame, symbol: str) -> pl.DataFrame:
    for col, dtype in CANDLE_SCHEMA.items():
        if col not in df.columns:
            raise SchemaError(f"{symbol}: missing column {col}")
        if df.schema[col] != dtype:
            raise SchemaError(f"{symbol}: column {col} is {df.schema[col]}, expected {dtype}")
    n0 = df.height
    df = df.unique(subset="ts_utc", keep="last").sort("ts_utc")
    if df.height != n0:
        log.info("%s: dropped %d duplicate minutes", symbol, n0 - df.height)
    bad = df.filter(~(pl.col("mark_close") > 0))
    if bad.height:
        log.warning("%s: %d bars with a non-positive or missing mark close dropped", symbol, bad.height)
        df = df.filter(pl.col("mark_close") > 0)
    if df.height == 0:
        raise SchemaError(f"{symbol}: no usable bar")
    return df


def load_market(symbol: str, raw_dir: Path = RAW_DIR) -> MarketCandles:
    path = raw_dir / "1m" / f"{symbol}.json.gz"
    if not path.exists():
        raise FileNotFoundError(path)
    with gzip.open(path, "rt", encoding="utf-8") as fh:
        doc = json.load(fh)
    rows = [b for b in doc["bars"] if b.get("isFinal", True) and not b.get("externalSource")]
    df = pl.DataFrame({
        "ts_utc": [int(b["time"]) for b in rows],
        "close": [b.get("close") for b in rows],
        "mark_open": [b.get("markOpen") for b in rows],
        "mark_high": [b.get("markHigh") for b in rows],
        "mark_low": [b.get("markLow") for b in rows],
        "mark_close": [b.get("markClose") for b in rows],
        "volume_quote": [b.get("volumeQuote") for b in rows],
        "trade_count": [b.get("tradeCount") for b in rows],
    }, schema={"ts_utc": pl.Int64, "close": pl.Float64, "mark_open": pl.Float64, "mark_high": pl.Float64,
               "mark_low": pl.Float64, "mark_close": pl.Float64, "volume_quote": pl.Float64,
               "trade_count": pl.Int64}, strict=False)
    df = df.with_columns(pl.col("ts_utc").cast(pl.Datetime("ms")).dt.replace_time_zone("UTC"))
    return MarketCandles(symbol=symbol, bars=validate_candles(df, symbol),
                         native_start_ms=int(doc["native_start_ms"]), fetch_end_ms=int(doc["fetch_end_ms"]),
                         fetched_at=str(doc["fetched_at"]), cache_path=path)


def cached_symbols(raw_dir: Path = RAW_DIR) -> list[str]:
    return sorted(p.name.removesuffix(".json.gz") for p in (raw_dir / "1m").glob("*.json.gz"))
