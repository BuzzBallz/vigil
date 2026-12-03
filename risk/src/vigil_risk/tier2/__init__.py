"""Tier 2 collateral classes (plan item R07): parameters and limits. A PROPOSAL: nothing here feeds risk-params.json.

The model is calibrate's (read its module docstring first); this module only supplies the moves and the exit costs
of three classes whose hedge perp is not an equity perp, and reuses calibrate's functions and constants for every
rule that is the same (tail quantiles, perp tier lambdas, risk to weight, hedged haircut, weekday equalisation,
the write invariants, kappa, the liquidation bonus, the listing rule).

Haircuts per row s, size tier k and level L (as calibrate, perp path only):
    unhedged  h = R(s, L) + lambda_perp(s, k) + beta + T + kappa_u(L)
    hedged    h0 = beta + lambda_perp round trip + T + kappa_h(L)
              (h, shortfall) = hedged_haircut(h0, U(s, L) + band(s))
    hedge margin = Phoenix maintenance for the short (0.5 / max leverage) + band(s) + U(s, L)
calibrate's OPEN direct token sale (min with the perp path) is left out: it can only lower a haircut, and a 24/7 token
has no OPEN of its own. Leaving it out is the conservative reading.

Moves (R down, U up), fractions of value
  Continuous rows (the hedge perp is priced externally): Phoenix 1-minute mark closes put on a 1-minute grid; a
  missing minute keeps the last mark for at most `moves.FFILL_LIMIT_MIN` minutes, after which the series breaks (as
  `moves.phoenix_moves`). Only minutes in the perp's active hours are kept (SOL: all; GOLD: Phoenix's cme_commodities
  calendar). A block is a run of consecutive priced, active minutes; inside a block, non-overlapping h-minute returns
  are taken from the block start.
      R(L) = max(q_L of the 15-minute down-move, q_wL of the 1-hour down-move)
  with q_L the level (q99 maintenance, q99.9 initial) and q_wL the whole-interval level (q95, q99). The 1-hour move
  is the analogue of calibrate's missed-session floor: a market with no session has no whole interval, and one hour
  is four missed 15-minute checks [D proposed]. U is the same on the up side. The returns are raw, not z-scores
  times a current sigma as in tier 1 [D proposed]: the sample is the recent past of the market itself.
  Gap rows (GOLD WEEKEND): the Friday close to Sunday open move of gold futures, q99 / q99.9 of the whole gap for R
  and U with no floor (calibrate's rule for gap rows).
  Then, as calibrate: NIGHT is never below EXTENDED, and a level is never below a lower one.

Layers (as calibrate): `model` (reaction move only, no kappa), `floor` (with the floor, no kappa), `kappa` (floor and
kappa), `final` = `kappa` with OPEN, EXTENDED and NIGHT equalised cell by cell (`calibrate.equalise_weekday`).

Exit costs
  perp: one read-only pass of simulated Phoenix quotes (cost vs mark, fee excluded), sells for lambda_perp through
  `calibrate.perp_tier_lambdas` (tier 2 = ten times the $100k cost [A], as calibrate), negative costs floored at 0;
  the round trip as calibrate: 2 x (the $100k sale + fee).
  token: Jupiter quotes; cost = 1 - USDC out / (quantity x reference price). The size at which a sale stays within a
  limit is read on the measured points by linear interpolation of cost in size between the two points that bracket
  the first crossing (`max_size_within`); nothing is extrapolated.
"""
from __future__ import annotations

import math
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from datetime import date
from typing import Any

import numpy as np
import polars as pl

from vigil_risk import calibrate as C
from vigil_risk.moves import FFILL_LIMIT_MIN

BPS = C.BPS
CAL_TZ = "America/New_York"          # [I] Phoenix's calendar times are New York time (see the README)
REACTION_MIN = C.REACTION_MIN        # 15
FLOOR_MIN = 60                       # the missed-check analogue [D proposed]
WEEKDAY_NAMES: tuple[str, ...] = ("Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun")
CLOSURE_MIN_DAYS = 3                 # a daily-bar closure: at least three calendar days between two bars (weekends)
LONG_CLOSURE_MIN = 24 * 60           # a minute-data closure of at least a day is a weekend or holiday closure


class Tier2Error(ValueError):
    """The tier 2 study cannot produce a value with the data it was given."""


# ===================================================================================================== calendar

def _hms_to_min(s: str, is_end: bool) -> int:
    h, m, sec = (int(x) for x in s.split(":"))
    v = h * 60 + m + (1 if sec else 0)
    return 1440 if is_end and v == 0 else v


def day_intervals(calendar: Mapping[str, Any], d: date) -> list[tuple[int, int]]:
    """Active [start, end) minute intervals of local day d: the date override if any, else the weekly schedule."""
    over = (calendar.get("date_overrides") or {}).get(d.isoformat())
    spec = over if over is not None else calendar["weekly_schedule"][WEEKDAY_NAMES[d.weekday()]]
    out = []
    for iv in spec.get("active_hours") or []:
        a, b = _hms_to_min(iv["start"], False), _hms_to_min(iv["end"], True)
        if not 0 <= a < b <= 1440:
            raise Tier2Error(f"calendar interval {iv} on {d} is not a forward interval within the day")
        out.append((a, b))
    return out


def active_mask(ts_utc: pl.Series, calendar: Mapping[str, Any] | None) -> np.ndarray:
    """True for each minute (bar start) inside the calendar's active hours; all True when calendar is None (24/7)."""
    n = ts_utc.len()
    if calendar is None:
        return np.ones(n, dtype=bool)
    loc = ts_utc.dt.convert_time_zone(CAL_TZ)
    days = loc.dt.date().to_numpy()
    mins = (loc.dt.hour().cast(pl.Int32) * 60 + loc.dt.minute().cast(pl.Int32)).to_numpy()
    out = np.zeros(n, dtype=bool)
    for d in np.unique(days):
        sel = days == d
        m = mins[sel]
        hit = np.zeros(m.size, dtype=bool)
        for a, b in day_intervals(calendar, d.astype("datetime64[D]").astype(date)):
            hit |= (m >= a) & (m < b)
        out[sel] = hit
    return out


# ===================================================================================================== moves

def minute_grid(bars: pl.DataFrame, calendar: Mapping[str, Any] | None) -> pl.DataFrame:
    """1-minute grid over the bars' span: ts_utc, px (mark close, forward-filled for at most FFILL_LIMIT_MIN minutes),
    active (calendar), block (consecutive priced, active minutes share a block id), i (index inside the block)."""
    if bars.height == 0:
        raise Tier2Error("no bars")
    b = bars.select("ts_utc", "mark_close").sort("ts_utc")
    t0, t1 = b["ts_utc"].min(), b["ts_utc"].max()
    grid = pl.DataFrame({"ts_utc": pl.datetime_range(t0, t1, interval="1m", eager=True)})  # type: ignore[arg-type]
    grid = grid.with_columns(pl.col("ts_utc").cast(b.schema["ts_utc"]))
    g = grid.join(b, on="ts_utc", how="left").with_columns(
        pl.col("mark_close").forward_fill(limit=FFILL_LIMIT_MIN).alias("px"))
    g = g.with_columns(pl.Series("active", active_mask(g["ts_utc"], calendar)))
    ok = pl.col("px").is_not_null() & pl.col("active")
    brk = ~ok | ~ok.shift(1).fill_null(False)
    g = g.with_columns(brk.cum_sum().alias("block"), ok.alias("ok"))
    return (g.with_columns(pl.when(pl.col("ok")).then(pl.int_range(pl.len()).over("block")).otherwise(None)
                           .alias("i"))
            .drop("mark_close"))


def block_returns(grid: pl.DataFrame, horizon_min: int) -> pl.DataFrame:
    """Non-overlapping `horizon_min`-minute returns inside each block, from the block start: ts_utc, ret."""
    if horizon_min <= 0:
        raise Tier2Error(f"horizon {horizon_min}")
    s = (grid.filter(pl.col("ok") & (pl.col("i") % horizon_min == 0))
         .with_columns(pl.col("px").shift(-1).over("block").alias("px_next"),
                       pl.col("i").shift(-1).over("block").alias("i_next")))
    s = s.filter(pl.col("i_next") == pl.col("i") + horizon_min)
    return (s.select("ts_utc", (pl.col("px_next") / pl.col("px") - 1).alias("ret"))
            .filter(pl.col("ret").is_finite()))


def minute_closure_gaps(grid: pl.DataFrame) -> pl.DataFrame:
    """Each break between two priced, active minutes that spans at least one inactive minute:
    last active minute before, first after, minutes between, kind ('daily' under a day, 'long' otherwise), ret."""
    g = grid.with_columns((~pl.col("active")).cast(pl.Int64).cum_sum().alias("_inact"))
    a = g.filter(pl.col("ok")).select("ts_utc", "px", "_inact")
    a = a.with_columns(pl.col("ts_utc").shift(-1).alias("ts_next"), pl.col("px").shift(-1).alias("px_next"),
                       pl.col("_inact").shift(-1).alias("_inact_next"))
    a = a.filter(pl.col("ts_next").is_not_null() & (pl.col("_inact_next") > pl.col("_inact")))
    mins = ((pl.col("ts_next") - pl.col("ts_utc")).dt.total_minutes()).alias("minutes")
    return (a.select(pl.col("ts_utc").alias("last_active_utc"), pl.col("ts_next").alias("first_active_utc"), mins,
                     (pl.col("px_next") / pl.col("px") - 1).alias("ret"))
            .with_columns(pl.when(pl.col("minutes") >= LONG_CLOSURE_MIN).then(pl.lit("long"))
                          .otherwise(pl.lit("daily")).alias("kind")))


def daily_closure_gaps(daily: pl.DataFrame, min_days: int = CLOSURE_MIN_DAYS, tz: str = CAL_TZ) -> pl.DataFrame:
    """Close of the last daily bar before a closure of at least `min_days` calendar days to the open of the first bar
    after it. Bars not stamped at local midnight (a live intraday bar) and bars without open or close are dropped.
    Returns date_before, date_after, days, close_before, open_after, ret."""
    loc = pl.col("ts_utc").dt.convert_time_zone(tz)
    d = (daily.filter(pl.col("open").is_not_null() & pl.col("close").is_not_null()
                      & (pl.col("open") > 0) & (pl.col("close") > 0)
                      & (loc.dt.hour() == 0) & (loc.dt.minute() == 0))
         .with_columns(loc.dt.date().alias("date")).sort("date").unique("date", keep="last", maintain_order=True))
    d = d.with_columns(pl.col("date").shift(1).alias("date_before"), pl.col("close").shift(1).alias("close_before"))
    days = (pl.col("date") - pl.col("date_before")).dt.total_days()
    return (d.filter(pl.col("date_before").is_not_null() & (days >= min_days))
            .select("date_before", pl.col("date").alias("date_after"), days.alias("days"), "close_before",
                    pl.col("open").alias("open_after"), (pl.col("open") / pl.col("close_before") - 1).alias("ret")))


# ===================================================================================================== quantiles

@dataclass(frozen=True)
class Quantile:
    value: float      # magnitude (positive fraction)
    method: str       # empirical | gpd
    n: int
    sample: str
    p: float
    side: str


def quantile(x: np.ndarray, p: float, side: str, sample: str) -> Quantile:
    """`calibrate.tail_quantile` of the sample, or Tier2Error when the sample does not support the level."""
    q = C.tail_quantile(np.asarray(x, dtype=float), p, side)
    if q is None:
        raise Tier2Error(f"sample {sample} ({np.asarray(x).size} obs) does not support {side} at {p}")
    return Quantile(q.value, q.method, q.n, sample, p, side)


@dataclass
class RowMoves:
    """R and U of one row: layer ('model', 'floor') -> level -> fraction; the quantiles that set them."""
    R: dict[str, dict[str, float]]
    U: dict[str, dict[str, float]]
    detail: dict[str, Quantile] = field(default_factory=dict)   # "<R|U>.<reaction|floor|gap>.<level>"
    floor_bound: list[str] = field(default_factory=list)       # "<R|U>.<level>" where the floor binds


def continuous_row(react: np.ndarray, floor: np.ndarray, react_name: str, floor_name: str,
                   levels: Mapping[str, float] = C.LEVELS,
                   whole_levels: Mapping[str, float] = C.WHOLE_LEVELS) -> RowMoves:
    """R / U of a row the hedge perp prices externally: the reaction move floored at the 1-hour move."""
    rm = RowMoves({"model": {}, "floor": {}}, {"model": {}, "floor": {}})
    for lvl, p in levels.items():
        pw = whole_levels[lvl]
        for part, side in (("R", "down"), ("U", "up")):
            rq = quantile(react, p, side, react_name)
            fq = quantile(floor, pw, side, floor_name)
            rm.detail[f"{part}.reaction.{lvl}"] = rq
            rm.detail[f"{part}.floor.{lvl}"] = fq
            target = rm.R if part == "R" else rm.U
            target["model"][lvl] = rq.value
            target["floor"][lvl] = max(rq.value, fq.value)
            if fq.value > rq.value:
                rm.floor_bound.append(f"{part}.{lvl}")
    return rm


def gap_row(gaps: np.ndarray, name: str, levels: Mapping[str, float] = C.LEVELS) -> RowMoves:
    """R / U of a gap row: the level's quantile of the whole gap, no floor (model == floor)."""
    rm = RowMoves({"model": {}, "floor": {}}, {"model": {}, "floor": {}})
    for lvl, p in levels.items():
        for part, side in (("R", "down"), ("U", "up")):
            q = quantile(gaps, p, side, name)
            rm.detail[f"{part}.gap.{lvl}"] = q
            target = rm.R if part == "R" else rm.U
            target["model"][lvl] = target["floor"][lvl] = q.value
    return rm


Moves = dict[str, dict[str, dict[str, float]]]   # layer -> row -> level -> fraction


def assemble(rows: Mapping[str, RowMoves]) -> tuple[Moves, Moves]:
    """(R, U) by layer, row and level for the five rows, with calibrate's two monotonicity rules (NIGHT never below
    EXTENDED; initial never below maintenance), and the `kappa` and `final` layers equal to `floor`."""
    if set(rows) != set(C.ROWS):
        raise Tier2Error(f"rows {sorted(rows)} must be {list(C.ROWS)}")
    R: Moves = {"model": {}, "floor": {}}
    U: Moves = {"model": {}, "floor": {}}
    for layer in ("model", "floor"):
        for row in C.ROWS:
            R[layer][row] = dict(rows[row].R[layer])
            U[layer][row] = dict(rows[row].U[layer])
        for lvl in R[layer]["NIGHT"]:
            R[layer]["NIGHT"][lvl] = max(R[layer]["NIGHT"][lvl], R[layer]["EXTENDED"][lvl])
            U[layer]["NIGHT"][lvl] = max(U[layer]["NIGHT"][lvl], U[layer]["EXTENDED"][lvl])
        for d in (R[layer], U[layer]):
            for row in d:
                d[row]["initial"] = max(d[row]["initial"], d[row]["maintenance"])
    R["kappa"], U["kappa"] = R["floor"], U["floor"]
    R["final"], U["final"] = R["floor"], U["floor"]
    return R, U


# ===================================================================================================== exits

def perp_lambdas(sell_bps: Mapping[int, float], fee_bps: float) -> tuple[list[float], list[float]]:
    """Tier lambdas (fractions, fee included) from measured sale costs at $1k, $10k, $100k by calibrate's perp rule;
    negative costs (a sale above the mark) floored at 0 as calibrate's ExitBook does."""
    need = (1_000, 10_000, C.HEDGE_COST_SIZE_USD)
    if any(s not in sell_bps for s in need):
        raise Tier2Error(f"perp sale costs needed at {need}, got {sorted(sell_bps)}")
    return C.perp_tier_lambdas({s: max(float(sell_bps[s]), 0.0) for s in need}, fee_bps)


def round_trip(sell_100k_bps: float, fee_bps: float) -> float:
    """Hedge round trip (fraction) as calibrate: 2 x (the $100k sale cost, floored at 0, + the taker fee)."""
    return 2 * (max(sell_100k_bps, 0.0) + fee_bps) / BPS


def liq_bonus_bps(token_100k_bps: float) -> int:
    """calibrate's liquidation bonus T: min(ceil(token $100k sale cost + 50), 300) bps."""
    return min(math.ceil(max(token_100k_bps, 0.0) + C.LIQ_BONUS_ADD_BPS), C.LIQ_BONUS_CAP_BPS)


def listing(token_100k_bps: float | None) -> tuple[bool, str]:
    """calibrate's listing rule (spec 6.1 criterion 3) on the token's $100k sale."""
    if token_100k_bps is None:
        return False, "the $100k sale was not measured (no route or no quote)"
    if token_100k_bps > C.LISTING_MAX_COST_BPS:
        return False, f"the $100k sale costs {token_100k_bps:.0f} bps, above {C.LISTING_MAX_COST_BPS:.0f}"
    return True, f"the $100k sale costs {token_100k_bps:.0f} bps (at most {C.LISTING_MAX_COST_BPS:.0f})"


def sale_cost_bps(qty: float, usdc_out: float, ref_price: float) -> float:
    """1 - USDC out / (quantity x reference price), in bps."""
    if not (qty > 0 and ref_price > 0 and usdc_out >= 0):
        raise Tier2Error(f"sale cost needs qty > 0, price > 0, out >= 0 (got {qty}, {ref_price}, {usdc_out})")
    return (1.0 - usdc_out / (qty * ref_price)) * BPS


def mid_price(sell_price: float, buy_price: float) -> float:
    """Mid of a small sale price (USDC per token received) and a small purchase price (USDC per token paid)."""
    if not (sell_price > 0 and buy_price > 0):
        raise Tier2Error(f"prices must be positive ({sell_price}, {buy_price})")
    return 0.5 * (sell_price + buy_price)


@dataclass(frozen=True)
class SizeLimit:
    size_usd: float | None    # None: the smallest measured size already exceeds the limit
    method: str
    bracket: tuple[tuple[float, float], tuple[float, float]] | None   # ((size, cost), (size, cost)) around the crossing


def max_size_within(points: Sequence[tuple[float, float]], limit_bps: float) -> SizeLimit:
    """Largest sale size whose cost stays within `limit_bps`, read on measured (size, cost) points.

    Points are sorted by size; the first point above the limit is the crossing. Between it and the point before,
    cost is interpolated linearly in size. Points beyond the first crossing are ignored even if cheaper (the
    conservative reading of a non-monotonic curve). Nothing is extrapolated: if no point crosses, the answer is the
    largest measured size and the method says so; if the smallest point already crosses, the answer is None.
    """
    pts = sorted((float(s), float(c)) for s, c in points)
    if not pts:
        raise Tier2Error("no measured point")
    if any(s <= 0 for s, _ in pts) or len({s for s, _ in pts}) != len(pts):
        raise Tier2Error(f"sizes must be positive and distinct: {pts}")
    for j, (s, c) in enumerate(pts):
        if c > limit_bps:
            if j == 0:
                return SizeLimit(None, f"the smallest measured size (${s:,.0f}) already costs {c:.1f} bps", None)
            s0, c0 = pts[j - 1]
            x = s0 + (limit_bps - c0) * (s - s0) / (c - c0)
            return SizeLimit(x, "linear interpolation of cost in size between the two measured points around the "
                                "first crossing", ((s0, c0), (s, c)))
    s, c = pts[-1]
    return SizeLimit(s, f"no measured size crosses the limit; largest measured size (${s:,.0f}, {c:.1f} bps), "
                        "not extrapolated", None)


# ===================================================================================================== tables

@dataclass(frozen=True)
class ExitInputs:
    lam_perp: Mapping[str, Sequence[float]]   # row -> three tier lambdas (fractions, fee included)
    lam_rt: float                             # hedge round trip (fraction)
    beta: float                               # token-to-index basis allowance (fraction)
    T: float                                  # liquidation bonus (fraction)
    band: Mapping[str, float]                 # row -> band added to the hedge's up-move (fraction)
    mm_short: float                           # Phoenix maintenance margin of the short (fraction)


def layer_table(R: Moves, U: Moves, ex: ExitInputs, layer: str, kappa_u: Mapping[str, float] = C.KAPPA_U,
                kappa_h: Mapping[str, float] = C.KAPPA_H) -> tuple[dict[str, Any], dict[str, Any]]:
    """One layer's table in the on-chain shape and its float components (bps) per row and level."""
    if layer not in C.COMPUTED_LAYERS:
        raise Tier2Error(f"layer {layer}")
    levels = list(C.LEVELS)
    ku = {lvl: (kappa_u[lvl] if layer == "kappa" else 0.0) for lvl in levels}
    kh = {lvl: (kappa_h[lvl] if layer == "kappa" else 0.0) for lvl in levels}
    rows, comp = [], {}
    for row in C.ROWS:
        lam = list(ex.lam_perp[row])
        if len(lam) != 3:
            raise Tier2Error(f"{row}: three tier lambdas needed")
        band = float(ex.band.get(row, 0.0))
        tiers: list[dict[str, int]] = [{}, {}, {}]
        hedged: dict[str, int] = {}
        comp[row] = {}
        for lvl in levels:
            r = R[layer][row][lvl]
            hs = [r + lam[k] + ex.beta + ex.T + ku[lvl] for k in range(3)]
            for k in range(3):
                tiers[k][lvl] = C.risk_to_weight(hs[k])
            u = U[layer][row][lvl]
            h0 = ex.beta + ex.lam_rt + ex.T + kh[lvl]
            hh, shortfall = C.hedged_haircut(h0, u + band)
            hedged[lvl] = C.risk_to_weight(hh)
            comp[row][lvl] = {
                "R": r * BPS, "U": u * BPS, "band": band * BPS, "U_hedge": (u + band) * BPS,
                "lambda_perp": [v * BPS for v in lam], "beta": ex.beta * BPS, "T": ex.T * BPS,
                "kappa_u": ku[lvl] * BPS, "kappa_h": kh[lvl] * BPS, "lambda_round_trip": ex.lam_rt * BPS,
                "haircut_unhedged": [v * BPS for v in hs], "h0": h0 * BPS, "haircut_hedged": hh * BPS,
                "shortfall": shortfall * BPS, "hedge_margin": (ex.mm_short + band + u) * BPS,
            }
        rows.append({"row": row, "tiers": tiers, "hedged": hedged})
    return {"size_thresholds_usd": [t * C.MICRO for t in C.THRESHOLDS_USD], "rows": rows}, comp


@dataclass
class Tables:
    tables: dict[str, dict[str, Any]]        # layer -> table
    components: dict[str, dict[str, Any]]    # computed layer -> row -> level -> components (bps, float)
    weekday_binding: dict[str, str]
    zero_cells: list[str]


def build_tables(R: Moves, U: Moves, ex: ExitInputs, kappa_u: Mapping[str, float] = C.KAPPA_U,
                 kappa_h: Mapping[str, float] = C.KAPPA_H) -> Tables:
    """All four layers; `final` is validated against the program's write invariants (raises on a violation)."""
    tables, comps = {}, {}
    for layer in C.COMPUTED_LAYERS:
        tables[layer], comps[layer] = layer_table(R, U, ex, layer, kappa_u, kappa_h)
    tables["final"], binding = C.equalise_weekday(tables["kappa"])
    C.validate_weight_table(tables["final"], "tier2.final")
    zero = [f"{r['row']}.tier{k}.{lvl}" for r in tables["final"]["rows"] for k, pair in enumerate(r["tiers"])
            for lvl, w in pair.items() if w == 0]
    return Tables(tables, comps, binding, zero)


def float_components(t: Tables, ndigits: int = 3) -> dict[str, Any]:
    """The `kappa` layer's components (the one `final` is equalised from), rounded for publication."""
    def rnd(v: Any) -> Any:
        if isinstance(v, list):
            return [rnd(x) for x in v]
        if isinstance(v, dict):
            return {k: rnd(x) for k, x in v.items()}
        return round(float(v), ndigits)
    return rnd(t.components["kappa"])
