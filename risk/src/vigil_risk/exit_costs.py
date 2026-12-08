"""Exit costs by asset, session and size: the tidy table, how it is built, and the fallback rules for empty cells.

Stage 1 (`build_inputs`, needs our internal folder of raw measurements, not in this repository) reads the raw
measurements and writes small curated CSV files under risk/inputs/, which are committed. Stage 2 (the
calibration) reads only those CSV files.

Measurements used (all read-only simulations or quotes; nothing was executed):
  perp, OPEN       our first read-only measurements (`exit_20261201T18*.json`): four snapshots 13:31 to 13:49 ET
                   on Tue 2026-12-01, simulated close of a long ($10k, $100k, $1M) against the visible book, cost
                   vs mark, fees excluded, with the filled fraction; our read-only mainnet measurements of 1 to 2
                   Dec 2026 (`depth_table.json`): Hawkeye `view_order_quote` sells of $1k, $10k, $100k at 15:51
                   and 15:55 ET (cash session).
  perp, EXTENDED   the same depth table at 16:25 ET (post-market); the night run of 1 to 2 Dec (`analysis.json`)
                   passes from 16:40 to 19:42 ET. No pre-market pass exists.
  perp, NIGHT      the night run of 1 to 2 Dec, passes from 20:10 to 03:43 ET (one night, Tue to Wed).
  token            the measurements of 1 Dec (`exit_*.json`): Jupiter Metis (AMM only) and Ultra (AMM + RFQ) sale
                   quotes of $1k, $10k, $100k, $1M, two runs in OPEN and seven between 16:42 and 03:08 ET.
Each run is labelled with the program's exit clock from its own UTC timestamp (`exit_clock`), not with the label
the source file carries. A cell's value is the WORST (highest cost) over the runs in that session; `fill_min` is
the lowest filled fraction. Perp costs are versus the mark, before the taker fee (added at calibration). Token
costs are versus the multiplier-adjusted Phoenix mark: cost = 1 - USDC out / (qty x k x mark), k = the token's
effective multiplier, so that a token worth 1.0075 shares (SPYx) is not counted as a 75 bps gain.
A cell that was never measured is written with an empty cost; nothing is interpolated in the table.
"""
from __future__ import annotations

import csv
import glob
import json
import logging
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Any

import polars as pl

from . import exit_clock as XC
from .fetch_yahoo import RISK_ROOT

log = logging.getLogger("vigil_risk.exit_costs")

INPUTS = RISK_ROOT / "inputs"
HACKATHON_ROOT = RISK_ROOT.parents[1]
RESEARCH = HACKATHON_ROOT / "research"

SIZES_USD: tuple[int, ...] = (1_000, 10_000, 100_000, 1_000_000)
SESSIONS: tuple[str, ...] = ("OPEN", "EXTENDED", "NIGHT", "WEEKEND")
FULL_FILL = 0.999

EXIT_SCHEMA: dict[str, pl.DataType] = {
    "instrument": pl.Utf8,      # perp | token
    "asset": pl.Utf8,           # perp symbol, or token symbol
    "session": pl.Utf8,
    "size_usd": pl.Int64,
    "cost_bps": pl.Float64,     # worst over runs; perp: vs mark, no fee; token AMM: vs k x mark
    "cost_rfq_bps": pl.Float64,  # token only: Jupiter Ultra (AMM + RFQ), worst over runs
    "impact_vs_1k_bps": pl.Float64,  # perp night run only: cost of this size minus cost of $1k
    "fill_min": pl.Float64,
    "n_runs": pl.Int64,
    "first_utc": pl.Utf8,
    "last_utc": pl.Utf8,
    "source": pl.Utf8,
}


class ExitCostError(ValueError):
    """An exit-cost input is missing or inconsistent."""


@dataclass(frozen=True)
class Obs:
    instrument: str
    asset: str
    utc: str
    size_usd: int
    cost_bps: float | None
    cost_rfq_bps: float | None
    impact_vs_1k_bps: float | None
    fill: float | None
    source: str


def _session_of(utc: str) -> str:
    ts = datetime.fromisoformat(utc.replace("Z", "+00:00"))
    return XC.session_at(ts).value


# ------------------------------------------------------------------------------------------------ stage 1

def _perp_obs_wave1(research: Path) -> list[Obs]:
    out: list[Obs] = []
    for f in sorted(glob.glob(str(research / "wave1" / "data" / "exit_20261201T18*.json"))):
        d = json.loads(Path(f).read_text())
        ts = d["ts"]
        utc = f"{ts[0:4]}-{ts[4:6]}-{ts[6:8]}T{ts[9:11]}:{ts[11:13]}:{ts[13:15]}+00:00"
        for r in d["rows"]:
            if r.get("class") != "equity":
                continue
            for size in (10_000, 100_000, 1_000_000):
                c = r.get(f"long_close_{size}_gap_bps")
                fill = r.get(f"long_close_{size}_fill")
                out.append(Obs("perp", r["symbol"], utc, size, None if c is None else float(c), None, None,
                               None if fill is None else float(fill), f"wave1/data/{Path(f).name}"))
    return out


def _perp_obs_depth(research: Path) -> list[Obs]:
    f = research / "wave2" / "phoenix-control" / "depth_table.json"
    out: list[Obs] = []
    for r in json.loads(f.read_text()):
        if r.get("err"):
            continue
        out.append(Obs("perp", r["sym"], r["utc"], int(r["usd"]), float(r["slip_bps"]), None, None,
                       float(r["filled_pct"]) / 100.0, "wave2/phoenix-control/depth_table.json"))
    return out


def _perp_obs_night(research: Path) -> list[Obs]:
    f = research / "wave2" / "night-20261202" / "analysis.json"
    out: list[Obs] = []
    for p in json.loads(f.read_text()):
        for sym, m in p["markets"].items():
            for size in (1_000, 10_000, 100_000):
                cvm = m.get(f"cost_vs_mark_{size}")
                imp = m.get(f"impact_{size}")
                fill = m.get(f"filled_{size}")
                out.append(Obs("perp", sym, p["utc"], size, None if cvm is None else float(cvm), None,
                               None if imp is None else float(imp), None if fill is None else float(fill),
                               "wave2/night-20261202/analysis.json"))
    return out


def _token_obs(research: Path, multipliers: dict[str, float]) -> list[Obs]:
    out: list[Obs] = []
    for f in sorted(glob.glob(str(research / "wave1" / "data" / "collateral" / "exit_*.json"))):
        d = json.loads(Path(f).read_text())
        for r in d["rows"]:
            tok = r["token"]
            if tok not in multipliers:
                continue
            k = multipliers[tok]
            mark = r.get("phoenix_mark")
            for q in r.get("quotes", []):
                size = int(q["size_usd"])
                utc = d["started_at"]
                priced = bool(mark) and bool(q.get("qty")) and not r.get("unit_mismatch")
                cost = rfq = None
                if priced and not q.get("no_exit") and not q.get("anomalous") and q.get("usdc_out") is not None:
                    cost = (1.0 - float(q["usdc_out"]) / (float(q["qty"]) * k * float(mark))) * 1e4
                u = q.get("ultra") or {}
                if priced and u.get("usdc_out") is not None and not u.get("anomalous"):
                    rfq = (1.0 - float(u["usdc_out"]) / (float(q["qty"]) * k * float(mark))) * 1e4
                out.append(Obs("token", tok, utc, size, cost, rfq, None, None,
                               f"wave1/data/collateral/{Path(f).name}"))
    return out


def aggregate(obs: list[Obs], scope: dict[str, set[str]]) -> pl.DataFrame:
    """Worst cost per (instrument, asset, session, size) over runs; the full grid of `scope`, empty if unmeasured."""
    rows = [{"instrument": o.instrument, "asset": o.asset, "session": _session_of(o.utc), "size_usd": o.size_usd,
             "cost_bps": o.cost_bps, "cost_rfq_bps": o.cost_rfq_bps, "impact_vs_1k_bps": o.impact_vs_1k_bps,
             "fill": o.fill, "utc": o.utc, "source": o.source} for o in obs]
    df = pl.DataFrame(rows, schema={"instrument": pl.Utf8, "asset": pl.Utf8, "session": pl.Utf8,
                                    "size_usd": pl.Int64, "cost_bps": pl.Float64, "cost_rfq_bps": pl.Float64,
                                    "impact_vs_1k_bps": pl.Float64, "fill": pl.Float64, "utc": pl.Utf8,
                                    "source": pl.Utf8})
    df = df.filter(pl.col("cost_bps").is_not_null() | pl.col("impact_vs_1k_bps").is_not_null())
    agg = (df.group_by("instrument", "asset", "session", "size_usd")
           .agg(pl.col("cost_bps").max(), pl.col("cost_rfq_bps").max(), pl.col("impact_vs_1k_bps").max(),
                pl.col("fill").min().alias("fill_min"), pl.len().alias("n_runs"),
                pl.col("utc").min().alias("first_utc"), pl.col("utc").max().alias("last_utc"),
                pl.col("source").unique().sort().str.join("; ").alias("source")))
    grid = pl.DataFrame([{"instrument": inst, "asset": a, "session": s, "size_usd": x}
                         for inst, assets in scope.items() for a in sorted(assets) for s in SESSIONS
                         for x in SIZES_USD],
                        schema={"instrument": pl.Utf8, "asset": pl.Utf8, "session": pl.Utf8, "size_usd": pl.Int64})
    full = grid.join(agg, on=["instrument", "asset", "session", "size_usd"], how="full", coalesce=True)
    full = full.with_columns(pl.col("n_runs").fill_null(0))
    return full.select(list(EXIT_SCHEMA)).cast(EXIT_SCHEMA).sort("instrument", "asset", "session", "size_usd")  # type: ignore[arg-type]


def _read_csv_dicts(path: Path) -> list[dict[str, str]]:
    with path.open(newline="") as fh:
        return list(csv.DictReader(fh))


def collateral_rows(research: Path) -> list[dict[str, str]]:
    """The 14 mints whose escrow by a PDA was simulated successfully (our read-only mainnet
    measurements of 1 to 2 Dec 2026), with their mint data."""
    raw = research / "wave2" / "collateral-tokens" / "raw"
    sim = json.loads((raw / "sim_summary.json").read_text())
    ok = {s["symbol"] for s in sim if s.get("err") is None and s.get("escrow_state") == "initialized"}
    mints = _read_csv_dicts(raw / "mints_flat.csv")
    out: list[dict[str, str]] = []
    for m in mints:
        issuer = m["issuer"]
        sim_name = f"{m['symbol']}(BP)" if issuer.startswith("Backpack") else m["symbol"]
        if sim_name not in ok:
            continue
        staged = m["mult_staged_future"].strip().lower() == "true"
        eff = m["multiplier"] if staged or not m["new_multiplier"] else m["new_multiplier"]
        token = sim_name.replace("(BP)", "-BP")
        out.append({"token": token, "issuer": issuer, "mint": m["mint"], "decimals": m["decimals"],
                    "token_program": m["program"], "underlying": m["perp"], "perp": m["perp"],
                    "multiplier_effective": eff, "escrow_simulated": "true"})
    if len(out) != len(ok):
        raise ExitCostError(f"escrow-verified mints {sorted(ok)} vs rows found {[r['token'] for r in out]}")
    return sorted(out, key=lambda r: r["token"])


def basis_rows(research: Path, quote_names: dict[str, str]) -> list[dict[str, str]]:
    """Token-to-index basis distribution by regime (our first measurements of 1 Dec
    2026, 91 days of hourly closes), per measured token."""
    d = json.loads((research / "wave1" / "data" / "collateral" / "analysis.json").read_text())
    out: list[dict[str, str]] = []
    for r in d["results"]:
        name = quote_names.get(f"{r['token']}|{r['issuer']}")
        if name is None:
            continue
        for regime, s in (r.get("basis_vs_phoenix_index_bps") or {}).items():
            if not s or s.get("n", 0) == 0:
                continue
            out.append({"token": name, "regime": regime, "n": str(s["n"]), "p1_bps": repr(float(s["p1"])),
                        "p50_bps": repr(float(s["p50"])), "p99_bps": repr(float(s["p99"])),
                        "unit_factor_k": repr(float(r.get("unit_factor_k") or 1.0))})
    return sorted(out, key=lambda r: (r["token"], r["regime"]))


def perp_market_rows(markets: list[dict[str, Any]]) -> list[dict[str, str]]:
    out = []
    for m in markets:
        if (m.get("metadata") or {}).get("assetClass") != "equities":
            continue
        lev = max(float(t["maxLeverage"]) for t in m["leverageTiers"])
        out.append({"symbol": m["symbol"], "max_leverage": repr(lev), "taker_fee_bps": repr(float(m["takerFee"]) * 1e4),
                    "calendar": str(((m.get("metadata") or {}).get("calendar") or {}).get("id", ""))})
    return sorted(out, key=lambda r: r["symbol"])


def _write_csv(path: Path, rows: list[dict[str, str]]) -> None:
    if not rows:
        raise ExitCostError(f"{path.name}: no rows")
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", newline="") as fh:
        w = csv.DictWriter(fh, fieldnames=list(rows[0]), lineterminator="\n")
        w.writeheader()
        w.writerows(rows)


def build_inputs(research: Path = RESEARCH, out_dir: Path = INPUTS,
                 markets: list[dict[str, Any]] | None = None) -> dict[str, Path]:
    """Stage 1: write collateral.csv, basis.csv, perp_markets.csv and exit_costs.csv under risk/inputs/."""
    if not research.exists():
        raise ExitCostError(f"research folder not found: {research}")
    coll = collateral_rows(research)
    # Quote files name Backpack tokens by the bare symbol (NVDA); our name is NVDA-BP. (symbol, issuer) is unique.
    mult: dict[str, float] = {}
    quote_names: dict[str, str] = {}
    for r in coll:
        base = r["token"].removesuffix("-BP")
        mult[base] = float(r["multiplier_effective"])
        quote_names[f"{base}|{r['issuer']}"] = r["token"]
    token_obs = _rename_tokens(research, _token_obs(research, mult), quote_names)
    perp_obs = _perp_obs_wave1(research) + _perp_obs_depth(research) + _perp_obs_night(research)
    perps = {r["perp"] for r in coll} | {o.asset for o in perp_obs}
    exits = aggregate(perp_obs + token_obs, {"perp": perps, "token": {r["token"] for r in coll}})
    paths = {"collateral": out_dir / "collateral.csv", "basis": out_dir / "basis.csv",
             "exit_costs": out_dir / "exit_costs.csv"}
    _write_csv(paths["collateral"], coll)
    _write_csv(paths["basis"], basis_rows(research, quote_names))
    exits.write_csv(paths["exit_costs"])
    from .universe import universe_from_overlap, write_universe_csv
    paths["universe"] = write_universe_csv(
        universe_from_overlap(research / "wave1" / "data" / "collateral" / "overlap.json"), out_dir / "universe.csv")
    if markets is not None:
        paths["perp_markets"] = out_dir / "perp_markets.csv"
        _write_csv(paths["perp_markets"], perp_market_rows(markets))
    return paths


def _rename_tokens(research: Path, obs: list[Obs], quote_names: dict[str, str]) -> list[Obs]:
    """Quotes carry (token, issuer); keep only listed tokens and give them their unique name (NVDA-BP...)."""
    issuer_of: dict[tuple[str, str], str] = {}
    for f in sorted(glob.glob(str(research / "wave1" / "data" / "collateral" / "exit_*.json"))):
        for r in json.loads(Path(f).read_text())["rows"]:
            issuer_of[(Path(f).name, r["token"])] = r["issuer"]
    out = []
    for o in obs:
        issuer = issuer_of.get((o.source.rsplit("/", 1)[-1], o.asset))
        name = quote_names.get(f"{o.asset}|{issuer}")
        if name is None:
            continue
        out.append(Obs(o.instrument, name, o.utc, o.size_usd, o.cost_bps, o.cost_rfq_bps, o.impact_vs_1k_bps,
                       o.fill, o.source))
    return out


# ------------------------------------------------------------------------------------------------ stage 2

def load_exit_costs(path: Path = INPUTS / "exit_costs.csv") -> pl.DataFrame:
    df = pl.read_csv(path, schema_overrides=EXIT_SCHEMA, infer_schema_length=0)  # type: ignore[arg-type]
    df = df.cast(EXIT_SCHEMA)  # type: ignore[arg-type]
    if list(df.columns) != list(EXIT_SCHEMA):
        raise ExitCostError(f"{path}: columns {df.columns}")
    bad = set(df["session"].unique().to_list()) - set(SESSIONS)
    if bad:
        raise ExitCostError(f"{path}: unknown sessions {bad}")
    if df.filter(~pl.col("instrument").is_in(["perp", "token"])).height:
        raise ExitCostError(f"{path}: unknown instrument")
    if df.select(pl.struct("instrument", "asset", "session", "size_usd").is_duplicated().any()).item():
        raise ExitCostError(f"{path}: duplicate cells")
    return df
