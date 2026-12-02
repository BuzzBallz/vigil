"""One command: cached data -> night moves, up-gap tails, exit costs, calibration, risk-params.json, notebook 02.

    cd risk && uv run python scripts/regenerate.py               # everything, notebook executed
    cd risk && uv run python scripts/regenerate.py --no-notebook # tables and risk-params.json only

Inputs (nothing is fetched):
  risk/out/gaps.parquet, intraday_5m.parquet, intraday_1h.parquet, dark_1h.parquet   R01 tables (notebook 01 / vigil_risk.dataset)
  risk/data/raw/phoenix/1m/*.json.gz                            Phoenix candles (scripts/fetch_phoenix.py)
  risk/inputs/*.csv                                             curated measurements (scripts/build_inputs.py)
Outputs:
  risk/out/risk-params.json        the parameters, their hash, and unhashed diagnostics
  risk/out/phoenix_night_stats.md  night moves by session (Phoenix candles), coverage, same-dates comparison
  risk/out/up_gap_stats.md         up-gap tails, same layout as gap_stats.md
  risk/out/exit_costs.md           the exit-cost table and the resolved cost curve per collateral
  risk/out/calibration_summary.md  weights per token, session and level
  risk/out/*.parquet               intermediate tables (git-ignored)
  risk/notebooks/02_calibration.ipynb and risk/figures/1*.png (unless --no-notebook; the sensitivity runs live
  in the notebook only)
The last line printed is the hash.
"""
from __future__ import annotations

import argparse
import logging
import subprocess
import sys
import time
from datetime import UTC, datetime
from pathlib import Path

import polars as pl

from vigil_risk import calibrate as C
from vigil_risk import exit_costs as EC
from vigil_risk import moves as M
from vigil_risk import report as RP
from vigil_risk import upgaps as UG
from vigil_risk.fetch_yahoo import RISK_ROOT
from vigil_risk.phoenix_candles import RAW_DIR, cached_symbols
from vigil_risk.stats import add_group_columns, group_expr

log = logging.getLogger("regenerate")
OUT = RISK_ROOT / "out"
HEADLINE = ("NVDAx", "TSLAx", "SPYx", "QQQx", "SPCX-BP", "ANT-BP")

REQUIRED: dict[str, dict[str, pl.DataType]] = {
    "gaps": {"ticker": pl.Utf8, "date": pl.Date, "interval_type": pl.Utf8, "gap": pl.Float64,
             "ret_cc": pl.Float64, "earnings": pl.Boolean},
    "intraday_5m": {"ticker": pl.Utf8, "date": pl.Date, "phase": pl.Utf8, "horizon_min": pl.Int32,
                    "start_minute": pl.Int32, "ret": pl.Float64},
    "intraday_1h": {"ticker": pl.Utf8, "date": pl.Date, "phase": pl.Utf8, "horizon_min": pl.Int32,
                    "start_minute": pl.Int32, "ret": pl.Float64},
    "dark_1h": {"ticker": pl.Utf8, "date": pl.Date, "interval_type": pl.Utf8, "ret": pl.Float64},
}


def load_r01(name: str) -> pl.DataFrame:
    path = OUT / f"{name}.parquet"
    if not path.exists():
        raise FileNotFoundError(f"{path}: build R01 first (notebook 01 or vigil_risk.dataset.build_all)")
    df = pl.read_parquet(path)
    for col, dt in REQUIRED[name].items():
        if col not in df.columns or df.schema[col] != dt:
            raise C.CalibrationError(f"{path}: column {col} missing or not {dt}")
    if df.height == 0 or not df.filter(pl.col("ret" if "ret" in df.columns else "gap").is_nan()).is_empty():
        raise C.CalibrationError(f"{path}: empty or NaN returns")
    return df


def night_report(pm: pl.DataFrame, cov: pl.DataFrame, ym: pl.DataFrame) -> str:
    pmg = M.with_group(pm).with_columns(M.phase_label())
    pooled = M.summary_table(pmg, ["group", "phase", "horizon_min"])
    per = M.summary_table(pmg.filter(pl.col("horizon_min") == M.HORIZONS_MIN[1]), ["ticker", "phase"])
    md = M.matched_night_dates(pm)
    same = M.with_group(M.same_dates_frame(pm, md)).with_columns(M.phase_label())
    same_y = M.with_group(M.same_dates_frame(ym.filter(pl.col("sub").is_not_null()).with_columns(
        pl.lit(None, pl.Date).alias("night_of")), md)).with_columns(M.phase_label())
    t_same = M.summary_table(same, ["group", "phase", "horizon_min"])
    t_same_y = M.summary_table(same_y, ["group", "phase", "horizon_min"])
    pooled.write_parquet(OUT / "phoenix_night_stats_pooled.parquet")
    per.write_parquet(OUT / "phoenix_night_stats_per_ticker.parquet")
    t_same.write_parquet(OUT / "phoenix_same_dates.parquet")
    t_same_y.write_parquet(OUT / "yahoo_same_dates.parquet")
    cols = ["raw_n", "raw_down_q99", "raw_down_q999", "raw_down_worst", "raw_up_q99", "raw_up_q999", "raw_up_worst",
            "z_n", "z_down_q99", "z_down_q999", "z_up_q99", "z_up_q999", "z_down_gpd_xi"]
    bpsc = [c for c in cols if c.startswith("raw_") and c != "raw_n"]

    def view(t: pl.DataFrame, keys: list[str]) -> str:
        return RP.md_table(RP.to_bps(t.select(*keys, *[c for c in cols if c in t.columns]), bpsc)
                           .with_columns(pl.col([c for c in t.columns if c.startswith("z_") and c != "z_n"
                                                 and c in cols]).round(2)))

    n_total = cov["n_nights"].sum()
    parts = [
        "# phoenix_night_stats (generated by scripts/regenerate.py)", "",
        "Phoenix's own 1-minute mark candles for every equity perp, labelled with the program's exit clock.",
        "Raw moves in bps; z = move / trailing 60-day daily sd of the underlying. Down quantiles are the lower",
        "tail as returns (negative), up quantiles the upper tail (positive); 'worst' is the most extreme move.",
        "Blocks never straddle a session boundary; a gap of more than 5 minutes in the candles breaks a block.",
        "",
        f"**Short sample.** {cov.height} markets, {n_total:,} market-nights in all; per market from "
        f"{cov['n_nights'].min()} to {cov['n_nights'].max()} nights, "
        f"{cov['first_night'].min()} to {cov['last_night'].max()}. Every number below that uses Phoenix's",
        "night data rests on this one regime (June to December 2026).", "",
        "## Coverage per market", "",
        RP.md_table(cov.select("ticker", "n_nights", "first_night", "last_night", "n_minutes",
                               "first_minute_utc", "last_minute_utc")), "",
        "## Pooled by group, phase and horizon (all dates)", "",
        view(pooled, ["group", "phase", "horizon_min"]), "",
        f"## Same dates: post-market of D, night of D, pre-market of D+1 ({md.height:,} market-nights)", "",
        "Phoenix candles:", "", view(t_same, ["group", "phase", "horizon_min"]), "",
        "The stock's own 5-minute prints (Yahoo, 59 days) on the same matched dates, where they exist:", "",
        view(t_same_y, ["group", "phase", "horizon_min"]), "",
        f"## Per market, {M.HORIZONS_MIN[1]}-minute moves", "",
        view(per, ["ticker", "phase"]), "",
    ]
    return "\n".join(parts)


def up_report(tabs: dict[str, pl.DataFrame]) -> str:
    per = tabs["per_ticker"].filter(pl.col("bucket").is_in(["overnight_ex_earn", "weekend_ex_earn",
                                                             "holiday_ex_earn", "closed_long_ex_earn", "earnings"]))
    b = ["up_median_abs", "up_q99", "up_q999", "up_worst", "up_es99", "up_gpd_q999"]
    pcols = ["up_n", "up_median_abs", "up_q99", "up_q999", "up_es99", "up_worst", "up_worst_date",
             "up_worst_ticker", "up_gpd_xi", "up_gpd_q999", "up_gpd_q999_severe", "up_gpd_q999_mild"]
    return "\n".join([
        "# up_gap_stats (generated by scripts/regenerate.py)", "",
        "Upper tail of the close-to-open total-return gaps, tabulated exactly like the down gaps of gap_stats.md",
        "(same buckets, same estimators, applied to -gap). Values in bps unless z; up quantiles are positive.", "",
        "## Per underlying x interval type (raw)", "",
        RP.md_table(RP.to_bps(per.select("ticker", "bucket", "up_n", *[c for c in b if c in per.columns],
                                         "up_worst_date"), b)), "",
        "## Pooled by group (raw)", "",
        RP.md_table(RP.to_bps(tabs["pooled_raw"].select("group", "bucket", *pcols),
                              b + ["up_gpd_q999_severe", "up_gpd_q999_mild"])), "",
        "## Pooled by group (z units)", "",
        RP.md_table(tabs["pooled_z"].select("group", "bucket", *pcols)), "",
    ])


def exit_report(exits: pl.DataFrame, results: dict[str, C.AssetResult], model: C.Model) -> str:
    measured = exits.filter(pl.col("n_runs") > 0)
    tok = measured.filter(pl.col("instrument") == "token").pivot(on="size_usd", index=["asset", "session"],
                                                                  values="cost_bps").sort("asset", "session")
    tok_rfq = measured.filter(pl.col("instrument") == "token").pivot(
        on="size_usd", index=["asset", "session"], values="cost_rfq_bps").sort("asset", "session")
    perps = sorted({r.coll.perp for r in results.values()})
    prp = exits.filter((pl.col("instrument") == "perp") & pl.col("asset").is_in(perps))
    prp_v = prp.pivot(on="size_usd", index=["asset", "session"], values="cost_bps").sort("asset", "session")
    fills = prp.filter(pl.col("size_usd") == 1_000_000).select("asset", "session", "fill_min").sort("asset", "session")
    lam_rows = []
    for tkn, r in sorted(results.items()):
        if not r.listed:
            continue
        for s in ("OPEN", "EXTENDED", "NIGHT"):
            lam_rows.append({"token": tkn, "exit": f"perp {s}", "tier0": r.lam_perp[s][0] * 1e4,
                             "tier1": r.lam_perp[s][1] * 1e4, "tier2 [A]": r.lam_perp[s][2] * 1e4,
                             "rule": r.lam_perp_rules[s]})
        lam_rows.append({"token": tkn, "exit": "token OPEN", "tier0": r.lam_token[0] * 1e4,
                         "tier1": r.lam_token[1] * 1e4, "tier2 [A]": r.lam_token[2] * 1e4, "rule": r.lam_token_rule})
    listing = pl.DataFrame([{"token": t, "listed": r.listed, "token_100k_open_bps": r.token_100k_open_bps,
                             "liq_bonus_bps": r.liq_bonus_bps if r.listed else None, "reason": r.listing_reason}
                            for t, r in sorted(results.items())])
    rnd = lambda df: df.with_columns(pl.col(pl.Float64).round(1))  # noqa: E731
    return "\n".join([
        "# exit_costs (generated by scripts/regenerate.py from risk/inputs/exit_costs.csv)", "",
        "Cost of a sale in bps, worst run per cell. Perp: versus the mark, before Phoenix's taker fee",
        f"({model.fee_bps('NVDA'):g} bps, added by the calibration). Token: Jupiter quote versus multiplier x mark.",
        "An empty cell was never measured; the calibration then applies the fallback rules of `ExitBook`.", "",
        "## Listing rule (spec 6.1 criterion 3) and liquidation bonus", "", RP.md_table(rnd(listing)), "",
        "## Token, AMM only (Jupiter Metis)", "", RP.md_table(rnd(tok)), "",
        "## Token, AMM + RFQ (Jupiter Ultra), recorded, not used", "", RP.md_table(rnd(tok_rfq)), "",
        "## Perp, linked markets", "", RP.md_table(rnd(prp_v)), "",
        "Filled fraction of the $1M perp sale where measured in wave 1 (not used: above $100k the calibration",
        "uses 10 x the $100k cost, [A] linear in size):", "",
        RP.md_table(rnd(fills.filter(pl.col("fill_min").is_not_null()))), "",
        "## Bracket lambdas used, bps (perp: fee included)", "", RP.md_table(rnd(pl.DataFrame(lam_rows))), "",
    ])


def table_rows(token: str, table: dict[str, object], layer: str) -> list[dict[str, object]]:
    out = []
    for r in table["rows"]:  # type: ignore[index]
        t, h = r["tiers"], r["hedged"]
        out.append({"token": token, "layer": layer, "row": r["row"],
                    "t0_init": t[0]["initial"], "t0_maint": t[0]["maintenance"],
                    "t1_init": t[1]["initial"], "t1_maint": t[1]["maintenance"],
                    "t2_init": t[2]["initial"], "t2_maint": t[2]["maintenance"],
                    "hedged_init": h["initial"], "hedged_maint": h["maintenance"]})
    return out


def summary_report(hashed: dict[str, object], results: dict[str, C.AssetResult]) -> str:
    final, layers = [], []
    unlisted = []
    for a in hashed["assets"]:  # type: ignore[union-attr]
        if a["listed"] != "true":
            unlisted.append(f"- {a['token']}: not listed, {a['listing_reason']}")
            continue
        final += table_rows(a["token"], a["weight_table"], "final")
        r = results[a["token"]]
        for layer in C.LAYERS:
            layers += table_rows(a["token"], r.tables[layer], layer)
    return "\n".join(["# calibration_summary (generated by scripts/regenerate.py)", "",
                      "Weights in bps. Tiers: t0 below $10,000, t1 $10,000 to $100,000, t2 above (brackets).", "",
                      *unlisted, "", "## Final table (hashed)", "", RP.md_table(pl.DataFrame(final)), "",
                      "## Layers: model only, with the missed-session floor, final (floor and kappa)", "",
                      RP.md_table(pl.DataFrame(layers)), ""])


def bootstrap_headline(model: C.Model, results: dict[str, C.AssetResult]) -> dict[str, object]:
    """95% bootstrap intervals of the sample quantile behind R for the headline cells (B = 200)."""
    out: dict[str, object] = {}
    cache: dict[tuple[str, float], tuple[float, float]] = {}
    for tkn in HEADLINE:
        r = results.get(tkn)
        if r is None or not r.listed:
            continue
        cells = {}
        for row in C.ROWS:
            for lvl in model.levels:
                src_row = row
                if row == "NIGHT" and f"NIGHT.{lvl}" in r.night_floor_bound:
                    src_row = "EXTENDED"            # NIGHT never below EXTENDED: EXTENDED's sample binds
                if src_row in C.REACTION_SOURCES:
                    part = "whole" if f"{src_row}.{lvl}" in r.floor_bound else "reaction"
                    p = model.whole_levels[lvl] if part == "whole" else model.levels[lvl]
                else:
                    part, p = "gap", model.levels[lvl]
                ch = r.choice[f"{src_row}.{part}.{lvl}"]
                if src_row != row:
                    part = f"EXTENDED {part} (NIGHT floor)"
                key = ch.key.split(" (")[0]
                if (key, p) not in cache:
                    cache[(key, p)] = C.bootstrap_interval(model.s.get(key), p, "down")
                lo, hi = cache[(key, p)]
                cells[f"{row}.{lvl}"] = {"R_bps": round(r.R["final"][row][lvl] * 1e4, 1),
                                         "sample_R_bps_ci95": [round(lo * r.sigma * 1e4, 1),
                                                               round(hi * r.sigma * 1e4, 1)],
                                         "binding_part": part, "level": p, "method": ch.method, "sample": key,
                                         "n": ch.n}
        out[tkn] = cells
    return out


def main() -> int:
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s [%(name)s] %(message)s")
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--no-notebook", action="store_true")
    ap.add_argument("--params-version", type=int, default=2)
    ap.add_argument("--out", type=Path, default=OUT / "risk-params.json")
    args = ap.parse_args()
    t0 = time.monotonic()

    gaps, i5, i1, dark = load_r01("gaps"), load_r01("intraday_5m"), load_r01("intraday_1h"), load_r01("dark_1h")
    syms = cached_symbols()
    pm, cov = M.all_phoenix_moves(syms)
    pm.write_parquet(OUT / "phoenix_moves.parquet")
    cov.write_parquet(OUT / "phoenix_coverage.parquet")
    log.info("phoenix: %d markets, %d moves (%.0f s)", cov.height, pm.height, time.monotonic() - t0)

    g = add_group_columns(gaps)
    ups = UG.up_tables(g, n_boot_ticker=0, n_boot_pooled=500)
    for k, t in ups.items():
        t.write_parquet(OUT / f"up_gap_stats_{k}.parquet")
    (OUT / "up_gap_stats.md").write_text(up_report(ups))

    exits = EC.load_exit_costs()
    basis = C.load_basis()
    pmk = C.load_perp_markets()
    coll = C.load_collateral()
    prep = C.prepare(gaps, i5, i1, dark, pm, cov)
    C.save_prepared(prep, OUT)
    sig = M.sigma_table(gaps)
    (OUT / "phoenix_night_stats.md").write_text(
        night_report(M.attach_z(pm, sig), cov, M.attach_z(M.yahoo_moves(i5), sig)))
    log.info("tables of moves done (%.0f s)", time.monotonic() - t0)

    inputs = {f"risk/out/{n}.parquet": C.file_sha256(OUT / f"{n}.parquet")
              for n in ("gaps", "intraday_5m", "intraday_1h", "dark_1h")}
    inputs.update({f"risk/inputs/{p.name}": C.file_sha256(p) for p in sorted(EC.INPUTS.glob("*.csv"))})
    inputs.update({f"risk/data/raw/phoenix/1m/{s}.json.gz": C.file_sha256(RAW_DIR / "1m" / f"{s}.json.gz")
                   for s in syms})
    hashed, results, model = C.run(prep, exits, basis, pmk, coll, inputs, params_version=args.params_version)
    log.info("calibration done (%.0f s)", time.monotonic() - t0)
    unhashed = {
        "generated_at_utc": datetime.now(UTC).isoformat(timespec="seconds"),
        "command": "cd risk && uv run python scripts/regenerate.py",
        "layers": C.layers_unhashed(results),
        "layers_note": "model = no missed-session floor and no kappa; floor = floor, no kappa; kappa = floor and kappa, weekday rows unequalised; final = the hashed table (weekday rows equalised to the lowest of the three)",
        "bootstrap_headline": bootstrap_headline(model, results),
        "components_float": {t: {"sigma": r.sigma, "beta": r.beta, "liq_bonus_bps": r.liq_bonus_bps,
                                 "lambda_perp": r.lam_perp, "lambda_token": r.lam_token,
                                 "lambda_round_trip": r.lam_rt, "R": r.R, "U": r.U, "haircuts": r.risk_float}
                             for t, r in sorted(results.items()) if r.listed},
    }
    hx = C.write_params(hashed, unhashed, args.out)
    C.verify_params(args.out)
    C.validate_schema(args.out)
    (OUT / "exit_costs.md").write_text(exit_report(exits, results, model))
    (OUT / "calibration_summary.md").write_text(summary_report(hashed, results))
    log.info("risk-params.json written: %s (%.0f s)", C.repo_relative(args.out), time.monotonic() - t0)
    if not args.no_notebook:
        here = Path(__file__).resolve().parent
        subprocess.run([sys.executable, str(here / "make_notebook_02.py")], check=True)
        nb = RISK_ROOT / "notebooks" / "02_calibration.ipynb"
        subprocess.run([sys.executable, "-m", "jupyter", "nbconvert", "--execute", "--to", "notebook", "--inplace",
                        "--ExecutePreprocessor.timeout=1800", "--ExecutePreprocessor.kernel_name=python3",
                        "notebooks/02_calibration.ipynb"], check=True, cwd=RISK_ROOT)
        subprocess.run([sys.executable, str(here / "make_notebook_02.py"), "--check", str(nb)], check=True)
        log.info("notebook executed (%.0f s)", time.monotonic() - t0)
    print(f"risk_params_hash {hx}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
