"""Analysis of the night measurement of perp depth and oracles. Read-only: it only reads the files of this folder.

Per pass (every ~30 minutes) the job stored, for ten Phoenix equity perps:
  - quotes_<TS>.json : simulated SELL quotes of $1k, $10k and $100k (Hawkeye view_order_quote),
  - cadence_<TS>.jsonl: two minutes of PerpAssetMap decodes for NVDA, TSLA, SPY (mark, five oracle spots, bid, ask).

The `slippage_bps` stored in the quotes is measured against a reference built at 15:55 ET on 1 Dec and is ignored.
Two measures are recomputed here:
  - impact: how much worse the average price of a $10k or $100k sale is than that of a $1k sale in the same pass
    (all ten markets; independent of any reference price);
  - cost versus mark: (mark - average sale price) / mark, for the three markets whose mark was recorded.

Usage: python3 analyze_night.py            (writes analysis.json and prints the tables)
"""

from __future__ import annotations

import glob
import json
import statistics as st
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
ET = timezone(timedelta(hours=-5))  # EST: no daylight saving in December
LOT = {"CRCL": 0.01, "TLT": 0.01, "MU": 0.0001}  # base lot in shares; default 0.001
TICK = 0.01  # USD per tick for the three markets with recorded marks
SIZES = (1_000, 10_000, 100_000)


def session_of(et: datetime) -> str:
    """Exit session of a weekday instant, as in the program's exit clock (no holiday in this window)."""
    minutes = et.hour * 60 + et.minute
    if 9 * 60 + 30 <= minutes < 16 * 60:
        return "OPEN"
    if 4 * 60 <= minutes < 9 * 60 + 30:
        return "EXTENDED-pre"
    if 16 * 60 <= minutes < 20 * 60:
        return "EXTENDED-post"
    return "NIGHT-early" if minutes >= 20 * 60 else "NIGHT-late"


@dataclass
class Quote:
    px: float  # USD per share
    filled_frac: float
    units: int


def load_quotes(path: Path) -> tuple[datetime, dict[str, dict[int, Quote]]]:
    raw = json.loads(path.read_text())
    out: dict[str, dict[int, Quote]] = {}
    when: datetime | None = None
    for name, entry in raw.items():
        _, sym, _, size = name.split("_")
        if entry.get("err") is not None or not entry.get("quote"):
            continue
        q = entry["quote"]
        if q["filled"] <= 0:
            continue
        shares = q["filled"] * LOT.get(sym, 0.001)
        out.setdefault(sym, {})[int(size)] = Quote(
            px=q["filled_quote"] / 1e6 / shares,
            filled_frac=q["filled"] / q["requested"] if q["requested"] else 0.0,
            units=entry.get("units") or 0,
        )
        when = when or datetime.fromisoformat(entry["utc"].replace("Z", "+00:00"))
    if when is None:
        raise ValueError(f"no usable quote in {path.name}")
    return when, out


def load_cadence(path: Path) -> dict[str, dict[str, float]]:
    """Per market: median mark, index, bid, ask (USD), mark-index bps, worst oracle age and write rate."""
    rows = [json.loads(line) for line in path.read_text().splitlines() if line.strip()]
    out: dict[str, dict[str, float]] = {}
    if not rows:
        return out
    span_s = max(rows[-1]["t"] - rows[0]["t"], 1e-9)
    for sym in ("NVDA", "TSLA", "SPY"):
        marks, indexes, bids, asks, ages, flags = [], [], [], [], [], set()
        writes = [set() for _ in range(5)]
        for r in rows:
            m = r.get(sym)
            if not m:
                continue
            spots = [s[1] for s in m["spot"]]
            marks.append(m["mark"][1] * TICK)
            indexes.append(st.median(spots) * TICK)
            bids.append(m["bid"][1] * TICK)
            asks.append(m["ask"][1] * TICK)
            # the index needs three fresh writes: the third-freshest write decides how stale it is
            slot_ages = sorted(r["ctx_slot"] - s[0] for s in m["spot"])
            ages.append(slot_ages[2])
            for i, s in enumerate(m["spot"]):
                writes[i].add(s[0])
            flags.add(m["flags"])
        if not marks:
            continue
        mark, index = st.median(marks), st.median(indexes)
        out[sym] = {
            "mark": mark,
            "index": index,
            "bid": st.median(bids),
            "ask": st.median(asks),
            "spread_bps": (st.median(asks) - st.median(bids)) / mark * 1e4,
            "mark_minus_index_bps": (mark - index) / index * 1e4,
            "third_freshest_age_slots_max": max(ages),
            "writes_per_min_per_oracle": st.mean(len(w) - 1 for w in writes) / span_s * 60,
            "flags": sorted(flags),
        }
    return out


def main() -> None:
    passes = []
    for qpath in sorted(glob.glob(str(HERE / "quotes_*.json"))):
        ts = Path(qpath).stem.split("_")[1]
        try:
            when, quotes = load_quotes(Path(qpath))
        except ValueError:
            continue
        cpath = HERE / f"cadence_{ts}.jsonl"
        cadence = load_cadence(cpath) if cpath.exists() else {}
        et = when.astimezone(ET)
        rec = {"utc": when.isoformat(), "et": et.strftime("%a %H:%M"), "session": session_of(et), "markets": {}}
        for sym, by_size in quotes.items():
            if 1_000 not in by_size:
                continue
            base = by_size[1_000].px
            m = {"px_1k": base}
            for size in SIZES:
                if size in by_size:
                    q = by_size[size]
                    m[f"impact_{size}"] = (base - q.px) / base * 1e4
                    m[f"filled_{size}"] = q.filled_frac
                    m[f"units_{size}"] = q.units
                    if sym in cadence:
                        m[f"cost_vs_mark_{size}"] = (cadence[sym]["mark"] - q.px) / cadence[sym]["mark"] * 1e4
            if sym in cadence:
                m.update({k: v for k, v in cadence[sym].items()})
            rec["markets"][sym] = m
        passes.append(rec)

    (HERE / "analysis.json").write_text(json.dumps(passes, indent=1))

    order = ["EXTENDED-post", "NIGHT-early", "NIGHT-late", "EXTENDED-pre", "OPEN"]
    by_session: dict[str, list[dict]] = {}
    for p in passes:
        by_session.setdefault(p["session"], []).append(p)
    syms = sorted({s for p in passes for s in p["markets"]})

    print(f"passes: {len(passes)}  from {passes[0]['et']} ET to {passes[-1]['et']} ET")
    for s in order:
        if s in by_session:
            print(f"  {s:14s} {len(by_session[s]):2d} passes  ({by_session[s][0]['et']} to {by_session[s][-1]['et']} ET)")

    def agg(session: str, sym: str, key: str, transform=None, worst=max) -> tuple[float, float] | None:
        """(median, worst) of a per-pass value; `transform` applies to each value first (e.g. abs), and `worst`
        is max for a cost, a spread or an age, min for a rate."""
        vals = [p["markets"][sym][key] for p in by_session.get(session, []) if sym in p["markets"] and key in p["markets"][sym]]
        if transform is not None:
            vals = [transform(v) for v in vals]
        return (st.median(vals), worst(vals)) if vals else None

    def cell(x: tuple[float, float] | None, fmt: str = "{:.0f}/{:.0f}") -> str:
        return fmt.format(*x) if x else "-"

    sess = [s for s in order if s in by_session]
    print("\nIMPACT of a $100k sale versus a $1k sale, bps (median/worst per session)")
    print("market  " + "  ".join(f"{s:>14s}" for s in sess))
    for sym in syms:
        print(f"{sym:6s}  " + "  ".join(f"{cell(agg(s, sym, 'impact_100000')):>14s}" for s in sess))
    print("\nIMPACT of a $10k sale versus a $1k sale, bps (median/worst)")
    for sym in syms:
        print(f"{sym:6s}  " + "  ".join(f"{cell(agg(s, sym, 'impact_10000')):>14s}" for s in sess))
    print("\nFILLED fraction of the $100k sale (median/worst = lowest)")
    for sym in syms:
        row = []
        for s in sess:
            vals = [p["markets"][sym]["filled_100000"] for p in by_session[s] if sym in p["markets"] and "filled_100000" in p["markets"][sym]]
            row.append(f"{st.median(vals):.2f}/{min(vals):.2f}" if vals else "-")
        print(f"{sym:6s}  " + "  ".join(f"{c:>14s}" for c in row))
    print("\nCOST VERSUS MARK, bps (median/worst), markets with a recorded mark")
    for sym in ("NVDA", "SPY", "TSLA"):
        for size in SIZES:
            print(f"{sym:5s} ${size:<7d} " + "  ".join(f"{cell(agg(s, sym, f'cost_vs_mark_{size}')):>14s}" for s in sess))
    print("\nBOOK AND ORACLES (median/worst)")
    for sym in ("NVDA", "SPY", "TSLA"):
        print(f"{sym:5s} spread bps        " + "  ".join(f"{cell(agg(s, sym, 'spread_bps'), '{:.1f}/{:.1f}'):>14s}" for s in sess))
        print(f"{sym:5s} |mark-index| bps  " + "  ".join(
            f"{cell(agg(s, sym, 'mark_minus_index_bps', transform=abs), '{:.1f}/{:.1f}'):>14s}" for s in sess))
        print(f"{sym:5s} 3rd-fresh age slot " + "  ".join(f"{cell(agg(s, sym, 'third_freshest_age_slots_max')):>14s}" for s in sess))
        print(f"{sym:5s} writes/min/oracle  " + "  ".join(
            f"{cell(agg(s, sym, 'writes_per_min_per_oracle', worst=min), '{:.1f}/{:.1f}'):>14s}" for s in sess))
    flags = sorted({f for p in passes for m in p["markets"].values() for f in m.get("flags", [])})
    print(f"\nasset_flags values seen on NVDA/SPY/TSLA over the whole run: {flags}")
    worst_units = max((m.get("units_100000", 0) for p in passes for m in p["markets"].values()), default=0)
    print(f"highest compute units of a $100k quote: {worst_units}")


if __name__ == "__main__":
    main()
