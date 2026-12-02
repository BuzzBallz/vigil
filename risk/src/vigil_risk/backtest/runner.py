"""Wiring: inputs -> out-of-sample weight paths -> books of accounts per regime and behaviour."""
from __future__ import annotations

import logging
from dataclasses import dataclass, field, replace
from datetime import date
from typing import Any

import numpy as np

from .. import calibrate as C
from . import market as MK
from . import program as PG
from . import weights as WT
from .engine import (
    ROW_WEEKEND,
    Account,
    AssetCosts,
    AssetPath,
    BacktestError,
    SimConfig,
    run_account,
)

log = logging.getLogger("vigil_risk.backtest.runner")

BURN_IN_FIRST = date(2012, 1, 4)
OOS_FIRST_YEAR = 2016                     # the pooled earnings sample supports EVENT from 1 Jan 2016 only
OOS_START = date(OOS_FIRST_YEAR, 1, 1)
LAST_YEAR = 2026
SEED = 20261202
V_REF = 50_000.0
FLAT_SPREAD = 0.05                        # A: maintenance = initial + 500 bps [A]
FLAT_GRID: tuple[float, ...] = tuple(round(0.40 + 0.05 * i, 2) for i in range(11))


@dataclass
class World:
    """Everything a run needs, built once per weight variant."""
    inputs: MK.Inputs
    grids: dict[str, MK.Grid]
    costs: dict[str, AssetCosts]
    basis_rules: dict[str, str]
    year_models: dict[int, WT.YearModel]
    W: dict[str, np.ndarray] = field(default_factory=dict)
    WH: dict[str, np.ndarray] = field(default_factory=dict)
    HM: dict[str, np.ndarray] = field(default_factory=dict)
    HMM: dict[str, np.ndarray] = field(default_factory=dict)
    capacity: dict[str, np.ndarray] = field(default_factory=dict)
    seed: int = SEED
    label: str = "base"


def build_world(inputs: MK.Inputs, kappa_mult: float = 1.0, sigma_refresh: str = "daily", seed: int = SEED,
                label: str = "base", year_models: dict[int, WT.YearModel] | None = None) -> World:
    if sigma_refresh not in ("daily", "monthly"):
        raise ValueError(sigma_refresh)
    ku = {k: v * kappa_mult for k, v in C.KAPPA_U.items()}
    kh = {k: v * kappa_mult for k, v in C.KAPPA_H.items()}
    if year_models is None:
        fixed = WT.fixed_move_samples(inputs.gz, inputs.moves_z)
        year_models = {y: WT.year_model(y, inputs.gz, fixed, inputs.exits, inputs.basis, inputs.perp_markets,
                                        inputs.collateral, inputs.groups, kappa_u=ku, kappa_h=kh)
                       for y in range(OOS_FIRST_YEAR, LAST_YEAR + 1)}
    grids = {tok: MK.build_grid(inputs.gz, und, OOS_START) for tok, und in MK.TOKENS.items()}
    ym0 = year_models[OOS_FIRST_YEAR]
    costs, rules = {}, {}
    for tok in MK.TOKENS:
        costs[tok], rules[tok] = MK.asset_costs(tok, ym0.results[tok], ym0.model, inputs.basis)
    published = MK.risk_params_liq_bonus()             # the liquidation bonus the program stores
    for tok, c in costs.items():
        if round(c.liq_bonus * 1e4) != published.get(tok):
            raise BacktestError(f"{tok}: liq_bonus {c.liq_bonus * 1e4:.0f} bps, risk-params.json says "
                                f"{published.get(tok)}")
    w = World(inputs, grids, costs, rules, year_models, seed=seed, label=label)
    for tok, g in grids.items():
        dates = g.frame["date"].to_list()
        sig = g.frame["sigma60"].to_numpy()
        if sigma_refresh == "monthly":
            s2 = sig.copy()
            for t in range(1, len(dates)):
                if dates[t].month == dates[t - 1].month:
                    s2[t] = s2[t - 1]
            sig = s2
        n = len(dates)
        W = np.zeros((n, 4, 3, 2))
        WH = np.zeros((n, 4, 2))
        HM = np.zeros((n, 4))
        HMM = np.zeros((n, 4))
        for t, d in enumerate(dates):
            W[t], WH[t], HM[t], HMM[t] = WT.daily_table_full(year_models[d.year], tok, float(sig[t]))
        w.W[tok], w.WH[tok], w.HM[tok], w.HMM[tok] = W, WH, HM, HMM
        w.capacity[tok] = WT.capacity_series(W, g.day_hours, V_REF)
    return w


def capacity_average(w: World, tokens: tuple[str, ...]) -> float:
    vals = [WT.time_average(w.capacity[t], w.grids[t].day_hours) for t in tokens]
    return float(np.mean(vals))


def paths_for(w: World, tokens: tuple[str, ...], flat: dict[str, float] | None,
              spread: float = FLAT_SPREAD) -> tuple[AssetPath, ...]:
    out = []
    for tok in tokens:
        g = w.grids[tok]
        HMM: np.ndarray | None
        if flat is None:
            W, WH, HM, HMM = w.W[tok], w.WH[tok], w.HM[tok], w.HMM[tok]
        else:
            W, WH, HM = WT.flat_tables(g.frame.height, flat[tok], spread)
            HMM = None
        out.append(MK.make_path(tok, g, W, WH, HM, w.costs[tok], w.seed, HMM=HMM))
    return tuple(MK.align(out)) if len(out) > 1 else tuple(out)


def accounts_spec() -> list[tuple[str, tuple[str, ...]]]:
    return [(t, (t,)) for t in MK.TOKENS] + [(f"{a}+{b}", (a, b)) for a, b in MK.PAIRS]


def run_book(w: World, cfg: SimConfig, flat: dict[str, float] | None = None, spread: float = FLAT_SPREAD,
             accounts: list[tuple[str, tuple[str, ...]]] | None = None,
             gap_override: dict[tuple[str, date], float] | None = None, seed: int | None = None) -> list[Account]:
    """Every account of the book under one regime / behaviour. `flat` (token -> w) makes it regime A."""
    if (flat is None) == (cfg.regime == "A"):
        raise ValueError("flat weights go with regime A and only with it")
    if cfg.regime == "P":
        return run_book_prog(w, cfg, accounts=accounts, gap_override=gap_override, seed=seed)
    out = []
    for acc_id, toks in (accounts or accounts_spec()):
        paths = paths_for(w, toks, flat, spread)
        if gap_override:
            paths = tuple(_override(p, gap_override) for p in paths)
        out.append(run_account(paths, cfg, acc_id, seed if seed is not None else w.seed, OOS_START))
    return out


def run_book_prog(w: World, cfg: SimConfig, accounts: list[tuple[str, tuple[str, ...]]] | None = None,
                  gap_override: dict[tuple[str, date], float] | None = None,
                  seed: int | None = None) -> list[Account]:
    """Regime P: the single-asset accounts in lock-step on one shared pool, the two-asset accounts on another."""
    specs = accounts or accounts_spec()
    out: list[Account] = []
    for name, group in (("singles", [s for s in specs if len(s[1]) == 1]),
                        ("pairs", [s for s in specs if len(s[1]) > 1])):
        if not group:
            continue
        built = []
        for acc_id, toks in group:
            paths = paths_for(w, toks, None)
            if gap_override:
                paths = tuple(_override(p, gap_override) for p in paths)
            built.append((paths, acc_id))
        out += PG.run_prog(built, cfg, seed if seed is not None else w.seed, OOS_START, pool_name=name)
    return out


def run_episode(w: World, cfg: SimConfig, token: str, day: date, flat: dict[str, float] | None = None,
                gap_override: dict[tuple[str, date], float] | None = None) -> Account:
    """A fresh account of v0 opened at the open of the trading day before `day`, closed at the open after it:
    every regime starts the episode from the same state, whatever the history did to the monthly cohorts."""
    dates = w.grids[token].frame["date"].to_list()
    if day not in dates:
        raise ValueError(f"{token}: {day} is not in the grid")
    i = dates.index(day)
    if i < 1 or i + 1 >= len(dates):
        raise ValueError(f"{token}: {day} has no previous or next trading day in the grid")
    if dates[i - 1].month != dates[i + 1].month:
        raise ValueError(f"{token}: {day} episode would straddle a monthly cohort boundary")
    paths = paths_for(w, (token,), flat)
    if gap_override:
        paths = tuple(_override(p, gap_override) for p in paths)
    if cfg.regime == "P":
        return PG.run_prog([(paths, f"episode:{token}:{day}")], cfg, w.seed, dates[i - 1], dates[i + 1],
                           pool_name="episode")[0]
    return run_account(paths, cfg, f"episode:{token}:{day}", w.seed, dates[i - 1], dates[i + 1])


def forced_hedge_episode(w: World, token: str, day: date, behaviour: str = "frac80",
                         frac: float = 1.0) -> Account:
    """Counterfactual: a fresh account opened at the open of the trading day before `day`, which at that close
    shorts `frac` of its collateral over the weekend (the user-triggered carry of spec 4.4 rule B, tier 1b), with
    the program's WEEKEND hedge margin; the reopen at `day` then runs the engine's usual open step."""
    dates = w.grids[token].frame["date"].to_list()
    i = dates.index(day)
    paths = paths_for(w, (token,), None)
    p = paths[0]
    cfg = SimConfig(regime="C", behaviour=behaviour)
    rng = np.random.default_rng([w.seed, 99])
    acc = Account(paths, cfg, f"carry:{token}:{day}", rng.random(len(p.dates)))
    acc.px = [p.tr_open[i - 1]]
    acc.open_new(i - 1, f"carry-{day}")
    acc.borrower_acts(i - 1)
    acc.move_prices([p.tr_close[i - 1]])
    cost = acc.place_hedge(i - 1, [frac], ROW_WEEKEND, "EXTENDED")
    acc.event(i - 1, "close", "hedge", frac=frac, notional=frac * acc.values()[0], margin=acc.M_out,
              open_cost=cost, d_trade=acc.D - acc.M_out, v=acc.values()[0], row="WEEKEND", session="EXTENDED")
    acc.check("carry hedge")
    acc.record(i - 1)
    acc.step_open(i)
    acc.borrower_acts(i)
    acc.step_close(i, last=False)
    acc.step_open(i + 1)
    acc.settle(i + 1)
    return acc


def _override(p: AssetPath, gaps: dict[tuple[str, date], float]) -> AssetPath:
    g = p.gap.copy()
    hit = False
    for (tok, d), v in gaps.items():
        if tok == p.token and d in p.dates:
            g[p.dates.index(d)] = v
            hit = True
    return replace(p, gap=g) if hit else p


def flat_by_class(w: World) -> dict[str, float]:
    ws = WT.match_flat_weight(capacity_average(w, MK.SINGLE_NAMES))
    we = WT.match_flat_weight(capacity_average(w, MK.ETFS))
    return {t: (we if t in MK.ETFS else ws) for t in MK.TOKENS}


def flat_by_asset(w: World) -> dict[str, float]:
    return {t: WT.match_flat_weight(capacity_average(w, (t,))) for t in MK.TOKENS}


def capacity_with_relief(w: World, tokens: tuple[str, ...], relief: dict[str, float]) -> float:
    """Average capacity of a class when each token's hour-weighted table capacity is raised by the hedge relief
    its accounts actually drew on (initial credit the shorts added, per dollar of collateral, time-weighted)."""
    vals = [WT.time_average(w.capacity[t], w.grids[t].day_hours) + relief[t] for t in tokens]
    return float(np.mean(vals))


def flat_matched(w: World, relief: dict[str, float], by: str = "class") -> dict[str, float]:
    """A's flat weight at the same average borrowing capacity as regime P (table capacity + hedge relief)."""
    if by == "asset":
        return {t: WT.match_flat_weight(capacity_with_relief(w, (t,), relief)) for t in MK.TOKENS}
    ws = WT.match_flat_weight(capacity_with_relief(w, MK.SINGLE_NAMES, relief))
    we = WT.match_flat_weight(capacity_with_relief(w, MK.ETFS, relief))
    return {t: (we if t in MK.ETFS else ws) for t in MK.TOKENS}


def describe_world(w: World) -> dict[str, Any]:
    return {"label": w.label, "oos_first": str(w.grids["NVDAx"].frame["date"][0]),
            "oos_last": str(w.grids["NVDAx"].frame["date"][-1]),
            "capacity_single": capacity_average(w, MK.SINGLE_NAMES), "capacity_etf": capacity_average(w, MK.ETFS),
            "capacity_by_token": {t: capacity_average(w, (t,)) for t in MK.TOKENS}}
