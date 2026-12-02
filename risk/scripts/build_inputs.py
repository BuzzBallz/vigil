"""Stage 1: curate the measurements the calibration needs into risk/inputs/*.csv (committed).

Reads the internal research folder (not in the repository) and the cached Phoenix market list:

    cd risk && uv run python scripts/build_inputs.py [--research PATH]

The calibration (scripts/regenerate.py) never reads the research folder: it reads only these CSV files, so the
public repository regenerates risk-params.json from what it contains plus the cached market data.
"""
from __future__ import annotations

import argparse
import logging
from pathlib import Path

from vigil_risk.exit_costs import RESEARCH, build_inputs
from vigil_risk.phoenix_candles import fetch_markets


def main() -> int:
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s [%(name)s] %(message)s")
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--research", type=Path, default=RESEARCH)
    args = ap.parse_args()
    paths = build_inputs(args.research, markets=fetch_markets())
    for name, p in paths.items():
        logging.getLogger("build_inputs").info("wrote %s: %s", name, p.name)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
