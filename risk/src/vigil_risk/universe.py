"""The study universe: underlyings of Phoenix's equity and ETF perps (wave 1 overlap.json) plus TLT, GLD, SGOV, BIL."""
from __future__ import annotations

import json
import logging
from dataclasses import dataclass
from pathlib import Path

log = logging.getLogger("vigil_risk.universe")

PROJECT_ROOT = Path(__file__).resolve().parents[3]
OVERLAP_JSON = PROJECT_ROOT / "research" / "wave1" / "data" / "collateral" / "overlap.json"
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
    n_tokens: int        # tokens on Solana matched in wave 1


def load_universe(overlap_path: Path = OVERLAP_JSON) -> list[Underlying]:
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
    log.info("universe: %d underlyings (%d ETFs)", len(out), sum(u.kind == "etf" for u in out))
    return out
