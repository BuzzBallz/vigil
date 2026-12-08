"""The study universe: underlyings of Phoenix's equity and ETF perps plus TLT, GLD, SGOV, BIL.

Source of truth: `risk/inputs/universe.csv` (committed). It was curated from the `overlap.json` of our first read-only
measurements of 1 Dec 2026 (internal folder, not in the repository) by `scripts/build_inputs.py`; `load_universe`
reads the CSV and only falls back to `overlap.json` when the CSV is absent.
"""
from __future__ import annotations

import csv
import json
import logging
from dataclasses import dataclass
from pathlib import Path

log = logging.getLogger("vigil_risk.universe")

RISK_DIR = Path(__file__).resolve().parents[2]
UNIVERSE_CSV = RISK_DIR / "inputs" / "universe.csv"
OVERLAP_JSON = RISK_DIR.parents[1] / "research" / "wave1" / "data" / "collateral" / "overlap.json"
CSV_FIELDS: tuple[str, ...] = ("symbol", "yahoo", "kind", "name", "on_phoenix", "n_tokens")
EXTRA: dict[str, str] = {"TLT": "etf", "GLD": "etf", "SGOV": "etf", "BIL": "etf"}
# Yahoo symbol when it differs from the Phoenix symbol (none found so far; every symbol resolved on 2026-12-01).
YAHOO_SYMBOL: dict[str, str] = {}


@dataclass(frozen=True)
class Underlying:
    symbol: str          # Phoenix perp symbol
    yahoo: str           # Yahoo ticker
    kind: str            # "equity" or "etf" (ANT, listed 2026-11-19, is reclassified to equity)
    name: str
    on_phoenix: bool     # has a Phoenix perp
    n_tokens: int        # tokens on Solana matched on 1 Dec 2026


def universe_from_overlap(overlap_path: Path = OVERLAP_JSON) -> list[Underlying]:
    data = json.loads(overlap_path.read_text())
    rows = data["rows"]
    if not isinstance(rows, list) or not rows:
        raise ValueError(f"{overlap_path}: no rows")
    out: list[Underlying] = []
    for r in rows:
        sym = str(r["phoenix_symbol"])
        kind = "equity" if r["kind"] == "pre-ipo" else str(r["kind"])
        if kind not in ("equity", "etf"):
            raise ValueError(f"unexpected kind {r['kind']} for {sym}")
        out.append(Underlying(sym, YAHOO_SYMBOL.get(sym, sym), kind, str(r.get("name", sym)), True,
                              len(r.get("tokens", []))))
    have = {u.symbol for u in out}
    for sym, kind in EXTRA.items():
        if sym not in have:
            out.append(Underlying(sym, sym, kind, sym, False, 0))
    return out


def write_universe_csv(universe: list[Underlying], path: Path = UNIVERSE_CSV) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", newline="") as fh:
        w = csv.writer(fh, lineterminator="\n")
        w.writerow(CSV_FIELDS)
        for u in universe:
            w.writerow([u.symbol, u.yahoo, u.kind, u.name, "true" if u.on_phoenix else "false", u.n_tokens])
    return path


def read_universe_csv(path: Path = UNIVERSE_CSV) -> list[Underlying]:
    with path.open(newline="") as fh:
        rows = list(csv.DictReader(fh))
    if not rows or tuple(rows[0]) != CSV_FIELDS:
        raise ValueError(f"{path}: expected columns {CSV_FIELDS}")
    out = []
    for r in rows:
        if r["kind"] not in ("equity", "etf") or r["on_phoenix"] not in ("true", "false"):
            raise ValueError(f"{path}: bad row {r}")
        out.append(Underlying(r["symbol"], r["yahoo"], r["kind"], r["name"], r["on_phoenix"] == "true",
                              int(r["n_tokens"])))
    if len({u.symbol for u in out}) != len(out):
        raise ValueError(f"{path}: duplicate symbols")
    return out


def load_universe(csv_path: Path = UNIVERSE_CSV, overlap_path: Path = OVERLAP_JSON) -> list[Underlying]:
    """The universe from the committed CSV; falls back to the research folder's overlap.json if it is absent."""
    if csv_path.exists():
        out = read_universe_csv(csv_path)
    else:
        log.warning("%s missing: falling back to %s", csv_path.name, overlap_path)
        out = universe_from_overlap(overlap_path)
    log.info("universe: %d underlyings (%d ETFs)", len(out), sum(u.kind == "etf" for u in out))
    return out
