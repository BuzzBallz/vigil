"""Calibration v2 (spec 5 with the decisions of 2 Dec): measured data -> weight tables -> risk-params.json + hash.

Haircuts, per collateral token a, row s, size tier k (brackets: below $10k, $10k to $100k, above) and level L
(maintenance, initial). The weight is 1 - haircut, in basis points, rounded down.

Unhedged slice, by exit path:
  perp path (OPEN, EXTENDED, NIGHT: the perp is externally priced, the keeper hedges within the reaction time and
  the token is then sold patiently, in clips):
      h = R(s, L) + lambda_perp(s, k) + beta + T + kappa_u(L)
  OPEN also has the direct token sale:
      h_OPEN = min(perp path, R(OPEN, L) + max(T, lambda_token(k) + 50 bps) + kappa_u(L))   per tier
  WEEKEND, EVENT (nothing can be done during the interval):
      h = R_gap(L) + lambda_perp(first external session after the interval, k) + beta + T + kappa_u(L)
      WEEKEND -> NIGHT (Phoenix's external pricing resumes Sunday 20:00); EVENT -> OPEN (the earnings gap is
      measured to the next open).
Hedged slice (one pair per row, size-free because the exit is patient):
      h0 = beta + lambda_perp round trip + T + kappa_h(L)
      w_hedged = (1 - h0 - U) / (1 - U)   (0 when U >= 1 - h0),   shortfall = U h0 / (1 - U)
  The shortfall [D, accepted 2 Dec as the working definition]: the short is margined to survive the L-level
  up-move U of the interval with no top-up (margin = Phoenix maintenance + band on WEEKEND + U, published as
  `hedge_margin`); over that move the short's loss U x H hits the hedge account's equity in full while the
  long's gain is credited at w_hedged, so health falls by (1 - w_hedged) U H. Charging it in the weight gives the
  closed form above. A rally beyond U is the (1 - L) tail: no bad debt (the stock gained more than the margin
  lost, spec 4.4); the slice is unhedged again.

Components
  R        z-quantile of the reaction-time move (15 min, pooled over the group) times the asset's sigma, with the
           missed-session floor: R(s, initial) = max(q99.9 reaction, q99 whole interval), R(s, maintenance) =
           max(q99 reaction, q95 whole interval), for OPEN, EXTENDED (pre-market, the longer window) and NIGHT;
           NIGHT is never below EXTENDED. Gap rows (WEEKEND, EVENT): q99 / q99.9 of the whole gap (v1 rules).
  lambda   perp: worst pass + taker fee by tier ($1k, $10k, $100k measured); above $100k ten times the $100k
           cost, [A] linear in size, to be measured. Token (OPEN only): AMM quote curve, v1 bracket secants.
  beta     v1: the 1% lower quantile of the token-to-index basis, as a cost.
  T        terminal allowance = the liquidation bonus: liq_bonus_bps = min(ceil(token $100k sale in OPEN + 50), 300).
  kappa    model-risk margin, a POLICY parameter (not a measurement): unhedged 500 / 250 bps, hedged 300 / 150 bps
           (initial / maintenance).
Listing (spec 6.1 criterion 3): a token whose $100k sale in OPEN was not measured or costs more than 250 bps is
`listed: false` and gets no table.
Layers: `model` (no floor, no kappa), `floor` (floor, no kappa), `final` (floor and kappa). Only `final` is
hashed and validated; the others are published in the unhashed part.
Rounding: risk summed in floating point, rounded UP to a whole bp; risk of 10,000 bps or more gives weight 0 and is
listed in `zero_weight_cells`. Nothing is clipped: `validate_weight_table` enforces the program's write invariants
and raises.
Weekday equalisation [D, 2 Dec]: in the final table OPEN, EXTENDED and NIGHT take, cell by cell, the lowest of the
three (`EQUALISATION_REASON`); the unequalised rows stay in the `kappa` layer. Layers: model -> floor -> kappa ->
final (equalised).
OPEN's direct-sale path [D, 2 Dec]: R(OPEN, L) + max(T, lambda_token(k) + 50 bps) + kappa_u(L): the bonus and the
token's own cost are the same money at the clip size, so they are not added.
"""
from __future__ import annotations

import hashlib
import json
import logging
import math
from dataclasses import dataclass, field, replace
from datetime import date
from pathlib import Path
from typing import Any

import numpy as np
import polars as pl

from . import exit_costs as EC
from . import moves as M
from .fetch_yahoo import RISK_ROOT
from .stats import BUCKETS, add_group_columns, group_expr
from .tails import fit_gpd_down

log = logging.getLogger("vigil_risk.calibrate")

FORMAT = "vigil-risk-params/2"
ROWS: tuple[str, ...] = ("OPEN", "EXTENDED", "NIGHT", "WEEKEND", "EVENT")
LEVELS: dict[str, float] = {"maintenance": 0.99, "initial": 0.999}
WHOLE_LEVELS: dict[str, float] = {"maintenance": 0.95, "initial": 0.99}
KAPPA_U: dict[str, float] = {"maintenance": 0.025, "initial": 0.05}
KAPPA_H: dict[str, float] = {"maintenance": 0.015, "initial": 0.03}
LIQ_BONUS_ADD_BPS = 50
LIQ_BONUS_CAP_BPS = 300
LISTING_SIZE_USD = 100_000
LISTING_MAX_COST_BPS = 250.0
THRESHOLDS_USD: tuple[int, int] = (10_000, 100_000)
MICRO = 1_000_000
BPS = 10_000
REACTION_MIN = 15
MIN_TAIL_OBS = 10            # empirical quantile only with at least 10 observations beyond it
MIN_OWN_INTERVALS = 500      # spec 5: names with fewer gap intervals take the pooled row of their group
SIGMA_FALLBACK_Q = 0.90
SIGMA_MIN_OWN = 5
BOOT_B = 200
SEED = 20261202
HEDGE_COST_SIZE_USD = 100_000
LINEAR_ABOVE_LAST = 10.0     # [A] cost above $100k = 10 x the $100k cost (linear in size)
NO_EXIT = 1.0
MAX_SAFE_INT = 2**53 - 1
EXIT_AFTER: dict[str, str] = {"WEEKEND": "NIGHT", "EVENT": "OPEN"}
LAYERS: tuple[str, ...] = ("model", "floor", "kappa", "final")
COMPUTED_LAYERS: tuple[str, ...] = ("model", "floor", "kappa")   # "final" = "kappa" with the weekday rows equalised
WEEKDAY_ROWS: tuple[str, ...] = ("OPEN", "EXTENDED", "NIGHT")
TOKEN_PATH_ADD_BPS = 50
EQUALISATION_REASON = (
    "OPEN, EXTENDED and NIGHT take, cell by cell (each tier, each level and the hedged pair), the lowest of the "
    "three [D, 2 Dec]. The three externally priced rows rest on different sources and sample lengths (14 years of "
    "open-to-close for OPEN; Phoenix blocks and two years of hourly bars for EXTENDED; the dark window for NIGHT), "
    "so the table does not claim a difference between them that the data cannot support; distinct rows would also "
    "make accounts near the limit be hedged every morning and unhedged every evening.")
SIGMA_MODES: tuple[str, ...] = ("own60", "own60_drop_max")


class CalibrationError(ValueError):
    """The calibration cannot produce a parameter with the data it was given."""


class RiskParamsInvariantError(ValueError):
    """A weight table violates an invariant the program enforces on write."""


# ===================================================================================================== tails

@dataclass(frozen=True)
class TailQ:
    value: float        # magnitude of the move (positive fraction or z units)
    method: str         # empirical | gpd
    n: int


def tail_quantile(x: np.ndarray, p: float, side: str) -> TailQ | None:
    """|q| of the down (side='down') or up ('up') tail of x at level p, or None if neither estimate is supported.

    Empirical when n (1 - p) >= MIN_TAIL_OBS, otherwise the GPD fit of `tails.fit_gpd_down` (threshold at the
    worst 10%, at least 30 exceedances).
    """
    x = np.asarray(x, dtype=float)
    x = x[np.isfinite(x)]
    if side not in ("down", "up"):
        raise ValueError(side)
    losses = -x if side == "down" else x
    n = int(losses.size)
    if n == 0:
        return None
    if n * (1 - p) >= MIN_TAIL_OBS:
        return TailQ(float(np.quantile(losses, p)), "empirical", n)
    fit = fit_gpd_down(-losses)
    if fit is None or (1 - p) >= fit.n_exceed / fit.n:
        return None
    return TailQ(float(fit.var(p)), "gpd", n)


def bootstrap_interval(x: np.ndarray, p: float, side: str, b: int = BOOT_B, seed: int = SEED) -> tuple[float, float]:
    """Percentile 95% interval of `tail_quantile` under the iid bootstrap (same estimator in each resample)."""
    rng = np.random.default_rng(seed)
    x = np.asarray(x, dtype=float)
    x = x[np.isfinite(x)]
    vals = []
    for _ in range(b):
        q = tail_quantile(rng.choice(x, size=x.size, replace=True), p, side)
        if q is not None:
            vals.append(q.value)
    if len(vals) < b // 2:
        raise CalibrationError(f"bootstrap: only {len(vals)} of {b} resamples estimable")
    return float(np.quantile(vals, 0.025)), float(np.quantile(vals, 0.975))


# ===================================================================================================== samples

@dataclass(frozen=True)
class SampleSet:
    """z-scored samples by key: 'react|<group>|<row>|<source>', 'whole|<group>|<row>|<source>',
    'gap|<group or ticker>|<bucket>'."""
    z: dict[str, np.ndarray]

    def get(self, key: str) -> np.ndarray:
        return self.z.get(key, np.array([], dtype=float))


REACTION_SOURCES: dict[str, tuple[tuple[str, str], ...]] = {
    # row -> (source, phase) pairs of 15-minute z moves pooled per group; the row takes the worst source.
    "OPEN": (("yahoo", "OPEN"), ("phoenix", "OPEN")),
    "EXTENDED": (("yahoo", "EXTENDED_pre"), ("yahoo", "EXTENDED_post"), ("phoenix", "EXTENDED_pre"),
                 ("phoenix", "EXTENDED_post")),
    "NIGHT": (("phoenix", "NIGHT"),),
}
WHOLE_SOURCES: dict[str, tuple[tuple[str, str], ...]] = {
    # row -> whole-interval move sources (the missed-session floor); the row takes the worst source.
    "OPEN": (("gaps_oc", "OPEN"), ("phoenix_whole", "OPEN")),                      # 09:30 to the close
    "EXTENDED": (("yahoo1h_whole", "EXTENDED_pre"), ("phoenix_whole", "EXTENDED_pre")),   # pre-market
    "NIGHT": (("dark", "NIGHT_whole_window"), ("phoenix_whole", "NIGHT")),        # 20:00 to 04:00
}
GAP_BUCKETS: dict[str, str] = {"WEEKEND": "closed_long_ex_earn", "EVENT": "earnings"}


def build_samples(gz: pl.DataFrame, moves_z: pl.DataFrame) -> SampleSet:
    """gz: gaps with `group`, `z_gap`, `z_oc`. moves_z: moves with `z`, `group`, `phase`, `source`, `horizon_min`."""
    out: dict[str, np.ndarray] = {}
    mv = moves_z.filter(pl.col("z").is_finite())
    for (grp, src, ph, h), d in mv.group_by(["group", "source", "phase", "horizon_min"], maintain_order=True):
        arr = d.sort("ticker", "ts_utc")["z"].to_numpy()
        for row, pairs in REACTION_SOURCES.items():
            if (src, ph) in pairs and h == REACTION_MIN:
                out[f"react|{grp}|{row}|{src}:{ph}"] = arr
        for row, pairs in WHOLE_SOURCES.items():
            if (src, ph) in pairs and h == 0:
                out[f"whole|{grp}|{row}|{src}:{ph}"] = arr
    g = gz.filter(pl.col("z_gap").is_finite())
    for bucket in sorted(set(GAP_BUCKETS.values())):
        sub = g.filter(BUCKETS[bucket]).sort("ticker", "date")
        for (grp,), d in sub.group_by(["group"], maintain_order=True):
            out[f"gap|{grp}|{bucket}"] = d["z_gap"].to_numpy()
        for (tk,), d in sub.group_by(["ticker"], maintain_order=True):
            out[f"gap|{tk}|{bucket}"] = d["z_gap"].to_numpy()
    oc = gz.filter(pl.col("z_oc").is_finite()).sort("ticker", "date")
    for (grp,), d in oc.group_by(["group"], maintain_order=True):
        out[f"whole|{grp}|OPEN|gaps_oc:OPEN"] = d["z_oc"].to_numpy()
    return SampleSet(out)


@dataclass(frozen=True)
class ZChoice:
    z: float
    method: str
    n: int
    key: str


def _worst(s: SampleSet, prefix: str, group: str, row: str, pairs: tuple[tuple[str, str], ...], p: float,
           side: str) -> ZChoice | None:
    best: ZChoice | None = None
    for src, ph in pairs:
        key = f"{prefix}|{group}|{row}|{src}:{ph}"
        q = tail_quantile(s.get(key), p, side)
        if q is not None and (best is None or q.value > best.z):
            best = ZChoice(q.value, q.method, q.n, key)
    return best


def reaction_z(s: SampleSet, group: str, row: str, p: float, side: str) -> ZChoice:
    """Worst z-quantile over the reaction-time sources of a row, pooled over the group."""
    best = _worst(s, "react", group, row, REACTION_SOURCES[row], p, side)
    if best is None:
        raise CalibrationError(f"no reaction-time sample supports {row} {side} at {p} for group {group}")
    return best


def whole_z(s: SampleSet, group: str, row: str, p: float, side: str) -> ZChoice:
    """Worst z-quantile over the whole-interval sources of a row, pooled over the group."""
    best = _worst(s, "whole", group, row, WHOLE_SOURCES[row], p, side)
    if best is None:
        raise CalibrationError(f"no whole-interval sample supports {row} {side} at {p} for group {group}")
    return best


def gap_z(s: SampleSet, ticker: str, group: str, n_gaps: int, row: str, p: float, side: str) -> ZChoice:
    """Own z-quantile if the name has >= 500 gap intervals and its sample supports the level; else pooled."""
    bucket = GAP_BUCKETS[row]
    if row != "EVENT" and n_gaps >= MIN_OWN_INTERVALS:
        key = f"gap|{ticker}|{bucket}"
        q = tail_quantile(s.get(key), p, side)
        if q is not None:
            return ZChoice(q.value, q.method, q.n, key)
    key = f"gap|{group}|{bucket}"
    q = tail_quantile(s.get(key), p, side)
    if q is None:
        raise CalibrationError(f"pooled sample {key} does not support {side} at {p}")
    return ZChoice(q.value, q.method, q.n, key)


# ===================================================================================================== exits

@dataclass(frozen=True)
class Cost:
    bps: float
    rule: str


class ExitBook:
    """Resolves exit costs from the tidy table, applying the stated fallback rules for empty cells.

    Perp (cost vs mark, before the taker fee), at $1k, $10k, $100k:
      P0 measured with a full fill -> the worst run;
      P1 only the impact against a $1k sale measured (night run) -> impact + the worst $1k cost vs mark measured on
         any market in that session;
      P2 the session not measured for this market -> the worst of this market's measured sessions at that size;
      P3 the market never measured at that size -> the worst of all measured markets in that session (or, if none,
         in any session) at that size.
      Above $100k: no measurement is used [A]: ten times the resolved $100k cost (linear in size).
    Token (AMM sale vs k x mark): T0 measured -> worst run; T1 the session not measured -> worst of the token's
    measured sessions at that size; T2 never measured at that size (no route) -> no exit (1.0).
    Negative costs (a sale above the mark) are floored at 0.
    """

    def __init__(self, table: pl.DataFrame) -> None:
        self.t = table
        self._cells: dict[tuple[str, str, str, int], dict[str, Any]] = {
            (r["instrument"], r["asset"], r["session"], r["size_usd"]): r for r in table.iter_rows(named=True)}

    def _measured_perp(self, asset: str, session: str, size: int) -> float | None:
        r = self._cells.get(("perp", asset, session, size))
        if r is None or r["cost_bps"] is None:
            return None
        if r["fill_min"] is not None and r["fill_min"] < EC.FULL_FILL:
            return None
        return float(r["cost_bps"])

    def _worst_1k(self, session: str) -> float | None:
        vals = [v for (i, a, s, x), r in self._cells.items()
                if i == "perp" and s == session and x == 1_000 and (v := self._measured_perp(a, s, x)) is not None]
        return max(vals) if vals else None

    def _perp_in_session(self, asset: str, session: str, size: int) -> Cost | None:
        v = self._measured_perp(asset, session, size)
        if v is not None:
            return Cost(v, "P0 measured")
        r = self._cells.get(("perp", asset, session, size))
        if r is not None and r["impact_vs_1k_bps"] is not None:
            w1k = self._worst_1k(session)
            if w1k is not None:
                return Cost(float(r["impact_vs_1k_bps"]) + w1k, "P1 impact + worst $1k vs mark")
        return None

    def perp(self, asset: str, session: str, size: int) -> Cost:
        if size > HEDGE_COST_SIZE_USD:
            base = self.perp(asset, session, HEDGE_COST_SIZE_USD)
            return Cost(LINEAR_ABOVE_LAST * base.bps, "[A] linear in size: 10 x the $100k cost")
        c = self._perp_in_session(asset, session, size)
        if c is None:
            others = [x for s in EC.SESSIONS if s != session
                      if (x := self._perp_in_session(asset, s, size)) is not None]
            if others:
                c = Cost(max(o.bps for o in others), "P2 worst other session")
        if c is None:
            pool = [x.bps for (i, a, s, sz) in self._cells if i == "perp" and s == session and sz == size
                    if (x := self._perp_in_session(a, s, sz)) is not None]
            if not pool:
                pool = [x.bps for (i, a, s, sz) in self._cells if i == "perp" and sz == size
                        if (x := self._perp_in_session(a, s, sz)) is not None]
            if not pool:
                raise CalibrationError(f"no perp cost measured at ${size:,} anywhere")
            c = Cost(max(pool), "P3 worst of all markets")
        return Cost(max(c.bps, 0.0), c.rule)

    def token(self, token: str, session: str, size: int) -> Cost:
        r = self._cells.get(("token", token, session, size))
        if r is not None and r["cost_bps"] is not None:
            return Cost(max(float(r["cost_bps"]), 0.0), "T0 measured")
        others = [float(rr["cost_bps"]) for (i, a, s, x), rr in self._cells.items()
                  if i == "token" and a == token and x == size and rr["cost_bps"] is not None]
        if others:
            return Cost(max(max(others), 0.0), "T1 worst other session")
        return Cost(NO_EXIT * BPS, "T2 no exit measured")

    def token_measured(self, token: str, session: str, size: int) -> float | None:
        r = self._cells.get(("token", token, session, size))
        return None if r is None or r["cost_bps"] is None else float(r["cost_bps"])


def tier_lambdas(cost_bps: dict[int, float], fee_bps: float = 0.0) -> tuple[list[float], list[float]]:
    """Bracket lambdas (fractions) for [0, t0), [t0, t1), [t1, inf) from average costs at $1k, $10k, $100k, $1M.

    With C(x) = x c(x) the total cost of selling x, each tier's lambda is the smallest constant that keeps the
    bracketed deduction D(x) >= C(x) at every given size: lambda0 = max(c(1k), c(10k));
    lambda1 = (C(100k) - D(10k)) / 90k; lambda2 = (C(1M) - D(100k)) / 900k; then made non-decreasing (running
    max, which only raises later tiers) and floored at 0, and the fee added. Returns (lambdas, raw secants).
    """
    c = {x: v / BPS for x, v in cost_bps.items()}
    t0, t1 = THRESHOLDS_USD
    l0 = max(c[1_000], c[10_000])
    d_t0 = l0 * t0
    l1 = (c[100_000] * 100_000 - d_t0) / (t1 - t0)
    d_t1 = d_t0 + l1 * (t1 - t0)
    l2 = (c[1_000_000] * 1_000_000 - d_t1) / (1_000_000 - t1)
    raw = [l0, l1, l2]
    lam, run = [], 0.0
    for v in raw:
        run = max(run, v, 0.0)
        lam.append(min(run + fee_bps / BPS, NO_EXIT))
    return lam, raw


def perp_tier_lambdas(cost_bps: dict[int, float], fee_bps: float) -> tuple[list[float], list[float]]:
    """Perp tiers (decision 7): tier 0 = max(c(1k), c(10k)); tier 1 = the secant that covers C(100k); tier 2 =
    the $100k cost times ten ([A] linear in size). Made non-decreasing, fee added. Returns (lambdas, raw)."""
    c = {x: v / BPS for x, v in cost_bps.items() if x <= HEDGE_COST_SIZE_USD}
    t0, t1 = THRESHOLDS_USD
    l0 = max(c[1_000], c[10_000])
    l1 = (c[100_000] * 100_000 - l0 * t0) / (t1 - t0)
    l2 = LINEAR_ABOVE_LAST * c[100_000]
    raw = [l0, l1, l2]
    lam, run = [], 0.0
    for v in raw:
        run = max(run, v, 0.0)
        lam.append(min(run + fee_bps / BPS, NO_EXIT))
    return lam, raw


# ===================================================================================================== model

@dataclass(frozen=True)
class Collateral:
    token: str
    issuer: str
    mint: str
    decimals: int
    token_program: str
    underlying: str
    perp: str
    multiplier_effective: str


@dataclass
class AssetResult:
    coll: Collateral
    group: str
    listed: bool
    listing_reason: str
    n_gaps: int
    sigma: float = 0.0
    sigma_rule: str = ""
    beta: float = 0.0
    beta_rule: str = ""
    liq_bonus_bps: int = 0
    token_100k_open_bps: float | None = None
    lam_perp: dict[str, list[float]] = field(default_factory=dict)      # session -> per tier (fee included)
    lam_perp_rules: dict[str, str] = field(default_factory=dict)
    lam_token: list[float] = field(default_factory=list)                # OPEN, per tier
    lam_token_rule: str = ""
    lam_rt: float = 0.0                                                # hedge round trip
    R: dict[str, dict[str, dict[str, float]]] = field(default_factory=dict)   # layer -> row -> level
    U: dict[str, dict[str, dict[str, float]]] = field(default_factory=dict)
    choice: dict[str, ZChoice] = field(default_factory=dict)          # "<row>.<part>.<level>" -> sample
    floor_bound: list[str] = field(default_factory=list)              # "<row>.<level>" where whole > reaction
    night_floor_bound: list[str] = field(default_factory=list)
    band: float = 0.0
    mm_short: float = 0.0
    tables: dict[str, dict[str, Any]] = field(default_factory=dict)  # layer -> on-chain table
    paths: dict[str, list[str]] = field(default_factory=dict)        # OPEN path per tier and level (final)
    risk_float: dict[str, Any] = field(default_factory=dict)
    zero_cells: list[str] = field(default_factory=list)
    open_below_extended_by_layer: dict[str, list[str]] = field(default_factory=dict)
    weekday_binding: dict[str, str] = field(default_factory=dict)    # "<tier|hedged>.<level>" -> lowest row
    assumed_cells: list[str] = field(default_factory=list)


def risk_to_weight(risk: float) -> int:
    """Weight in bps from a risk fraction: risk rounded UP to a whole bp, weight = 10,000 - risk, floor 0."""
    if not math.isfinite(risk) or risk < 0:
        raise CalibrationError(f"invalid risk {risk}")
    return max(BPS - math.ceil(risk * BPS), 0)


def hedged_haircut(h0: float, u: float) -> tuple[float, float]:
    """(haircut, shortfall) of the hedged slice from the other haircuts h0 and the up-move U."""
    w = max(0.0, (1 - h0 - u) / (1 - u)) if u < 1 else 0.0
    return 1 - w, (1 - w) - h0


class Model:
    def __init__(self, samples: SampleSet, exits: ExitBook, basis: pl.DataFrame, perp_markets: pl.DataFrame,
                 sigma_now: pl.DataFrame, n_gaps: dict[str, int], groups: dict[str, str],
                 levels: dict[str, float] | None = None, whole_levels: dict[str, float] | None = None,
                 kappa_u: dict[str, float] | None = None, kappa_h: dict[str, float] | None = None,
                 sigma_mode: str = "own60") -> None:
        self.s = samples
        self.exits = exits
        self.basis = basis
        self.perp_markets = {r["symbol"]: r for r in perp_markets.iter_rows(named=True)}
        self.sigma_now = sigma_now
        self.n_gaps = n_gaps
        self.groups = groups
        self.levels = dict(levels or LEVELS)
        self.whole_levels = dict(whole_levels or WHOLE_LEVELS)
        self.kappa_u = dict(kappa_u if kappa_u is not None else KAPPA_U)
        self.kappa_h = dict(kappa_h if kappa_h is not None else KAPPA_H)
        if sigma_mode not in SIGMA_MODES:
            raise CalibrationError(f"sigma mode {sigma_mode}")
        self.sigma_mode = sigma_mode
        if not (0.5 < self.levels["maintenance"] <= self.levels["initial"] < 1):
            raise CalibrationError(f"levels {self.levels}")
        if any(v < 0 for v in (*self.kappa_u.values(), *self.kappa_h.values())):
            raise CalibrationError("kappa must be non-negative")

    def with_options(self, **kw: Any) -> "Model":
        """Same samples and inputs, other levels, kappa or sigma mode (for the sensitivity runs)."""
        args = dict(levels=self.levels, whole_levels=self.whole_levels, kappa_u=self.kappa_u, kappa_h=self.kappa_h,
                    sigma_mode=self.sigma_mode)
        args.update(kw)
        return Model(self.s, self.exits, self.basis, pl.DataFrame(list(self.perp_markets.values())),
                     self.sigma_now, self.n_gaps, self.groups, **args)

    # ------------------------------------------------------------------------------------------- sigma, beta
    def sigma(self, ticker: str) -> tuple[float, str]:
        row = self.sigma_now.filter(pl.col("ticker") == ticker)
        col = "sigma" if self.sigma_mode == "own60" else "sigma_drop_max"
        own = None if row.height == 0 or col not in row.columns else row[col][0]
        n = 0 if row.height == 0 else int(row["n_returns"][0])
        if own is not None and np.isfinite(own) and n >= M.SIGMA_MIN:
            label = "own 60-day sd" if self.sigma_mode == "own60" else "own 60-day sd without the largest move"
            return float(own), f"{label} ({min(n, M.SIGMA_WINDOW)} returns)"
        grp = self.groups.get(ticker, "single_name")
        peers = [float(v) for t, v in zip(self.sigma_now["ticker"].to_list(), self.sigma_now["sigma"].to_list(),
                                          strict=True)
                 if v is not None and np.isfinite(v) and self.groups.get(t) == grp]
        if not peers:
            raise CalibrationError(f"{ticker}: no sigma and no peer sigma in group {grp}")
        floor = float(np.quantile(peers, SIGMA_FALLBACK_Q))
        own_short = row["sd_all"][0] if row.height and "sd_all" in row.columns else None
        if own_short is not None and np.isfinite(own_short) and n >= SIGMA_MIN_OWN and own_short > floor:
            return float(own_short), f"own sd of {n} returns (short history, above the group q90)"
        return floor, f"group {grp} q90 of current sigmas ({n} own returns)"

    def beta(self, token: str) -> tuple[float, str]:
        b = self.basis.filter(pl.col("token") == token)
        if b.height:
            net = ((1 + b["p1_bps"] / BPS) / b["unit_factor_k"] - 1) * BPS
            return max(0.0, -float(net.min())) / BPS, f"own p1 basis, worst of {b.height} regimes"
        allb = ((1 + self.basis["p1_bps"] / BPS) / self.basis["unit_factor_k"] - 1) * BPS
        return max(0.0, -float(allb.min())) / BPS, "not measured: worst p1 basis of all measured tokens"

    def fee_bps(self, perp: str) -> float:
        m = self.perp_markets.get(perp)
        if m is None:
            raise CalibrationError(f"{perp}: no Phoenix market parameters")
        return float(m["taker_fee_bps"])

    # ------------------------------------------------------------------------------------------- listing
    def listing(self, c: Collateral) -> tuple[bool, str, float | None]:
        v = self.exits.token_measured(c.token, "OPEN", LISTING_SIZE_USD)
        if v is None:
            return False, "the $100k sale in OPEN was not measured (no AMM route or no quote)", None
        if v > LISTING_MAX_COST_BPS:
            return False, f"the $100k sale in OPEN costs {v:.0f} bps, above {LISTING_MAX_COST_BPS:.0f}", v
        return True, f"the $100k sale in OPEN costs {v:.0f} bps (at most {LISTING_MAX_COST_BPS:.0f})", v

    # ------------------------------------------------------------------------------------------- exits
    def exits_for(self, c: Collateral, res: AssetResult) -> None:
        fee = self.fee_bps(c.perp)
        for s in ("OPEN", "EXTENDED", "NIGHT"):
            cs = {x: self.exits.perp(c.perp, s, x) for x in (1_000, 10_000, 100_000)}
            res.lam_perp[s], _ = perp_tier_lambdas({x: v.bps for x, v in cs.items()}, fee)
            res.lam_perp_rules[s] = (f"perp sale in {s}, worst pass + {fee:g} bps fee: "
                                     + ", ".join(sorted({v.rule for v in cs.values()}))
                                     + "; tier 2 [A] 10 x the $100k cost")
        tok = {x: self.exits.token(c.token, "OPEN", x) for x in EC.SIZES_USD}
        res.lam_token, _ = tier_lambdas({x: v.bps for x, v in tok.items()})
        res.lam_token_rule = "token AMM sale in OPEN: " + ", ".join(sorted({v.rule for v in tok.values()}))
        worst100 = max(self.exits.perp(c.perp, s, HEDGE_COST_SIZE_USD).bps for s in ("OPEN", "EXTENDED", "NIGHT"))
        res.lam_rt = 2 * (worst100 + fee) / BPS

    # ------------------------------------------------------------------------------------------- R and U
    def moves_for(self, c: Collateral, res: AssetResult) -> None:
        grp, sig = res.group, res.sigma
        n_g = self.n_gaps.get(c.underlying, 0)
        R: dict[str, dict[str, dict[str, float]]] = {"model": {}, "floor": {}}
        U: dict[str, dict[str, dict[str, float]]] = {"model": {}, "floor": {}}
        for row in ROWS:
            for d in (*R.values(), *U.values()):
                d[row] = {}
            for lvl, p in self.levels.items():
                if row in REACTION_SOURCES:
                    rz, ruz = (reaction_z(self.s, grp, row, p, side) for side in ("down", "up"))
                    pw = self.whole_levels[lvl]
                    wz, wuz = (whole_z(self.s, grp, row, pw, side) for side in ("down", "up"))
                    res.choice[f"{row}.reaction.{lvl}"] = rz
                    res.choice[f"{row}.whole.{lvl}"] = wz
                    R["model"][row][lvl], U["model"][row][lvl] = rz.z * sig, ruz.z * sig
                    R["floor"][row][lvl] = max(rz.z, wz.z) * sig
                    U["floor"][row][lvl] = max(ruz.z, wuz.z) * sig
                    if wz.z > rz.z:
                        res.floor_bound.append(f"{row}.{lvl}")
                else:
                    gap_row = row
                    if row == "EVENT" and not self.s.get(f"gap|{grp}|earnings").size:
                        gap_row = "WEEKEND"
                    dz = gap_z(self.s, c.underlying, grp, n_g, gap_row, p, "down")
                    uz = gap_z(self.s, c.underlying, grp, n_g, gap_row, p, "up")
                    if gap_row != row:
                        dz = replace(dz, key=dz.key + " (no earnings in group: WEEKEND)")
                    res.choice[f"{row}.gap.{lvl}"] = dz
                    for layer in ("model", "floor"):
                        R[layer][row][lvl], U[layer][row][lvl] = dz.z * sig, uz.z * sig
        for layer in ("model", "floor"):
            for lvl in self.levels:
                if R[layer]["NIGHT"][lvl] < R[layer]["EXTENDED"][lvl] and layer == "floor":
                    res.night_floor_bound.append(f"NIGHT.{lvl}")
                R[layer]["NIGHT"][lvl] = max(R[layer]["NIGHT"][lvl], R[layer]["EXTENDED"][lvl])
                U[layer]["NIGHT"][lvl] = max(U[layer]["NIGHT"][lvl], U[layer]["EXTENDED"][lvl])
            for d in (R[layer], U[layer]):   # a higher level is never below a lower one
                for row in d:
                    d[row]["initial"] = max(d[row]["initial"], d[row]["maintenance"])
        R["kappa"], U["kappa"] = R["floor"], U["floor"]   # kappa adds a margin, not a move
        R["final"], U["final"] = R["floor"], U["floor"]
        res.R, res.U = R, U

    # ------------------------------------------------------------------------------------------- tables
    def _table(self, res: AssetResult, layer: str) -> tuple[dict[str, Any], dict[str, Any]]:
        R, U = res.R[layer], res.U[layer]
        ku = self.kappa_u if layer == "kappa" else {lvl: 0.0 for lvl in self.levels}
        kh = self.kappa_h if layer == "kappa" else {lvl: 0.0 for lvl in self.levels}
        T = res.liq_bonus_bps / BPS
        rows, rf = [], {}
        for row in ROWS:
            tiers, rf_row = [], {"tiers": [], "hedged": {}}
            for k in range(3):
                pair, fl = {}, {}
                for lvl in self.levels:
                    if row in ("OPEN", "EXTENDED", "NIGHT"):
                        perp_h = R[row][lvl] + res.lam_perp[row][k] + res.beta + T + ku[lvl]
                        h, path = perp_h, "perp"
                        if row == "OPEN":
                            tok_h = R[row][lvl] + max(T, res.lam_token[k] + TOKEN_PATH_ADD_BPS / BPS) + ku[lvl]
                            if tok_h < perp_h:
                                h, path = tok_h, "token"
                            if layer == "kappa":
                                res.paths.setdefault(f"tier{k}", []).append(f"{lvl}:{path}")
                    else:
                        h = R[row][lvl] + res.lam_perp[EXIT_AFTER[row]][k] + res.beta + T + ku[lvl]
                        path = f"perp in {EXIT_AFTER[row]}"
                    pair[lvl] = risk_to_weight(h)
                    fl[lvl] = {"haircut": h, "path": path}
                tiers.append(pair)
                rf_row["tiers"].append(fl)
            hedged = {}
            for lvl in self.levels:
                u = U[row][lvl] + (res.band if row == "WEEKEND" else 0.0)
                h0 = res.beta + res.lam_rt + T + kh[lvl]
                h, shortfall = hedged_haircut(h0, u)
                hedged[lvl] = risk_to_weight(h)
                rf_row["hedged"][lvl] = {"haircut": h, "shortfall": shortfall, "U": u,
                                         "hedge_margin": res.mm_short + (res.band if row == "WEEKEND" else 0.0)
                                         + U[row][lvl]}
            rows.append({"row": row, "tiers": tiers, "hedged": hedged})
            rf[row] = rf_row
        return {"size_thresholds_usd": [t * MICRO for t in THRESHOLDS_USD], "rows": rows}, rf

    def calibrate(self, c: Collateral) -> AssetResult:
        grp = self.groups[c.underlying]
        listed, reason, c100 = self.listing(c)
        res = AssetResult(c, grp, listed, reason, self.n_gaps.get(c.underlying, 0), token_100k_open_bps=c100)
        if not listed:
            return res
        res.sigma, res.sigma_rule = self.sigma(c.underlying)
        res.beta, res.beta_rule = self.beta(c.token)
        assert c100 is not None
        res.liq_bonus_bps = min(math.ceil(max(c100, 0.0) + LIQ_BONUS_ADD_BPS), LIQ_BONUS_CAP_BPS)
        lev = float(self.perp_markets[c.perp]["max_leverage"])
        res.band, res.mm_short = 1.0 / lev, 0.5 / lev
        self.exits_for(c, res)
        self.moves_for(c, res)
        for layer in COMPUTED_LAYERS:
            res.tables[layer], res.risk_float[layer] = self._table(res, layer)
        res.tables["final"], res.weekday_binding = equalise_weekday(res.tables["kappa"])
        for layer in LAYERS:
            rows = {r["row"]: r for r in res.tables[layer]["rows"]}
            res.open_below_extended_by_layer[layer] = [
                f"tier{k}.{lvl}" for k in range(3) for lvl in self.levels
                if rows["OPEN"]["tiers"][k][lvl] < rows["EXTENDED"]["tiers"][k][lvl]]
        for r in res.tables["final"]["rows"]:
            for k, pair in enumerate(r["tiers"]):
                res.zero_cells += [f"{r['row']}.tier{k}.{lvl}" for lvl, w in pair.items() if w == 0]
        res.assumed_cells = [f"{row}.tier2" for row in ROWS]
        return res


def equalise_weekday(table: dict[str, Any]) -> tuple[dict[str, Any], dict[str, str]]:
    """Copy of `table` whose OPEN, EXTENDED and NIGHT rows all take, cell by cell, the lowest of the three.

    Returns (table, binding) with binding["tier<k>.<level>" | "hedged.<level>"] = the row (or rows, joined by '+')
    holding the lowest weight. The minimum of three valid rows keeps every write invariant: initial <= maintenance,
    non-increasing with the tier, and hedged >= tier 0 (each holds row by row, so it holds for the cellwise minimum).
    """
    rows = {r["row"]: r for r in table["rows"]}
    binding: dict[str, str] = {}

    def low(cells: dict[str, int], key: str) -> int:
        m = min(cells.values())
        binding[key] = "+".join(r for r in WEEKDAY_ROWS if cells[r] == m)
        return m

    levels = list(rows["OPEN"]["hedged"])
    tiers = [{lvl: low({r: rows[r]["tiers"][k][lvl] for r in WEEKDAY_ROWS}, f"tier{k}.{lvl}") for lvl in levels}
             for k in range(3)]
    hedged = {lvl: low({r: rows[r]["hedged"][lvl] for r in WEEKDAY_ROWS}, f"hedged.{lvl}") for lvl in levels}
    out_rows = []
    for r in table["rows"]:
        if r["row"] in WEEKDAY_ROWS:
            out_rows.append({"row": r["row"], "tiers": [dict(t) for t in tiers], "hedged": dict(hedged)})
        else:
            out_rows.append({"row": r["row"], "tiers": [dict(t) for t in r["tiers"]], "hedged": dict(r["hedged"])})
    return {"size_thresholds_usd": list(table["size_thresholds_usd"]), "rows": out_rows}, binding


# ===================================================================================================== validator

def validate_weight_table(table: dict[str, Any], where: str = "table") -> None:
    """The program's write invariants (registry.rs `validate_weight_table`, state.rs types), all checked.

    - two thresholds, u64, above zero and strictly increasing;
    - five rows in the order OPEN, EXTENDED, NIGHT, WEEKEND, EVENT, three tiers each and a hedged pair;
    - every weight an integer in [0, 10,000] (u16, at most 10,000 bps);
    - initial <= maintenance in every cell, hedged cells included;
    - weights do not increase from tier 0 to tier 2, for either level;
    - hedged >= the tier 0 unhedged weight of the same row and level.
    Raises RiskParamsInvariantError listing every violation.
    """
    errs: list[str] = []
    th = table.get("size_thresholds_usd")
    if not (isinstance(th, list) and len(th) == 2 and all(isinstance(t, int) and not isinstance(t, bool)
                                                         for t in th)):
        errs.append(f"{where}: size_thresholds_usd must be two integers")
    else:
        t0, t1 = th
        if not (0 < t0 < t1 <= 2**64 - 1):
            errs.append(f"{where}: thresholds {th} must satisfy 0 < t0 < t1 < 2^64")
    rows = table.get("rows")
    if not isinstance(rows, list) or [r.get("row") for r in rows] != list(ROWS):
        errs.append(f"{where}: rows must be {list(ROWS)} in this order")
        raise RiskParamsInvariantError("; ".join(errs))
    for r in rows:
        name = f"{where}.{r['row']}"
        pairs = [(f"{name}.tier{k}", p) for k, p in enumerate(r.get("tiers", []))] + [(f"{name}.hedged", r.get("hedged"))]
        if len(r.get("tiers", [])) != 3:
            errs.append(f"{name}: three tiers required")
            continue
        for label, p in pairs:
            if not isinstance(p, dict) or set(p) != {"initial", "maintenance"}:
                errs.append(f"{label}: needs exactly initial and maintenance")
                continue
            for lvl, w in p.items():
                if not isinstance(w, int) or isinstance(w, bool) or not 0 <= w <= BPS:
                    errs.append(f"{label}.{lvl} = {w!r}: not an integer in [0, 10000]")
            if isinstance(p["initial"], int) and isinstance(p["maintenance"], int) and p["initial"] > p["maintenance"]:
                errs.append(f"{label}: initial {p['initial']} > maintenance {p['maintenance']}")
        if errs:
            continue
        tiers = r["tiers"]
        for lvl in ("initial", "maintenance"):
            for k in (1, 2):
                if tiers[k][lvl] > tiers[k - 1][lvl]:
                    errs.append(f"{name}.tier{k}.{lvl} {tiers[k][lvl]} > tier{k - 1} {tiers[k - 1][lvl]}")
            if r["hedged"][lvl] < tiers[0][lvl]:
                errs.append(f"{name}.hedged.{lvl} {r['hedged'][lvl]} < tier0 {tiers[0][lvl]}")
    if errs:
        raise RiskParamsInvariantError("; ".join(errs))


# ===================================================================================================== canonical form

def _check_canonical(obj: Any, path: str = "$") -> None:
    if isinstance(obj, bool) or obj is None or isinstance(obj, float):
        raise CalibrationError(f"{path}: {type(obj).__name__} not allowed in the hashed part")
    if isinstance(obj, int):
        if abs(obj) > MAX_SAFE_INT:
            raise CalibrationError(f"{path}: integer {obj} beyond 2^53 - 1")
    elif isinstance(obj, str):
        if not obj.isascii():
            raise CalibrationError(f"{path}: non-ASCII string")
    elif isinstance(obj, list):
        for i, v in enumerate(obj):
            _check_canonical(v, f"{path}[{i}]")
    elif isinstance(obj, dict):
        for k, v in obj.items():
            if not isinstance(k, str) or not k.isascii():
                raise CalibrationError(f"{path}: key {k!r} must be an ASCII string")
            _check_canonical(v, f"{path}.{k}")
    else:
        raise CalibrationError(f"{path}: {type(obj).__name__} not allowed")


def canonical_bytes(obj: Any) -> bytes:
    """Canonical serialization of the hashed part: JSON with keys sorted, no insignificant whitespace,
    ASCII strings, integers only (|n| <= 2^53 - 1), no floats, booleans or nulls. For this subset it is
    identical to RFC 8785 (JCS), so a TypeScript or Rust loader can recompute it."""
    _check_canonical(obj)
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode("ascii")


def params_hash(hashed: dict[str, Any]) -> str:
    return hashlib.sha256(canonical_bytes(hashed)).hexdigest()


def file_sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def code_sha256() -> str:
    """SHA-256 over the package's source files (sorted by name, name and bytes), the code version in the hash."""
    h = hashlib.sha256()
    src = Path(__file__).resolve().parent
    for p in sorted(src.glob("*.py")):
        h.update(p.name.encode())
        h.update(b"\0")
        h.update(p.read_bytes())
        h.update(b"\0")
    return h.hexdigest()


# ===================================================================================================== pipeline

def load_collateral(path: Path = EC.INPUTS / "collateral.csv") -> list[Collateral]:
    df = pl.read_csv(path, infer_schema_length=0)
    need = ["token", "issuer", "mint", "decimals", "token_program", "underlying", "perp", "multiplier_effective"]
    if not set(need) <= set(df.columns):
        raise CalibrationError(f"{path}: columns {df.columns}")
    out = [Collateral(r["token"], r["issuer"], r["mint"], int(r["decimals"]), r["token_program"], r["underlying"],
                      r["perp"], r["multiplier_effective"]) for r in df.iter_rows(named=True)]
    if len({c.token for c in out}) != len(out) or len({c.mint for c in out}) != len(out):
        raise CalibrationError(f"{path}: duplicate token or mint")
    return sorted(out, key=lambda c: c.token)


def load_basis(path: Path = EC.INPUTS / "basis.csv") -> pl.DataFrame:
    df = pl.read_csv(path, schema_overrides={"token": pl.Utf8, "regime": pl.Utf8, "n": pl.Int64,
                                             "p1_bps": pl.Float64, "p50_bps": pl.Float64, "p99_bps": pl.Float64,
                                             "unit_factor_k": pl.Float64})
    if df.filter(~pl.col("p1_bps").is_finite() | (pl.col("unit_factor_k") <= 0)).height:
        raise CalibrationError(f"{path}: non-finite basis or non-positive k")
    return df


def load_perp_markets(path: Path = EC.INPUTS / "perp_markets.csv") -> pl.DataFrame:
    df = pl.read_csv(path, schema_overrides={"symbol": pl.Utf8, "max_leverage": pl.Float64,
                                             "taker_fee_bps": pl.Float64, "calendar": pl.Utf8})
    if df.filter(~(pl.col("max_leverage") >= 1) | ~(pl.col("taker_fee_bps") >= 0)).height:
        raise CalibrationError(f"{path}: invalid leverage or fee")
    return df


@dataclass
class Prepared:
    gz: pl.DataFrame
    moves_z: pl.DataFrame
    sigma_now: pl.DataFrame
    calib_date: date
    phoenix_cov: pl.DataFrame
    windows: dict[str, str]


def _sd_drop_max(x: pl.Expr) -> pl.Expr:
    """sd of the last 60 returns without the single largest absolute one."""
    tail = x.tail(M.SIGMA_WINDOW)
    return tail.filter(tail.abs() < tail.abs().max()).std()


def prepare(gaps: pl.DataFrame, intraday_5m: pl.DataFrame, intraday_1h: pl.DataFrame, dark_1h: pl.DataFrame,
            phoenix_moves: pl.DataFrame, phoenix_cov: pl.DataFrame) -> Prepared:
    if gaps.height == 0:
        raise CalibrationError("empty gaps table")
    calib_date = gaps["date"].max()
    assert isinstance(calib_date, date)
    gz = add_group_columns(gaps).with_columns((pl.col("ret_oc") / pl.col("sigma60")).alias("z_oc"))
    sig = M.sigma_table(gaps)
    mv = pl.concat([phoenix_moves.select(list(M.MOVE_SCHEMA)), M.yahoo_moves(intraday_5m),
                    M.yahoo_pre_whole(intraday_1h), M.dark_moves(dark_1h)])
    mv = M.attach_z(mv, sig).with_columns(group_expr(), M.phase_label())
    now = M.sigma_asof(sig, calib_date)
    extra = (gaps.filter(pl.col("date") <= calib_date).sort("ticker", "date").group_by("ticker", maintain_order=True)
             .agg(pl.col("ret_cc").tail(M.SIGMA_WINDOW).std().alias("sd_all"),
                  _sd_drop_max(pl.col("ret_cc")).alias("sigma_drop_max_raw"), pl.len().alias("_n")))
    now = (now.join(extra, on="ticker", how="left")
           .with_columns(pl.when(pl.col("_n") >= M.SIGMA_MIN).then(pl.col("sigma_drop_max_raw"))
                         .otherwise(None).alias("sigma_drop_max")).drop("sigma_drop_max_raw", "_n"))
    ph = phoenix_moves
    windows = {
        "gaps_first": str(gaps["date"].min()), "gaps_last": str(calib_date),
        "yahoo_5m_first": str(intraday_5m["date"].min()), "yahoo_5m_last": str(intraday_5m["date"].max()),
        "yahoo_1h_first": str(intraday_1h["date"].min()), "yahoo_1h_last": str(intraday_1h["date"].max()),
        "dark_first": str(dark_1h["date"].min()), "dark_last": str(dark_1h["date"].max()),
        "phoenix_first_utc": str(ph["ts_utc"].min()), "phoenix_last_utc": str(ph["ts_utc"].max()),
    }
    return Prepared(gz, mv, now, calib_date, phoenix_cov, windows)


def save_prepared(prep: Prepared, out_dir: Path) -> None:
    """Write the prepared tables (git-ignored) so the notebook can rebuild the model without recomputing them."""
    prep.gz.write_parquet(out_dir / "prepared_gaps_z.parquet")
    prep.moves_z.write_parquet(out_dir / "moves_z.parquet")
    prep.sigma_now.write_parquet(out_dir / "prepared_sigma_now.parquet")
    (out_dir / "prepared_meta.json").write_text(json.dumps({"calib_date": str(prep.calib_date),
                                                            "windows": prep.windows}, indent=1))


def load_prepared(out_dir: Path) -> Prepared:
    meta = json.loads((out_dir / "prepared_meta.json").read_text())
    return Prepared(pl.read_parquet(out_dir / "prepared_gaps_z.parquet"), pl.read_parquet(out_dir / "moves_z.parquet"),
                    pl.read_parquet(out_dir / "prepared_sigma_now.parquet"), date.fromisoformat(meta["calib_date"]),
                    pl.read_parquet(out_dir / "phoenix_coverage.parquet"), meta["windows"])


def build_model(prep: Prepared, exits: pl.DataFrame, basis: pl.DataFrame, perp_markets: pl.DataFrame,
                **kw: Any) -> Model:
    samples = build_samples(prep.gz, prep.moves_z)
    n_gaps = {t: int(n) for t, n in prep.gz.group_by("ticker").len().iter_rows()}
    groups = {t: g for t, g in prep.gz.select("ticker", "group").unique().iter_rows()}
    return Model(samples, ExitBook(exits), basis, perp_markets, prep.sigma_now, n_gaps, groups, **kw)


def _bps_int(x: float) -> int:
    return math.ceil(x * BPS)


def sample_sizes(res: AssetResult, prep: Prepared) -> dict[str, int]:
    cov = prep.phoenix_cov.filter(pl.col("ticker") == res.coll.perp)
    return {"gap_intervals": res.n_gaps, "phoenix_nights": int(cov["n_nights"][0]) if cov.height else 0}


def asset_entry(res: AssetResult, prep: Prepared, levels: dict[str, float]) -> dict[str, Any]:
    """The hashed per-asset object. Unlisted tokens carry their identity and the reason only."""
    c = res.coll
    base: dict[str, Any] = {
        "token": c.token, "mint": c.mint, "issuer": c.issuer, "decimals": c.decimals,
        "token_program": c.token_program, "underlying": c.underlying, "perp": c.perp, "group": res.group,
        "multiplier_effective": c.multiplier_effective, "listed": "true" if res.listed else "false",
        "listing_reason": res.listing_reason,
        "token_100k_open_bps": None if res.token_100k_open_bps is None else _bps_int(res.token_100k_open_bps / BPS),
    }
    if base["token_100k_open_bps"] is None:
        base.pop("token_100k_open_bps")
    if not res.listed:
        return base
    comp: dict[str, Any] = {}
    fin = res.risk_float["kappa"]
    for row in ROWS:
        entry: dict[str, Any] = {
            "R": {lvl: _bps_int(res.R["final"][row][lvl]) for lvl in levels},
            "R_model": {lvl: _bps_int(res.R["model"][row][lvl]) for lvl in levels},
            "U_up": {lvl: _bps_int(fin[row]["hedged"][lvl]["U"]) for lvl in levels},
            "shortfall": {lvl: _bps_int(fin[row]["hedged"][lvl]["shortfall"]) for lvl in levels},
            "hedge_margin": {lvl: _bps_int(fin[row]["hedged"][lvl]["hedge_margin"]) for lvl in levels},
            "lambda_perp": [_bps_int(v) for v in res.lam_perp[EXIT_AFTER.get(row, row)]],
            "exit_session": EXIT_AFTER.get(row, row),
        }
        if row == "OPEN":
            entry["lambda_token"] = [_bps_int(v) for v in res.lam_token]
            entry["path"] = {f"tier{k}": {lvl: fin[row]["tiers"][k][lvl]["path"] for lvl in levels}
                             for k in range(3)}
        comp[row] = entry
    samples = {k: {"key": ch.key, "method": ch.method, "n": ch.n} for k, ch in sorted(res.choice.items())}
    fitted = sorted(k for k, ch in res.choice.items() if ch.method == "gpd")
    base.update({
        "liq_bonus_bps": res.liq_bonus_bps,
        "sigma_daily_bps_e2": math.ceil(res.sigma * BPS * 100), "sigma_rule": res.sigma_rule,
        "sample_sizes": sample_sizes(res, prep),
        "samples": samples, "fitted_cells": fitted,
        "beta_bps": _bps_int(res.beta), "beta_rule": res.beta_rule,
        "lambda_perp_round_trip_bps": _bps_int(res.lam_rt),
        "lambda_rules": {**res.lam_perp_rules, "OPEN_token": res.lam_token_rule},
        "band_bps": _bps_int(res.band), "phoenix_mm_short_bps": _bps_int(res.mm_short),
        "floor_bound": sorted(res.floor_bound), "night_floor_bound": sorted(res.night_floor_bound),
        "components_bps": comp,
        "weight_table": res.tables["final"],
        "zero_weight_cells": sorted(res.zero_cells),
        "weekday_binding_rows": dict(sorted(res.weekday_binding.items())),
        "assumed_cells": sorted(res.assumed_cells),
    })
    return base


def run(prep: Prepared, exits: pl.DataFrame, basis: pl.DataFrame, perp_markets: pl.DataFrame,
        collateral: list[Collateral], input_files: dict[str, str], params_version: int = 2,
        model: Model | None = None) -> tuple[dict[str, Any], dict[str, AssetResult], Model]:
    """Calibrate every collateral token. Returns (hashed part, results, model). Raises on an invariant violation."""
    model = model or build_model(prep, exits, basis, perp_markets)
    lv = model.levels
    results: dict[str, AssetResult] = {}
    assets: list[dict[str, Any]] = []
    violations: list[str] = []
    for c in collateral:
        res = model.calibrate(c)
        results[c.token] = res
        if res.listed:
            try:
                validate_weight_table(res.tables["final"], f"{c.token}.final")
            except RiskParamsInvariantError as exc:
                violations.append(str(exc))
        assets.append(asset_entry(res, prep, lv))
    if violations:
        raise RiskParamsInvariantError(" | ".join(violations))
    hashed = {
        "format": FORMAT,
        "params_version": params_version,
        "calibration_date": str(prep.calib_date),
        "data_window": prep.windows,
        "units": {"weights": "basis points of value (0 to 10000)", "size_thresholds_usd": "micro-USD (USDC atoms)",
                  "components_bps": "basis points, each rounded up", "sigma_daily_bps_e2": "hundredths of a bp",
                  "liq_bonus_bps": "basis points of the collateral value seized"},
        "levels_bps": {k: round(v * BPS) for k, v in lv.items()},
        "whole_interval_levels_bps": {k: round(v * BPS) for k, v in model.whole_levels.items()},
        "policy": {
            "kappa_unhedged_bps": {k: round(v * BPS) for k, v in model.kappa_u.items()},
            "kappa_hedged_bps": {k: round(v * BPS) for k, v in model.kappa_h.items()},
            "liq_bonus": {"add_bps": LIQ_BONUS_ADD_BPS, "cap_bps": LIQ_BONUS_CAP_BPS,
                          "base": "token AMM sale of $100k in OPEN"},
            "listing": {"size_usd": LISTING_SIZE_USD, "max_cost_bps": int(LISTING_MAX_COST_BPS)},
            "perp_cost_above_100k": "10 x the $100k cost [A]",
            "exit_after": dict(EXIT_AFTER),
            "weekday_equalisation": EQUALISATION_REASON,
            "open_token_path": "R(OPEN) + max(T, lambda_token(tier) + 50 bps) + kappa_u",
        },
        "size_thresholds_usd": [t * MICRO for t in THRESHOLDS_USD],
        "row_order": list(ROWS),
        "reaction_minutes": REACTION_MIN,
        "code": {"package": "vigil-risk", "source_sha256": code_sha256()},
        "inputs": [{"path": p, "sha256": h} for p, h in sorted(input_files.items())],
        "assets": assets,
    }
    return hashed, results, model


def layers_unhashed(results: dict[str, AssetResult]) -> dict[str, Any]:
    """The three layers of every listed token's table (model only, with the floor, final), for the paper, with
    the OPEN-below-EXTENDED cells of each layer."""
    return {t: {**{layer: r.tables[layer] for layer in LAYERS},
                "open_below_extended": r.open_below_extended_by_layer,
                "weekday_binding_rows": r.weekday_binding,
                "equalisation_reason": EQUALISATION_REASON}
            for t, r in sorted(results.items()) if r.listed}


def write_params(hashed: dict[str, Any], unhashed: dict[str, Any], path: Path) -> str:
    """Write risk-params.json: {hashed, hash, unhashed}. Returns the hex hash."""
    hx = params_hash(hashed)
    doc = {"hashed": hashed,
           "hash": {"algorithm": "sha256", "over": "canonical_bytes(hashed)", "hex": hx,
                    "bytes32": list(bytes.fromhex(hx))},
           "unhashed": unhashed}
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(doc, indent=1, sort_keys=True) + "\n")
    return hx


def verify_params(path: Path) -> str:
    """Re-read a risk-params.json: recompute the hash, re-validate every listed table. Returns the hash."""
    doc = json.loads(path.read_text())
    hx = params_hash(doc["hashed"])
    if hx != doc["hash"]["hex"] or bytes(doc["hash"]["bytes32"]).hex() != hx:
        raise RiskParamsInvariantError(f"{path}: stored hash does not match the canonical form")
    for a in doc["hashed"]["assets"]:
        if a["listed"] == "true":
            validate_weight_table(a["weight_table"], f"{a['token']}.final")
        elif "weight_table" in a:
            raise RiskParamsInvariantError(f"{a['token']}: unlisted token carries a table")
    return hx


SCHEMA = RISK_ROOT.parent / "docs" / "contracts" / "risk-params.schema.json"


def validate_schema(path: Path, schema_path: Path = SCHEMA) -> None:
    """Validate a risk-params.json against the JSON Schema contract (draft 2020-12); raise on any error."""
    from jsonschema import Draft202012Validator

    schema = json.loads(schema_path.read_text())
    Draft202012Validator.check_schema(schema)
    errors = sorted(Draft202012Validator(schema).iter_errors(json.loads(path.read_text())), key=lambda e: e.path)
    if errors:
        raise RiskParamsInvariantError("schema: " + "; ".join(
            f"{'/'.join(map(str, e.path))}: {e.message}" for e in errors[:20]))


def repo_relative(p: Path) -> str:
    """Path relative to the repository root when inside it, else the path as given (never raises)."""
    try:
        return str(p.resolve().relative_to(RISK_ROOT.parent.resolve()))
    except ValueError:
        return str(p)
