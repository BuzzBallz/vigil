"""Backtest of the risk model (plan item R05): flat haircut (A), session-aware weights (B), session-aware weights
with the hedge before the dark (C), on the same history and the same borrowers.

Design: docs/backtest.md section 1. Modules:
  engine    deterministic daily engine of one account (money flows, accounting identity, the three rules)
  market    daily paths, calendar rows, hours, costs and basis from the cached R01 tables and risk/inputs
  weights   out-of-sample weight tables (yearly expanding-window z-quantiles through the calibration's own
            functions, the day's sigma), flat tables, capacity and the equal-capacity match
  metrics   bad debt, capacity, forced sales, hedge cost, pool liquidity, lender return, year block bootstrap
  intraday  the second, shorter experiment on Phoenix's minute marks (in sample)

This is a package and not a module `vigil_risk/backtest.py` on purpose: `calibrate.code_sha256()` hashes
`vigil_risk/*.py` into the hashed part of risk-params.json, so a new top-level file would change the calibration's
code hash at its next regeneration although no calibration code changed.
"""
from __future__ import annotations

from .engine import (  # noqa: F401
    BEHAVIOURS,
    REGIMES,
    ROW_EVENT,
    ROW_EVENT_WEEKEND,
    ROW_WEEKDAY,
    ROW_WEEKEND,
    AccountingError,
    AssetCosts,
    AssetPath,
    BacktestError,
    SimConfig,
    run_account,
)
