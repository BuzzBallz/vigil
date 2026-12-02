"""Export session test vectors from `vigil_risk.sessions` for the on-chain exit clock.

    cd risk && uv run python scripts/export_session_vectors.py          # write the files
    cd risk && uv run python scripts/export_session_vectors.py --check  # exit 1 if they differ

Writes, under `tests/fixtures/sessions/` at the repository root:

- `python-calendar.json`: the full closures and 13:00 early closes this module computes for
  2025-12-01 to 2027-12-31 (ET calendar days).
- `python-session-vectors.csv`: one row per instant, `ts,session,phase,pre_close,kind`:
  - `ts`: unix seconds, every instant in [2026-01-01T00:00Z, 2028-01-01T00:00Z);
  - `session`: `session_at(ts).session` (`OPEN`, `OVERNIGHT`, `WEEKEND`);
  - `phase`: `phase_at(ts)` (`pre`, `regular`, `post`, `closed`);
  - `pre_close`: 1 when `session_at(ts).pre_close`;
  - `kind`: why the instant is in the file (`edge` around a local time where a session can
    change, `pre` at the start of the 15 minutes before a close, `midnight`, `dst` around a
    daylight-saving change, `random`).

Edges: for every ET day, 04:00, 09:30, 13:00, 16:00 and 20:00 at -1 s, 0 and +1 s; 12:45 and
15:45 at -1 s and 0; 17:00 (the end of post-market after an early close); 00:00 at -1 s and 0.
DST: each change instant (2026-03-08 07:00Z, 2026-11-01 06:00Z, 2027-03-14 07:00Z,
2027-11-07 06:00Z) at -1 s, 0, +1 s. Random: 3,000 instants from `random.Random(20261202)`.

The Rust test `tests/sessions_cross.rs` recomputes every row with the program's exit clock.
`tests/test_session_vectors.py` checks that the committed files equal a fresh export.
"""
from __future__ import annotations

import argparse
import json
import random
import sys
from datetime import date, datetime, time, timedelta
from pathlib import Path

from vigil_risk import sessions as S

REPO = Path(__file__).resolve().parents[2]
OUT_DIR = REPO / "tests" / "fixtures" / "sessions"
CALENDAR_FILE = OUT_DIR / "python-calendar.json"
VECTORS_FILE = OUT_DIR / "python-session-vectors.csv"

CAL_FIRST = date(2025, 12, 1)
CAL_LAST = date(2027, 12, 31)
START = datetime(2026, 1, 1, tzinfo=S.UTC)
END = datetime(2028, 1, 1, tzinfo=S.UTC)
SEED = 20261202
RANDOM_COUNT = 3000

EDGE_TIMES = [time(4, 0), time(9, 30), time(13, 0), time(16, 0), time(20, 0)]
PRE_TIMES = [time(12, 45), time(15, 45)]
DST_CHANGES = [
    datetime(2026, 3, 8, 7, 0, tzinfo=S.UTC),
    datetime(2026, 11, 1, 6, 0, tzinfo=S.UTC),
    datetime(2027, 3, 14, 7, 0, tzinfo=S.UTC),
    datetime(2027, 11, 7, 6, 0, tzinfo=S.UTC),
]


def calendar_json() -> str:
    closures: list[str] = []
    early: list[str] = []
    d = CAL_FIRST
    while d <= CAL_LAST:
        if d.weekday() < 5 and d in S.holidays(d.year):
            closures.append(d.isoformat())
        if d in S.early_closes(d.year):
            early.append(d.isoformat())
        d += timedelta(days=1)
    doc = {
        "generated_by": "risk/scripts/export_session_vectors.py",
        "source": "vigil_risk.sessions.holidays and early_closes (NYSE Rule 7.2 rules, "
                  "audited against SPY daily bars 2012-2026)",
        "first_day": CAL_FIRST.isoformat(),
        "last_day": CAL_LAST.isoformat(),
        "closures": closures,
        "early_closes": early,
    }
    return json.dumps(doc, indent=1) + "\n"


def _et_instant(d: date, t: time) -> int:
    return int(datetime.combine(d, t, S.ET).timestamp())


def instants() -> list[tuple[int, str]]:
    lo, hi = int(START.timestamp()), int(END.timestamp())
    out: dict[int, str] = {}

    def add(ts: int, kind: str) -> None:
        if lo <= ts < hi and ts not in out:
            out[ts] = kind

    d = date(2025, 12, 31)
    while d <= date(2028, 1, 1):
        for t in EDGE_TIMES:
            base = _et_instant(d, t)
            for delta in (-1, 0, 1):
                add(base + delta, "edge")
        for t in PRE_TIMES:
            base = _et_instant(d, t)
            for delta in (-1, 0):
                add(base + delta, "pre")
        add(_et_instant(d, time(17, 0)), "edge")
        base = _et_instant(d, time(0, 0))
        for delta in (-1, 0):
            add(base + delta, "midnight")
        d += timedelta(days=1)
    for change in DST_CHANGES:
        base = int(change.timestamp())
        for delta in (-1, 0, 1):
            add(base + delta, "dst")
    rng = random.Random(SEED)
    for _ in range(RANDOM_COUNT):
        add(rng.randrange(lo, hi), "random")
    return sorted(out.items())


def vectors_csv() -> str:
    lines = ["ts,session,phase,pre_close,kind"]
    for ts, kind in instants():
        instant = datetime.fromtimestamp(ts, S.UTC)
        st = S.session_at(instant)
        phase = S.phase_at(instant)
        lines.append(f"{ts},{st.session.value},{phase.value},{int(st.pre_close)},{kind}")
    return "\n".join(lines) + "\n"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true", help="compare instead of writing")
    args = parser.parse_args()
    files = {CALENDAR_FILE: calendar_json(), VECTORS_FILE: vectors_csv()}
    if args.check:
        stale = [p for p, text in files.items() if not p.exists() or p.read_text() != text]
        for p in stale:
            print(f"stale: {p}", file=sys.stderr)
        return 1 if stale else 0
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    for p, text in files.items():
        p.write_text(text)
        print(f"wrote {p} ({text.count(chr(10))} lines)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
