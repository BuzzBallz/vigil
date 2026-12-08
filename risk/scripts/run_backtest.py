"""The backtest of the risk model, one command: out-of-sample backtest of the regimes, tables and summary, notebook 03.

Regimes: A (flat haircut matched to C_prog's borrowing capacity), B (session-aware, forced sales), C_maint (the
first version of rule C: hedge to maintenance, released at the reopen), C_prog (the rules the program ships, module
vigil_risk.backtest.program, with the rule of 3 Dec: a keeper's hedge gives no new borrowing power), C_prog_relief
(the superseded run of 3 Dec, where the borrower could borrow against the keeper's hedge), C_prog_floor50 (a
borrower who sets a 50% carry floor on purpose). The C_prog runs go first; A is then matched to their capacity.

    cd risk && uv run python scripts/run_backtest.py                # everything, notebook executed
    cd risk && uv run python scripts/run_backtest.py --no-notebook  # tables only

Inputs (nothing is fetched): risk/out/prepared_gaps_z.parquet, moves_z.parquet (written by scripts/regenerate.py),
risk/inputs/*.csv, and for the intraday experiment risk/data/raw/phoenix/1m/*.json.gz.
Outputs: risk/out/backtest/*.csv, summary.md, inputs.json; risk/notebooks/03_backtest.ipynb; risk/figures/2*.png.
Reads risk/out/risk-params.json only to check it; writes nothing outside risk/out/backtest, the notebook and figures.
Every run is seeded per account (SEED); the process pool changes the order of execution, never a number.
The last line printed is the SHA-256 over the output tables.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import logging
import os

# One polars thread: a multithreaded group-by sums floats in an order that varies between runs, which changed the
# last digit of a few aggregates from one run to the next. Set before polars is imported (workers inherit it).
os.environ["POLARS_MAX_THREADS"] = "1"

import subprocess  # noqa: E402
import sys  # noqa: E402
import time  # noqa: E402
from concurrent.futures import ProcessPoolExecutor  # noqa: E402
from dataclasses import asdict  # noqa: E402
from datetime import date  # noqa: E402
from pathlib import Path  # noqa: E402
from typing import Any  # noqa: E402

import numpy as np  # noqa: E402
import polars as pl  # noqa: E402

from vigil_risk import calibrate as C
from vigil_risk import report as RP
from vigil_risk.backtest import intraday as ID
from vigil_risk.backtest import market as MK
from vigil_risk.backtest import metrics as MT
from vigil_risk.backtest import program as PG
from vigil_risk.backtest import runner as RN
from vigil_risk.backtest import weights as WT
from vigil_risk.backtest.engine import SimConfig
from vigil_risk.fetch_yahoo import RISK_ROOT

log = logging.getLogger("run_backtest")
OUT = RISK_ROOT / "out" / "backtest"
BEHAVIOURS = ("max", "frac80", "frac50")
P_MISS_HEADLINE = 0.01
POOL_MULT = 2.0                                # lenders' deposits = 2 x the book's collateral at each cohort [A]
POOL_CEILING = 0.5                             # ordinary borrowing stops at 50% utilisation (launch value)
PROG_RELIEF: dict[str, Any] = {"pool_mult": POOL_MULT, "pool_ceiling": POOL_CEILING}   # superseded (3 Dec)
# the rule of 3 Dec: borrowing judged on the borrowing measure; the keeper calls at every check, so a hedge goes
# as soon as the restoring measure no longer needs it
PROG: dict[str, Any] = {**PROG_RELIEF, "borrow_measure": "floor", "shrink_policy": "every"}
CARRY_FLOOR = 0.5
POOL_GRID: tuple[tuple[float | None, float], ...] = ((1.0, 0.5), (1.5, 0.5), (3.0, 0.5), (None, 0.5), (1.0, 0.9),
                                                     (1.0, 1.0))
P_MISS_GRID = (0.01, 0.05, 0.25)
N_SEEDS = 20
KAPPA_MULTS = (0.0, 0.5, 1.5, 2.0)
BAD_WEEKS: tuple[tuple[date, date], ...] = (
    (date(2020, 3, 2), date(2020, 3, 20)),     # the COVID crash: three weekends
    (date(2022, 2, 2), date(2022, 2, 2)),      # META -24% earnings night
    (date(2022, 10, 26), date(2022, 10, 26)),  # META -25% earnings night
    (date(2024, 8, 2), date(2024, 8, 2)),      # NVDA -14% weekend
    (date(2020, 9, 4), date(2020, 9, 4)),      # TSLA -15% Labor Day weekend
)
SYNTH_DAY = date(2020, 3, 16)                  # weekend of 2020-03-13 to 16
SYNTH_MULT = 1.5
EPISODES: tuple[tuple[str, date, tuple[str, ...]], ...] = (
    ("weekend 2020-03-13 to 16", date(2020, 3, 16), tuple(MK.TOKENS)),
    ("largest earnings down gap: META 2022-10-27", date(2022, 10, 27), ("METAx",)),
    ("largest earnings up gap: NVDA 2023-05-25", date(2023, 5, 25), ("NVDAx",)),
    ("largest single-name weekend/holiday down gap: TSLA 2020-09-08", date(2020, 9, 8), ("TSLAx",)),
    ("largest Friday-to-Monday down gap: NVDA 2024-08-05", date(2024, 8, 5), ("NVDAx",)),
    ("NVDA +33% open of 2026-11-23", date(2026, 11, 23), ("NVDAx",)),
)

# ------------------------------------------------------------------------------------------- worker side
_WORLDS: dict[str, RN.World] = {}
_INPUTS: MK.Inputs | None = None


def _world(variant: str) -> RN.World:
    global _INPUTS
    if variant not in _WORLDS:
        if _INPUTS is None:
            _INPUTS = MK.load_inputs()
        kind, _, val = variant.partition(":")
        if kind == "base":
            _WORLDS[variant] = RN.build_world(_INPUTS)
        elif kind == "kappa":
            _WORLDS[variant] = RN.build_world(_INPUTS, kappa_mult=float(val), label=variant)
        elif kind == "sigma":
            _WORLDS[variant] = RN.build_world(_INPUTS, sigma_refresh=val, label=variant)
        else:
            raise ValueError(variant)
    return _WORLDS[variant]


POOL_SCHEMA: dict[str, pl.DataType] = {"pool": pl.Utf8, "t": pl.Int64, "date": pl.Date, "cash": pl.Float64,
                                       "debt": pl.Float64, "margin": pl.Float64, "trading": pl.Float64,
                                       "utilisation": pl.Float64, "label": pl.Utf8}
Result = tuple[pl.DataFrame, pl.DataFrame, pl.DataFrame]


def _run(spec: dict[str, Any]) -> tuple[str, pl.DataFrame, pl.DataFrame, pl.DataFrame]:
    w = _world(spec["world"])
    flat = None
    if spec["regime"] == "A":
        f = spec["flat"]
        flat = dict(f) if isinstance(f, dict) else RN.flat_by_class(w) if f == "class" else \
            RN.flat_by_asset(w) if f == "asset" else {t: float(f) for t in MK.TOKENS}
    cfg = SimConfig(regime=spec["regime"], behaviour=spec["behaviour"], **spec.get("cfg", {}))
    accs = RN.run_book(w, cfg, flat=flat, spread=spec.get("spread", RN.FLAT_SPREAD),
                       accounts=spec.get("accounts"), gap_override=spec.get("gap_override"), seed=spec.get("seed"))
    pools: dict[str, Any] = {}
    for a in accs:
        pool = getattr(a, "pool", None)
        if pool is not None:
            pools[pool.name] = pool
    rows = [r | {"label": spec["label"]} for name in sorted(pools) for r in pools[name].records]
    pf = pl.DataFrame(rows, schema=POOL_SCHEMA) if rows else pl.DataFrame(schema=POOL_SCHEMA)
    return spec["label"], MT.events_frame(accs, spec["label"]), MT.daily_frame(accs, spec["label"]), pf


def run_all(specs: list[dict[str, Any]], workers: int) -> dict[str, Result]:
    labels = [s["label"] for s in specs]
    if len(set(labels)) != len(labels):
        raise ValueError("duplicate run labels")
    out: dict[str, Result] = {}
    if workers <= 1:
        for s in specs:
            lab, e, d, pf = _run(s)
            out[lab] = (e, d, pf)
    else:
        with ProcessPoolExecutor(max_workers=workers) as ex:
            for lab, e, d, pf in ex.map(_run, specs, chunksize=1):
                out[lab] = (e, d, pf)
    return {lab: out[lab] for lab in labels}


# ------------------------------------------------------------------------------------------- specs

def prog(label: str, beh: str = "max", world: str = "base", base: dict[str, Any] | None = None,
         **cfg: Any) -> dict[str, Any]:
    return {"label": label, "world": world, "regime": "P", "behaviour": beh,
            "cfg": {**(PROG if base is None else base), **cfg}}


def specs_prog_main() -> list[dict[str, Any]]:
    s: list[dict[str, Any]] = []
    for beh in BEHAVIOURS:
        s.append(prog(f"C_prog|{beh}", beh, p_miss=P_MISS_HEADLINE))
        s.append(prog(f"C_prog_p0|{beh}", beh))
        s.append(prog(f"C_prog_relief|{beh}", beh, base=PROG_RELIEF, p_miss=P_MISS_HEADLINE))
        s.append(prog(f"C_prog_relief_p0|{beh}", beh, base=PROG_RELIEF))
    for beh in ("max", "frac80"):        # the separate experiment: a 50% carry floor set by the owner
        s.append(prog(f"C_prog_floor50|{beh}", beh, p_miss=P_MISS_HEADLINE, carry_floor=CARRY_FLOOR))
    return s


def specs_main(flat_class: dict[str, float], flat_asset: dict[str, float],
               flat_relief: dict[str, float]) -> list[dict[str, Any]]:
    """Every regime but the C_prog runs (run first, see specs_prog_main); A is matched to C_prog's capacity,
    A_relief to the superseded run's (hedge relief included), A_table to the weight table alone."""
    s: list[dict[str, Any]] = []
    for beh in BEHAVIOURS:
        s.append({"label": f"A|{beh}", "world": "base", "regime": "A", "behaviour": beh, "flat": flat_class})
        s.append({"label": f"A_asset|{beh}", "world": "base", "regime": "A", "behaviour": beh, "flat": flat_asset})
        s.append({"label": f"A_relief|{beh}", "world": "base", "regime": "A", "behaviour": beh,
                  "flat": flat_relief})
        s.append({"label": f"A_table|{beh}", "world": "base", "regime": "A", "behaviour": beh, "flat": "class"})
        s.append({"label": f"B|{beh}", "world": "base", "regime": "B", "behaviour": beh})
        s.append({"label": f"C_maint|{beh}", "world": "base", "regime": "C", "behaviour": beh,
                  "cfg": {"p_miss": P_MISS_HEADLINE}})
        s.append({"label": f"C_maint_p0|{beh}", "world": "base", "regime": "C", "behaviour": beh})
        for wf in RN.FLAT_GRID:
            s.append({"label": f"A_w{wf:.2f}|{beh}", "world": "base", "regime": "A", "behaviour": beh,
                      "flat": f"{wf}"})
    return s


def specs_prog_sensitivity() -> list[dict[str, Any]]:
    s: list[dict[str, Any]] = []
    for p in P_MISS_GRID:
        for k in range(N_SEEDS):
            spec = prog(f"keeper_p{p}_s{k}|max", p_miss=p)
            spec["seed"] = RN.SEED + 1000 + k
            s.append(spec)
    s.append(prog("keeper_p1.0|max", p_miss=1.0))
    for m in KAPPA_MULTS:
        s.append(prog(f"kappa{m}_P|max", world=f"kappa:{m}"))
    s += [prog("sigma_monthly_P|max", world="sigma:monthly"),
          prog("funding_pay20_P|max", funding_short=0.20),
          prog("funding_recv16_P|max", funding_short=-0.16),
          prog("keeper_down_bad_weeks_P|max", keeper_down=BAD_WEEKS),
          prog("liquidator_first_P|max", p_miss=P_MISS_HEADLINE, liquidator_first=True),
          prog("shrink_at_reopenings_P|max", p_miss=P_MISS_HEADLINE, shrink_policy="reopen")]
    for mult, ceil in POOL_GRID:
        tag = "unlimited" if mult is None else f"m{mult}_c{ceil}"
        s.append(prog(f"pool_{tag}_P|max", p_miss=P_MISS_HEADLINE, pool_mult=mult, pool_ceiling=ceil))
    return s


def specs_sensitivity() -> list[dict[str, Any]]:
    """The first receipt's sensitivities of A, B and C_maint (kept as comparisons)."""
    s: list[dict[str, Any]] = []
    for m in KAPPA_MULTS:
        for reg in ("A", "B", "C"):
            spec: dict[str, Any] = {"label": f"kappa{m}_{reg}|max", "world": f"kappa:{m}", "regime": reg,
                                    "behaviour": "max"}
            if reg == "A":
                spec["flat"] = "class"
            s.append(spec)
    for reg in ("A", "B", "C"):
        spec = {"label": f"sigma_monthly_{reg}|max", "world": "sigma:monthly", "regime": reg, "behaviour": "max"}
        if reg == "A":
            spec["flat"] = "class"
        s.append(spec)
    s += [
        {"label": "funding_pay20_C|max", "world": "base", "regime": "C", "behaviour": "max",
         "cfg": {"funding_short": 0.20}},
        {"label": "funding_recv16_C|max", "world": "base", "regime": "C", "behaviour": "max",
         "cfg": {"funding_short": -0.16}},
        {"label": "liq_to_maint_B|max", "world": "base", "regime": "B", "behaviour": "max",
         "cfg": {"liq_target": "maintenance"}},
        {"label": "liq_to_maint_C|max", "world": "base", "regime": "C", "behaviour": "max",
         "cfg": {"liq_target": "maintenance"}},
        {"label": "hedge_to_init_C|max", "world": "base", "regime": "C", "behaviour": "max",
         "cfg": {"hedge_target": "initial"}},
        {"label": "spread250_A|max", "world": "base", "regime": "A", "behaviour": "max", "flat": "class",
         "spread": 0.025},
        {"label": "spread1000_A|max", "world": "base", "regime": "A", "behaviour": "max", "flat": "class",
         "spread": 0.10},
        {"label": "keeper_down_bad_weeks_C|max", "world": "base", "regime": "C", "behaviour": "max",
         "cfg": {"keeper_down": BAD_WEEKS}},
    ]
    return s


def relief_by_token(daily: pl.DataFrame) -> dict[str, float]:
    """Hedge relief per dollar of collateral, time-weighted, per single-asset account (C_prog|max)."""
    d = singles(daily).group_by("account").agg(((pl.col("relief") * pl.col("dt")).sum()
                                                / (pl.col("v") * pl.col("dt")).sum()).alias("r"))
    out = {a: float(r) for a, r in d.iter_rows()}
    if set(out) != set(MK.TOKENS):
        raise RuntimeError(f"relief missing for {set(MK.TOKENS) - set(out)}")
    return out


# ------------------------------------------------------------------------------------------- tables

def singles(df: pl.DataFrame) -> pl.DataFrame:
    return df.filter(~pl.col("account").str.contains(r"\+", literal=False))


def pairs_only(df: pl.DataFrame) -> pl.DataFrame:
    return df.filter(pl.col("account").str.contains(r"\+", literal=False))


def split_label(df: pl.DataFrame) -> pl.DataFrame:
    return df.with_columns(pl.col("label").str.split("|").list.get(0).alias("regime"),
                           pl.col("label").str.split("|").list.get(1).alias("behaviour"))


def gaps_frame(w: RN.World) -> pl.DataFrame:
    return pl.concat([g.frame.select(pl.lit(t).alias("token"), "date", "gap", "ret_oc", "interval_type",
                                     "scheduled", "z_gap") for t, g in w.grids.items()])


def beyond_window(w: RN.World, inputs: MK.Inputs) -> pl.DataFrame:
    """Out-of-sample gaps more extreme (in z) than anything in the pooled calibration sample in force."""
    gz = inputs.gz
    rows = []
    for tok, und in MK.TOKENS.items():
        g = w.grids[tok].frame
        grp = inputs.groups[und]
        for r in g.filter(pl.col("z_gap").is_finite()).iter_rows(named=True):
            bucket = "earnings" if r["scheduled"] else ("closed" if r["interval_type"] != "overnight" else None)
            if bucket is None:
                continue
            cut = gz.filter((pl.col("date") < date(r["date"].year, 1, 1)) & (pl.col("group") == grp)
                            & pl.col("z_gap").is_finite())
            cut = cut.filter(pl.col("earnings")) if bucket == "earnings" else cut.filter(
                pl.col("interval_type").is_in(["weekend", "holiday"]) & ~pl.col("earnings"))
            lo, hi = float(cut["z_gap"].min()), float(cut["z_gap"].max())
            if r["z_gap"] < lo or r["z_gap"] > hi:
                rows.append({"token": tok, "date": r["date"], "bucket": bucket, "gap": r["gap"], "z_gap": r["z_gap"],
                             "window_min_z": lo, "window_max_z": hi, "window_n": cut.height})
    return pl.DataFrame(rows)


SIG_DIGITS = 12


def round_sig(df: pl.DataFrame, digits: int = SIG_DIGITS) -> pl.DataFrame:
    """Floats at `digits` significant digits: sums of ~1e9 dollar-days computed from frames returned by the worker
    processes differed in their last bit from run to run (summation order), which is noise, not a result."""
    out = []
    for c in df.columns:
        if df.schema[c] == pl.Float64:
            x = df[c].to_numpy().astype(float)
            with np.errstate(divide="ignore", invalid="ignore"):
                mag = np.where(np.isfinite(x) & (x != 0), np.floor(np.log10(np.abs(x))), 0.0)
                scale = 10.0 ** (digits - 1 - mag)
                y = np.where(np.isfinite(x), np.round(x * scale) / scale, x)
            out.append(pl.Series(c, y, dtype=pl.Float64))
        else:
            out.append(df[c])
    return pl.DataFrame(out)


def write_csv(df: pl.DataFrame, name: str) -> Path:
    p = OUT / name
    round_sig(df).write_csv(p)
    return p


def fmt_pct(x: float | None, nd: int = 2) -> str:
    return "" if x is None or x != x else f"{100 * x:.{nd}f}%"


CORE = ("A", "A_asset", "A_table", "A_relief", "B", "C_maint", "C_maint_p0", "C_prog", "C_prog_p0",
        "C_prog_relief", "C_prog_relief_p0", "C_prog_floor50")
HEAD4 = ("A", "B", "C_maint", "C_prog")


def boot_pairs(beh: str) -> list[tuple[str, str]]:
    pp = [("C_prog", "A"), ("C_prog", "A_asset"), ("C_prog", "A_table"), ("C_prog", "B"), ("C_prog", "C_maint"),
          ("C_prog", "C_prog_relief"), ("C_prog_p0", "B"), ("C_prog_p0", "C_maint_p0"),
          ("C_prog_p0", "C_prog_relief_p0"), ("C_prog_relief", "A_relief"), ("C_prog_relief", "A_table"),
          ("C_prog_relief", "B"), ("C_prog_floor50", "C_prog"), ("C_prog_floor50", "A_table"),
          ("C_prog_floor50", "B"), ("B", "A"), ("C_maint", "A")]
    return [(f"{x}|{beh}", f"{y}|{beh}") for x, y in pp]


def pool_summary(pf: pl.DataFrame, ceiling_of: dict[str, float]) -> pl.DataFrame:
    """Per label and book (singles, pairs): the pool's cash, utilisation and margin over the closes."""
    if pf.height == 0:
        return pl.DataFrame()
    return (pf.with_columns((pl.col("cash") / (pl.col("cash") + pl.col("debt"))).alias("cash_share"),
                            pl.when(pl.col("trading") > 0).then(pl.col("margin") / pl.col("trading"))
                            .otherwise(0.0).alias("margin_over_trading"),
                            pl.col("label").replace_strict(ceiling_of, default=None).alias("ceiling"))
            .group_by("label", "pool", maintain_order=True)
            .agg(pl.len().alias("closes"), pl.col("utilisation").max().alias("utilisation_peak"),
                 pl.col("utilisation").mean().alias("utilisation_mean"),
                 (pl.col("utilisation") > pl.col("ceiling") + 1e-9).sum().alias("closes_above_ceiling"),
                 pl.col("cash_share").min().alias("cash_share_min"),
                 pl.col("margin").max().alias("margin_peak_usd"), pl.col("margin").mean().alias("margin_mean_usd"),
                 pl.col("margin_over_trading").max().alias("margin_over_trading_peak"),
                 pl.col("margin_over_trading").mean().alias("margin_over_trading_mean"),
                 pl.col("date").filter(pl.col("margin") == pl.col("margin").max()).first().alias("margin_peak_date"))
            .sort("label", "pool"))


def weekend_question(w: RN.World, runs: dict[str, tuple[pl.DataFrame, pl.DataFrame]]) -> pl.DataFrame:
    """Per token and kind of dark interval (weekend/holiday, earnings): (1) a borrower exactly at the weekday
    initial limit at the close: share of the pre-dark checks at which the program hedges, the hedged fraction when
    it does, and what protects it otherwise; (2) the same closes in the max-borrower runs of `runs` (tag ->
    daily, events), before the interval and at the close of the reopening day."""
    rows = []
    for tok, g in w.grids.items():
        st = PG.static_pre_dark(tok, tuple(g.frame["date"].to_list()), g.dark_row, w.W[tok], w.WH[tok],
                                w.costs[tok], RN.V_REF)
        rows += st
    stat = pl.DataFrame(rows)
    nxt = pl.concat([g.frame.select(pl.lit(t).alias("token"), "date", pl.col("gap").shift(-1).alias("next_gap"),
                                    pl.col("date").shift(-1).alias("next_date")) for t, g in w.grids.items()])
    stat = stat.join(nxt, on=["token", "date"], how="left").with_columns(
        (pl.col("next_gap") < pl.col("debt_over_v") - 1.0).alias("gap_beyond_cushion"),
        (pl.col("next_gap") < pl.col("next_maint_over_v") - 1.0).alias("gap_beyond_next_maint"))
    agg = stat.group_by("token", "kind").agg(
        pl.len().alias("checks"), pl.col("triggered").mean().alias("share_hedged_at_limit"),
        pl.col("hedge_frac").filter(pl.col("triggered")).mean().alias("hedged_frac_mean_when_hedged"),
        pl.col("hedge_frac").filter(pl.col("triggered")).median().alias("hedged_frac_median_when_hedged"),
        pl.col("full_not_enough").sum().alias("full_not_enough"),
        pl.col("debt_over_v").median().alias("weekday_init_over_v_median"),
        pl.col("next_maint_over_v").median().alias("next_maint_over_v_median"),
        pl.col("next_init_over_v").median().alias("next_init_over_v_median"),
        pl.col("headroom_over_v").median().alias("headroom_over_v_median"),
        (1.0 - pl.col("debt_over_v")).median().alias("cushion_to_bad_debt_median"),
        pl.col("next_gap").min().alias("worst_gap"),
        pl.col("gap_beyond_cushion").sum().alias("gaps_beyond_cushion"),
        pl.col("gap_beyond_next_maint").sum().alias("gaps_beyond_next_maint"))
    # the runs: each regime's max borrower at the close before the interval (hedged after that close's checks)
    # and at the close of the reopening day (after the interval)
    kinds = stat.select("token", "date", "next_date", "kind")
    out = agg
    for tag, (dl, ev) in runs.items():
        d = singles(dl).select(pl.col("account").alias("token"), "date", "hedged", "h_notional", "v", "d_trade")
        before = d.join(kinds.drop("next_date"), on=["token", "date"], how="inner").group_by("token", "kind").agg(
            pl.len().alias(f"{tag}_closes"), pl.col("hedged").mean().alias(f"{tag}_share_hedged_before"),
            (pl.col("h_notional") / pl.col("v")).filter(pl.col("hedged")).mean()
            .alias(f"{tag}_hedged_frac_before"),
            (pl.col("d_trade") / pl.col("v")).median().alias(f"{tag}_trading_debt_over_v_before"))
        after = (d.rename({"date": "next_date"}).join(kinds.drop("date"), on=["token", "next_date"], how="inner")
                 .group_by("token", "kind").agg(pl.col("hedged").mean().alias(f"{tag}_share_hedged_after"),
                                                (pl.col("h_notional") / pl.col("v")).filter(pl.col("hedged")).mean()
                                                .alias(f"{tag}_hedged_frac_after")))
        grew = (singles(ev).filter((pl.col("kind") == "hedge") & pl.col("check").is_in(["predark", "close"]))
                .select(pl.col("account").alias("token"), "date")
                .join(kinds.drop("next_date"), on=["token", "date"], how="inner")
                .group_by("token", "kind").agg(pl.len().alias(f"{tag}_hedges_grown_before")))
        out = (out.join(before, on=["token", "kind"], how="left").join(after, on=["token", "kind"], how="left")
               .join(grew, on=["token", "kind"], how="left")
               .with_columns(pl.col(f"{tag}_hedges_grown_before").fill_null(0)))
    return out.sort("kind", "token")


def main() -> int:
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s [%(name)s] %(message)s")
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--no-notebook", action="store_true")
    ap.add_argument("--workers", type=int, default=min(8, os.cpu_count() or 1))
    args = ap.parse_args()
    t0 = time.monotonic()
    params = RISK_ROOT / "out" / "risk-params.json"
    params_sha_before = C.file_sha256(params)
    OUT.mkdir(parents=True, exist_ok=True)

    inputs = MK.load_inputs()
    w = _world("base")
    log.info("base world built (%.0f s)", time.monotonic() - t0)
    gaps = gaps_frame(w)
    desc = RN.describe_world(w)

    # synthetic gap: 1.5 x the largest down gap of the name's full history, on the weekend of 2020-03-13 to 16
    synth = {}
    for tok, und in MK.TOKENS.items():
        worst = float(inputs.gz.filter(pl.col("ticker") == und)["gap"].min())
        synth[(tok, SYNTH_DAY)] = max(SYNTH_MULT * worst, -0.95)

    # stage 1: C_prog (A's match needs its realised hedge relief); stage 2: everything else
    specs1 = specs_prog_main() + specs_prog_sensitivity()
    res = run_all(specs1, args.workers)
    log.info("stage 1: %d C_prog runs done (%.0f s)", len(specs1), time.monotonic() - t0)
    relief = relief_by_token(res["C_prog|max"][1])
    relief_old = relief_by_token(res["C_prog_relief|max"][1])
    flat_c, flat_a = RN.flat_matched(w, relief, "class"), RN.flat_matched(w, relief, "asset")
    flat_r = RN.flat_matched(w, relief_old, "class")
    flat_table = RN.flat_by_class(w)
    specs2 = specs_main(flat_c, flat_a, flat_r) + specs_sensitivity()
    res.update(run_all(specs2, args.workers))
    specs = specs1 + specs2
    log.info("stage 2: %d runs done (%.0f s)", len(specs2), time.monotonic() - t0)
    ev_all = pl.concat([r[0] for r in res.values()], how="vertical_relaxed", rechunk=True)
    dl_all = pl.concat([r[1] for r in res.values()], how="vertical_relaxed", rechunk=True)
    pf_all = pl.concat([r[2] for r in res.values()], how="vertical_relaxed", rechunk=True)
    for _, d, _ in res.values():   # every run recorded and every account reconciled (Account.check raised otherwise)
        if d.height == 0:
            raise RuntimeError("a run produced no daily record")

    main_labels = [s["label"] for s in specs_prog_main() + specs_main(flat_c, flat_a, flat_r)]
    ev_m = ev_all.filter(pl.col("label").is_in(main_labels))
    dl_m = dl_all.filter(pl.col("label").is_in(main_labels))

    # ---- headline and per-asset
    head = split_label(MT.summarise(singles(ev_m), singles(dl_m), by_account=False))
    head = head.join(MT.pool_liquidity(singles(dl_m)), on="label", how="left")
    by_asset = split_label(MT.summarise(ev_m, dl_m, by_account=True))
    pairs = split_label(MT.summarise(pairs_only(ev_m), pairs_only(dl_m), by_account=False)).join(
        MT.pool_liquidity(pairs_only(dl_m)), on="label", how="left")
    yr = MT.yearly(singles(ev_m), singles(dl_m))
    present = set(main_labels)
    core = [f"{r}|{b}" for b in BEHAVIOURS for r in CORE if f"{r}|{b}" in present]
    pairs_b = [pp for b in BEHAVIOURS for pp in boot_pairs(b) if pp[0] in present and pp[1] in present]
    boot, boot_diff = MT.bootstrap(yr, core, pairs_b)
    worst = MT.worst_events(singles(ev_m.filter(pl.col("label").is_in(core))), singles(dl_m), gaps)
    worst_pairs = MT.worst_events(pairs_only(ev_m.filter(pl.col("label").is_in(core))), pairs_only(dl_m), gaps, n=5)

    def epi_accounts(tok: str, day: date, gap_override: dict[tuple[str, date], float] | None = None
                     ) -> dict[str, Any]:
        return {"A": RN.run_episode(w, SimConfig(regime="A", behaviour="max"), tok, day, flat=flat_c,
                                    gap_override=gap_override),
                "B": RN.run_episode(w, SimConfig(regime="B", behaviour="max"), tok, day, gap_override=gap_override),
                "C_maint": RN.run_episode(w, SimConfig(regime="C", behaviour="max"), tok, day,
                                          gap_override=gap_override),
                "C_prog": RN.run_episode(w, SimConfig(regime="P", behaviour="max", **PROG), tok, day,
                                         gap_override=gap_override),
                "C_prog_relief": RN.run_episode(w, SimConfig(regime="P", behaviour="max", **PROG_RELIEF), tok, day,
                                                gap_override=gap_override),
                "C_prog_keeper_missed": RN.run_episode(w, SimConfig(regime="P", behaviour="max", p_miss=1.0, **PROG),
                                                       tok, day, gap_override=gap_override)}

    epi = []
    for name, day, toks in EPISODES:
        for tok in toks:
            epi.append(MT.episode(epi_accounts(tok, day), day).with_columns(pl.lit(name).alias("episode"),
                                                                            pl.lit(day).alias("day")))
    carry_day = date(2026, 11, 23)                 # the short against NVDA's +33% open: counterfactual carry
    epi.append(MT.episode({"C_carry_full_hedge (counterfactual)": RN.forced_hedge_episode(w, "NVDAx", carry_day)},
                          carry_day).with_columns(
        pl.lit("NVDA +33% open of 2026-11-23: counterfactual full short placed at Friday's close").alias("episode"),
        pl.lit(carry_day).alias("day")))
    for tok in MK.TOKENS:      # a gap larger than anything in the calibration window, injected on 2020-03-16
        epi.append(MT.episode(epi_accounts(tok, SYNTH_DAY, synth), SYNTH_DAY).with_columns(
            pl.lit(f"synthetic: {SYNTH_MULT} x the name's worst gap, weekend of 2020-03-13 to 16").alias("episode"),
            pl.lit(SYNTH_DAY).alias("day")))
    episodes = pl.concat(epi, how="vertical_relaxed")
    grid = head.filter(pl.col("regime").str.starts_with("A_w")).with_columns(
        pl.col("regime").str.slice(3).cast(pl.Float64).alias("flat_weight"))

    # ---- sensitivities
    sens_labels = [s["label"] for s in specs_prog_sensitivity() + specs_sensitivity()]
    ev_s = singles(ev_all.filter(pl.col("label").is_in(sens_labels)))
    dl_s = singles(dl_all.filter(pl.col("label").is_in(sens_labels)))
    sens = split_label(MT.summarise(ev_s, dl_s, by_account=False)).join(MT.pool_liquidity(dl_s), on="label",
                                                                       how="left")
    keeper = (sens.filter(pl.col("regime").str.starts_with("keeper_p"))
              .with_columns(pl.col("regime").str.extract(r"keeper_p([0-9.]+)").cast(pl.Float64).alias("p_miss"))
              .group_by("p_miss").agg(pl.len().alias("seeds"),
                                      pl.col("bad_debt_per_loan_year").mean().alias("bad_debt_per_loan_year_mean"),
                                      pl.col("bad_debt_per_loan_year").quantile(0.05).alias("p05"),
                                      pl.col("bad_debt_per_loan_year").quantile(0.95).alias("p95"),
                                      pl.col("bad_debt_events").mean().alias("bad_debt_events_mean"),
                                      pl.col("keeper_misses").mean().alias("keeper_misses_mean"),
                                      pl.col("liquidations").mean().alias("liquidations_mean"),
                                      pl.col("worst_usd").max().alias("worst_usd_max")).sort("p_miss"))
    h0 = head.filter(pl.col("label") == "C_prog_p0|max").select(
        pl.lit(0.0).alias("p_miss"), pl.lit(1, pl.UInt32).alias("seeds"),
        pl.col("bad_debt_per_loan_year").alias("bad_debt_per_loan_year_mean"),
        pl.col("bad_debt_per_loan_year").alias("p05"), pl.col("bad_debt_per_loan_year").alias("p95"),
        pl.col("bad_debt_events").cast(pl.Float64).alias("bad_debt_events_mean"),
        pl.col("keeper_misses").cast(pl.Float64).alias("keeper_misses_mean"),
        pl.col("liquidations").cast(pl.Float64).alias("liquidations_mean"), "worst_usd")
    keeper = pl.concat([h0.rename({"worst_usd": "worst_usd_max"}), keeper], how="vertical_relaxed").sort("p_miss")

    kappa_rows = []
    for m in (*KAPPA_MULTS, 1.0):
        wk = _world(f"kappa:{m}") if m != 1.0 else w
        for reg in ("A", "B", "C", "P"):
            lab = f"kappa{m}_{reg}|max" if m != 1.0 else {"A": "A|max", "B": "B|max", "C": "C_maint_p0|max",
                                                           "P": "C_prog_p0|max"}[reg]
            src = sens if m != 1.0 else head
            r = src.filter(pl.col("label") == lab).row(0, named=True)
            kappa_rows.append({"kappa_mult": m, "regime": {"C": "C_maint", "P": "C_prog"}.get(reg, reg),
                               "bad_debt_per_loan_year": r["bad_debt_per_loan_year"],
                               "bad_debt_events": r["bad_debt_events"], "liquidations": r["liquidations"],
                               "hedges": r["hedges"], "hedge_cost_per_loan_year": r["hedge_cost_per_loan_year"],
                               "utilisation": r["utilisation"],
                               "capacity_single": RN.capacity_average(wk, MK.SINGLE_NAMES),
                               "flat_weight_single": (flat_c if m == 1.0 else RN.flat_by_class(wk))["NVDAx"]})
    kappa = pl.DataFrame(kappa_rows).sort("kappa_mult", "regime")
    other = sens.filter(~pl.col("regime").str.starts_with("keeper_p") & ~pl.col("regime").str.starts_with("kappa"))
    ceiling_of = {s["label"]: float(s.get("cfg", {}).get("pool_ceiling", POOL_CEILING)) for s in specs
                  if s["regime"] == "P"}
    pools = pool_summary(pf_all.filter(pl.col("label").is_in(
        [*[f"{r}|{b}" for b in BEHAVIOURS for r in ("C_prog", "C_prog_p0", "C_prog_relief", "C_prog_relief_p0",
                                                       "C_prog_floor50")],
         *[x for x in ceiling_of if x.startswith("pool_") or x.startswith("liquidator") or x.startswith("shrink")]])),
        ceiling_of)
    pool_monthly = (pf_all.filter((pl.col("label") == "C_prog|max") & (pl.col("pool") == "singles"))
                    .group_by(pl.col("date").dt.truncate("1mo"))
                    .agg(pl.col("utilisation").max().alias("utilisation_max"),
                         pl.col("margin").max().alias("margin_max_usd"),
                         (pl.col("margin") / pl.col("trading")).max().alias("margin_over_trading_max"),
                         (pl.col("cash") / (pl.col("cash") + pl.col("debt"))).min().alias("cash_share_min"))
                    .sort("date"))
    weekend = weekend_question(w, {tag: (dl_all.filter(pl.col("label") == f"{tag}|max"),
                                         ev_all.filter(pl.col("label") == f"{tag}|max"))
                                   for tag in ("C_prog", "C_prog_relief")})

    # ---- calibration record, capacity, beyond-window gaps, intraday
    cal = pl.DataFrame(WT.summary_of_year_models(w.year_models))
    cap_rows = []
    for tok in MK.TOKENS:
        c = w.capacity[tok]
        cap_rows.append({"token": tok, "capacity_time_avg": RN.capacity_average(w, (tok,)),
                         "c_prog_hedge_relief": relief[tok],
                         "capacity_c_prog": RN.capacity_with_relief(w, (tok,), relief),
                         "c_prog_relief_hedge_relief": relief_old[tok],
                         "capacity_c_prog_relief": RN.capacity_with_relief(w, (tok,), relief_old),
                         "p05": float(np.quantile(c, 0.05)), "p50": float(np.quantile(c, 0.5)),
                         "p95": float(np.quantile(c, 0.95)), "min": float(c.min()), "max": float(c.max()),
                         "flat_class": flat_c[tok], "flat_asset": flat_a[tok], "flat_table_class": flat_table[tok],
                         "flat_relief_class": flat_r[tok]})
    capacity = pl.DataFrame(cap_rows)
    cap_monthly = pl.concat([pl.DataFrame({"token": tok, "date": w.grids[tok].frame["date"],
                                           "capacity": w.capacity[tok],
                                           "weekday_t0_init": w.W[tok][:, 0, 0, 0],
                                           "weekend_t0_init": w.W[tok][:, 1, 0, 0],
                                           "weekend_t0_maint": w.W[tok][:, 1, 0, 1],
                                           "event_t0_init": w.W[tok][:, 2, 0, 0]})
                             for tok in MK.TOKENS]).group_by("token", pl.col("date").dt.truncate("1mo")).agg(
        pl.all().mean()).sort("token", "date")
    beyond = beyond_window(w, inputs)
    if beyond.height:
        regs = ("A", "B", "C_maint", "C_prog", "C_prog_p0", "C_prog_relief")
        bd_on = (ev_m.filter((pl.col("kind") == "liquidation") & pl.col("label").is_in([f"{r}|max" for r in regs]))
                 .group_by("account", "date").agg(
            *[pl.col("bad_debt").filter(pl.col("label") == f"{r}|max").sum().alias(f"bad_debt_{r}") for r in regs]))
        beyond = beyond.join(bd_on.rename({"account": "token"}), on=["token", "date"], how="left").with_columns(
            pl.col("^bad_debt_.*$").fill_null(0.0))
    intr = ID.run_experiment(w)
    log.info("tables done (%.0f s)", time.monotonic() - t0)

    tables = {"headline.csv": head, "by_asset.csv": by_asset, "pairs.csv": pairs, "yearly.csv": yr,
              "bootstrap.csv": boot, "bootstrap_differences.csv": boot_diff, "worst_events.csv": worst,
              "worst_events_pairs.csv": worst_pairs, "episodes.csv": episodes, "flat_grid.csv": grid,
              "sensitivity_keeper.csv": keeper, "sensitivity_kappa.csv": kappa, "sensitivity_other.csv": other,
              "pool.csv": pools, "pool_monthly.csv": pool_monthly, "weekend_question.csv": weekend,
              "calibration_oos.csv": cal, "capacity.csv": capacity, "capacity_monthly.csv": cap_monthly,
              "beyond_window.csv": beyond, "intraday_nights.csv": intr["nights"],
              "intraday_summary.csv": intr["summary"]}
    paths = [write_csv(df, n) for n, df in tables.items()]
    meta = {"command": "cd risk && uv run python scripts/run_backtest.py", "seed": RN.SEED,
            "oos": [desc["oos_first"], desc["oos_last"]], "burn_in": [str(RN.BURN_IN_FIRST), "2015-12-31"],
            "recalibration": "every 1 January, expanding window, data strictly before that date",
            "flat_spread": RN.FLAT_SPREAD, "flat_class": flat_c, "flat_asset": flat_a,
            "flat_table_class": flat_table, "flat_relief_class": flat_r, "c_prog_hedge_relief": relief,
            "c_prog_relief_hedge_relief": relief_old, "carry_floor_experiment": CARRY_FLOOR,
            "prog_cfg": PROG, "prog_relief_cfg": PROG_RELIEF, "v0_usd": RN.V_REF,
            "rate": SimConfig(regime="A", behaviour="max").rate, "p_miss_headline": P_MISS_HEADLINE,
            "pool_mult": POOL_MULT, "pool_ceiling": POOL_CEILING,
            "pool_grid": [[m, c] for m, c in POOL_GRID],
            "n_seeds": N_SEEDS, "bad_weeks": [[str(a), str(b)] for a, b in BAD_WEEKS],
            "synthetic_gap": {f"{t}|{d}": v for (t, d), v in synth.items()},
            "basis_rules": w.basis_rules,
            "costs": {t: {"liq_bonus": c.liq_bonus, "fee": c.fee, "mm_short": c.mm_short,
                          "token_curve": c.token_curve, "perp_curves": c.perp_curves, "basis_knots": c.basis_knots}
                      for t, c in w.costs.items()},
            "inputs": inputs.input_files, "risk_params_sha256": params_sha_before,
            "capacity": desc, "runs": len(specs)}
    (OUT / "inputs.json").write_text(json.dumps(meta, indent=1, sort_keys=True, default=str) + "\n")
    paths.append(OUT / "inputs.json")
    rs = round_sig
    (OUT / "summary.md").write_text(summary_md(rs(head), rs(boot), rs(boot_diff), rs(worst), rs(episodes), rs(keeper),
                                               rs(kappa), rs(other), rs(pairs), rs(capacity), rs(beyond),
                                               rs(intr["summary"]), meta, rs(grid), rs(pools), rs(weekend)))
    paths.append(OUT / "summary.md")
    for stale in sorted(set(OUT.glob("*.csv")) - set(paths)):
        log.warning("stale output not written by this run: %s", stale.name)
    h = hashlib.sha256()
    for p in sorted(paths):
        h.update(p.name.encode() + b"\0" + p.read_bytes())
    if C.file_sha256(params) != params_sha_before:
        raise RuntimeError("risk-params.json changed during the backtest")
    log.info("outputs written (%.0f s)", time.monotonic() - t0)
    if not args.no_notebook:
        here = Path(__file__).resolve().parent
        subprocess.run([sys.executable, str(here / "make_notebook_03.py")], check=True)
        nb = RISK_ROOT / "notebooks" / "03_backtest.ipynb"
        subprocess.run([sys.executable, "-m", "jupyter", "nbconvert", "--execute", "--to", "notebook", "--inplace",
                        "--ExecutePreprocessor.timeout=1800", "--ExecutePreprocessor.kernel_name=python3",
                        "notebooks/03_backtest.ipynb"], check=True, cwd=RISK_ROOT)
        subprocess.run([sys.executable, str(here / "make_notebook_03.py"), "--check", str(nb)], check=True)
        log.info("notebook executed (%.0f s)", time.monotonic() - t0)
    print(f"risk-params.json sha256 {params_sha_before} (unchanged)")
    print(f"backtest_outputs_sha256 {h.hexdigest()}")
    return 0


def summary_md(head: pl.DataFrame, boot: pl.DataFrame, diff: pl.DataFrame, worst: pl.DataFrame,
               episodes: pl.DataFrame, keeper: pl.DataFrame, kappa: pl.DataFrame, other: pl.DataFrame,
               pairs: pl.DataFrame, capacity: pl.DataFrame, beyond: pl.DataFrame, intr: pl.DataFrame,
               meta: dict[str, Any], grid: pl.DataFrame, pools: pl.DataFrame, weekend: pl.DataFrame) -> str:
    def pct(df: pl.DataFrame, cols: list[str], nd: int = 3) -> pl.DataFrame:
        return df.with_columns([(pl.col(c) * 100).round(nd).alias(f"{c} %") for c in cols if c in df.columns]).drop(
            [c for c in cols if c in df.columns])

    hcols = ["regime", "behaviour", "bad_debt_events", "bad_debt_usd", "worst_usd", "bad_debt_per_loan_year",
             "utilisation", "liquidations", "pre_dark_sales", "seized_usd_per_year", "hedges", "hedge_shrinks",
             "hedged_closes",
             "hedges_full_not_enough", "hedges_margin_limited", "borrows_capped", "hedge_cost_per_loan_year",
             "hedge_cost_ex_settle_per_loan_year", "margin_over_loans_peak", "margin_over_loans_avg_time",
             "shorts_liquidated", "keeper_misses", "lender_net_return"]
    hv = head.filter(pl.col("regime").is_in(CORE)).select(hcols).with_columns(
        pl.col(["bad_debt_usd", "worst_usd", "seized_usd_per_year"]).round(0))
    hv = pct(hv, ["bad_debt_per_loan_year", "utilisation", "hedge_cost_per_loan_year",
                  "hedge_cost_ex_settle_per_loan_year", "margin_over_loans_peak", "margin_over_loans_avg_time",
                  "lender_net_return"])
    return "\n".join([
        "# Backtest (generated by scripts/run_backtest.py)", "",
        f"Out of sample {meta['oos'][0]} to {meta['oos'][1]}; burn-in {meta['burn_in'][0]} to {meta['burn_in'][1]};"
        f" {meta['recalibration']}. Seed {meta['seed']}. Book: the eight single-asset accounts (monthly cohorts of"
        f" ${meta['v0_usd']:,.0f}); pairs apart. A: flat initial weight, maintenance + {meta['flat_spread']:.0%},"
        f" matched to C_prog's borrowing capacity: {meta['flat_class']['NVDAx']:.4f} (single names),"
        f" {meta['flat_class']['SPYx']:.4f} (ETFs); A_relief matched to C_prog_relief's"
        f" ({meta['flat_relief_class']['NVDAx']:.4f}, {meta['flat_relief_class']['SPYx']:.4f}). C_maint = the first"
        f" spec's rule C; C_prog = the program's rules with no new credit from a keeper's hedge (rule of 3 Dec);"
        f" C_prog_relief = the superseded run that borrowed against it; C_prog_floor50 = an owner's 50% carry floor;"
        f" pool deposits {meta['pool_mult']} x the book's collateral, borrowing ceiling {meta['pool_ceiling']:.0%};"
        f" all with a {meta['p_miss_headline']:.0%} keeper miss (the _p0 rows: none).", "",
        "## Headline (single-asset book)", "", RP.md_table(hv), "",
        "## Bad debt per loan-year, year block bootstrap (95%)", "",
        RP.md_table(pct(boot, ["bad_debt_per_loan_year", "ci95_lo", "ci95_hi"], 4)), "",
        RP.md_table(pct(diff, ["difference", "ci95_lo", "ci95_hi"], 4)), "",
        "## The weekend question: a borrower at the weekday limit before each dark interval", "",
        RP.md_table(pct(weekend, ["share_hedged_at_limit", "hedged_frac_mean_when_hedged",
                                  "hedged_frac_median_when_hedged", "weekday_init_over_v_median",
                                  "next_maint_over_v_median", "next_init_over_v_median", "headroom_over_v_median",
                                  "cushion_to_bad_debt_median", "worst_gap"]
                        + [f"{t}_{c}" for t in ("C_prog", "C_prog_relief")
                           for c in ("share_hedged_before", "hedged_frac_before", "trading_debt_over_v_before",
                                     "share_hedged_after", "hedged_frac_after")], 2)), "",
        "## C_prog's pool", "", RP.md_table(pools) if pools.height else "none", "",
        "## Worst ten bad-debt events per regime (single-asset book)", "",
        RP.md_table(worst.select("label", "date", "account", "phase", "reason", "bad_debt_usd",
                                 "bad_debt_over_account_loan", "bad_debt_over_book_loans", "gap", "before")
                    .with_columns(pl.col("bad_debt_usd").round(0))) if worst.height else "none", "",
        "## Named episodes (max borrower)", "",
        "Fresh $50,000 accounts opened at the open of the previous trading day, max borrower, no keeper miss; the",
        "same state for every regime. Ratios are over the collateral after the previous close.", "",
        RP.md_table(episodes.select("episode", "label", "account",
                                    "trading_debt_over_collateral_after_prev_close", "hedge_margin_over_collateral",
                                    "prev_close_action", "sold_at_prev_close_usd", "hedge_frac", "gap",
                                    "open_outcome", "seized_at_open_usd", "bad_debt_usd",
                                    "collateral_after_open_close_usd")
                    .with_columns(pl.col(pl.Float64).round(3))), "",
        "## Keeper miss (C_prog, max borrower)", "",
        RP.md_table(pct(keeper, ["bad_debt_per_loan_year_mean", "p05", "p95"], 4)),
        "", "## Model-risk margin kappa (multiplier of the policy values; max borrower; A matched to the table)", "",
        RP.md_table(pct(kappa, ["bad_debt_per_loan_year", "hedge_cost_per_loan_year", "utilisation",
                                "capacity_single", "flat_weight_single"], 3)),
        "", "## Other sensitivities and stresses (max borrower)", "",
        RP.md_table(pct(other.select("regime", "bad_debt_events", "bad_debt_usd", "worst_usd",
                                     "bad_debt_per_loan_year", "liquidations", "pre_dark_sales", "hedges",
                                     "hedges_margin_limited", "hedges_refused", "borrows_capped",
                                     "hedge_cost_per_loan_year", "utilisation", "shorts_liquidated",
                                     "keeper_misses"),
                        ["bad_debt_per_loan_year", "hedge_cost_per_loan_year", "utilisation"], 4)
                    .with_columns(pl.col(["bad_debt_usd", "worst_usd"]).round(0))), "",
        "## Two-asset accounts", "",
        RP.md_table(pct(pairs.filter(pl.col("regime").is_in(CORE)).select(
            "regime", "behaviour", "bad_debt_events", "bad_debt_usd", "bad_debt_per_loan_year", "liquidations",
            "hedges", "hedge_cost_per_loan_year", "margin_over_loans_peak"),
            ["bad_debt_per_loan_year", "hedge_cost_per_loan_year", "margin_over_loans_peak"], 4)), "",
        "## Flat grid (A, single-asset book)", "",
        RP.md_table(pct(grid.select("flat_weight", "behaviour", "bad_debt_events", "bad_debt_per_loan_year",
                                    "liquidations", "utilisation"), ["bad_debt_per_loan_year", "utilisation"], 4)), "",
        "## Capacity (initial credit per dollar at $50k, hour-weighted; C_prog adds its hedge relief)", "",
        RP.md_table(capacity), "",
        "## Gaps beyond the calibration window in force", "",
        RP.md_table(beyond) if beyond.height else "none", "",
        "## Intraday experiment (Phoenix minute marks, weekday nights, in sample)", "", RP.md_table(intr), "",
    ])


if __name__ == "__main__":
    raise SystemExit(main())
