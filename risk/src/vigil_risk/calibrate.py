"""Calibration v1 (spec 5): measured data -> per-asset weight tables -> risk-params.json and its hash.

Model, per collateral token a, session row s, size tier k and level L (maintenance 99%, initial 99.9%):

    w(a, s, k, L)    = 1 - [ R(a, s, L) + lambda(a, s, k) + beta(a) ]
    w_hedged(a, s, L) = 1 - [ beta(a) + lambda_perp(a) + shortfall(a, s, L) ]

R          quantile of the z-scored move over the interval that matters in row s, times the asset's sigma at the
           calibration date (`RowSpec` below says which sample feeds which row). Not scaled by sqrt(time).
lambda     exit cost of the slice in tier k (bracket secant of the measured cost curve, see `tier_lambdas`).
beta       token-to-index basis: the 1% lower quantile of token / (k x index) - 1 over 91 days, as a cost.
shortfall  PROPOSAL (spec 5 leaves it open): the hedge's short is margined to survive the L-level up-move U of the
           interval in which no top-up can happen (margin = Phoenix maintenance + band + U). Over that up-move the
           short's loss U x H counts in full in the locked equity E while the long's gain counts at w_hedged, so
           health falls by (1 - w_hedged) x U x H. Charging it in the weight gives
               w_hedged = (1 - beta - lambda_perp - U) / (1 - U),  shortfall = U (beta + lambda_perp) / (1 - U),
           with w_hedged = 0 when U >= 1 - beta - lambda_perp (no margin can make the short survive the move).
           A rally beyond U is the (1 - L) tail: the short may then be liquidated, but the stock has gained more
           than the margin lost (spec 4.4), so it creates no bad debt; the slice is unhedged again and the health
           check applies the unhedged weight to it.

Rounding: each cell's risk is summed in floating point, converted to basis points and rounded UP
(weight = 10,000 - ceil(risk_bps)); a risk of 10,000 bps or more gives weight 0 and is listed in
`zero_weight_cells`. No other clipping: the validator (`validate_weight_table`) enforces the program's write
invariants (registry.rs `validate_weight_table`) and raises on any violation.
"""
from __future__ import annotations

import hashlib
import json
import logging
import math
from dataclasses import dataclass, field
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

FORMAT = "vigil-risk-params/1"
ROWS: tuple[str, ...] = ("OPEN", "EXTENDED", "NIGHT", "WEEKEND", "EVENT")
LEVELS: dict[str, float] = {"maintenance": 0.99, "initial": 0.999}
THRESHOLDS_USD: tuple[int, int] = (10_000, 100_000)
MICRO = 1_000_000
BPS = 10_000
REACTION_MIN = 15
MIN_TAIL_OBS = 10            # empirical quantile only with at least 10 observations beyond it
MIN_OWN_INTERVALS = 500      # spec 5: names with fewer gap intervals take the pooled row of their group
SIGMA_FALLBACK_Q = 0.90      # short histories: sigma at least the group's 90th percentile of current sigmas
SIGMA_MIN_OWN = 5            # ... or their own sd when they have at least 5 daily returns, if larger
BOOT_B = 200
SEED = 20261202
HEDGE_COST_SIZE_USD = 100_000
NO_EXIT = 1.0                # lambda of a slice with no measured exit: the whole slice
MAX_SAFE_INT = 2**53 - 1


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
    """z-scored samples by key. Keys: 'react|<group>|<row>|<source>' and 'gap|<group or ticker>|<bucket>'."""
    z: dict[str, np.ndarray]

    def get(self, key: str) -> np.ndarray:
        return self.z.get(key, np.array([], dtype=float))


REACTION_SOURCES: dict[str, tuple[tuple[str, str], ...]] = {
    # row -> (source, phase) pairs whose 15-minute z moves are pooled per group; the row takes the worst source.
    "OPEN": (("yahoo", "OPEN"), ("phoenix", "OPEN")),
    "EXTENDED": (("yahoo", "EXTENDED_pre"), ("yahoo", "EXTENDED_post"), ("phoenix", "EXTENDED_pre"),
                 ("phoenix", "EXTENDED_post")),
    "NIGHT": (("phoenix", "NIGHT"),),
    "NIGHT_WHOLE": (("dark", "NIGHT_whole_window"),),
}
GAP_BUCKETS: dict[str, str] = {"WEEKEND": "closed_long_ex_earn", "EVENT": "earnings"}


def build_samples(gz: pl.DataFrame, moves_z: pl.DataFrame) -> SampleSet:
    """gz: gaps with `group` and `z_gap` (stats.add_group_columns). moves_z: moves with `z`, `group`, `phase`."""
    out: dict[str, np.ndarray] = {}
    mv = moves_z.filter(pl.col("z").is_finite() & ((pl.col("horizon_min") == REACTION_MIN)
                                                   | (pl.col("source") == "dark")))
    for (grp, src, ph), d in mv.group_by(["group", "source", "phase"], maintain_order=True):
        for row, pairs in REACTION_SOURCES.items():
            if (src, ph) in pairs:
                out[f"react|{grp}|{row}|{src}:{ph}"] = d.sort("ticker", "ts_utc")["z"].to_numpy()
    g = gz.filter(pl.col("z_gap").is_finite())
    for bucket in set(GAP_BUCKETS.values()):
        sub = g.filter(BUCKETS[bucket]).sort("ticker", "date")
        for (grp,), d in sub.group_by(["group"], maintain_order=True):
            out[f"gap|{grp}|{bucket}"] = d["z_gap"].to_numpy()
        for (tk,), d in sub.group_by(["ticker"], maintain_order=True):
            out[f"gap|{tk}|{bucket}"] = d["z_gap"].to_numpy()
    return SampleSet(out)


@dataclass(frozen=True)
class ZChoice:
    z: float
    method: str
    n: int
    key: str


def reaction_z(s: SampleSet, group: str, row: str, p: float, side: str) -> ZChoice:
    """Worst (largest) z-quantile over the sources feeding a reaction-time row, pooled over the group."""
    best: ZChoice | None = None
    for src, ph in REACTION_SOURCES[row]:
        key = f"react|{group}|{row}|{src}:{ph}"
        q = tail_quantile(s.get(key), p, side)
        if q is not None and (best is None or q.value > best.z):
            best = ZChoice(q.value, q.method, q.n, key)
    if best is None:
        raise CalibrationError(f"no reaction-time sample supports {row} {side} at {p} for group {group}")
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

    Perp (cost vs mark, before the taker fee):
      P0 measured with a full fill -> the worst run;
      P1 only the impact against a $1k sale measured (night run, 7 markets) -> impact + the worst $1k cost vs mark
         measured on any market in that session;
      P2 the session not measured for this market -> the worst of this market's measured sessions at that size;
      P3 the market never measured at that size -> the worst of all measured markets in that session (or, if none,
         in any session) at that size;
      P4 $1M not measured with a full fill -> linear depth: 10 x the resolved $100k cost, and at least any partial
         or other-session $1M measurement.
    Token (AMM sale vs k x mark): T0 measured -> worst run; T1 the session not measured -> worst of the token's
    measured sessions at that size; T2 never measured at that size (no route, no AMM exit) -> no exit (1.0).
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
        if size == 1_000_000:
            return self._perp_1m(asset, session)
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

    def _perp_1m(self, asset: str, session: str) -> Cost:
        v = self._measured_perp(asset, session, 1_000_000)
        if v is not None:
            return Cost(max(v, 0.0), "P0 measured")
        base = 10.0 * self.perp(asset, session, 100_000).bps
        partial = [float(r["cost_bps"]) for (i, a, s, x), r in self._cells.items()
                   if i == "perp" and a == asset and x == 1_000_000 and r["cost_bps"] is not None]
        return Cost(max([base, *partial, 0.0]), "P4 linear depth from $100k")

    def token(self, token: str, session: str, size: int) -> Cost:
        r = self._cells.get(("token", token, session, size))
        if r is not None and r["cost_bps"] is not None:
            return Cost(max(float(r["cost_bps"]), 0.0), "T0 measured")
        others = [float(rr["cost_bps"]) for (i, a, s, x), rr in self._cells.items()
                  if i == "token" and a == token and x == size and rr["cost_bps"] is not None]
        if others:
            return Cost(max(max(others), 0.0), "T1 worst other session")
        return Cost(NO_EXIT * BPS, "T2 no exit measured")


def tier_lambdas(cost_bps: dict[int, float], fee_bps: float = 0.0) -> tuple[list[float], list[float]]:
    """Bracket lambdas (fractions) for [0, t0), [t0, t1), [t1, inf) from average costs at $1k, $10k, $100k, $1M.

    With C(x) = x c(x) the total cost of selling x, each tier's lambda is the smallest constant that keeps the
    bracketed deduction D(x) >= C(x) at every measured size: lambda0 = max(c(1k), c(10k));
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
    sigma: float
    sigma_rule: str
    n_gaps: int
    beta: float
    beta_rule: str
    lam: dict[str, list[float]]                 # row -> per tier
    lam_rules: dict[str, str]
    lam_perp_hedged: float
    R: dict[str, dict[str, float]]              # row -> level -> fraction (NIGHT = reaction; NIGHT_WHOLE too)
    R_choice: dict[str, dict[str, ZChoice]]
    U: dict[str, dict[str, float]]
    band: float
    mm_short: float
    night_floor_bound: dict[str, bool]
    tables: dict[str, dict[str, Any]] = field(default_factory=dict)   # variant -> on-chain table (ints)
    risk_float: dict[str, Any] = field(default_factory=dict)
    zero_cells: list[str] = field(default_factory=list)


def risk_to_weight(risk: float) -> int:
    """Weight in bps from a risk fraction: risk rounded UP to a whole bp, weight = 10,000 - risk, floor 0."""
    if not math.isfinite(risk) or risk < 0:
        raise CalibrationError(f"invalid risk {risk}")
    r_bps = math.ceil(risk * BPS)
    return max(BPS - r_bps, 0)


class Model:
    def __init__(self, samples: SampleSet, exits: ExitBook, basis: pl.DataFrame, perp_markets: pl.DataFrame,
                 sigma_now: pl.DataFrame, n_gaps: dict[str, int], groups: dict[str, str],
                 levels: dict[str, float] | None = None) -> None:
        self.s = samples
        self.exits = exits
        self.basis = basis
        self.perp_markets = {r["symbol"]: r for r in perp_markets.iter_rows(named=True)}
        self.sigma_now = sigma_now
        self.n_gaps = n_gaps
        self.groups = groups
        self.levels = dict(levels or LEVELS)
        if not (0.5 < self.levels["maintenance"] <= self.levels["initial"] < 1):
            raise CalibrationError(f"levels {self.levels}")

    # ------------------------------------------------------------------------------------------- sigma, beta
    def sigma(self, ticker: str) -> tuple[float, str]:
        row = self.sigma_now.filter(pl.col("ticker") == ticker)
        own = None if row.height == 0 else row["sigma"][0]
        n = 0 if row.height == 0 else int(row["n_returns"][0])
        if own is not None and np.isfinite(own) and n >= M.SIGMA_MIN:
            return float(own), f"own 60-day sd ({min(n, M.SIGMA_WINDOW)} returns)"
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

    # ------------------------------------------------------------------------------------------- exits
    def fee_bps(self, perp: str) -> float:
        m = self.perp_markets.get(perp)
        if m is None:
            raise CalibrationError(f"{perp}: no Phoenix market parameters")
        return float(m["taker_fee_bps"])

    def lambdas(self, c: Collateral) -> tuple[dict[str, list[float]], dict[str, str], float]:
        sizes = EC.SIZES_USD
        fee = self.fee_bps(c.perp)

        def perp_curve(session: str) -> tuple[dict[int, float], str]:
            cs = {x: self.exits.perp(c.perp, session, x) for x in sizes}
            return {x: v.bps for x, v in cs.items()}, ", ".join(sorted({v.rule for v in cs.values()}))

        tok = {x: self.exits.token(c.token, "OPEN", x) for x in sizes}
        tok_curve = {x: v.bps for x, v in tok.items()}
        lam: dict[str, list[float]] = {}
        rules: dict[str, str] = {}
        lam["OPEN"], _ = tier_lambdas(tok_curve)
        rules["OPEN"] = "token AMM sale in OPEN: " + ", ".join(sorted({v.rule for v in tok.values()}))
        ext, ext_r = perp_curve("EXTENDED")
        nig, nig_r = perp_curve("NIGHT")
        lam["EXTENDED"], _ = tier_lambdas(ext, fee)
        rules["EXTENDED"] = f"perp sale in EXTENDED + {fee:g} bps fee: {ext_r}"
        lam["NIGHT"], _ = tier_lambdas(nig, fee)
        rules["NIGHT"] = f"perp sale in NIGHT + {fee:g} bps fee: {nig_r}"
        lam["WEEKEND"] = [max(a, b) for a, b in zip(lam["OPEN"], lam["EXTENDED"], strict=True)]
        rules["WEEKEND"] = "worse of the token sale in OPEN and the perp sale in EXTENDED (exit after the reopen)"
        lam["EVENT"] = [max(a, b, d) for a, b, d in zip(lam["OPEN"], lam["EXTENDED"], lam["NIGHT"], strict=True)]
        rules["EVENT"] = "worst of the token sale in OPEN and the perp sale in EXTENDED and NIGHT (exit after the jump)"
        hedge = max(self.exits.perp(c.perp, s, HEDGE_COST_SIZE_USD).bps for s in ("OPEN", "EXTENDED", "NIGHT"))
        return lam, rules, (hedge + fee) / BPS

    # ------------------------------------------------------------------------------------------- R and U
    def moves(self, c: Collateral, sigma: float) -> tuple[dict[str, dict[str, float]], dict[str, dict[str, ZChoice]],
                                                          dict[str, dict[str, float]], dict[str, bool]]:
        grp = self.groups[c.underlying]
        n_g = self.n_gaps.get(c.underlying, 0)
        R: dict[str, dict[str, float]] = {}
        U: dict[str, dict[str, float]] = {}
        ch: dict[str, dict[str, ZChoice]] = {}
        for row in ("OPEN", "EXTENDED", "NIGHT", "NIGHT_WHOLE", "WEEKEND", "EVENT"):
            R[row], U[row], ch[row] = {}, {}, {}
            for lvl, p in self.levels.items():
                if row in REACTION_SOURCES:
                    dz, uz = (reaction_z(self.s, grp, row, p, side) for side in ("down", "up"))
                elif row == "EVENT" and not self.s.get(f"gap|{grp}|earnings").size:
                    dz = gap_z(self.s, c.underlying, grp, n_g, "WEEKEND", p, "down")
                    uz = gap_z(self.s, c.underlying, grp, n_g, "WEEKEND", p, "up")
                    dz = ZChoice(dz.z, dz.method, dz.n, dz.key + " (no earnings in group: WEEKEND)")
                else:
                    dz, uz = (gap_z(self.s, c.underlying, grp, n_g, row, p, side) for side in ("down", "up"))
                R[row][lvl], U[row][lvl], ch[row][lvl] = dz.z * sigma, uz.z * sigma, dz
        floor_bound: dict[str, bool] = {}
        for night in ("NIGHT", "NIGHT_WHOLE"):
            for lvl in self.levels:
                bound = R[night][lvl] < R["EXTENDED"][lvl]
                floor_bound[f"{night}.{lvl}"] = bound
                R[night][lvl] = max(R[night][lvl], R["EXTENDED"][lvl])
                U[night][lvl] = max(U[night][lvl], U["EXTENDED"][lvl])
        for d in (R, U):   # a higher level is never below a lower one (both estimates can be fitted)
            for row in d:
                d[row]["initial"] = max(d[row]["initial"], d[row]["maintenance"])
        return R, ch, U, floor_bound

    # ------------------------------------------------------------------------------------------- tables
    def calibrate(self, c: Collateral) -> AssetResult:
        grp = self.groups[c.underlying]
        sigma, sigma_rule = self.sigma(c.underlying)
        beta, beta_rule = self.beta(c.token)
        lam, lam_rules, lam_p = self.lambdas(c)
        R, ch, U, floor_bound = self.moves(c, sigma)
        m = self.perp_markets[c.perp]
        lev = float(m["max_leverage"])
        band, mm = 1.0 / lev, 0.5 / lev
        res = AssetResult(c, grp, sigma, sigma_rule, self.n_gaps.get(c.underlying, 0), beta, beta_rule, lam,
                          lam_rules, lam_p, R, ch, U, band, mm, floor_bound)
        for variant, night_key in (("reaction", "NIGHT"), ("whole_window", "NIGHT_WHOLE")):
            rows, rf = [], {}
            for row in ROWS:
                rk = night_key if row == "NIGHT" else row
                u_extra = band if row == "WEEKEND" else 0.0
                tiers, rf_row = [], {"tiers": [], "hedged": {}}
                for k in range(3):
                    pair = {}
                    for lvl in self.levels:
                        risk = R[rk][lvl] + lam[row][k] + beta
                        w = risk_to_weight(risk)
                        if w == 0:
                            res.zero_cells.append(f"{variant}.{row}.tier{k}.{lvl}")
                        pair[lvl] = w
                    tiers.append(pair)
                    rf_row["tiers"].append({lvl: R[rk][lvl] + lam[row][k] + beta for lvl in self.levels})
                hedged = {}
                for lvl in self.levels:
                    u = U[rk][lvl] + u_extra
                    w_h = max(0.0, (1 - beta - lam_p - u) / (1 - u)) if u < 1 else 0.0
                    shortfall = 1 - beta - lam_p - w_h
                    risk = beta + lam_p + shortfall
                    hedged[lvl] = risk_to_weight(risk)
                    rf_row["hedged"][lvl] = {"risk": risk, "shortfall": shortfall, "U": u,
                                             "hedge_margin": mm + u_extra + U[rk][lvl]}
                rows.append({"row": row, "tiers": tiers, "hedged": hedged})
                rf[row] = rf_row
            res.tables[variant] = {"size_thresholds_usd": [t * MICRO for t in THRESHOLDS_USD], "rows": rows}
            res.risk_float[variant] = rf
        return res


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
    if df.columns[: len(need)] != need and not set(need) <= set(df.columns):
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


def prepare(gaps: pl.DataFrame, intraday_5m: pl.DataFrame, dark_1h: pl.DataFrame, phoenix_moves: pl.DataFrame,
            phoenix_cov: pl.DataFrame) -> Prepared:
    if gaps.height == 0:
        raise CalibrationError("empty gaps table")
    calib_date = gaps["date"].max()
    assert isinstance(calib_date, date)
    gz = add_group_columns(gaps)
    sig = M.sigma_table(gaps)
    ym = M.yahoo_moves(intraday_5m)
    dm = M.dark_moves(dark_1h)
    mv = pl.concat([phoenix_moves.select(list(M.MOVE_SCHEMA)), ym, dm])
    mv = M.attach_z(mv, sig).with_columns(group_expr(), M.phase_label())
    now = M.sigma_asof(sig, calib_date)
    sd_all = (gaps.filter(pl.col("date") <= calib_date).group_by("ticker")
              .agg(pl.col("ret_cc").tail(M.SIGMA_WINDOW).std().alias("sd_all")))
    now = now.join(sd_all, on="ticker", how="left")
    ph = phoenix_moves
    windows = {
        "gaps_first": str(gaps["date"].min()), "gaps_last": str(calib_date),
        "yahoo_5m_first": str(intraday_5m["date"].min()), "yahoo_5m_last": str(intraday_5m["date"].max()),
        "dark_first": str(dark_1h["date"].min()), "dark_last": str(dark_1h["date"].max()),
        "phoenix_first_utc": str(ph["ts_utc"].min()), "phoenix_last_utc": str(ph["ts_utc"].max()),
    }
    return Prepared(gz, mv, now, calib_date, phoenix_cov, windows)


def build_model(prep: Prepared, exits: pl.DataFrame, basis: pl.DataFrame, perp_markets: pl.DataFrame,
                levels: dict[str, float] | None = None) -> Model:
    samples = build_samples(prep.gz, prep.moves_z)
    n_gaps = {t: int(n) for t, n in prep.gz.group_by("ticker").len().iter_rows()}
    groups = {t: g for t, g in prep.gz.select("ticker", "group").unique().iter_rows()}
    return Model(samples, ExitBook(exits), basis, perp_markets, prep.sigma_now, n_gaps, groups, levels)


def _bps_int(x: float) -> int:
    return math.ceil(x * BPS)


def asset_entry(res: AssetResult, prep: Prepared, levels: dict[str, float]) -> dict[str, Any]:
    """The hashed per-asset object: identity, sample sizes, integer components (bps, rounded up) and tables."""
    c = res.coll
    cov = prep.phoenix_cov.filter(pl.col("ticker") == c.perp)
    nights = int(cov["n_nights"][0]) if cov.height else 0
    comp: dict[str, Any] = {}
    for row in ROWS:
        rk = row
        comp[row] = {
            "R": {lvl: _bps_int(res.R[rk][lvl]) for lvl in levels},
            "lambda": [_bps_int(v) for v in res.lam[row]],
            "U_up": {lvl: _bps_int(res.U[rk][lvl] + (res.band if row == "WEEKEND" else 0.0)) for lvl in levels},
            "shortfall": {lvl: _bps_int(res.risk_float["reaction"][row]["hedged"][lvl]["shortfall"])
                          for lvl in levels},
            "hedge_margin": {lvl: _bps_int(res.risk_float["reaction"][row]["hedged"][lvl]["hedge_margin"])
                             for lvl in levels},
        }
    comp["NIGHT_WHOLE_WINDOW"] = {
        "R": {lvl: _bps_int(res.R["NIGHT_WHOLE"][lvl]) for lvl in levels},
        "U_up": {lvl: _bps_int(res.U["NIGHT_WHOLE"][lvl]) for lvl in levels},
        "shortfall": {lvl: _bps_int(res.risk_float["whole_window"]["NIGHT"]["hedged"][lvl]["shortfall"])
                      for lvl in levels},
    }
    samples = {f"{row}.{lvl}": {"key": ch.key, "method": ch.method, "n": ch.n}
               for row, d in res.R_choice.items() for lvl, ch in d.items()}
    fitted = sorted(f"{row}.{lvl}" for row, d in res.R_choice.items() for lvl, ch in d.items() if ch.method == "gpd")
    return {
        "token": c.token, "mint": c.mint, "issuer": c.issuer, "decimals": c.decimals,
        "token_program": c.token_program, "underlying": c.underlying, "perp": c.perp, "group": res.group,
        "multiplier_effective": c.multiplier_effective,
        "sigma_daily_bps_e2": math.ceil(res.sigma * BPS * 100), "sigma_rule": res.sigma_rule,
        "sample_sizes": {"gap_intervals": res.n_gaps, "phoenix_nights": nights},
        "samples": samples, "fitted_cells": fitted,
        "beta_bps": _bps_int(res.beta), "beta_rule": res.beta_rule,
        "lambda_perp_hedged_bps": _bps_int(res.lam_perp_hedged),
        "lambda_rules": res.lam_rules,
        "band_bps": _bps_int(res.band), "phoenix_mm_short_bps": _bps_int(res.mm_short),
        "night_floor_bound": sorted(k for k, v in res.night_floor_bound.items() if v),
        "components_bps": comp,
        "weight_table": res.tables["reaction"],
        "weight_table_night_whole_window": res.tables["whole_window"],
        "zero_weight_cells": sorted(res.zero_cells),
    }


def run(prep: Prepared, exits: pl.DataFrame, basis: pl.DataFrame, perp_markets: pl.DataFrame,
        collateral: list[Collateral], input_files: dict[str, str], params_version: int = 1,
        levels: dict[str, float] | None = None) -> tuple[dict[str, Any], dict[str, AssetResult]]:
    """Calibrate every collateral token. Returns (hashed part, results). Raises on any invariant violation."""
    lv = dict(levels or LEVELS)
    model = build_model(prep, exits, basis, perp_markets, lv)
    results: dict[str, AssetResult] = {}
    assets: list[dict[str, Any]] = []
    violations: list[str] = []
    for c in collateral:
        res = model.calibrate(c)
        results[c.token] = res
        for variant, table in res.tables.items():
            try:
                validate_weight_table(table, f"{c.token}.{variant}")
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
                  "components_bps": "basis points, each rounded up", "sigma_daily_bps_e2": "hundredths of a bp"},
        "levels_bps": {k: round(v * BPS) for k, v in lv.items()},
        "size_thresholds_usd": [t * MICRO for t in THRESHOLDS_USD],
        "row_order": list(ROWS),
        "reaction_minutes": REACTION_MIN,
        "default_night_variant": "reaction",
        "night_variants": {"reaction": "weight_table", "whole_window": "weight_table_night_whole_window"},
        "code": {"package": "vigil-risk", "source_sha256": code_sha256()},
        "inputs": [{"path": p, "sha256": h} for p, h in sorted(input_files.items())],
        "assets": assets,
    }
    return hashed, results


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
    """Re-read a risk-params.json: recompute the hash, re-validate every table. Returns the hash."""
    doc = json.loads(path.read_text())
    hx = params_hash(doc["hashed"])
    if hx != doc["hash"]["hex"] or bytes(doc["hash"]["bytes32"]).hex() != hx:
        raise RiskParamsInvariantError(f"{path}: stored hash does not match the canonical form")
    for a in doc["hashed"]["assets"]:
        validate_weight_table(a["weight_table"], f"{a['token']}.reaction")
        validate_weight_table(a["weight_table_night_whole_window"], f"{a['token']}.whole_window")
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
    return str(p.resolve().relative_to(RISK_ROOT.parent))
