"""R07 tier 2 study: JitoSOL, gold (XAUt0), T-bills (USDY). A PROPOSAL: risk-params.json is not touched.

Reads the gitignored cache under risk/data/raw/ and fetches what is missing (read-only public endpoints only, with
the generic client of `vigil_risk.http`): Phoenix 1-minute candles for SOL and GOLD, Phoenix's market list and the
cme_commodities calendar, Yahoo GC=F daily bars, one getAccountInfo per mint on the public Solana RPC, and Jupiter
quotes. Writes risk/out/tier2/: tier2-proposal.json, README.md, token_quotes.csv, move_quantiles.csv,
gold_weekend_crosscheck.csv.

    cd risk && uv run python scripts/tier2_study.py                 # from the cache, fetching what is missing
    cd risk && uv run python scripts/tier2_study.py --refresh-quotes  # a new Jupiter pass (and marks), same candles
"""
from __future__ import annotations

import argparse
import csv
import hashlib
import json
import logging
import math
import sys
import time
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import httpx
import numpy as np
import polars as pl

from vigil_risk import calibrate as C
from vigil_risk import exit_costs as EC
from vigil_risk import fetch_yahoo as Y
from vigil_risk import phoenix_candles as P
from vigil_risk import tier2 as T2
from vigil_risk.http import BACKOFF_S, USER_AGENT, FetchError, get_json

log = logging.getLogger("tier2_study")

RISK = Y.RISK_ROOT
OUT = RISK / "out" / "tier2"
RAW = RISK / "data" / "raw"
QUOTES_RAW = RAW / "jupiter" / "tier2_quotes.json"
MINTS_RAW = RAW / "solana" / "tier2_mints.json"
CAL_RAW = P.RAW_DIR / "calendars" / "cme_commodities.json"
PASS_FILE = OUT / "perp_pass_20261203T001349Z.json"
PARAMS = RISK / "out" / "risk-params.json"

USDC = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"
QUOTE_URL = "https://lite-api.jup.ag/swap/v1/quote"
RPC_URL = "https://api.mainnet-beta.solana.com"
SLIPPAGE_BPS = 50
SIZES_USD: tuple[int, ...] = (1_000, 10_000, 100_000, 1_000_000)
BUY_PROBE_USD = 1_000
JUP_SPACING_S = 1.2
REFINE_POINTS = 8
CAP_ROUND_USD = 1_000
COMPARE_TOKEN = "NVDAx"

TOKENS: dict[str, dict[str, Any]] = {
    "JitoSOL": {"mint": "J1toso1uCk3RLmjorhTtrVwY9HJ7X8V9yYac6Y7kGCPn", "class": "StakedSol", "perp": "SOL",
                "valuation": "RateTimesIndex (stake-pool rate x SOL index)"},
    "XAUt0": {"mint": "AymATz4TCL9sWNEEV9Kvyz45CHVhDZ6kUgjTJPzLpU9P", "class": "Gold", "perp": "GOLD",
              "valuation": "PhoenixIndex (GOLD), k = 1 (one troy ounce)"},
    "USDY": {"mint": "A1KLoBrKBde8Ty9qtNQUtq3C2ortoC3u7twggz7sEto6", "class": "TBill", "perp": None,
             "valuation": "none the program can read"},
}
MARK_REFERENCE = {"XAUt0": "GOLD"}   # tokens whose sale is also priced against a Phoenix mark (k = 1)


# ===================================================================================================== fetching

def _now_iso() -> str:
    return datetime.now(UTC).isoformat()


def rpc_mint(mint: str) -> dict[str, Any]:
    """getAccountInfo (jsonParsed) of a mint on the public RPC: read-only, generic User-Agent, retried with backoff."""
    body = {"jsonrpc": "2.0", "id": 1, "method": "getAccountInfo", "params": [mint, {"encoding": "jsonParsed"}]}
    last = ""
    for attempt in range(len(BACKOFF_S) + 1):
        try:
            r = httpx.post(RPC_URL, json=body, headers={"User-Agent": USER_AGENT}, timeout=30.0)
            if r.status_code == 200:
                doc = r.json()
                if doc.get("error"):
                    raise FetchError(f"RPC error for {mint}: {doc['error']}")
                return doc
            last = f"HTTP {r.status_code}"
        except httpx.HTTPError as exc:
            last = f"{type(exc).__name__}: {exc}"
        log.warning("getAccountInfo %s attempt %d: %s", mint, attempt + 1, last)
        if attempt < len(BACKOFF_S):
            time.sleep(BACKOFF_S[attempt])
    raise FetchError(f"getAccountInfo {mint} failed: {last}")


def load_mints(refresh: bool) -> dict[str, Any]:
    if MINTS_RAW.exists() and not refresh:
        return json.loads(MINTS_RAW.read_text())
    doc = {"fetched_at": _now_iso(), "url": RPC_URL, "accounts": {}}
    for tok, cfg in TOKENS.items():
        doc["accounts"][tok] = rpc_mint(cfg["mint"])
        time.sleep(0.5)
    MINTS_RAW.parent.mkdir(parents=True, exist_ok=True)
    MINTS_RAW.write_text(json.dumps(doc))
    return doc


def mint_facts(doc: dict[str, Any]) -> dict[str, dict[str, Any]]:
    out = {}
    for tok, raw in doc["accounts"].items():
        v = raw["result"]["value"]
        if v is None:
            raise T2.Tier2Error(f"{tok}: mint account not found")
        info = v["data"]["parsed"]["info"]
        out[tok] = {"owner_program": v["owner"], "decimals": int(info["decimals"]),
                    "mint_authority": info.get("mintAuthority"), "freeze_authority": info.get("freezeAuthority"),
                    "extensions": [e.get("extension") for e in info.get("extensions") or []],
                    "supply_ui": int(info["supply"]) / 10 ** int(info["decimals"]),
                    "slot": raw["result"]["context"]["slot"]}
    return out


def load_calendar(refresh: bool) -> dict[str, Any]:
    if CAL_RAW.exists() and not refresh:
        return json.loads(CAL_RAW.read_text())
    url = "https://phoenixcdn.trade/calendars/cme_commodities.json"
    doc = {"fetched_at": _now_iso(), "url": url, "body": get_json(url)}
    CAL_RAW.parent.mkdir(parents=True, exist_ok=True)
    CAL_RAW.write_text(json.dumps(doc))
    return doc


def latest_mark(symbol: str) -> dict[str, Any]:
    """The most recent 1-minute bar's mark of a Phoenix perp (partial bar allowed), with its time."""
    now_ms = int(time.time() * 1000)
    url = P.CANDLES_URL.format(symbol=symbol)
    body = get_json(url, params={"timeframe": "1m", "from": now_ms - 10 * 60_000, "to": now_ms + 60_000,
                                 "limit": 20, "includePartial": "true"})
    bars = [b for b in body.get("bars", []) if b.get("markClose")]
    if not bars:
        raise T2.Tier2Error(f"{symbol}: no recent bar with a mark")
    b = max(bars, key=lambda x: int(x["time"]))
    return {"symbol": symbol, "bar_time_utc": datetime.fromtimestamp(int(b["time"]) / 1000, UTC).isoformat(),
            "mark_close": float(b["markClose"]), "read_at_utc": _now_iso(), "is_final": b.get("isFinal")}


def jup_quote(in_mint: str, out_mint: str, amount: int) -> dict[str, Any]:
    time.sleep(JUP_SPACING_S)
    params: dict[str, str | int] = {"inputMint": in_mint, "outputMint": out_mint, "amount": amount,
                                    "slippageBps": SLIPPAGE_BPS}
    rec: dict[str, Any] = {"request": {"url": QUOTE_URL, "params": params}, "ts_utc": _now_iso()}
    try:
        rec["response"] = get_json(QUOTE_URL, params=params)
    except FetchError as exc:
        rec["error"] = str(exc)[:500]
    return rec


def _sell_amount(usd: float, price: float, decimals: int) -> int:
    return math.floor(usd / price * 10 ** decimals)


def fetch_quotes(mints: dict[str, dict[str, Any]]) -> dict[str, Any]:
    """One Jupiter pass: per token a $1k purchase (for the mid), sales at $1k to $1M sized at the purchase price,
    and, when the $100k sale fails the listing limit, sales on a geometric grid inside the crossing bracket."""
    doc: dict[str, Any] = {"fetched_at": _now_iso(), "endpoint": QUOTE_URL, "slippage_bps": SLIPPAGE_BPS,
                           "tokens": {}}
    for tok, cfg in TOKENS.items():
        dec = mints[tok]["decimals"]
        t: dict[str, Any] = {"mint": cfg["mint"], "decimals": dec, "sells": [], "refine": []}
        t["buy"] = jup_quote(USDC, cfg["mint"], BUY_PROBE_USD * 10 ** 6)
        t["buy"]["usd_target"] = BUY_PROBE_USD
        if "response" not in t["buy"]:
            raise T2.Tier2Error(f"{tok}: the ${BUY_PROBE_USD} purchase quote failed: {t['buy'].get('error')}")
        buy_px = BUY_PROBE_USD / (int(t["buy"]["response"]["outAmount"]) / 10 ** dec)
        if tok in MARK_REFERENCE:
            t["mark"] = latest_mark(MARK_REFERENCE[tok])
        for usd in SIZES_USD:
            q = jup_quote(cfg["mint"], USDC, _sell_amount(usd, buy_px, dec))
            q["usd_target"] = usd
            t["sells"].append(q)
        if tok in MARK_REFERENCE:
            t["mark_after"] = latest_mark(MARK_REFERENCE[tok])
        doc["tokens"][tok] = t
        rows = quote_rows(tok, t)
        pts = [(r["notional_usd"], r["cost_bps"]) for r in rows if r["side"] == "sell" and r["cost_bps"] is not None]
        lim = T2.max_size_within(pts, C.LISTING_MAX_COST_BPS) if pts else None
        if lim is not None and lim.bracket is not None:
            (s0, _), (s1, _) = lim.bracket
            for usd in np.geomspace(s0, s1, REFINE_POINTS + 2)[1:-1]:
                usd_r = float(round(usd / 100) * 100)
                q = jup_quote(cfg["mint"], USDC, _sell_amount(usd_r, buy_px, dec))
                q["usd_target"] = usd_r
                t["refine"].append(q)
        log.info("%s: %d sale quotes, %d refinement quotes", tok, len(t["sells"]), len(t["refine"]))
    QUOTES_RAW.parent.mkdir(parents=True, exist_ok=True)
    QUOTES_RAW.write_text(json.dumps(doc))
    return doc


# ===================================================================================================== quotes -> costs

def _labels(resp: dict[str, Any]) -> str:
    return " > ".join(r["swapInfo"]["label"] for r in resp.get("routePlan", []))


def quote_rows(tok: str, t: dict[str, Any]) -> list[dict[str, Any]]:
    """Every quote of a token as a flat row with its costs. The reference for the decisions is `cost_bps`: the
    higher of the cost vs the mid of the $1k purchase and sale, and (XAUt0) the cost vs the GOLD mark."""
    dec = t["decimals"]
    buy = t["buy"]["response"]
    buy_px = BUY_PROBE_USD / (int(buy["outAmount"]) / 10 ** dec)
    sell1k = next(q for q in t["sells"] if q["usd_target"] == SIZES_USD[0])
    if "response" not in sell1k:
        raise T2.Tier2Error(f"{tok}: the $1k sale quote failed: {sell1k.get('error')}")
    s = sell1k["response"]
    sell_px = (int(s["outAmount"]) / 1e6) / (int(s["inAmount"]) / 10 ** dec)
    mid = T2.mid_price(sell_px, buy_px)
    mark = None
    if "mark" in t:
        mark = min(t["mark"]["mark_close"], t.get("mark_after", t["mark"])["mark_close"])
    rows = [{"token": tok, "kind": "probe", "side": "buy", "usd_target": BUY_PROBE_USD,
             "qty": int(buy["outAmount"]) / 10 ** dec, "usdc": BUY_PROBE_USD, "price": buy_px, "mid": mid,
             "mark": mark, "notional_usd": BUY_PROBE_USD, "cost_vs_mid_bps": (buy_px / mid - 1) * C.BPS,
             "cost_vs_mark_bps": None if mark is None else (buy_px / mark - 1) * C.BPS,
             "cost_bps": None, "price_impact_pct": buy.get("priceImpactPct"), "route": _labels(buy),
             "context_slot": buy.get("contextSlot"), "ts_utc": t["buy"]["ts_utc"], "error": ""}]
    for kind, qs in (("grid", t["sells"]), ("refine", t["refine"])):
        for q in qs:
            base = {"token": tok, "kind": kind, "side": "sell", "usd_target": q["usd_target"], "mid": mid,
                    "mark": mark, "ts_utc": q["ts_utc"]}
            if "response" not in q:
                rows.append({**base, "qty": int(q["request"]["params"]["amount"]) / 10 ** dec, "usdc": None,
                             "price": None, "notional_usd": None, "cost_vs_mid_bps": None, "cost_vs_mark_bps": None,
                             "cost_bps": None, "price_impact_pct": None, "route": "", "context_slot": None,
                             "error": q.get("error", "")})
                continue
            r = q["response"]
            qty = int(r["inAmount"]) / 10 ** dec
            out = int(r["outAmount"]) / 1e6
            c_mid = T2.sale_cost_bps(qty, out, mid)
            c_mark = None if mark is None else T2.sale_cost_bps(qty, out, mark)
            ref = mid if c_mark is None or c_mid >= c_mark else mark
            rows.append({**base, "qty": qty, "usdc": out, "price": out / qty, "notional_usd": qty * ref,
                         "cost_vs_mid_bps": c_mid, "cost_vs_mark_bps": c_mark,
                         "cost_bps": c_mid if c_mark is None else max(c_mid, c_mark),
                         "price_impact_pct": r.get("priceImpactPct"), "route": _labels(r),
                         "context_slot": r.get("contextSlot"), "error": ""})
    return rows


# ===================================================================================================== inputs

def perp_pass(path: Path) -> dict[str, Any]:
    """Sale and purchase costs vs mark by size, the band and flags of each market, from the one measured pass."""
    d = json.loads(path.read_text())
    if d.get("errors") or d.get("missing"):
        raise T2.Tier2Error(f"{path.name}: errors {d.get('errors')} missing {d.get('missing')}")
    out: dict[str, Any] = {"utc": d["utc"], "file": path.name, "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
                           "markets": {}}
    for sym, m in d["markets"].items():
        cost: dict[str, dict[int, float]] = {"sell": {}, "buy": {}}
        for q in m["quotes"]:
            v = q["sim"]["view"]
            if q["sim"].get("err") or v["outcome"] != "accepted" or v["filled_base_lots"] != v["requested_base_lots"]:
                raise T2.Tier2Error(f"{sym} {q['side']} ${q['usd']}: not a full fill")
            cost[q["side"]][int(q["usd"])] = float(v["cost_vs_mark_bps"])
        out["markets"][sym] = {"cost_bps": cost, "band_bps": float(m["pam"]["after_hours_radius_bps"]),
                               "asset_flags": int(m["pam"]["asset_flags"]), "internal": bool(m["pam"]["internal"]),
                               "mark_usd": float(m["pam"]["mark_usd"])}
    return out


def market_params(markets: list[dict[str, Any]], symbol: str) -> dict[str, Any]:
    m = next((x for x in markets if x["symbol"] == symbol), None)
    if m is None:
        raise T2.Tier2Error(f"{symbol}: not in Phoenix's market list")
    lev = max(float(t["maxLeverage"]) for t in m["leverageTiers"])
    meta = m.get("metadata") or {}
    return {"max_leverage": lev, "taker_fee_bps": float(m["takerFee"]) * C.BPS,
            "maintenance_share_of_initial": float(m["riskFactors"]["maintenance"]) / 100,
            "asset_class": meta.get("assetClass"), "calendar": (meta.get("calendar") or {}).get("id"),
            "calendar_sha256": (meta.get("calendar") or {}).get("contentSha256")}


# ===================================================================================================== class study

def summarize_bars(mc: P.MarketCandles, grid: pl.DataFrame) -> dict[str, Any]:
    return {"source": f"Phoenix 1m candles {mc.symbol} (mark close), {P.CANDLES_URL.format(symbol=mc.symbol)}",
            "first_utc": str(mc.bars["ts_utc"].min()), "last_utc": str(mc.bars["ts_utc"].max()),
            "bars": mc.bars.height, "grid_minutes": grid.height, "active_minutes": int(grid["active"].sum()),
            "priced_active_minutes": int(grid["ok"].sum()),
            "blocks": int(grid.filter(pl.col("ok"))["block"].n_unique()), "fetched_at": mc.fetched_at}


def quantile_rows(name: str, x: np.ndarray, levels: dict[str, float]) -> list[dict[str, Any]]:
    out = []
    for lvl, p in levels.items():
        for side in ("down", "up"):
            q = T2.quantile(x, p, side, name)
            out.append({"sample": name, "level_name": lvl, "p": p, "side": side, "value_bps": q.value * C.BPS,
                        "method": q.method, "n": q.n})
    return out


def exit_inputs(perp: dict[str, Any], mp: dict[str, Any], beta: float, T: int,
                band_rows: tuple[str, ...]) -> tuple[T2.ExitInputs, dict[str, Any]]:
    fee = mp["taker_fee_bps"]
    sell = perp["cost_bps"]["sell"]
    lam, raw = T2.perp_lambdas(sell, fee)
    lam_rt = T2.round_trip(sell[C.HEDGE_COST_SIZE_USD], fee)
    lev = mp["max_leverage"]
    band_lev = 1.0 / lev            # calibrate's derivation
    band_meas = perp["band_bps"] / C.BPS
    band = max(band_lev, band_meas) if band_rows else 0.0
    ex = T2.ExitInputs(lam_perp={row: lam for row in C.ROWS}, lam_rt=lam_rt, beta=beta, T=T / C.BPS,
                       band={row: band for row in band_rows}, mm_short=0.5 / lev)
    info = {"fee_bps": fee, "lambda_perp_bps": [v * C.BPS for v in lam],
            "lambda_perp_raw_bps": [v * C.BPS for v in raw],
            "lambda_rule": "calibrate.perp_tier_lambdas on the sale costs at $1k, $10k, $100k + fee; "
                           "tier 2 = 10 x the $100k cost [A]",
            "lambda_round_trip_bps": lam_rt * C.BPS, "round_trip_rule": "2 x ($100k sale + fee), as calibrate",
            "round_trip_sell_plus_buy_bps": (max(sell[100_000], 0) + max(perp["cost_bps"]["buy"][100_000], 0)
                                             + 2 * fee),
            "max_leverage": lev, "band_bps": band * C.BPS, "band_from_leverage_bps": band_lev * C.BPS,
            "band_measured_bps": perp["band_bps"], "band_rows": list(band_rows),
            "phoenix_mm_short_bps": 0.5 / lev * C.BPS,
            "mm_rule": "0.5 / max leverage, as calibrate (Phoenix riskFactors.maintenance = "
                       f"{mp['maintenance_share_of_initial']:.0%} of initial)"}
    return ex, info


def tables_block(R: T2.Moves, U: T2.Moves, ex: T2.ExitInputs) -> tuple[T2.Tables, dict[str, Any]]:
    t = T2.build_tables(R, U, ex)
    return t, {"weight_table": t.tables["final"], "layers": t.tables, "components_bps": T2.float_components(t),
               "weekday_binding_rows": dict(sorted(t.weekday_binding.items())), "zero_weight_cells": t.zero_cells}


def sensitivity(R: T2.Moves, U: T2.Moves, ex: T2.ExitInputs, perp: dict[str, Any], fee: float,
                alt_beta: float | None) -> dict[str, Any]:
    """Final tables under the readings this study did not adopt (reported, not proposed)."""
    out: dict[str, Any] = {}
    sell = perp["cost_bps"]["sell"]
    lam_1m, _ = C.tier_lambdas({s: max(v, 0.0) for s, v in sell.items()}, fee)
    out["lambda_tier2_from_measured_1m"] = T2.build_tables(
        R, U, T2.ExitInputs({r: lam_1m for r in C.ROWS}, ex.lam_rt, ex.beta, ex.T, ex.band, ex.mm_short)
    ).tables["final"]
    rt_sb = (max(sell[100_000], 0) + max(perp["cost_bps"]["buy"][100_000], 0) + 2 * fee) / C.BPS
    out["round_trip_sell_plus_buy"] = T2.build_tables(
        R, U, T2.ExitInputs(ex.lam_perp, rt_sb, ex.beta, ex.T, ex.band, ex.mm_short)).tables["final"]
    if alt_beta is not None:
        out["beta_calibrate_fallback"] = T2.build_tables(
            R, U, T2.ExitInputs(ex.lam_perp, ex.lam_rt, alt_beta, ex.T, ex.band, ex.mm_short)).tables["final"]
    return out


def crosscheck_weekends(gold_closures: pl.DataFrame, yahoo_gaps: pl.DataFrame) -> pl.DataFrame:
    """Phoenix GOLD weekend closures (mark at the last active minute to the first active minute) against the GC=F
    Friday close to Monday-bar open over the same weekends; the difference shows roll jumps and close conventions."""
    ph = (gold_closures.filter(pl.col("kind") == "long")
          .with_columns(pl.col("first_active_utc").dt.convert_time_zone(T2.CAL_TZ).dt.date().alias("_d"))
          .with_columns((pl.col("_d") + pl.duration(days=1)).alias("date_after")).sort("date_after"))
    y = yahoo_gaps.sort("date_after")
    j = ph.join_asof(y, on="date_after", strategy="forward", suffix="_yahoo")
    return j.select(pl.col("last_active_utc").cast(pl.Utf8), pl.col("first_active_utc").cast(pl.Utf8), "minutes",
                    (pl.col("ret") * C.BPS).alias("phoenix_bps"), "date_before", "date_after",
                    pl.col("days").alias("yahoo_days"), (pl.col("ret_yahoo") * C.BPS).alias("yahoo_bps"),
                    ((pl.col("ret_yahoo") - pl.col("ret")) * C.BPS).alias("diff_bps"))


def token_exit_block(tok: str, rows: list[dict[str, Any]]) -> dict[str, Any]:
    sells = [r for r in rows if r["side"] == "sell" and r["kind"] == "grid"]
    by = {int(r["usd_target"]): r for r in sells}
    c100 = by.get(100_000, {}).get("cost_bps")
    ok, reason = T2.listing(c100)
    pts = [(r["notional_usd"], r["cost_bps"]) for r in rows if r["side"] == "sell" and r["cost_bps"] is not None]
    lim = T2.max_size_within(pts, C.LISTING_MAX_COST_BPS)
    return {"cost_bps_by_size": {str(k): v["cost_bps"] for k, v in sorted(by.items())},
            "cost_vs_mid_bps_by_size": {str(k): v["cost_vs_mid_bps"] for k, v in sorted(by.items())},
            "cost_vs_mark_bps_by_size": {str(k): v["cost_vs_mark_bps"] for k, v in sorted(by.items())},
            "errors_by_size": {str(k): v["error"] for k, v in sorted(by.items()) if v["error"]},
            "mid_usd": rows[0]["mid"], "mark_usd": rows[0]["mark"],
            "token_100k_bps": c100, "listing_pass": ok, "listing_reason": reason,
            "max_size_within_250bps": {"size_usd": lim.size_usd, "method": lim.method,
                                       "bracket": lim.bracket}}


# ===================================================================================================== README

def f1(x: float | None) -> str:
    return "n/a" if x is None else f"{x:,.1f}"


def f0(x: float | None) -> str:
    return "n/a" if x is None else f"{x:,.0f}"


def weights_md(table: dict[str, Any]) -> str:
    lines = ["| Row | tier 0 (< $10k) init / maint | tier 1 ($10k-$100k) | tier 2 (> $100k) | hedged |",
             "|---|---|---|---|---|"]
    for r in table["rows"]:
        cells = [f"{t['initial']:,} / {t['maintenance']:,}" for t in r["tiers"]]
        h = r["hedged"]
        lines.append(f"| {r['row']} | " + " | ".join(cells) + f" | {h['initial']:,} / {h['maintenance']:,} |")
    return "\n".join(lines)


def components_md(comp: dict[str, Any], rules: dict[str, str]) -> str:
    lines = [("| Row | Level | R | U (+band) | lambda_perp tiers | beta | T | kappa_u | h unhedged tiers | "
             "h0 (kappa_h) | h hedged | shortfall | hedge margin | R rule |"),
             "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for row in C.ROWS:
        for lvl in ("maintenance", "initial"):
            c = comp[row][lvl]
            lam = " / ".join(f1(v) for v in c["lambda_perp"])
            hs = " / ".join(f1(v) for v in c["haircut_unhedged"])
            lines.append(f"| {row} | {lvl} | {f1(c['R'])} | {f1(c['U'])} (+{f1(c['band'])}) | {lam} | "
                         f"{f1(c['beta'])} | {f1(c['T'])} | {f1(c['kappa_u'])} | {hs} | {f1(c['h0'])} "
                         f"({f1(c['kappa_h'])}) | {f1(c['haircut_hedged'])} | {f1(c['shortfall'])} | "
                         f"{f1(c['hedge_margin'])} | {rules[row]} |")
    return "\n".join(lines)


def quotes_md(rows: list[dict[str, Any]]) -> str:
    lines = [("| Side | Target | Quantity | USDC | Price | Cost vs mid (bps) | Cost vs mark (bps) | Cost used (bps) | "
             "Route | Slot | Time (UTC) |"), "|---|---|---|---|---|---|---|---|---|---|---|"]
    for r in sorted(rows, key=lambda r: (r["side"] != "buy", r["usd_target"])):
        usdc = "n/a" if r["usdc"] is None else f"{r['usdc']:,.2f}"
        price = "n/a" if r["price"] is None else f"{r['price']:,.4f}"
        lines.append(f"| {r['side']} {r['kind']} | ${f0(r['usd_target'])} | {r['qty']:,.6g} | {usdc} | {price}"
                     f" | {f1(r['cost_vs_mid_bps'])} | {f1(r['cost_vs_mark_bps'])} | {f1(r['cost_bps'])} | "
                     f"{r['route'] or short_error(r['error'])} | {r['context_slot'] or ''} | {r['ts_utc'][:19]} |")
    return "\n".join(lines)


def compare_md(proposals: dict[str, dict[str, Any]], ref: dict[str, Any], ref_name: str) -> str:
    lines = [f"| Row (tier 0 and hedged, initial / maintenance) | {ref_name} | " + " | ".join(proposals) + " |",
             "|---|---|" + "---|" * len(proposals)]
    def cell(t: dict[str, Any], i: int) -> str:
        r = t["rows"][i]
        return (f"{r['tiers'][0]['initial']:,} / {r['tiers'][0]['maintenance']:,}; hedged "
                f"{r['hedged']['initial']:,} / {r['hedged']['maintenance']:,}")

    for i, row in enumerate(C.ROWS):
        lines.append(f"| {row} | {cell(ref, i)} | " + " | ".join(cell(t, i) for t in proposals.values()) + " |")
    return "\n".join(lines)


def phoenix_classes(markets: list[dict[str, Any]]) -> str:
    classes = sorted({str(c) for x in markets if (c := (x.get("metadata") or {}).get("assetClass"))})
    none = sorted(x["symbol"] for x in markets if not (x.get("metadata") or {}).get("assetClass"))
    return ", ".join(classes) + (f", and {len(none)} markets with no class ({', '.join(none)})" if none else "")


def short_error(err: str) -> str:
    """The API's message of a failed quote (the part after the status), for a table cell."""
    tail = err.split("-> ", 1)[-1]
    try:
        body = json.loads(tail.split(": ", 1)[1])
        return f"{tail.split(':', 1)[0]}: {body.get('error')} ({body.get('errorCode')})"
    except (IndexError, ValueError, AttributeError):
        return tail[:80]


def compare_text(doc: dict[str, Any]) -> str:
    """Differences against the tier 1 token, row by row, and the components that drive them."""
    ref = doc["comparison"]
    rc = ref["components"]
    lines = []
    for tok in ("JitoSOL", "XAUt0"):
        rows = zip(doc["classes"][tok]["weight_table"]["rows"], ref["weight_table"]["rows"], strict=True)
        pairs = [(r["tiers"][0]["initial"] - q["tiers"][0]["initial"], r["hedged"]["initial"] - q["hedged"]["initial"])
                 for r, q in rows]
        lines.append(f"- {tok} minus {ref['token']}, initial weight, OPEN to EVENT: tier 0 "
                     + ", ".join(f"{a:+,}" for a, _ in pairs) + "; hedged " + ", ".join(f"{b:+,}" for _, b in pairs)
                     + ".")
    j = doc["classes"]["JitoSOL"]["components_bps"]
    g = doc["classes"]["XAUt0"]["components_bps"]
    lines.append(
        f"- R at the initial level: {ref['token']} {f0(rc['OPEN']['R']['initial'])} (OPEN), "
        f"{f0(rc['WEEKEND']['R']['initial'])} (WEEKEND), {f0(rc['EVENT']['R']['initial'])} (EVENT) bps; JitoSOL "
        f"{f0(j['OPEN']['initial']['R'])} in every row; XAUt0 {f0(g['OPEN']['initial']['R'])} on weekdays and "
        f"{f0(g['WEEKEND']['initial']['R'])} on WEEKEND. The unhedged slice follows R.")
    jo, go = j["OPEN"]["initial"], g["OPEN"]["initial"]
    lines.append(
        f"- The hedged slice follows h0 = beta + round trip + T + kappa_h. {ref['token']}: "
        f"{f0(ref['beta_bps'])} + {f0(ref['lambda_perp_round_trip_bps'])} + {ref['liq_bonus_bps']}; JitoSOL: "
        f"{f0(jo['beta'])} + {f0(jo['lambda_round_trip'])} + {f0(jo['T'])}; XAUt0: {f0(go['beta'])} + "
        f"{f0(go['lambda_round_trip'])} + {f0(go['T'])} (bps, before kappa_h). XAUt0's assumed beta and its capped "
        "bonus (a thin token market) put its hedged weight below the tier 1 token's where the up-move is small.")
    return "\n".join(lines)


def readme(doc: dict[str, Any], quotes: dict[str, list[dict[str, Any]]]) -> str:
    j, g, u = doc["classes"]["JitoSOL"], doc["classes"]["XAUt0"], doc["classes"]["USDY"]
    jd, gd = j["data"], g["data"]
    pp = doc["perp_pass"]
    cap = g["deposit_cap_proposal"]
    xc = g["data"]["weekend_crosscheck"]
    yq = {(r["level_name"], r["side"]): r for r in gd["yahoo_weekend_gaps"]["quantiles"]}
    y3 = {(r["level_name"], r["side"]): r for r in gd["yahoo_weekend_gaps"]["quantiles_three_day_only"]}
    sens_j, sens_g = j["sensitivity_final_tables"], g["sensitivity_final_tables"]

    def w(t: dict[str, Any], row: str, k: int, lvl: str) -> int:
        return next(r for r in t["rows"] if r["row"] == row)["tiers"][k][lvl]

    def hw(t: dict[str, Any], row: str, lvl: str) -> int:
        return next(r for r in t["rows"] if r["row"] == row)["hedged"][lvl]

    jt, gt = j["weight_table"], g["weight_table"]
    md = f"""# Tier 2 collateral: parameters and limits (plan item R07)

**Status: proposal.** Nothing here is in `risk/out/risk-params.json` or on chain, and no existing file was changed.
Generated by `risk/scripts/tier2_study.py` at {doc['generated_at_utc'][:19]} UTC from the data listed below; the
numbers in this file and in `tier2-proposal.json` come from the same run.

Labels: [E] executed, [R] read on a primary source, [I] inferred, [A] assumption, [D] decision (here always
[D proposed]: nobody has accepted them yet).

## Summary

| Class | Token | Program today [R] | This proposal |
|---|---|---|---|
| Staked SOL | JitoSOL | Not listable: `list_asset` refuses `RateTimesIndex`; on every equity weekend the two clocks disagree for a 24/7 perp | A weight table (all rows equal). The $100k sale costs {f1(j['token_exit']['token_100k_bps'])} bps, so the listing rule passes. |
| Gold | XAUt0 | Listable as `PhoenixIndex` on the GOLD perp; the CME and NYSE calendars differ for about 5 hours a week | A weight table, and a deposit cap of ${f0(cap['cap_usd'])}: the $100k sale costs {f0(g['token_exit']['token_100k_bps'])} bps, so the listing rule fails at $100k. |
| T-bills | USDY | Not listable: no price source the program can read | No weight table. Exit quotes only. |

## How the numbers are made

The rules are calibrate's (`risk/src/vigil_risk/calibrate.py`), reused through its functions, not copied.
Unhedged haircut h = R + lambda_perp(tier) + beta + T + kappa_u(level). Hedged: h0 = beta + round trip + T +
kappa_h(level), then `hedged_haircut(h0, U + band)`. Weight = 10,000 - ceil(h in bps). Layers `model`, `floor`,
`kappa` and `final` as calibrate; `final` is OPEN, EXTENDED and NIGHT equalised cell by cell and passes
`validate_weight_table` (the program's write invariants). Policy constants are calibrate's: levels q99
(maintenance) and q99.9 (initial); whole-interval levels q95 and q99; kappa unhedged 250 / 500 bps, hedged
150 / 300 bps; T = min(ceil(token $100k sale + 50), 300) bps; listing at $100k within 250 bps; size tiers at
$10k and $100k.

What differs from tier 1, each a [D proposed]:
- R and U on a continuously priced perp: R(L) = max(q_L of the 15-minute down-move, q_wL of the 1-hour
  down-move). The 1-hour move stands in for calibrate's missed-session floor: a 24/7 market has no session to
  miss, and one hour is four missed 15-minute checks. U is the same on the up side.
- The moves are raw returns of the perp's own mark, not z-scores times today's sigma as in tier 1. The tables
  therefore carry the volatility of the sample period, not today's.
- calibrate's direct token sale in OPEN (min with the perp path) is left out. It can only lower a haircut.

Perp exit costs [E, one pass]: `{pp['file']}` (copied here from the measurement pass of {pp['utc']}, Wed 2 Dec
19:13 ET; simulated Hawkeye quotes on mainnet, read-only), cost vs mark in bps, fee excluded. Taker fee
{f1(doc['market_params']['SOL']['taker_fee_bps'])} bps [R, Phoenix market list `takerFee` 0.00035]. Max leverage
{f0(doc['market_params']['SOL']['max_leverage'])}x for SOL and GOLD [R, Phoenix market list].

| Perp | sell $1k | $10k | $100k | $1M | buy $1k | $10k | $100k | $1M | band [E] |
|---|---|---|---|---|---|---|---|---|---|
""" + "\n".join(
        f"| {s} | " + " | ".join(f1(m['cost_bps']['sell'][str(x)]) for x in SIZES_USD) + " | "
        + " | ".join(f1(m['cost_bps']['buy'][str(x)]) for x in SIZES_USD) + f" | {f0(m['band_bps'])} bps |"
        for s, m in pp["markets"].items()) + f"""

## 1. JitoSOL (staked SOL)

**Program today [R].** `ValuationKind::RateTimesIndex` is laid out in `programs/vigil/src/state.rs`, and
`list_asset` refuses it (`instructions/asset_admin.rs`, `ValuationNotSupported`). The calendar is the NYSE one for
the whole pool (`sessions.rs`), and `valuation::combine_clocks` sets `TWO_CLOCK_DISAGREEMENT` when Phoenix's
internal flag differs from `session == WEEKEND`. Phoenix never prices SOL internally (asset_flags
{pp['markets']['SOL']['asset_flags']}, band {f0(pp['markets']['SOL']['band_bps'])} bps [E]), so every equity
weekend and holiday would flag a disagreement: all session rows apply and borrowing is frozen. Because the
proposed rows are equal, the weights would not change, but borrowing would stop every weekend.

**What it would need.** (1) The valuation slice for `RateTimesIndex`: read the Jito stake pool account
(`total_lamports / pool_token_supply`), check it is fresh (updated this epoch) and multiply by the SOL index.
(2) A per-asset clock: for a perp with no calendar, skip the session clock (every row equal) and do not compare
it with Phoenix's flag. (3) The table below.

**Mint [E, getAccountInfo].** Owner {j['mint_facts']['owner_program']} (SPL Token),
{j['mint_facts']['decimals']} decimals, mint
authority {j['mint_facts']['mint_authority']}, freeze authority {j['mint_facts']['freeze_authority']}.

**Data [E].** {jd['moves']['source']}; {jd['moves']['first_utc'][:16]} to {jd['moves']['last_utc'][:16]} UTC,
{jd['moves']['bars']:,} bars, {jd['moves']['priced_active_minutes']:,} priced minutes in {jd['moves']['blocks']}
block(s); {jd['n_15m']:,} non-overlapping 15-minute moves and {jd['n_1h']:,} 1-hour moves. All rows use the same
sample. EVENT does not apply to SOL (no scheduled event): it gets the same values as the other rows.

**beta [A].** 0. The basis between the token's market price and rate x SOL index is not measured. A quote of
JitoSOL -> SOL against the stake pool's own rate, taken at intervals over several days, would measure it.
calibrate's rule for an unmeasured token (worst p1 basis of the measured equity tokens) would give
{f1(j['beta_calibrate_fallback_bps'])} bps; that variant is in the sensitivity block of the JSON.

**Exit [E, one pass].** Reference price: the mid of the $1k purchase and $1k sale quotes
(${j['token_exit']['mid_usd']:,.4f}). There is no mark reference because the stake-pool rate was not read.
T = {j['liq_bonus_bps']} bps.

{quotes_md(quotes['JitoSOL'])}

**Components (bps, final layer before equalisation).** Rows are identical.

{components_md(j['components_bps'], j['row_rules'])}

**Proposed table (final).**

{weights_md(jt)}

## 2. Gold (XAUt0)

**Program today [R].** GOLD is a `PhoenixIndex` perp (entry 20, `asset_id` 0x1_0014; `check_perp_link` locates
it by index and market account). Phoenix prices GOLD on its `cme_commodities` calendar [R, market list and
calendar file]: active Sunday 18:00 to Friday 17:00 New York time, with a daily break from 17:00 to 18:00, plus
date overrides (early closes, Christmas). The program's clock is the NYSE calendar. The two disagree on: Friday
17:00 to 20:00 (Phoenix internal, calendar EXTENDED), Sunday 18:00 to 20:00 (Phoenix external, calendar WEEKEND),
the daily break if Phoenix flags it internal [I], and CME holidays that differ from NYSE ones. In each case
`combine_clocks` applies every session row (so the WEEKEND row binds) and freezes borrowing. This is the
conservative side, so the program could list XAUt0 as it is; borrowing would stop 5 hours a week (Friday 17:00
to 20:00, Sunday 18:00 to 20:00), 9 if the daily break is flagged internal.

**What it would need.** Nothing to value it. A per-asset calendar (or a per-asset WEEKEND definition) would
remove the weekly freezes. A per-asset deposit cap is needed for the size limit below (the `Asset` account has a
cap field [R, docs/collateral-side.md]).

**Mint [E, getAccountInfo].** Owner {g['mint_facts']['owner_program']} (SPL Token),
{g['mint_facts']['decimals']} decimals, mint
authority {g['mint_facts']['mint_authority']}, freeze authority {g['mint_facts']['freeze_authority']}.
The issuer can freeze accounts; the escrow test (criterion 1) has not been simulated for this mint.

**Data [E].**
- Weekday rows: {gd['moves']['source']}; {gd['moves']['first_utc'][:16]} to {gd['moves']['last_utc'][:16]} UTC,
  {gd['moves']['bars']:,} bars, {gd['moves']['priced_active_minutes']:,} priced minutes inside active hours in
  {gd['moves']['blocks']} blocks; {gd['n_15m']:,} 15-minute moves and {gd['n_1h']:,} 1-hour moves. Minutes outside
  active hours are left out: Phoenix keeps trading GOLD there, inside its band ({gd['inactive_minutes_with_bars']:,}
  such minutes with a bar, the mark changed in {gd['inactive_minutes_mark_changed']:,} of them).
- WEEKEND: Yahoo `GC=F` daily bars, {gd['yahoo_weekend_gaps']['first']} to {gd['yahoo_weekend_gaps']['last']},
  {gd['yahoo_weekend_gaps']['n']:,} closures of at least three calendar days (close of the last bar before, open of the
  first bar after). [A] The Monday-dated bar's open is the Sunday 18:00 open, and the Friday bar's close is the
  Friday close (Yahoo may use the settlement price, at 13:30, not the 17:00 last trade). [A] `GC=F` is a
  continuous front-month series: a contract roll over a weekend adds the carry (about 0.5% to 0.8% for two months)
  to that gap. {gd['yahoo_weekend_gaps']['zero_gaps']} gaps are exactly 0 (open equal to the previous close).
  Closures of 4 or 5 days include Thanksgiving, where Yahoo has no bar for sessions CME did hold; they are kept
  (longer intervals, larger moves, the conservative side).
- Cross-check [E]: over the {xc['n']} weekends Phoenix's own GOLD mark covers, the Phoenix weekend move (last
  active minute to first active minute) and the GC=F gap differ by {f0(xc['median_abs_diff_bps'])} bps at the
  median and {f0(xc['max_abs_diff_bps'])} bps at most (`gold_weekend_crosscheck.csv`). The large differences are
  holiday closures, where the Yahoo interval is longer than the closure and holds trading hours (19 June, 3 July,
  Thanksgiving). On the {xc['n_three_day']} plain weekends: {f0(xc['three_day_median_abs_diff_bps'])} bps at the
  median, {f0(xc['three_day_max_abs_diff_bps'])} bps at most (Monday {xc['three_day_max_weekend']}; the GC=F move
  is the larger one, as a December-to-February roll would make it [I]). A 13:30 settlement against a 17:00 last
  price would explain a median difference of this size [I]. Phoenix's largest weekend move in that sample is
  {f0(xc['phoenix_max_abs_bps'])} bps.
- Daily break [E]: {gd['daily_break']['n']} breaks in the Phoenix sample; the move across a break is at most
  {f0(gd['daily_break']['max_abs_bps'])} bps (q95 of the absolute move {f0(gd['daily_break']['q95_abs_bps'])} bps), well inside the weekday R.

WEEKEND quantiles of the GC=F gap: down q99 {f0(yq[('maintenance', 'down')]['value_bps'])} bps
({yq[('maintenance', 'down')]['method']}), q99.9 {f0(yq[('initial', 'down')]['value_bps'])} bps
({yq[('initial', 'down')]['method']}); up q99 {f0(yq[('maintenance', 'up')]['value_bps'])}, q99.9
{f0(yq[('initial', 'up')]['value_bps'])}. With the three-day closures only: down {f0(y3[('maintenance', 'down')]['value_bps'])}
/ {f0(y3[('initial', 'down')]['value_bps'])}, up {f0(y3[('maintenance', 'up')]['value_bps'])} /
{f0(y3[('initial', 'up')]['value_bps'])}. The hedge's up-move on WEEKEND adds the band ({f0(g['exit']['band_bps'])} bps, equal to
1 / 25x and to the radius measured on 3 Dec), as calibrate does for a banded perp. EVENT: gold has no scheduled
event in this model; EVENT takes NIGHT's values.

**beta [A].** {f1(g['beta_bps'])} bps: {g['beta_rule']} (calibrate's rule for a token whose basis is not measured).
One snapshot [E]: the mid of the $1k quotes was {f1(g['snapshot_mid_vs_mark_bps'])} bps from the GOLD mark read
at the same time. Quotes of XAUt0 against the GOLD index across sessions would measure the basis.

**Exit [E, one pass].** Each sale is priced against both the $1k mid (${g['token_exit']['mid_usd']:,.2f}) and
the GOLD mark at quote time (${g['token_exit']['mark_usd']:,.2f}, k = 1); the higher cost is used. T =
{g['liq_bonus_bps']} bps (the cap). The listing rule fails: {g['token_exit']['listing_reason']}.

{quotes_md(quotes['XAUt0'])}

**Deposit cap [D proposed].** {cap['rule']} Method: {cap['method']} (${f0(cap['bracket'][0][0])} at
{f1(cap['bracket'][0][1])} bps, ${f0(cap['bracket'][1][0])} at {f1(cap['bracket'][1][1])} bps). Result:
${f0(cap['size_within_250bps_usd'])}, rounded down to **${f0(cap['cap_usd'])}** for the whole pool. Under the cap,
the whole pool's XAUt0 sells within 250 bps on this pass, so T stays min(250 + 50, 300) = 300 bps. The
design-phase quotes (1 Dec: 41 bps at $10k, 1,774 bps at $100k) and this pass agree on the shape: a cliff between
the two sizes. The table is computed anyway, as if listed.

**Components (bps, final layer before equalisation).**

{components_md(g['components_bps'], g['row_rules'])}

**Proposed table (final).**

{weights_md(gt)}

## 3. T-bills (USDY)

**Program today [R].** No `ValuationKind` can value USDY: `PhoenixIndex` needs a Phoenix perp, and
`RateTimesIndex` needs a perp index too. `AssetClass::TBill` exists in `state.rs`, nothing else does.

**What was checked [E].** Phoenix's market list ({doc['phoenix_classes']}): no T-bill, rate or dollar-yield
market, so neither a price nor a hedge. The mint: {u['mint_facts']['owner_program']},
{u['mint_facts']['decimals']} decimals, freeze authority {u['mint_facts']['freeze_authority']}.

**What it would need.** A price the program can read and check for staleness: Ondo's published USDY redemption
price, or an oracle feed of it, read by a new `ValuationKind`. Not checked here: whether such an account exists on
Solana and who can write it [I]. Without a perp there is no hedged slice and no perp exit: the haircut would be
R + lambda_token + beta + T + kappa, with R the move of the redemption price between two checks (small, but its
jumps are set by the issuer) and lambda_token the sale below. The freeze authority is an issuer power to weigh
under listing criterion 1.

**Exit [E, one pass].** Reference: the $1k mid (${u['token_exit']['mid_usd']:,.4f}). The $100k sale costs
{f1(u['token_exit']['token_100k_bps'])} bps.

{quotes_md(quotes['USDY'])}

## Comparison with a tier 1 token ({COMPARE_TOKEN}, risk-params.json)

{compare_md({'JitoSOL': jt, 'XAUt0': gt}, doc['comparison']['weight_table'], COMPARE_TOKEN)}

{compare_text(doc)}

## Sensitivity (not proposed; full tables in the JSON)

| Variant | JitoSOL OPEN tier 2 init / maint | JitoSOL hedged init | XAUt0 OPEN tier 2 init / maint | XAUt0 WEEKEND hedged init |
|---|---|---|---|---|
| Proposal | {w(jt, 'OPEN', 2, 'initial'):,} / {w(jt, 'OPEN', 2, 'maintenance'):,} | {hw(jt, 'OPEN', 'initial'):,} | {w(gt, 'OPEN', 2, 'initial'):,} / {w(gt, 'OPEN', 2, 'maintenance'):,} | {hw(gt, 'WEEKEND', 'initial'):,} |
""" + "\n".join(
        f"| {name} | {w(sens_j[name], 'OPEN', 2, 'initial'):,} / {w(sens_j[name], 'OPEN', 2, 'maintenance'):,} | "
        f"{hw(sens_j[name], 'OPEN', 'initial'):,} | "
        + (f"{w(sens_g[name], 'OPEN', 2, 'initial'):,} / {w(sens_g[name], 'OPEN', 2, 'maintenance'):,} | "
           f"{hw(sens_g[name], 'WEEKEND', 'initial'):,} |" if name in sens_g else "n/a | n/a |")
        for name in sens_j) + """

- `lambda_tier2_from_measured_1m`: tier 2 from the measured $1M sale (calibrate's `tier_lambdas` secant) instead
  of ten times the $100k cost.
- `round_trip_sell_plus_buy`: the hedge round trip as the $100k sale plus the $100k purchase, instead of
  calibrate's two sales.
- `beta_calibrate_fallback` (JitoSOL): beta from calibrate's rule for an unmeasured token instead of 0.

## Decisions proposed

""" + "\n".join(f"- [D proposed] {d}" for d in doc["decisions_proposed"]) + """

## Assumptions

""" + "\n".join(f"- [A] {a}" for a in doc["assumptions"]) + """

## Not measured

""" + "\n".join(f"- {n}" for n in doc["not_measured"]) + """

## Files

- `tier2-proposal.json`: every number above, the four layers of each table, float components per row and level,
  the sensitivity tables, data spans and sample sizes, input hashes.
- `token_quotes.csv`: every Jupiter quote of the pass, with its time, slot, route and costs.
- `move_quantiles.csv`: each quantile behind R and U, with the sample, its size and the estimator.
- `gold_weekend_crosscheck.csv`: Phoenix GOLD weekend moves against the GC=F gaps.
- `perp_pass_20261203T001349Z.json`: the raw perp measurement pass (source of the perp exit costs).
- Raw inputs stay in the gitignored cache: `risk/data/raw/phoenix/1m/{SOL,GOLD}.json.gz`,
  `risk/data/raw/phoenix/markets.json`, `risk/data/raw/phoenix/calendars/cme_commodities.json`,
  `risk/data/raw/yahoo/1d/GC=F.json`, `risk/data/raw/jupiter/tier2_quotes.json`,
  `risk/data/raw/solana/tier2_mints.json`.
"""
    return md


# ===================================================================================================== main

def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--refresh-quotes", action="store_true", help="new Jupiter pass and marks")
    ap.add_argument("--refresh-candles", action="store_true", help="refetch the SOL and GOLD 1m candles")
    ap.add_argument("--refresh-meta", action="store_true", help="refetch market list, calendar, mints, GC=F")
    args = ap.parse_args()
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s [%(name)s] %(message)s")
    logging.getLogger("httpx").setLevel(logging.WARNING)
    OUT.mkdir(parents=True, exist_ok=True)
    if not PASS_FILE.exists():
        raise SystemExit(f"{PASS_FILE} missing: it is the source of the perp exit costs")

    # ---------------------------------------------------------------- inputs (cache first)
    markets = P.fetch_markets(refresh=args.refresh_meta)
    end_ms = (int(datetime.now(UTC).timestamp()) // 60) * 60_000
    for sym in ("SOL", "GOLD"):
        P.fetch_market(sym, end_ms, refresh=args.refresh_candles)
    cal_doc = load_calendar(args.refresh_meta)
    gc = Y.load("GC=F", "1d", refresh=args.refresh_meta)
    mints = mint_facts(load_mints(args.refresh_meta))
    qdoc = (json.loads(QUOTES_RAW.read_text()) if QUOTES_RAW.exists() and not args.refresh_quotes
            else fetch_quotes(mints))
    perp = perp_pass(PASS_FILE)
    mp = {s: market_params(markets, s) for s in ("SOL", "GOLD")}
    model = C.Model(C.SampleSet({}), C.ExitBook(EC.load_exit_costs()), C.load_basis(), C.load_perp_markets(),
                    pl.DataFrame(), {}, {})
    for tok in TOKENS:
        if mints[tok]["decimals"] != qdoc["tokens"][tok]["decimals"]:
            raise T2.Tier2Error(f"{tok}: decimals in the quote cache differ from the mint")
    quotes = {tok: quote_rows(tok, qdoc["tokens"][tok]) for tok in TOKENS}
    exits = {tok: token_exit_block(tok, quotes[tok]) for tok in TOKENS}

    # ---------------------------------------------------------------- moves
    qrows: list[dict[str, Any]] = []
    sol = P.load_market("SOL")
    sol_grid = T2.minute_grid(sol.bars, None)
    s15 = T2.block_returns(sol_grid, T2.REACTION_MIN)["ret"].to_numpy()
    s60 = T2.block_returns(sol_grid, T2.FLOOR_MIN)["ret"].to_numpy()
    sol_row = T2.continuous_row(s15, s60, "phoenix SOL 15m", "phoenix SOL 1h")
    qrows += quantile_rows("phoenix SOL 15m", s15, C.LEVELS) + quantile_rows("phoenix SOL 1h", s60, C.WHOLE_LEVELS)
    R_j, U_j = T2.assemble({row: sol_row for row in C.ROWS})

    cal = cal_doc["body"]
    gold = P.load_market("GOLD")
    gold_grid = T2.minute_grid(gold.bars, cal)
    g15 = T2.block_returns(gold_grid, T2.REACTION_MIN)["ret"].to_numpy()
    g60 = T2.block_returns(gold_grid, T2.FLOOR_MIN)["ret"].to_numpy()
    gold_row = T2.continuous_row(g15, g60, "phoenix GOLD 15m (CME active hours)", "phoenix GOLD 1h (CME active hours)")
    ygaps = T2.daily_closure_gaps(gc.bars)
    yx = ygaps["ret"].to_numpy()
    wk_row = T2.gap_row(yx, "yahoo GC=F weekend gaps")
    y3 = ygaps.filter(pl.col("days") == 3)["ret"].to_numpy()
    qrows += (quantile_rows("phoenix GOLD 15m (CME active hours)", g15, C.LEVELS)
              + quantile_rows("phoenix GOLD 1h (CME active hours)", g60, C.WHOLE_LEVELS)
              + quantile_rows("yahoo GC=F weekend gaps", yx, C.LEVELS)
              + quantile_rows("yahoo GC=F 3-day closures only", y3, C.LEVELS))
    R_g, U_g = T2.assemble({"OPEN": gold_row, "EXTENDED": gold_row, "NIGHT": gold_row, "EVENT": gold_row,
                            "WEEKEND": wk_row})
    closures = T2.minute_closure_gaps(gold_grid)
    daily = closures.filter(pl.col("kind") == "daily")["ret"].to_numpy()
    xchk = crosscheck_weekends(closures, ygaps)
    xchk.write_csv(OUT / "gold_weekend_crosscheck.csv", float_precision=2)
    x3 = xchk.filter(pl.col("yahoo_days") == 3)
    gb = gold.bars.with_columns(pl.Series("active", T2.active_mask(gold.bars["ts_utc"], cal))).sort("ts_utc")
    gb = gb.with_columns((pl.col("mark_close").diff() != 0).alias("_chg"))
    inactive = gb.filter(~pl.col("active"))

    # ---------------------------------------------------------------- tables
    beta_fb, beta_fb_rule = model.beta("XAUt0")      # no XAUt0 row in basis.csv: calibrate's fallback
    T_j = T2.liq_bonus_bps(exits["JitoSOL"]["token_100k_bps"])
    T_g = T2.liq_bonus_bps(exits["XAUt0"]["token_100k_bps"])
    ex_j, info_j = exit_inputs(perp["markets"]["SOL"], mp["SOL"], 0.0, T_j, ())
    ex_g, info_g = exit_inputs(perp["markets"]["GOLD"], mp["GOLD"], beta_fb, T_g, ("WEEKEND",))
    tj, blk_j = tables_block(R_j, U_j, ex_j)
    _, blk_g = tables_block(R_g, U_g, ex_g)

    lim = exits["XAUt0"]["max_size_within_250bps"]
    if lim["size_usd"] is None:
        raise T2.Tier2Error("XAUt0: even the smallest sale exceeds 250 bps")
    cap_usd = math.floor(lim["size_usd"] / CAP_ROUND_USD) * CAP_ROUND_USD
    mid_g, mark_g = exits["XAUt0"]["mid_usd"], exits["XAUt0"]["mark_usd"]

    params = json.loads(PARAMS.read_text())["hashed"]
    ref = next(a for a in params["assets"] if a["token"] == COMPARE_TOKEN)

    def moves_detail(rm: T2.RowMoves) -> dict[str, Any]:
        return {k: {"value_bps": q.value * C.BPS, "method": q.method, "n": q.n, "sample": q.sample, "p": q.p,
                    "side": q.side} for k, q in sorted(rm.detail.items())}

    rule_cont = "max(q99 / q99.9 15m down, q95 / q99 1h down), Phoenix {}"
    doc: dict[str, Any] = {
        "format": "vigil-tier2-proposal/1",
        "status": "PROPOSAL (plan item R07). Not part of risk-params.json; nothing on chain.",
        "generated_at_utc": _now_iso(),
        "command": "cd risk && uv run python scripts/tier2_study.py",
        "code": {"tier2.py_sha256": hashlib.sha256((RISK / "src/vigil_risk/tier2.py").read_bytes()).hexdigest(),
                 "script_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest()},
        "policy_from_calibrate": {
            "levels": C.LEVELS, "whole_levels": C.WHOLE_LEVELS, "kappa_u": C.KAPPA_U, "kappa_h": C.KAPPA_H,
            "liq_bonus": {"add_bps": C.LIQ_BONUS_ADD_BPS, "cap_bps": C.LIQ_BONUS_CAP_BPS},
            "listing": {"size_usd": C.LISTING_SIZE_USD, "max_cost_bps": C.LISTING_MAX_COST_BPS},
            "size_thresholds_usd": list(C.THRESHOLDS_USD), "row_order": list(C.ROWS),
            "reaction_minutes": T2.REACTION_MIN, "floor_minutes": T2.FLOOR_MIN},
        "units": {"weights": "bps of value", "components_bps": "bps, floats (not rounded up)",
                  "size_thresholds_usd": "micro-USD in the weight tables"},
        "perp_pass": {"file": perp["file"], "sha256": perp["sha256"], "utc": perp["utc"],
                      "label": "[E, one pass] simulated Hawkeye quotes, cost vs mark, fee excluded",
                      "markets": {s: {**m, "cost_bps": {side: {str(k): v for k, v in c.items()}
                                                        for side, c in m["cost_bps"].items()}}
                                  for s, m in perp["markets"].items()}},
        "market_params": mp,
        "phoenix_classes": phoenix_classes(markets),
        "inputs": {"phoenix_markets_fetched_at": json.loads((P.RAW_DIR / "markets.json").read_text())["fetched_at"],
                   "calendar": {"url": cal_doc["url"], "fetched_at": cal_doc["fetched_at"],
                                "sha256_listed_by_phoenix": mp["GOLD"]["calendar_sha256"]},
                   "yahoo_gc_fetched_at": gc.fetched_at, "quotes_fetched_at": qdoc["fetched_at"],
                   "mints_fetched_at": json.loads(MINTS_RAW.read_text())["fetched_at"]},
        "classes": {},
    }
    doc["classes"]["JitoSOL"] = {
        "token": "JitoSOL", "mint": TOKENS["JitoSOL"]["mint"], "asset_class": "StakedSol", "perp": "SOL",
        "valuation": TOKENS["JitoSOL"]["valuation"], "mint_facts": mints["JitoSOL"],
        "program_today": "not listable: list_asset refuses RateTimesIndex; two-clock disagreement every equity "
                         "weekend (Phoenix never internal for SOL) freezes borrowing",
        "listed_if_supported": exits["JitoSOL"]["listing_pass"],
        "data": {"moves": summarize_bars(sol, sol_grid), "n_15m": int(s15.size), "n_1h": int(s60.size),
                 "quantiles": moves_detail(sol_row), "floor_bound": sol_row.floor_bound},
        "row_rules": {row: rule_cont.format("SOL") for row in C.ROWS},
        "event_row": "EVENT does not apply to SOL; same values as the other rows",
        "beta_bps": 0.0, "beta_rule": "[A] 0: the token-to-(rate x index) basis is not measured",
        "beta_calibrate_fallback_bps": beta_fb * C.BPS,
        "liq_bonus_bps": T_j, "token_exit": exits["JitoSOL"], "exit": info_j, **blk_j,
        "sensitivity_final_tables": sensitivity(R_j, U_j, ex_j, perp["markets"]["SOL"], mp["SOL"]["taker_fee_bps"],
                                                beta_fb),
    }
    doc["classes"]["XAUt0"] = {
        "token": "XAUt0", "mint": TOKENS["XAUt0"]["mint"], "asset_class": "Gold", "perp": "GOLD",
        "valuation": TOKENS["XAUt0"]["valuation"], "mint_facts": mints["XAUt0"],
        "program_today": "listable as PhoenixIndex; NYSE calendar vs CME calendar disagree (Fri 17-20, Sun 18-20 "
                         "New York, the daily break if flagged internal, CME holidays): all rows apply and "
                         "borrowing freezes in those windows",
        "listed_if_supported": exits["XAUt0"]["listing_pass"],
        "data": {"moves": summarize_bars(gold, gold_grid), "n_15m": int(g15.size), "n_1h": int(g60.size),
                 "quantiles": {"weekday": moves_detail(gold_row), "weekend": moves_detail(wk_row)},
                 "floor_bound": gold_row.floor_bound,
                 "inactive_minutes_with_bars": inactive.height,
                 "inactive_minutes_mark_changed": int(inactive["_chg"].fill_null(False).sum()),
                 "daily_break": {"n": int(daily.size), "max_abs_bps": float(np.abs(daily).max() * C.BPS),
                                 "q95_abs_bps": float(np.quantile(np.abs(daily), 0.95) * C.BPS)},
                 "yahoo_weekend_gaps": {
                     "source": "Yahoo GC=F daily, close of the last bar before a closure of >= 3 days to the open "
                               "of the first bar after",
                     "first": str(ygaps["date_before"].min()), "last": str(ygaps["date_after"].max()),
                     "n": ygaps.height, "days_distribution": {str(k): v for k, v in
                                                              ygaps["days"].value_counts().sort("days").iter_rows()},
                     "zero_gaps": int((yx == 0).sum()),
                     "quantiles": quantile_rows("yahoo GC=F weekend gaps", yx, C.LEVELS),
                     "quantiles_three_day_only": quantile_rows("yahoo GC=F 3-day closures only", y3, C.LEVELS)},
                 "weekend_crosscheck": {
                     "n": xchk.height, "n_three_day": x3.height,
                     "median_abs_diff_bps": float(xchk["diff_bps"].abs().median() or 0.0),
                     "max_abs_diff_bps": float(xchk["diff_bps"].abs().max() or 0.0),
                     "three_day_median_abs_diff_bps": float(x3["diff_bps"].abs().median() or 0.0),
                     "three_day_max_abs_diff_bps": float(x3["diff_bps"].abs().max() or 0.0),
                     "three_day_max_weekend": str(x3.sort(pl.col("diff_bps").abs())["date_after"][-1]),
                     "phoenix_max_abs_bps": float(xchk["phoenix_bps"].abs().max() or 0.0)}},
        "row_rules": {**{row: rule_cont.format("GOLD, CME active hours") for row in ("OPEN", "EXTENDED", "NIGHT")},
                      "WEEKEND": "q99 / q99.9 of the GC=F weekend gap (no floor); hedge U + band",
                      "EVENT": "no scheduled gold event: same as NIGHT"},
        "beta_bps": beta_fb * C.BPS, "beta_rule": beta_fb_rule,
        "snapshot_mid_vs_mark_bps": (mid_g / mark_g - 1) * C.BPS,
        "liq_bonus_bps": T_g, "token_exit": exits["XAUt0"], "exit": info_g, **blk_g,
        "deposit_cap_proposal": {
            "rule": "The largest pool-wide XAUt0 deposit whose full sale costs at most 250 bps (the listing limit), "
                    "read on this pass's quotes, rounded down to $1,000.",
            "size_within_250bps_usd": lim["size_usd"], "method": lim["method"], "bracket": lim["bracket"],
            "cap_usd": cap_usd, "label": "[D proposed], one pass [E]"},
        "sensitivity_final_tables": sensitivity(R_g, U_g, ex_g, perp["markets"]["GOLD"],
                                                mp["GOLD"]["taker_fee_bps"], None),
    }
    doc["classes"]["USDY"] = {
        "token": "USDY", "mint": TOKENS["USDY"]["mint"], "asset_class": "TBill", "perp": None,
        "mint_facts": mints["USDY"], "listed": False,
        "reason": "no price source the program can read (ValuationKind has PhoenixIndex and RateTimesIndex, both "
                  "need a Phoenix perp index; Phoenix lists no T-bill or rate market)",
        "would_need": "a new ValuationKind reading a checked, fresh USDY price (Ondo's redemption price or an oracle "
                      "feed of it); an unhedged-only table with the token sale as the exit",
        "token_exit": exits["USDY"], "weight_table": None,
    }
    doc["comparison"] = {"token": COMPARE_TOKEN, "weight_table": ref["weight_table"],
                         "components": ref["components_bps"], "beta_bps": ref["beta_bps"],
                         "lambda_perp_round_trip_bps": ref["lambda_perp_round_trip_bps"],
                         "liq_bonus_bps": ref["liq_bonus_bps"],
                         "source": "risk/out/risk-params.json (hashed part, read only)"}
    doc["decisions_proposed"] = [
        ("R and U on a 24/7 or calendar-priced perp: the 15-minute move at the level's quantile, floored at the "
        "1-hour move at the whole-interval level (the missed-check analogue)."),
        ("Raw returns of the perp's own mark, not z-scores times today's sigma (the tables carry the sample period's "
        "volatility)."),
        "JitoSOL: every row equal; EVENT does not apply and takes the same values.",
        ("Gold: weekday rows from GOLD's moves inside CME active hours (Phoenix's cme_commodities calendar); WEEKEND "
        "from the GC=F weekend gap with calibrate's gap rule; EVENT = NIGHT."),
        ("Token sale cost: against the mid of the $1k purchase and sale quotes, and for XAUt0 also against the GOLD "
        "mark (k = 1); the higher cost is used."),
        f"XAUt0 pool-wide deposit cap of ${cap_usd:,} (largest size whose sale stays within 250 bps on this pass).",
        "Perp path only (calibrate's OPEN direct token sale is not used).",
        "The band on GOLD's WEEKEND row = max(1 / max leverage, the measured radius); both are 400 bps.",
    ]
    doc["assumptions"] = [
        "JitoSOL beta = 0: the token-to-(rate x SOL index) basis is not measured.",
        (f"XAUt0 beta = {beta_fb * C.BPS:.1f} bps: calibrate's fallback, the worst p1 basis of the measured equity "
        "tokens; gold's own basis is not measured."),
        ("Perp lambdas from one pass (Wed 2 Dec 19:13 ET) apply to every row; tier 2 = 10 x the $100k cost "
        "(calibrate's rule) although $1M was measured."),
        ("GC=F: the Monday bar's open is the Sunday 18:00 open; the Friday bar's close is the Friday close "
        "(possibly the 13:30 settlement); front-month rolls over a weekend add the carry to that gap."),
        "Phoenix's calendar times are New York time (the next transition 22:00 UTC on 3 Dec = 17:00 EST).",
        "Phoenix's GOLD history (since 4 May 2026) and SOL's (since 18 Nov 2025) stand for their future moves.",
    ]
    doc["not_measured"] = [
        "JitoSOL: the stake-pool rate and its staleness; the basis between JitoSOL's price and rate x index.",
        "XAUt0: the basis against the GOLD index beyond one snapshot; escrow simulation of the mint.",
        ("Perp exit costs in other sessions, on a weekend reopen, or on more than one pass; SOL or GOLD at $1M beyond "
        "one pass."),
        "Token exit costs beyond one pass (depth changes through the day and at the weekend).",
        "Whether Phoenix flags GOLD internal during the daily 17:00 to 18:00 break (the mark keeps moving there).",
        "USDY: a readable price account on Solana and who can write it.",
        "JitoSOL: a fall of the stake-pool rate (a loss in the pool); R and U cover the SOL index only.",
    ]
    (OUT / "tier2-proposal.json").write_text(json.dumps(doc, indent=1, default=str) + "\n")

    with (OUT / "token_quotes.csv").open("w", newline="") as fh:
        cols = ["token", "kind", "side", "usd_target", "qty", "usdc", "price", "mid", "mark", "notional_usd",
                "cost_vs_mid_bps", "cost_vs_mark_bps", "cost_bps", "price_impact_pct", "route", "context_slot",
                "ts_utc", "error"]
        wr = csv.DictWriter(fh, fieldnames=cols)
        wr.writeheader()
        for tok in TOKENS:
            for r in quotes[tok]:
                wr.writerow({k: (f"{v:.6g}" if isinstance(v, float) else v) for k, v in r.items()})
    pl.DataFrame(qrows).write_csv(OUT / "move_quantiles.csv", float_precision=3)
    (OUT / "README.md").write_text(readme(doc, quotes))
    log.info("JitoSOL final OPEN tier0 %s, XAUt0 cap $%s; wrote %s", tj.tables["final"]["rows"][0]["tiers"][0],
             f"{cap_usd:,}", OUT)
    return 0


if __name__ == "__main__":
    sys.exit(main())
