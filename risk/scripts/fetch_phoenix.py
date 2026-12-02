"""Fetch Phoenix's own 1-minute candles for every equity perp into risk/data/raw/phoenix/ (read-only GETs).

    cd risk && uv run python scripts/fetch_phoenix.py            # fetch what is not cached
    cd risk && uv run python scripts/fetch_phoenix.py --refresh  # re-fetch everything
"""
from __future__ import annotations

import json
import logging
import sys

from vigil_risk.phoenix_candles import RAW_DIR, fetch_all


def main() -> int:
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s [%(name)s] %(message)s")
    failures = fetch_all(refresh="--refresh" in sys.argv)
    (RAW_DIR / "fetch_failures.json").write_text(json.dumps(failures, indent=1))
    logging.getLogger("fetch_phoenix").info("done, %d failures", len(failures))
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
