"""Write notebooks/03_backtest.ipynb from the cell sources below; `--check NB` fails if an executed notebook
contains an absolute or personal path. scripts/run_backtest.py runs both and executes the notebook in between."""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

import nbformat as nbf

CELLS: list[tuple[str, str]] = [
("md", """# 03 Backtest of the risk model (R05)

Three regimes on the same history and the same borrowers (design: `docs/backtest.md`, section 1):

- **A, flat haircut**: one initial weight per asset class at all times, maintenance 500 bps above, no action before
  a dark period. Compared at **equal average borrowing capacity** with C (one weight per class, and per asset).
- **B, session-aware weights, no hedge**: the calibration's weights by row; an account above the next row's limit
  is liquidated in the pre-close window.
- **C, the product**: the same weights; before a dark period whose weights fall, the keeper shorts the perp for
  the smallest hedge that makes the account healthy at the next row's maintenance; released after the reopen.

Out of sample only (2016-01-04 to 2026-11-30, recalibrated every 1 January on an expanding window with the
calibration's own functions, sigma known at the time). This notebook computes nothing new: it reads
`out/backtest/*.csv`, written by `scripts/run_backtest.py`, and draws the figures (`figures/20_*` to `26_*`)."""),
("code", """import json
import numpy as np
import polars as pl
import matplotlib.pyplot as plt
%matplotlib inline
from vigil_risk.fetch_yahoo import RISK_ROOT

pl.Config.set_tbl_rows(80); pl.Config.set_tbl_cols(30); pl.Config.set_tbl_width_chars(220); pl.Config.set_fmt_float("mixed")
B, FIG = RISK_ROOT / "out" / "backtest", RISK_ROOT / "figures"; FIG.mkdir(exist_ok=True)
rd = lambda n: pl.read_csv(B / n, try_parse_dates=True)
meta = json.loads((B / "inputs.json").read_text())
head, boot, diff = rd("headline.csv"), rd("bootstrap.csv"), rd("bootstrap_differences.csv")
COL = {"A_class": "#eb6834", "A_asset": "#b65a2e", "B": "#2a78d6", "C": "#1baf7a", "C_p0": "#0d7a54",
       "C_keeper_missed": "#8a5cd6", "ink": "#0b0b0b", "ink2": "#52514e", "grid": "#e4e3df", "surface": "#fcfcfb"}
plt.rcParams.update({"figure.facecolor": COL["surface"], "axes.facecolor": COL["surface"], "axes.edgecolor": COL["ink2"],
                     "axes.labelcolor": COL["ink"], "xtick.color": COL["ink2"], "ytick.color": COL["ink2"],
                     "axes.grid": True, "grid.color": COL["grid"], "grid.linewidth": 0.6, "axes.spines.top": False,
                     "axes.spines.right": False, "font.size": 9, "lines.linewidth": 2, "savefig.dpi": 160})
def save(fig, name): fig.savefig(FIG / name, bbox_inches="tight", metadata={"Software": None})
print("out of sample", meta["oos"], "| burn-in", meta["burn_in"], "|", meta["recalibration"])
print("flat weights matched to C's capacity, by class:", {k: meta["flat_class"][k] for k in ("NVDAx", "SPYx")})
print("seed", meta["seed"], "| runs", meta["runs"], "| keeper miss in the headline", meta["p_miss_headline"])"""),
("md", """## 1. The out-of-sample calibration record

Every 1 January the z-quantiles are rebuilt from the gaps strictly before that date. The earnings sample supports
the `EVENT` row only from 1 January 2016 (383 pooled single-name nights; the calibration's GPD rule needs 300 at
99%), so 2012 to 2015 are burn-in. `fixed_sample_binds` lists any cell where the fixed 2026 reaction-time sample
binds (it would carry 2026 information into an earlier year)."""),
("code", """cal = rd("calibration_oos.csv")
print("cells where the fixed reaction-time sample binds:", cal.filter(pl.col("fixed_sample_binds").is_not_null() & (pl.col("fixed_sample_binds") != "")).height)
print(cal.filter(pl.col("token").is_in(["NVDAx", "SPYx"])).select("year", "token", "R_z_OPEN_initial", "R_z_WEEKEND_initial",
      "R_z_EVENT_initial", "U_z_WEEKEND_initial", "U_z_EVENT_initial", "method_weekend_initial", "method_event_initial"))
fig, ax = plt.subplots(1, 2, figsize=(10, 3.2))
for tok, ls in (("NVDAx", "-"), ("SPYx", "--")):
    d = cal.filter(pl.col("token") == tok)
    for row, c in (("OPEN", "#2a78d6"), ("WEEKEND", "#eb6834"), ("EVENT", "#8a5cd6")):
        if tok == "SPYx" and row == "EVENT": continue
        ax[0].plot(d["year"], d[f"R_z_{row}_initial"], ls, color=c, label=f"{tok} {row}")
        ax[1].plot(d["year"], d[f"U_z_{row}_initial"], ls, color=c, label=f"{tok} {row}")
ax[0].set_title("down move R at the initial level, z units"); ax[1].set_title("up move U at the initial level, z units")
ax[0].legend(fontsize=7, ncol=2); fig.suptitle("20  Expanding-window z-quantiles in force each year", x=0.01, ha="left")
save(fig, "20_oos_z_by_year.png")"""),
("md", """## 2. Weights over time and the equal-capacity match

Capacity = initial credit per dollar of collateral at $50,000, weighted by the hours the program's clock spends on
each row (weekday, `WEEKEND`, `EVENT`). A's flat weight equals the time average of C's capacity."""),
("code", """cap, capm = rd("capacity.csv"), rd("capacity_monthly.csv")
print(cap)
fig, ax = plt.subplots(1, 2, figsize=(11, 3.2), sharey=True)
for a, tok in zip(ax, ("NVDAx", "SPYx")):
    d = capm.filter(pl.col("token") == tok)
    a.plot(d["date"], d["weekday_t0_init"], color="#2a78d6", lw=1.2, label="weekday row")
    a.plot(d["date"], d["weekend_t0_init"], color="#eb6834", lw=1.2, label="WEEKEND row")
    if tok != "SPYx": a.plot(d["date"], d["event_t0_init"], color="#8a5cd6", lw=1.2, label="EVENT row")
    a.plot(d["date"], d["capacity"], color=COL["ink"], lw=1.6, label="capacity (hour-weighted)")
    a.axhline(meta["flat_class"][tok], color=COL["A_class"], ls="--", lw=1.2, label="A, flat (equal capacity)")
    a.set_title(f"{tok}: tier-0 initial weight, monthly mean"); a.set_ylim(0, 1)
ax[0].legend(fontsize=7); fig.suptitle("21  Session-aware weights out of sample, and the flat weight of A", x=0.01, ha="left")
save(fig, "21_weights_over_time.png")"""),
("md", """## 3. Headline: three regimes at equal capacity (single-asset book)

`C` is the product with a 1% keeper miss at each hedging boundary; `C_p0` never misses. Rates are per year of
trading loans outstanding. `utilisation` = average trading debt over collateral."""),
("code", """cols = ["regime", "behaviour", "bad_debt_events", "bad_debt_usd", "worst_usd", "bad_debt_per_loan_year", "utilisation",
        "liquidations", "pre_dark_sales", "seized_usd_per_year", "hedges", "hedge_cost_per_loan_year",
        "margin_over_loans_peak", "margin_over_loans_avg_time", "shorts_liquidated", "keeper_misses", "lender_net_return"]
core = ["A_class", "A_asset", "B", "C", "C_p0"]
print(head.filter(pl.col("regime").is_in(core)).select(cols).sort("behaviour", "regime"))
print(boot)
print(diff)
for r in diff.iter_rows(named=True):
    if not r["distinguishable"] and abs(r["difference"]) > 0:
        print(f"NOT DISTINGUISHABLE at 95%: {r['pair']}: {r['difference']*100:+.3f}% a year [{r['ci95_lo']*100:+.3f}, {r['ci95_hi']*100:+.3f}]")"""),
("code", """grid = rd("flat_grid.csv").filter(pl.col("behaviour") == "max").sort("flat_weight")
fig, ax = plt.subplots(figsize=(6.4, 3.8))
ax.plot(grid["utilisation"] * 100, grid["bad_debt_per_loan_year"] * 100, "o-", color=COL["A_class"], lw=1.2, ms=3,
        label="A, flat grid 40% to 90%")
for lab in ("A_class", "B", "C", "C_p0"):
    r = head.filter((pl.col("regime") == lab) & (pl.col("behaviour") == "max")).row(0, named=True)
    b = boot.filter(pl.col("label") == f"{lab}|max").row(0, named=True)
    ax.errorbar(r["utilisation"] * 100, r["bad_debt_per_loan_year"] * 100,
                yerr=[[100 * (b["bad_debt_per_loan_year"] - b["ci95_lo"])], [100 * (b["ci95_hi"] - b["bad_debt_per_loan_year"])]],
                fmt="s", color=COL[lab], capsize=3, label=f"{lab} (95% year bootstrap)")
ax.set_xlabel("utilisation: trading debt / collateral, %"); ax.set_ylabel("bad debt, % of loans a year")
ax.set_ylim(bottom=-0.05); ax.legend(fontsize=7)
ax.set_title("22  Max borrower: bad debt against how much is lent", loc="left")
save(fig, "22_flat_frontier.png")"""),
("code", """yr = rd("yearly.csv").filter(pl.col("label").is_in([f"{r}|max" for r in ("A_class", "B", "C")]))
fig, ax = plt.subplots(figsize=(8, 3.2))
yrs = sorted(yr["year"].unique().to_list())
for k, lab in enumerate(("A_class", "B", "C")):
    d = {r["year"]: r for r in yr.filter(pl.col("label") == f"{lab}|max").iter_rows(named=True)}
    ax.bar(np.array(yrs) + (k - 1) * 0.27, [100 * d[y]["bad_debt_usd"] / d[y]["loan_years"] if y in d and d[y]["loan_years"] else 0 for y in yrs],
           width=0.27, color=COL[lab], label=lab)
ax.set_ylabel("bad debt, % of loans"); ax.legend(fontsize=7)
ax.set_title("23  Bad debt by year, max borrower (the blocks of the bootstrap)", loc="left")
save(fig, "23_bad_debt_by_year.png")"""),
("md", "## 4. The worst events, per regime"),
("code", """print(rd("worst_events.csv").select("label", "date", "account", "phase", "reason", "bad_debt_usd", "bad_debt_over_account_loan",
                                   "bad_debt_over_book_loans", "gap", "before"))"""),
("md", """## 5. Named episodes

Fresh $50,000 accounts, max borrower, opened at the open of the trading day before the event so that every regime
starts from the same state; `C_keeper_missed` is the product with the keeper missing that boundary."""),
("code", """ep = rd("episodes.csv")
for name in ep["episode"].unique(maintain_order=True).to_list():
    print("\\n" + name)
    print(ep.filter(pl.col("episode") == name).select("label", "account", "trading_debt_over_collateral_after_prev_close",
          "hedge_margin_over_collateral", "prev_close_action", "sold_at_prev_close_usd", "hedge_frac", "gap", "open_outcome",
          "seized_at_open_usd", "bad_debt_usd", "short_liquidated", "collateral_after_open_close_usd"))"""),
("code", """agg = (ep.group_by("episode", "label", maintain_order=True)
       .agg(pl.col("bad_debt_usd").sum(), pl.col("collateral_after_open_close_usd").sum(), pl.len().alias("n")))
names = agg["episode"].unique(maintain_order=True).to_list()
labs = ["A_class", "B", "C", "C_keeper_missed"]
fig, ax = plt.subplots(1, 2, figsize=(12, 3.6))
for k, lab in enumerate(labs):
    d = {r["episode"]: r for r in agg.filter(pl.col("label") == lab).iter_rows(named=True)}
    x = np.arange(len(names)) + (k - 1.5) * 0.2
    ax[0].bar(x, [d[n]["bad_debt_usd"] if n in d else 0.0 for n in names], width=0.2, color=COL[lab], label=lab)
    ax[1].bar(x, [d[n]["collateral_after_open_close_usd"] / (50_000 * d[n]["n"]) * 100 if n in d else np.nan for n in names],
              width=0.2, color=COL[lab])
for a in ax:
    a.set_xticks(range(len(names))); a.set_xticklabels([n.split(":")[0][:28] for n in names], rotation=25, ha="right", fontsize=7)
ax[0].set_ylabel("bad debt, USD"); ax[1].set_ylabel("collateral kept after the event, % of $50k")
ax[0].legend(fontsize=7); fig.suptitle("24  Named episodes, fresh accounts", x=0.01, ha="left")
save(fig, "24_episodes.png")"""),
("md", """## 6. Hedges: cost to the borrower and pool liquidity

Cost = both perp legs (worst measured pass, interpolated by size, plus the 3.5 bps taker fee) + funding (0 in the
base case [A]) + interest on the hedge margin, as an annual percentage of the trading loan. The margin is pool
USDC: `margin_over_loans_*` is the margin outstanding over the trading loans of the book, per close."""),
("code", """print(head.filter(pl.col("regime").is_in(["C", "C_p0"])).select("regime", "behaviour", "hedges", "mean_hedge_notional",
      "hedge_open_cost", "hedge_close_cost", "funding_usd", "margin_interest_usd", "hedge_cost_per_loan_year",
      "margin_over_loans_peak", "peak_date", "margin_over_loans_avg_time", "margin_over_loans_avg_hedged_nights", "hedged_nights"))"""),
("md", "## 7. Sensitivity: keeper misses and the model-risk margin"),
("code", """kp = rd("sensitivity_keeper.csv"); print(kp)
kap = rd("sensitivity_kappa.csv"); print(kap)
fig, ax = plt.subplots(1, 2, figsize=(11, 3.4))
ax[0].errorbar(kp["p_miss"], kp["bad_debt_per_loan_year_mean"] * 100,
               yerr=[(kp["bad_debt_per_loan_year_mean"] - kp["p05"]) * 100, (kp["p95"] - kp["bad_debt_per_loan_year_mean"]) * 100],
               fmt="o-", color=COL["C"], capsize=3, label="C, max borrower (5-95% over seeds)")
for lab in ("A_class", "B"):
    v = head.filter((pl.col("regime") == lab) & (pl.col("behaviour") == "max"))["bad_debt_per_loan_year"][0] * 100
    ax[0].axhline(v, color=COL[lab], ls="--", lw=1.2, label=lab)
ax[0].set_xscale("symlog", linthresh=0.01); ax[0].set_xlabel("probability the keeper misses a boundary")
ax[0].set_ylabel("bad debt, % of loans a year"); ax[0].legend(fontsize=7)
ax[0].set_title("25  Keeper misses", loc="left")
for reg, lab in (("A", "A_class"), ("B", "B"), ("C", "C_p0")):
    d = kap.filter(pl.col("regime") == reg).sort("kappa_mult")
    ax[1].plot(d["kappa_mult"], d["bad_debt_per_loan_year"] * 100, "o-", color=COL[lab], label=f"{reg}")
ax[1].set_xlabel("kappa, multiple of the policy values (1 = 500/250 bps unhedged)"); ax[1].set_ylabel("bad debt, % of loans a year")
ax[1].legend(fontsize=7); ax[1].set_title("26  Model-risk margin (A re-matched at each)", loc="left")
save(fig, "25_26_sensitivity.png")"""),
("code", """print(rd("sensitivity_other.csv").select("regime", "bad_debt_events", "bad_debt_usd", "worst_usd", "bad_debt_per_loan_year",
      "liquidations", "hedges", "hedge_cost_per_loan_year", "shorts_liquidated", "keeper_misses", "utilisation"))"""),
("md", "## 8. Two-asset accounts, gaps beyond the calibration window, the intraday experiment"),
("code", """print(rd("pairs.csv").filter(pl.col("regime").is_in(core)).select("regime", "behaviour", "bad_debt_events", "bad_debt_usd",
      "bad_debt_per_loan_year", "liquidations", "hedges", "hedge_cost_per_loan_year", "margin_over_loans_peak"))
print(rd("beyond_window.csv"))
print("intraday (Phoenix minute marks, weekday nights, IN SAMPLE):")
print(rd("intraday_summary.csv"))"""),
("md", """## 9. Limits (details in `docs/backtest.md`)

- Daily grid: no intraday path; weekday nights are treated as dark for every regime (conservative for B and C, see
  the intraday experiment); liquidation at the open or the close price, not at the breach.
- Universe of eight tokens whose underlyings exist today (survivorship); pooled samples are also today's names.
- One perp venue (Phoenix) whose own history starts in June 2026; its costs, band and leverage are those of
  Nov-Dec 2026, applied to 2016-2026. Funding is not measured here ([A]).
- Costs, basis and bonus are fixed at today's measurements; the `EXTENDED` and `NIGHT` rows are left out because
  their data start in 2024 or 2026."""),
]

ABS_PATH = re.compile(r"(/Users/|/home/|/private/|/var/folders/|/tmp/|C:\\\\)")


def write(out: Path) -> None:
    nb = nbf.v4.new_notebook()
    nb["cells"] = [nbf.v4.new_markdown_cell(s) if k == "md" else nbf.v4.new_code_cell(s) for k, s in CELLS]
    for i, cell in enumerate(nb["cells"]):
        cell["id"] = f"cell-{i:02d}"                    # nbformat draws random ids: fixed so two runs are identical
    nb["metadata"]["kernelspec"] = {"name": "python3", "display_name": "Python 3 (risk/.venv)", "language": "python"}
    out.parent.mkdir(exist_ok=True)
    nbf.write(nb, out)


def check(path: Path) -> int:
    """Fail if any output of the executed notebook contains an absolute path; drop volatile metadata."""
    nb = json.loads(path.read_text())
    bad = []
    for i, cell in enumerate(nb["cells"]):
        cell.get("metadata", {}).pop("execution", None)
        for o in cell.get("outputs", []):
            if ABS_PATH.search(json.dumps(o)):
                bad.append(i)
    if ABS_PATH.search(json.dumps(nb["metadata"])):
        bad.append(-1)
    path.write_text(json.dumps(nb, indent=1, ensure_ascii=False) + "\n")
    if bad:
        print(f"absolute path in the outputs of cells {bad}", file=sys.stderr)
        return 1
    return 0


def main() -> int:
    if len(sys.argv) == 3 and sys.argv[1] == "--check":
        return check(Path(sys.argv[2]))
    write(Path(__file__).resolve().parents[1] / "notebooks" / "03_backtest.ipynb")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
