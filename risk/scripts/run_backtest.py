"""R05, the one command: out-of-sample backtest of the three regimes, tables and summary, notebook 03.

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
from vigil_risk.backtest import runner as RN
from vigil_risk.backtest import weights as WT
from vigil_risk.backtest.engine import SimConfig
from vigil_risk.fetch_yahoo import RISK_ROOT

log = logging.getLogger("run_backtest")
OUT = RISK_ROOT / "out" / "backtest"
BEHAVIOURS = ("max", "frac80", "frac50")
P_MISS_HEADLINE = 0.01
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


def _run(spec: dict[str, Any]) -> tuple[str, pl.DataFrame, pl.DataFrame]:
    w = _world(spec["world"])
    flat = None
    if spec["regime"] == "A":
        f = spec["flat"]
        flat = RN.flat_by_class(w) if f == "class" else RN.flat_by_asset(w) if f == "asset" else \
            {t: float(f) for t in MK.TOKENS}
    cfg = SimConfig(regime=spec["regime"], behaviour=spec["behaviour"], **spec.get("cfg", {}))
    accs = RN.run_book(w, cfg, flat=flat, spread=spec.get("spread", RN.FLAT_SPREAD),
                       accounts=spec.get("accounts"), gap_override=spec.get("gap_override"), seed=spec.get("seed"))
    return spec["label"], MT.events_frame(accs, spec["label"]), MT.daily_frame(accs, spec["label"])


def run_all(specs: list[dict[str, Any]], workers: int) -> dict[str, tuple[pl.DataFrame, pl.DataFrame]]:
    labels = [s["label"] for s in specs]
    if len(set(labels)) != len(labels):
        raise ValueError("duplicate run labels")
    out: dict[str, tuple[pl.DataFrame, pl.DataFrame]] = {}
    if workers <= 1:
        for s in specs:
            lab, e, d = _run(s)
            out[lab] = (e, d)
    else:
        with ProcessPoolExecutor(max_workers=workers) as ex:
            for lab, e, d in ex.map(_run, specs, chunksize=1):
                out[lab] = (e, d)
    return {lab: out[lab] for lab in labels}


# ------------------------------------------------------------------------------------------- specs

def specs_main() -> list[dict[str, Any]]:
    s: list[dict[str, Any]] = []
    for beh in BEHAVIOURS:
        s.append({"label": f"A_class|{beh}", "world": "base", "regime": "A", "behaviour": beh, "flat": "class"})
        s.append({"label": f"A_asset|{beh}", "world": "base", "regime": "A", "behaviour": beh, "flat": "asset"})
        s.append({"label": f"B|{beh}", "world": "base", "regime": "B", "behaviour": beh})
        s.append({"label": f"C|{beh}", "world": "base", "regime": "C", "behaviour": beh,
                  "cfg": {"p_miss": P_MISS_HEADLINE}})
        s.append({"label": f"C_p0|{beh}", "world": "base", "regime": "C", "behaviour": beh})
        for wf in RN.FLAT_GRID:
            s.append({"label": f"A_w{wf:.2f}|{beh}", "world": "base", "regime": "A", "behaviour": beh,
                      "flat": f"{wf}"})
    return s


def specs_sensitivity(synth: dict[tuple[str, date], float]) -> list[dict[str, Any]]:
    s: list[dict[str, Any]] = []
    for p in P_MISS_GRID:
        for k in range(N_SEEDS):
            s.append({"label": f"keeper_p{p}_s{k}|max", "world": "base", "regime": "C", "behaviour": "max",
                      "cfg": {"p_miss": p}, "seed": RN.SEED + 1000 + k})
    s.append({"label": "keeper_p1.0|max", "world": "base", "regime": "C", "behaviour": "max", "cfg": {"p_miss": 1.0}})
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
    flat_c, flat_a = RN.flat_by_class(w), RN.flat_by_asset(w)

    # synthetic gap: 1.5 x the largest down gap of the name's full history, on the weekend of 2020-03-13 to 16
    synth = {}
    for tok, und in MK.TOKENS.items():
        worst = float(inputs.gz.filter(pl.col("ticker") == und)["gap"].min())
        synth[(tok, SYNTH_DAY)] = max(SYNTH_MULT * worst, -0.95)

    specs = specs_main() + specs_sensitivity(synth)
    res = run_all(specs, args.workers)
    log.info("%d runs done (%.0f s)", len(specs), time.monotonic() - t0)
    ev_all = pl.concat([e for e, _ in res.values()], how="vertical_relaxed", rechunk=True)
    dl_all = pl.concat([d for _, d in res.values()], how="vertical_relaxed", rechunk=True)
    for e, d in res.values():   # every run recorded and every account reconciled (Account.check raised otherwise)
        if d.height == 0:
            raise RuntimeError("a run produced no daily record")

    main_labels = [s["label"] for s in specs_main()]
    ev_m = ev_all.filter(pl.col("label").is_in(main_labels))
    dl_m = dl_all.filter(pl.col("label").is_in(main_labels))

    # ---- headline and per-asset
    head = split_label(MT.summarise(singles(ev_m), singles(dl_m), by_account=False))
    pool = MT.pool_liquidity(singles(dl_m))
    head = head.join(pool, on="label", how="left")
    by_asset = split_label(MT.summarise(ev_m, dl_m, by_account=True))
    pairs = split_label(MT.summarise(pairs_only(ev_m), pairs_only(dl_m), by_account=False)).join(
        MT.pool_liquidity(pairs_only(dl_m)), on="label", how="left")
    yr = MT.yearly(singles(ev_m), singles(dl_m))
    core = [f"{r}|{b}" for b in BEHAVIOURS for r in ("A_class", "A_asset", "B", "C", "C_p0")]
    boot_pairs = [(f"C|{b}", f"A_class|{b}") for b in BEHAVIOURS] + [(f"C|{b}", f"B|{b}") for b in BEHAVIOURS] + \
        [(f"B|{b}", f"A_class|{b}") for b in BEHAVIOURS] + [(f"C|{b}", f"A_asset|{b}") for b in BEHAVIOURS] + \
        [(f"C_p0|{b}", f"B|{b}") for b in BEHAVIOURS]
    boot, boot_diff = MT.bootstrap(yr, core, boot_pairs)
    worst = MT.worst_events(singles(ev_m.filter(pl.col("label").is_in(core))), singles(dl_m), gaps)
    worst_pairs = MT.worst_events(pairs_only(ev_m.filter(pl.col("label").is_in(core))), pairs_only(dl_m), gaps, n=5)
    epi = []
    for name, day, toks in EPISODES:
        for tok in toks:
            accs = {"A_class": RN.run_episode(w, SimConfig(regime="A", behaviour="max"), tok, day, flat=flat_c),
                    "B": RN.run_episode(w, SimConfig(regime="B", behaviour="max"), tok, day),
                    "C": RN.run_episode(w, SimConfig(regime="C", behaviour="max"), tok, day),
                    "C_keeper_missed": RN.run_episode(w, SimConfig(regime="C", behaviour="max", p_miss=1.0), tok,
                                                      day)}
            epi.append(MT.episode(accs, day).with_columns(pl.lit(name).alias("episode"), pl.lit(day).alias("day")))
    carry_day = date(2026, 11, 23)                 # the short against NVDA's +33% open: counterfactual carry
    epi.append(MT.episode({"C_carry_full_hedge (counterfactual)": RN.forced_hedge_episode(w, "NVDAx", carry_day)},
                          carry_day).with_columns(
        pl.lit("NVDA +33% open of 2026-11-23: counterfactual full short placed at Friday's close").alias("episode"),
        pl.lit(carry_day).alias("day")))
    for tok in MK.TOKENS:      # a gap larger than anything in the calibration window, injected on 2020-03-16
        accs = {"A_class": RN.run_episode(w, SimConfig(regime="A", behaviour="max"), tok, SYNTH_DAY, flat=flat_c,
                                          gap_override=synth),
                "B": RN.run_episode(w, SimConfig(regime="B", behaviour="max"), tok, SYNTH_DAY, gap_override=synth),
                "C": RN.run_episode(w, SimConfig(regime="C", behaviour="max"), tok, SYNTH_DAY, gap_override=synth),
                "C_keeper_missed": RN.run_episode(w, SimConfig(regime="C", behaviour="max", p_miss=1.0), tok,
                                                  SYNTH_DAY, gap_override=synth)}
        epi.append(MT.episode(accs, SYNTH_DAY).with_columns(
            pl.lit(f"synthetic: {SYNTH_MULT} x the name's worst gap, weekend of 2020-03-13 to 16").alias("episode"),
            pl.lit(SYNTH_DAY).alias("day")))
    episodes = pl.concat(epi, how="vertical_relaxed")
    grid = head.filter(pl.col("regime").str.starts_with("A_w")).with_columns(
        pl.col("regime").str.slice(3).cast(pl.Float64).alias("flat_weight"))

    # ---- sensitivities
    sens_labels = [s["label"] for s in specs_sensitivity(synth)]
    sens = split_label(MT.summarise(singles(ev_all.filter(pl.col("label").is_in(sens_labels))),
                                    singles(dl_all.filter(pl.col("label").is_in(sens_labels))), by_account=False))
    sens = sens.join(MT.pool_liquidity(singles(dl_all.filter(pl.col("label").is_in(sens_labels)))), on="label",
                     how="left")
    keeper = (sens.filter(pl.col("regime").str.starts_with("keeper_p"))
              .with_columns(pl.col("regime").str.extract(r"keeper_p([0-9.]+)").cast(pl.Float64).alias("p_miss"))
              .group_by("p_miss").agg(pl.len().alias("seeds"),
                                      pl.col("bad_debt_per_loan_year").mean().alias("bad_debt_per_loan_year_mean"),
                                      pl.col("bad_debt_per_loan_year").quantile(0.05).alias("p05"),
                                      pl.col("bad_debt_per_loan_year").quantile(0.95).alias("p95"),
                                      pl.col("bad_debt_events").mean().alias("bad_debt_events_mean"),
                                      pl.col("keeper_misses").mean().alias("keeper_misses_mean"),
                                      pl.col("worst_usd").max().alias("worst_usd_max")).sort("p_miss"))
    h0 = head.filter(pl.col("label") == "C_p0|max").select(
        pl.lit(0.0).alias("p_miss"), pl.lit(1, pl.UInt32).alias("seeds"),
        pl.col("bad_debt_per_loan_year").alias("bad_debt_per_loan_year_mean"),
        pl.col("bad_debt_per_loan_year").alias("p05"), pl.col("bad_debt_per_loan_year").alias("p95"),
        pl.col("bad_debt_events").cast(pl.Float64).alias("bad_debt_events_mean"),
        pl.col("keeper_misses").cast(pl.Float64).alias("keeper_misses_mean"), "worst_usd")
    keeper = pl.concat([h0.rename({"worst_usd": "worst_usd_max"}), keeper], how="vertical_relaxed").sort("p_miss")

    kappa_rows = []
    for m in (*KAPPA_MULTS, 1.0):
        wk = _world(f"kappa:{m}") if m != 1.0 else w
        for reg in ("A", "B", "C"):
            lab = f"kappa{m}_{reg}|max" if m != 1.0 else {"A": "A_class|max", "B": "B|max", "C": "C_p0|max"}[reg]
            src = sens if m != 1.0 else head
            r = src.filter(pl.col("label") == lab).row(0, named=True)
            kappa_rows.append({"kappa_mult": m, "regime": reg, "bad_debt_per_loan_year": r["bad_debt_per_loan_year"],
                               "bad_debt_events": r["bad_debt_events"], "liquidations": r["liquidations"],
                               "hedges": r["hedges"], "utilisation": r["utilisation"],
                               "capacity_single": RN.capacity_average(wk, MK.SINGLE_NAMES),
                               "flat_weight_single": RN.flat_by_class(wk)["NVDAx"]})
    kappa = pl.DataFrame(kappa_rows).sort("kappa_mult", "regime")
    other = sens.filter(~pl.col("regime").str.starts_with("keeper_p") & ~pl.col("regime").str.starts_with("kappa"))

    # ---- calibration record, capacity, beyond-window gaps, intraday
    cal = pl.DataFrame(WT.summary_of_year_models(w.year_models))
    cap_rows = []
    for tok in MK.TOKENS:
        c = w.capacity[tok]
        cap_rows.append({"token": tok, "capacity_time_avg": RN.capacity_average(w, (tok,)),
                         "p05": float(np.quantile(c, 0.05)), "p50": float(np.quantile(c, 0.5)),
                         "p95": float(np.quantile(c, 0.95)), "min": float(c.min()), "max": float(c.max()),
                         "flat_class": flat_c[tok], "flat_asset": flat_a[tok]})
    capacity = pl.DataFrame(cap_rows)
    cap_monthly = pl.concat([pl.DataFrame({"token": tok, "date": w.grids[tok].frame["date"],
                                           "capacity": w.capacity[tok],
                                           "weekday_t0_init": w.W[tok][:, 0, 0, 0],
                                           "weekend_t0_init": w.W[tok][:, 1, 0, 0],
                                           "event_t0_init": w.W[tok][:, 2, 0, 0]})
                             for tok in MK.TOKENS]).group_by("token", pl.col("date").dt.truncate("1mo")).agg(
        pl.all().mean()).sort("token", "date")
    beyond = beyond_window(w, inputs)
    if beyond.height:
        bd_on = (ev_m.filter((pl.col("kind") == "liquidation") & pl.col("label").is_in([f"{r}|max" for r in
                                                                                         ("A_class", "B", "C", "C_p0")]))
                 .group_by("account", "date").agg(
            *[pl.col("bad_debt").filter(pl.col("label") == f"{r}|max").sum().alias(f"bad_debt_{r}")
              for r in ("A_class", "B", "C", "C_p0")]))
        beyond = beyond.join(bd_on.rename({"account": "token"}), on=["token", "date"], how="left").with_columns(
            pl.col("^bad_debt_.*$").fill_null(0.0))
    intr = ID.run_experiment(w)
    log.info("tables done (%.0f s)", time.monotonic() - t0)

    tables = {"headline.csv": head, "by_asset.csv": by_asset, "pairs.csv": pairs, "yearly.csv": yr,
              "bootstrap.csv": boot, "bootstrap_differences.csv": boot_diff, "worst_events.csv": worst,
              "worst_events_pairs.csv": worst_pairs, "episodes.csv": episodes, "flat_grid.csv": grid,
              "sensitivity_keeper.csv": keeper, "sensitivity_kappa.csv": kappa, "sensitivity_other.csv": other,
              "calibration_oos.csv": cal, "capacity.csv": capacity, "capacity_monthly.csv": cap_monthly,
              "beyond_window.csv": beyond, "intraday_nights.csv": intr["nights"],
              "intraday_summary.csv": intr["summary"]}
    paths = [write_csv(df, n) for n, df in tables.items()]
    meta = {"command": "cd risk && uv run python scripts/run_backtest.py", "seed": RN.SEED,
            "oos": [desc["oos_first"], desc["oos_last"]], "burn_in": [str(RN.BURN_IN_FIRST), "2015-12-31"],
            "recalibration": "every 1 January, expanding window, data strictly before that date",
            "flat_spread": RN.FLAT_SPREAD, "flat_class": flat_c, "flat_asset": flat_a, "v0_usd": RN.V_REF,
            "rate": SimConfig(regime="A", behaviour="max").rate, "p_miss_headline": P_MISS_HEADLINE,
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
                                               rs(intr["summary"]), meta, rs(grid)))
    paths.append(OUT / "summary.md")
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
               meta: dict[str, Any], grid: pl.DataFrame) -> str:
    def pct(df: pl.DataFrame, cols: list[str], nd: int = 3) -> pl.DataFrame:
        return df.with_columns([(pl.col(c) * 100).round(nd).alias(f"{c} %") for c in cols if c in df.columns]).drop(
            [c for c in cols if c in df.columns])

    core = ["A_class", "A_asset", "B", "C", "C_p0"]
    hcols = ["regime", "behaviour", "bad_debt_events", "bad_debt_usd", "worst_usd", "bad_debt_per_loan_year",
             "utilisation", "liquidations", "pre_dark_sales", "seized_usd_per_year", "hedges",
             "hedge_cost_per_loan_year", "margin_over_loans_peak", "margin_over_loans_avg_time",
             "shorts_liquidated", "keeper_misses", "lender_net_return"]
    hv = head.filter(pl.col("regime").is_in(core)).select(hcols).with_columns(
        pl.col(["bad_debt_usd", "worst_usd", "seized_usd_per_year"]).round(0))
    hv = pct(hv, ["bad_debt_per_loan_year", "utilisation", "hedge_cost_per_loan_year", "margin_over_loans_peak",
                  "margin_over_loans_avg_time", "lender_net_return"])
    return "\n".join([
        "# Backtest R05 (generated by scripts/run_backtest.py)", "",
        f"Out of sample {meta['oos'][0]} to {meta['oos'][1]}; burn-in {meta['burn_in'][0]} to {meta['burn_in'][1]};"
        f" {meta['recalibration']}. Seed {meta['seed']}. Book: the eight single-asset accounts (monthly cohorts of"
        f" ${meta['v0_usd']:,.0f}); pairs apart. A: flat initial weight, maintenance + {meta['flat_spread']:.0%}."
        f" A_class = equal capacity per class {meta['flat_class']['NVDAx']:.4f} (single names),"
        f" {meta['flat_class']['SPYx']:.4f} (ETFs); A_asset = equal capacity per asset. C = the product with a"
        f" {meta['p_miss_headline']:.0%} keeper miss; C_p0 = no miss.", "",
        "## Headline (single-asset book)", "", RP.md_table(hv), "",
        "## Bad debt per loan-year, year block bootstrap (95%)", "",
        RP.md_table(pct(boot, ["bad_debt_per_loan_year", "ci95_lo", "ci95_hi"], 4)), "",
        RP.md_table(pct(diff, ["difference", "ci95_lo", "ci95_hi"], 4)), "",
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
        "## Keeper miss (C, max borrower)", "", RP.md_table(pct(keeper, ["bad_debt_per_loan_year_mean", "p05", "p95"], 4)),
        "", "## Model-risk margin kappa (multiplier of the policy values; max borrower)", "",
        RP.md_table(pct(kappa, ["bad_debt_per_loan_year", "utilisation", "capacity_single", "flat_weight_single"], 3)),
        "", "## Other sensitivities and stresses (max borrower)", "",
        RP.md_table(pct(other.select("regime", "bad_debt_events", "bad_debt_usd", "worst_usd",
                                     "bad_debt_per_loan_year", "liquidations", "hedges", "hedge_cost_per_loan_year",
                                     "shorts_liquidated", "keeper_misses"),
                        ["bad_debt_per_loan_year", "hedge_cost_per_loan_year"], 4)
                    .with_columns(pl.col(["bad_debt_usd", "worst_usd"]).round(0))), "",
        "## Two-asset accounts", "",
        RP.md_table(pct(pairs.filter(pl.col("regime").is_in(core)).select(
            "regime", "behaviour", "bad_debt_events", "bad_debt_usd", "bad_debt_per_loan_year", "liquidations",
            "hedges", "hedge_cost_per_loan_year", "margin_over_loans_peak"),
            ["bad_debt_per_loan_year", "hedge_cost_per_loan_year", "margin_over_loans_peak"], 4)), "",
        "## Flat grid (A, single-asset book)", "",
        RP.md_table(pct(grid.select("flat_weight", "behaviour", "bad_debt_events", "bad_debt_per_loan_year",
                                    "liquidations", "utilisation"), ["bad_debt_per_loan_year", "utilisation"], 4)), "",
        "## Capacity (initial credit per dollar at $50k, hour-weighted)", "", RP.md_table(capacity), "",
        "## Gaps beyond the calibration window in force", "",
        RP.md_table(beyond) if beyond.height else "none", "",
        "## Intraday experiment (Phoenix minute marks, weekday nights, in sample)", "", RP.md_table(intr), "",
    ])


if __name__ == "__main__":
    raise SystemExit(main())
