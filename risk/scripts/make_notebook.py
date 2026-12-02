"""Write notebooks/01_gap_risk_by_session.ipynb from the cell sources below (the notebook is generated, then
executed with `jupyter nbconvert --execute --to notebook --inplace`)."""
from __future__ import annotations

from pathlib import Path

import nbformat as nbf

CELLS: list[tuple[str, str]] = [
("md", """# 01 Gap risk by session (R01)

Data foundation of the Vigil risk model (spec section 5). No model here: this notebook builds the empirical
distributions the weights will be calibrated on.

* **Universe**: the underlyings of Phoenix's 52 equity and ETF perps (wave 1 `overlap.json`) plus TLT, GLD, SGOV, BIL.
* **Gaps**: close-to-open, total return (dividend added back on the ex-date, because the token's multiplier carries
  it), split-adjusted, daily bars 2012-01-03 to 2026-11-30 (Yahoo v8 chart).
* **Intervals**: weekday `overnight`, `weekend`, `holiday` (contains a weekday exchange holiday), from
  `vigil_risk.sessions` (NYSE calendar audited against every SPY trading day 2012-2026 and against Yahoo's
  regular-session hours for 2024-12-02 to 2026-12-01).
* **Earnings nights**: SEC EDGAR 8-K item 2.02 acceptance times (reported); volume-spike rule for foreign
  issuers and pre-EDGAR history (labelled inferred).
* **Short-interval returns**: 5-minute bars (59 days) and 1-hour bars (2 years) with pre- and post-market."""),
("code", """import logging
from pathlib import Path
import numpy as np
import polars as pl
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

from vigil_risk import dataset as DS, stats as ST
from vigil_risk.fetch_yahoo import RISK_ROOT

logging.basicConfig(level=logging.WARNING, format="%(asctime)s %(levelname)s [%(name)s] %(message)s")
pl.Config.set_tbl_rows(80); pl.Config.set_tbl_cols(30); pl.Config.set_tbl_width_chars(220); pl.Config.set_fmt_float("mixed")
FIG = RISK_ROOT / "figures"; OUT = RISK_ROOT / "out"; FIG.mkdir(exist_ok=True); OUT.mkdir(exist_ok=True)
# Reference palette (dataviz skill, light mode): categorical slots in fixed order, text and surface tokens.
C = {"overnight": "#2a78d6", "weekend": "#eb6834", "holiday": "#1baf7a", "earnings": "#eda100",
     "ink": "#0b0b0b", "ink2": "#52514e", "grid": "#e4e3df", "surface": "#fcfcfb"}
plt.rcParams.update({"figure.facecolor": C["surface"], "axes.facecolor": C["surface"], "axes.edgecolor": C["ink2"],
                     "axes.labelcolor": C["ink"], "xtick.color": C["ink2"], "ytick.color": C["ink2"],
                     "axes.grid": True, "grid.color": C["grid"], "grid.linewidth": 0.6, "axes.spines.top": False,
                     "axes.spines.right": False, "font.size": 9, "lines.linewidth": 2, "savefig.dpi": 160})
BP = lambda x: None if x is None else round(1e4 * x)  # return -> basis points"""),
("md", "## 1. Build the dataset from the raw cache (no network unless the cache is empty)"),
("code", """raw_ok = all((RISK_ROOT / "data/raw/yahoo" / iv).exists() for iv in ("1d", "1h", "5m"))
res = DS.build_all(fetch=not raw_ok)
cov = res["coverage"].sort("first_date")
print(cov.select("ticker", "kind", "first_date", "last_date", "n_gaps", "n_earnings_reported", "n_earnings_inferred"))
short = cov.filter(pl.col("n_gaps") < 500)["ticker"].to_list()
print("history shorter than 500 intervals (kept, flagged):", short)"""),
("code", """g = ST.add_group_columns(res["gaps"])
assert g["gap"].is_finite().all() and g.height > 100_000
print(g.group_by("group", "interval_type").agg(pl.len().alias("n")).sort("group", "interval_type"))
print("earnings nights by source:", g.filter("earnings").group_by("earnings_source").len().rows())
print("split audit:", res["split_audit"].group_by("status").len().rows())
print("bad intraday prints dropped (spike-and-revert):",
      res["spike_audit"].group_by("interval").agg(pl.col("n_spikes_dropped").sum(), pl.col("n_bars").sum()).rows())"""),
("md", """## 2. Per underlying and interval type

`q99`, `q999` are the 1% and 0.1% lower quantiles of the gap (negative = down), `es99` the mean below `q99`.
Empirical quantiles are null when the sample does not reach the level. `gpd_*` are peaks-over-threshold estimates
(threshold = worst 10% of intervals, at least 30 exceedances) with 95% bootstrap bounds (B = 200 per name)."""),
("code", """pt = ST.per_ticker_table(g, n_boot=200)
pt.write_parquet(OUT / "gap_stats_per_ticker.parquet")
view = pt.filter(pl.col("bucket").is_in(["overnight_ex_earn", "weekend_ex_earn", "holiday_ex_earn", "earnings"]))
print(view.select("ticker", "group", "bucket", "n", "median_abs", "q99", "q999", "es99", "worst", "worst_date",
                  "gpd_xi", "gpd_q999").with_columns(pl.col(pl.Float64).round(4)))"""),
("md", "## 3. Pooled by group: raw gaps and gaps in units of trailing daily volatility"),
("code", """pooled_raw = ST.pooled_table(g, "gap", n_boot=500)
pooled_z = ST.pooled_table(g.filter(pl.col("z_gap").is_not_null()), "z_gap", n_boot=500)
cols = ["group", "bucket", "n", "median_abs", "q95", "q99", "q995", "q999", "es99", "worst", "worst_date",
        "worst_ticker", "gpd_xi", "gpd_xi_lo", "gpd_xi_hi", "gpd_q999", "gpd_q999_severe", "gpd_q999_mild"]
print(pooled_raw.select(cols).with_columns(pl.col(pl.Float64).round(4)))
print(pooled_z.select(cols).with_columns(pl.col(pl.Float64).round(3)))"""),
("code", """# One long table for the model: scope (ticker | pooled), metric (gap | z_gap)
gs = pl.concat([
    pt.with_columns(pl.lit("ticker").alias("scope"), pl.lit("gap").alias("metric")).rename({"ticker": "name"}),
    pooled_raw.with_columns(pl.lit("pooled").alias("scope"), pl.col("group").alias("name")),
    pooled_z.with_columns(pl.lit("pooled").alias("scope"), pl.col("group").alias("name")),
], how="diagonal_relaxed")
gs.write_parquet(OUT / "gap_stats.parquet")
print(gs.shape)"""),
("md", "## 4. Figures"),
("code", """# Fig 1: survival of standardized down gaps, single names, by bucket (log scale)
fig, ax = plt.subplots(figsize=(6.4, 4))
sn = g.filter((pl.col("group") == "single_name") & pl.col("z_gap").is_not_null())
for name, expr, col in [("weekday overnight", ST.BUCKETS["overnight_ex_earn"], C["overnight"]),
                        ("weekend", ST.BUCKETS["weekend_ex_earn"], C["weekend"]),
                        ("holiday", ST.BUCKETS["holiday_ex_earn"], C["holiday"]),
                        ("earnings night", ST.BUCKETS["earnings"], C["earnings"])]:
    x = np.sort(-sn.filter(expr)["z_gap"].to_numpy()); x = x[x > 0]
    n = sn.filter(expr).height
    surv = 1 - np.arange(len(x)) / n - (n - len(x)) / n
    ax.step(x, surv, where="post", color=col, label=f"{name} (n={n:,})")
ax.set_yscale("log"); ax.set_xlim(0, 16); ax.set_ylim(1e-5, 1)
ax.set_xlabel("down gap, in trailing 60-day daily standard deviations"); ax.set_ylabel("share of intervals at least this bad")
ax.set_title("Single names 2012-2026: down-gap tail by interval type", loc="left", color=C["ink"])
ax.legend(frameon=False); fig.tight_layout(); fig.savefig(FIG / "01_z_gap_survival_single_names.png"); plt.show()"""),
("code", """# Fig 2: per-ticker 1% down gap by bucket (dot plot, bps), names with >= 500 intervals
pv = (pt.filter(pl.col("bucket").is_in(["overnight_ex_earn", "closed_long_ex_earn", "earnings"]) & ~pl.col("ticker").is_in(short))
        .select("ticker", "bucket", "q99").pivot(on="bucket", index="ticker", values="q99")
        .sort("overnight_ex_earn"))
fig, ax = plt.subplots(figsize=(6.4, 8.5))
y = np.arange(pv.height)
for b, col, lab in [("overnight_ex_earn", C["overnight"], "weekday overnight"), ("closed_long_ex_earn", C["weekend"], "weekend + holiday"),
                    ("earnings", C["earnings"], "earnings night")]:
    if b in pv.columns:
        ax.scatter(-1e4 * pv[b].to_numpy(), y, s=22, color=col, label=lab, zorder=3, edgecolors=C["surface"], linewidths=1)
ax.set_yticks(y, pv["ticker"].to_list(), fontsize=7); ax.set_xscale("log")
ax.set_xlabel("1% worst down gap (bps, log scale)")
ax.set_title("1% down gap per underlying, 2012-2026", loc="left", color=C["ink"])
ax.legend(frameon=False, loc="lower right"); fig.tight_layout(); fig.savefig(FIG / "02_q99_down_gap_by_ticker.png"); plt.show()"""),
("md", "## 5. Short-interval returns (the risk left when one can react in minutes)"),
("code", """i5 = res["intraday_5m"].with_columns(ST.group_expr())
i1 = res["intraday_1h"].with_columns(ST.group_expr())
t5 = ST.intraday_table(i5, ["group", "phase", "horizon_min"])
t1 = ST.intraday_table(i1, ["group", "phase", "interval_type", "horizon_min"])
print("5-minute bars, last 59 days:"); print(t5.with_columns(pl.col(pl.Float64).round(5)))
print("1-hour bars, 2 years:"); print(t1.with_columns(pl.col(pl.Float64).round(5)))
t5.write_parquet(OUT / "intraday_stats_5m.parquet"); t1.write_parquet(OUT / "intraday_stats_1h.parquet")
pt15 = ST.intraday_table(i5.filter(pl.col("horizon_min") == 15), ["ticker", "phase"])
pt15.write_parquet(OUT / "intraday_stats_15m_per_ticker.parquet")"""),
("code", """dk = res["dark_1h"].with_columns(ST.group_expr())
td = ST.intraday_table(dk, ["group", "interval_type"])
print("Dark interval (last post-market print -> first pre-market print), 1h bars, 2 years:")
print(td.with_columns(pl.col(pl.Float64).round(4)))
td.write_parquet(OUT / "dark_stats_1h.parquet")"""),
("code", """# Fig 3: down quantile vs horizon, single names, pre / regular / post (5-minute bars)
fig, ax = plt.subplots(figsize=(6.4, 3.8))
sty = {"pre": (C["overnight"], "pre-market 04:00-09:30"), "regular": (C["ink2"], "regular 09:30-16:00"), "post": (C["weekend"], "post-market 16:00-20:00")}
for ph, (col, lab) in sty.items():
    d = t5.filter((pl.col("group") == "single_name") & (pl.col("phase") == ph)).sort("horizon_min")
    ax.plot(d["horizon_min"], -1e4 * d["q999"].to_numpy(), marker="o", ms=5, color=col, label=lab + " (0.1%)")
    ax.plot(d["horizon_min"], -1e4 * d["q99"].to_numpy(), marker="o", ms=4, ls="--", color=col, alpha=0.7)
ax.set_xlabel("reaction time (minutes)"); ax.set_ylabel("down move (bps); solid 0.1%, dashed 1%")
ax.set_xticks([5, 15, 30, 60])
ax.set_title("Single names, last 59 days: worst moves within a reaction time", loc="left", color=C["ink"])
ax.legend(frameon=False, fontsize=8); fig.tight_layout(); fig.savefig(FIG / "03_short_interval_quantiles.png"); plt.show()"""),
("md", "## 6. The 91-day wave 1 window against the long history"),
("code", """W0, W1 = pl.date(2026, 9, 1), pl.date(2026, 11, 30)
names = ["NVDA", "TSLA", "MU", "CRCL", "SPY", "QQQ", "SPCX"]
rows = []
for t in names:
    d = g.filter(pl.col("ticker") == t)
    for b in ["overnight_ex_earn", "closed_long_ex_earn", "earnings"]:
        full = d.filter(ST.BUCKETS[b]); win = full.filter(pl.col("date").is_between(W0, W1))
        q99 = float(full["gap"].quantile(0.01)) if full.height >= 100 else None
        rows.append({"ticker": t, "bucket": b, "n_full": full.height, "n_window": win.height,
                     "worst_window": win["gap"].min(), "q99_full": q99, "worst_full": full["gap"].min(),
                     "full_days_worse_than_window_worst": full.filter(pl.col("gap") < win["gap"].min()).height if win.height else None})
cmp91 = pl.DataFrame(rows)
print(cmp91.with_columns(pl.col(pl.Float64).round(4)))
cmp91.write_parquet(OUT / "window91_vs_history.parquet")"""),
("code", """# Probability that a 13-weekend window of single-name closed-long gaps contains no gap below the long-run q99
cl = g.filter((pl.col("group") == "single_name") & ST.BUCKETS["closed_long_ex_earn"])
q99_all = float(cl["gap"].quantile(0.01))
print("pooled single-name closed-long q99:", round(q99_all, 4))
print("P(no exceedance in 13 iid draws) =", round((1 - 0.01) ** 13, 3))
print("P(no exceedance in 15 iid draws) =", round((1 - 0.01) ** 15, 3))"""),
("md", "## 7. Largest single-name down gaps and the headline markdown"),
("code", """worst = (g.filter(pl.col("group") == "single_name").sort("gap").head(25)
         .select("ticker", "date", "prev_date", "interval_type", "earnings", "earnings_source", "prev_close", "open", "gap", "z_gap"))
print(worst.with_columns(pl.col(pl.Float64).round(4)))
worst.write_parquet(OUT / "worst_single_name_gaps.parquet")"""),
("code", """def md(df: pl.DataFrame) -> str:
    cols = df.columns
    lines = ["| " + " | ".join(cols) + " |", "|" + "---|" * len(cols)]
    for r in df.iter_rows():
        lines.append("| " + " | ".join("" if v is None else (f"{v:,.0f}" if isinstance(v, float) and abs(v) >= 100 else (f"{v:.2f}" if isinstance(v, float) else str(v))) for v in r) + " |")
    return "\\n".join(lines)

def bps(df, cols):
    return df.with_columns([(pl.col(c) * 1e4).round(0) for c in cols])

parts = ["# gap_stats (generated by notebooks/01_gap_risk_by_session.ipynb)", "",
         "Values in bps unless named z (units of trailing 60-day daily sd). Down quantiles are negative.", ""]
parts += ["## Per underlying x interval type (raw total-return gaps)", "",
          md(bps(view.select("ticker", "bucket", "n", "median_abs", "q99", "q999", "worst", "worst_date", "es99", "gpd_q999"),
                 ["median_abs", "q99", "q999", "worst", "es99", "gpd_q999"])), ""]
parts += ["## Pooled by group (raw)", "", md(bps(pooled_raw.select("group", "bucket", "n", "median_abs", "q99", "q999", "es99", "worst", "worst_date", "worst_ticker", "gpd_xi", "gpd_q999", "gpd_q999_severe", "gpd_q999_mild"),
          ["median_abs", "q99", "q999", "es99", "worst", "gpd_q999", "gpd_q999_severe", "gpd_q999_mild"])), ""]
parts += ["## Pooled by group (z units)", "", md(pooled_z.select("group", "bucket", "n", "median_abs", "q99", "q999", "es99", "worst", "worst_date", "worst_ticker", "gpd_xi", "gpd_xi_lo", "gpd_xi_hi", "gpd_q999", "gpd_q999_severe", "gpd_q999_mild")), ""]
parts += ["## Short-interval returns, 5-minute bars (59 days)", "", md(bps(t5, ["median_abs", "q95", "q99", "q995", "q999", "es99", "worst", "gpd_q999", "up_q999"])), ""]
parts += ["## Short-interval returns, 1-hour bars (2 years)", "", md(bps(t1, ["median_abs", "q95", "q99", "q995", "q999", "es99", "worst", "gpd_q999", "up_q999"])), ""]
parts += ["## Dark interval (post-market last -> pre-market first), 1-hour bars", "", md(bps(td, ["median_abs", "q95", "q99", "q995", "q999", "es99", "worst", "gpd_q999", "up_q999"])), ""]
parts += ["## 91-day window vs history", "", md(bps(cmp91, ["worst_window", "q99_full", "worst_full"])), ""]
parts += ["## 25 largest single-name down gaps", "", md(bps(worst, ["gap"]).with_columns(pl.col("z_gap").round(1))), ""]
(OUT / "gap_stats.md").write_text("\\n".join(parts))
print("wrote", (OUT / "gap_stats.md").relative_to(RISK_ROOT.parent))"""),
]


def main() -> None:
    nb = nbf.v4.new_notebook()
    nb["cells"] = [nbf.v4.new_markdown_cell(s) if k == "md" else nbf.v4.new_code_cell(s) for k, s in CELLS]
    nb["metadata"]["kernelspec"] = {"name": "vigil-risk", "display_name": "vigil-risk (uv)", "language": "python"}
    out = Path(__file__).resolve().parents[1] / "notebooks" / "01_gap_risk_by_session.ipynb"
    out.parent.mkdir(exist_ok=True)
    nbf.write(nb, out)


if __name__ == "__main__":
    main()
