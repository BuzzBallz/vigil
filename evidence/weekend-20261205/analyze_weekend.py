"""Analysis of the weekend measurement of perp depth, band, funding and oracles. Read-only: it only reads the
files of one folder.

Each pass of `vigil-measure run` wrote, for every market:
  - pass_<TS>.json: the PerpAssetMap entry (mark, five oracle spots, flags, the after-hours band fields), Hawkeye's
    book view (best bid and ask, mark, index), Hawkeye's funding view, and order quotes, sell and buy, at each size;
  - cadence_<TS>.jsonl: about two minutes of the same entries for a few markets, read every two seconds.

Every quote is costed against the mark of the book view taken just before it (`reference_ticks`), in bps, positive
when adverse, fees excluded.

Usage: python3 -I analyze_weekend.py [FOLDER]     (default: this script's folder; writes analysis.json there and
                                                   prints the tables)
"""

from __future__ import annotations

import json
import statistics as st
import sys
from collections import Counter, defaultdict
from datetime import datetime, timedelta, timezone
from pathlib import Path

ET = timezone(timedelta(hours=-5))  # EST: no daylight saving in December
ORDER = ["OPEN", "EXTENDED-post", "WEEKEND", "NIGHT", "EXTENDED-pre"]


def session_of(et: datetime) -> str:
    """Exit session of an instant: the weekend runs from Friday 20:00 to Sunday 20:00 ET (no holiday here)."""
    wd, minutes = et.weekday(), et.hour * 60 + et.minute
    if (wd == 4 and minutes >= 20 * 60) or wd == 5 or (wd == 6 and minutes < 20 * 60):
        return "WEEKEND"
    if minutes >= 20 * 60 or minutes < 4 * 60:
        return "NIGHT"
    if minutes < 9 * 60 + 30:
        return "EXTENDED-pre"
    if minutes < 16 * 60:
        return "OPEN"
    return "EXTENDED-post"


def bps(a: float, b: float) -> float:
    return (a - b) / b * 1e4


def flatten(path: Path) -> dict:
    """One pass as a flat record per market."""
    raw = json.loads(path.read_text())
    when = datetime.fromtimestamp(raw["unix_ms"] / 1000, tz=timezone.utc)
    et = when.astimezone(ET)
    rec = {"file": path.name, "utc": when.isoformat(), "et": et.strftime("%a %H:%M"), "session": session_of(et),
           "markets": {}}
    for sym, m in raw["markets"].items():
        p = m["pam"]
        out = {
            "flags": p["asset_flags"], "internal": p["internal"], "reopen": p["reopen"],
            "band_bps": p["after_hours_radius_bps"], "band_ticks": p["after_hours_radius_ticks"],
            "last_known_index_ticks": p["last_known_index_ticks"], "mark_usd": p["mark_usd"],
            "index_usd": p["index_usd"],
        }
        if p["last_known_index_ticks"] and p["mark"][1]:
            out["mark_vs_last_known_index_bps"] = bps(p["mark"][1], p["last_known_index_ticks"])
        if p["last_known_index_ticks"] and p["after_hours_radius_ticks"]:
            out["band_radius_bps_from_ticks"] = p["after_hours_radius_ticks"] / p["last_known_index_ticks"] * 1e4
        b = m["bbo"].get("view")
        if b:
            if b["best_bid_ticks"] and b["best_ask_ticks"] and b["mark_ticks"]:
                out["spread_bps"] = (b["best_ask_ticks"] - b["best_bid_ticks"]) / b["mark_ticks"] * 1e4
            if b["index_ticks"] and b["mark_ticks"]:
                out["mark_vs_index_bps"] = bps(b["mark_ticks"], b["index_ticks"])
        f = m["funding"].get("view")
        if f:
            out["funding_current_raw"] = f["current_rate_micro_bps"]
            out["funding_projected_1h_raw"] = f["projected_1h_rate_micro_bps"]
        for q in m["quotes"]:
            key = f"{q['side']}_{q['usd']}"
            v = q["sim"].get("view")
            if q["sim"].get("err") or not v:
                out[f"{key}_status"] = "error"
                continue
            out[f"{key}_status"] = v["outcome"] if v["outcome"] != "rejected" else f"rejected:{v['rejection']}"
            out[f"{key}_filled"] = v["filled_base_lots"] / q["lots"] if q["lots"] else 0.0
            if v.get("cost_vs_mark_bps") is not None:
                out[f"{key}_cost_bps"] = v["cost_vs_mark_bps"]
        rec["markets"][sym] = out
    return rec


def cadence_stats(path: Path) -> dict[str, dict[str, float]]:
    """Per market: oracle writes per minute (mean over the five), worst third-freshest age, spot changes, flags."""
    rows = [json.loads(line) for line in path.read_text().splitlines() if line.strip()]
    rows = [r for r in rows if "error" not in r]
    out: dict[str, dict[str, float]] = {}
    if len(rows) < 2:
        return out
    span_min = max((rows[-1]["t_ms"] - rows[0]["t_ms"]) / 60_000, 1e-9)
    for sym in sorted({k for r in rows for k in r if k not in ("t_ms", "ctx_slot")}):
        writes = [set() for _ in range(5)]
        ages, values, flags = [], set(), set()
        for r in rows:
            m = r.get(sym)
            if not m:
                continue
            for i, (slot, ticks) in enumerate(m["spot"]):
                writes[i].add(slot)
                values.add(ticks)
            ages.append(sorted(r["ctx_slot"] - s for s, _ in m["spot"])[2])
            flags.add(m["flags"])
        out[sym] = {
            "writes_per_min_per_oracle": st.mean(len(w) - 1 for w in writes) / span_min,
            "third_freshest_age_slots_max": max(ages) if ages else None,
            "distinct_spot_values": len(values),
            "flags": sorted(flags),
        }
    return out


def main() -> None:
    here = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent
    passes = [flatten(p) for p in sorted(here.glob("pass_*.json")) if not p.name.endswith(".error.json")]
    failed = sorted(p.name for p in here.glob("pass_*.error.json"))
    cadences = {}
    for c in sorted(here.glob("cadence_*.jsonl")):
        ts = c.stem.split("_")[1]
        et = datetime.strptime(ts, "%Y%m%dT%H%M%SZ").replace(tzinfo=timezone.utc).astimezone(ET)
        cadences[ts] = {"session": session_of(et), "et": et.strftime("%a %H:%M"), "markets": cadence_stats(c)}
    (here / "analysis.json").write_text(json.dumps({"passes": passes, "cadence": cadences}, indent=1) + "\n")
    if not passes:
        print("no pass file")
        return

    by_session: dict[str, list[dict]] = defaultdict(list)
    for p in passes:
        by_session[p["session"]].append(p)
    sess = [s for s in ORDER if s in by_session]
    syms = sorted({s for p in passes for s in p["markets"]})
    print(f"passes: {len(passes)} from {passes[0]['et']} ET to {passes[-1]['et']} ET; failed to start: {len(failed)}")
    for s in sess:
        print(f"  {s:14s} {len(by_session[s]):3d} passes  ({by_session[s][0]['et']} to {by_session[s][-1]['et']} ET)")

    def vals(session: str, sym: str, key: str, transform=None) -> list[float]:
        out = [p["markets"][sym][key] for p in by_session[session] if sym in p["markets"] and key in p["markets"][sym]]
        return [transform(v) for v in out] if transform else out

    def cell(v: list[float], worst=max, fmt: str = "{:.0f}/{:.0f}") -> str:
        return fmt.format(st.median(v), worst(v)) if v else "-"

    header = "market  " + "  ".join(f"{s:>14s}" for s in sess)
    for side in ("sell", "buy"):
        for usd in (1_000, 10_000, 100_000):
            print(f"\nCOST of a ${usd:,} {side.upper()} versus the mark, bps (median/worst)")
            print(header)
            for sym in syms:
                print(f"{sym:6s}  " + "  ".join(f"{cell(vals(s, sym, f'{side}_{usd}_cost_bps')):>14s}" for s in sess))

    print("\nFILLED fraction of the $100k orders, sell and buy (lowest over the passes)")
    print(header)
    for sym in syms:
        row = []
        for s in sess:
            v = vals(s, sym, "sell_100000_filled") + vals(s, sym, "buy_100000_filled")
            row.append(f"{min(v):.2f}" if v else "-")
        print(f"{sym:6s}  " + "  ".join(f"{c:>14s}" for c in row))

    print("\nQUOTES not accepted, by session and status")
    for s in sess:
        counts = Counter(
            m[k] for p in by_session[s] for m in p["markets"].values() for k in m
            if k.endswith("_status") and m[k] != "accepted"
        )
        print(f"  {s:14s} {dict(counts) if counts else 'none'}")

    print("\nBAND: share of passes priced internally, band radius bps, |mark - last known index| bps (median/worst)")
    print(header)
    for sym in syms:
        row = []
        for s in sess:
            internal = vals(s, sym, "internal")
            share = f"{sum(internal) / len(internal):.0%}" if internal else "-"
            radius = vals(s, sym, "band_bps")
            dev = vals(s, sym, "mark_vs_last_known_index_bps", abs)
            row.append(f"{share} {cell(radius, max, '{:.0f}') if radius else '-'} {cell(dev, max, '{:.0f}/{:.0f}')}")
        print(f"{sym:6s}  " + "  ".join(f"{c:>14s}" for c in row))

    print("\nBOOK: spread bps and |mark - index| bps (median/worst)")
    for sym in syms:
        print(f"{sym:6s} spread  " + "  ".join(f"{cell(vals(s, sym, 'spread_bps'), max, '{:.1f}/{:.1f}'):>14s}" for s in sess))
        print(f"{sym:6s} m-i     " + "  ".join(
            f"{cell(vals(s, sym, 'mark_vs_index_bps', abs), max, '{:.1f}/{:.1f}'):>14s}" for s in sess))

    print("\nFUNDING, Hawkeye's current rate as returned (field current_funding_rate_micro_bps; unit not documented"
          " in the SDK), median per session")
    print(header)
    for sym in syms:
        print(f"{sym:6s}  " + "  ".join(
            f"{(f'{st.median(v):.0f}' if (v := vals(s, sym, 'funding_current_raw')) else '-'):>14s}" for s in sess))

    if cadences:
        print("\nORACLES (cadence windows): writes per minute per oracle (median/lowest), third-freshest age in slots"
              " (worst), distinct spot values seen (max)")
        by_s: dict[str, list[dict]] = defaultdict(list)
        for c in cadences.values():
            by_s[c["session"]].append(c)
        cs = [s for s in ORDER if s in by_s]
        csyms = sorted({m for c in cadences.values() for m in c["markets"]})
        print("market  " + "  ".join(f"{s:>18s}" for s in cs))
        for sym in csyms:
            row = []
            for s in cs:
                w = [c["markets"][sym]["writes_per_min_per_oracle"] for c in by_s[s] if sym in c["markets"]]
                a = [c["markets"][sym]["third_freshest_age_slots_max"] for c in by_s[s] if sym in c["markets"]]
                d = [c["markets"][sym]["distinct_spot_values"] for c in by_s[s] if sym in c["markets"]]
                row.append(f"{st.median(w):.1f}/{min(w):.1f} {max(a)} {max(d)}" if w else "-")
            print(f"{sym:6s}  " + "  ".join(f"{c:>18s}" for c in row))

    flags = sorted({m["flags"] for p in passes for m in p["markets"].values()})
    print(f"\nasset_flags values seen over the whole run: {flags}")


if __name__ == "__main__":
    main()
