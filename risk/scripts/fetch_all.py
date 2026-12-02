"""Fetch daily, hourly and 5-minute Yahoo bars for the whole universe into risk/data/raw/yahoo/."""
from __future__ import annotations

import json
import logging
import sys
from pathlib import Path

from vigil_risk.fetch_yahoo import fetch_universe
from vigil_risk.universe import load_universe


def main() -> int:
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s [%(name)s] %(message)s")
    tickers = [u.yahoo for u in load_universe()]
    failures = fetch_universe(tickers, refresh="--refresh" in sys.argv)
    out = Path(__file__).resolve().parents[1] / "data" / "raw" / "fetch_failures.json"
    out.write_text(json.dumps(failures, indent=1))
    logging.getLogger("fetch_all").info("done: %d tickers, %d with failures", len(tickers), len(failures))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
