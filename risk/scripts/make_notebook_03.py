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

Four regimes on the same history and the same borrowers (design: `docs/backtest.md`, sections 0 and 1):

- **A, flat haircut**: one initial weight per asset class at all times, maintenance 500 bps above, no action before
  a dark period; matched to **C_prog's** average borrowing capacity, the hedge relief its borrowers drew on included.
- **B, session-aware weights, no hedge**: the calibration's weights by row; an account above the next row's limit
  is liquidated before the dark period.
- **C_maint (first spec)**: before a dark period whose weights fall, the keeper hedges to the next row's
  maintenance level; released at the reopen.
- **C_prog (the headline)**: the rules the on-chain program ships (`vigil_risk.backtest.program`): grow when
  below maintenance under the applicable rows, target the initial level after the trade's cost, shrink only with a
  rebuild buffer, margin from a pool of finite cash under a 50% borrowing ceiling, liquidation only in `OPEN`, at
  most to the initial level, with the short trimmed in the same step; and, since 3 Dec, **a keeper's hedge gives
  no new borrowing power** (borrowing is judged on a measure where a short earns the hedged weight only up to the
  owner's floor, zero here), so the hedge goes at the first check where the debt no longer needs it.
- **C_prog_relief (superseded)**: the run of 3 Dec in which the borrower could borrow against the keeper's hedge.
- **C_prog_floor50 (separate experiment)**: an owner who sets a 50% carry floor on purpose.

Out of sample only (2016-01-04 to 2026-11-30, recalibrated every 1 January on an expanding window with the
calibration's own functions, sigma known at the time). This notebook computes nothing new: it reads
`out/backtest/*.csv`, written by `scripts/run_backtest.py`, and draws the figures (`figures/20_*` to `28_*`)."""),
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
COL = {"A": "#eb6834", "A_asset": "#b65a2e", "A_table": "#d99a6c", "A_relief": "#a14a1f", "B": "#2a78d6",
       "C_maint": "#8f9a3a", "C_maint_p0": "#6b7330", "C_prog": "#1baf7a", "C_prog_p0": "#0d7a54",
       "C_prog_relief": "#9ab8ad", "C_prog_relief_p0": "#7a9a8f", "C_prog_floor50": "#c2a400",
       "C_prog_keeper_missed": "#8a5cd6",
       "ink": "#0b0b0b", "ink2": "#52514e", "grid": "#e4e3df", "surface": "#fcfcfb"}
plt.rcParams.update({"figure.facecolor": COL["surface"], "axes.facecolor": COL["surface"], "axes.edgecolor": COL["ink2"],
                     "axes.labelcolor": COL["ink"], "xtick.color": COL["ink2"], "ytick.color": COL["ink2"],
                     "axes.grid": True, "grid.color": COL["grid"], "grid.linewidth": 0.6, "axes.spines.top": False,
                     "axes.spines.right": False, "font.size": 9, "lines.linewidth": 2, "savefig.dpi": 160})
def save(fig, name): fig.savefig(FIG / name, bbox_inches="tight", metadata={"Software": None})
print("out of sample", meta["oos"], "| burn-in", meta["burn_in"], "|", meta["recalibration"])
print("A's flat weight, matched to C_prog's borrowing capacity:", {k: meta["flat_class"][k] for k in ("NVDAx", "SPYx")})
print("  A_relief, matched to the superseded C_prog_relief (hedge relief included):", {k: meta["flat_relief_class"][k] for k in ("NVDAx", "SPYx")})
print("  matched to the weight table alone (the first receipt):", {k: meta["flat_table_class"][k] for k in ("NVDAx", "SPYx")})
print("C_prog pool: deposits", meta["pool_mult"], "x the book's collateral, borrowing ceiling", meta["pool_ceiling"])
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
each row (weekday, `WEEKEND`, `EVENT`), plus the hedge relief the max borrower could borrow against (zero under
the rule of 3 Dec; the shorts' relief in the superseded C_prog_relief). A's flat weight equals that average."""),
("code", """cap, capm = rd("capacity.csv"), rd("capacity_monthly.csv")
print(cap)
fig, ax = plt.subplots(1, 2, figsize=(11, 3.2), sharey=True)
for a, tok in zip(ax, ("NVDAx", "SPYx")):
    d = capm.filter(pl.col("token") == tok)
    a.plot(d["date"], d["weekday_t0_init"], color="#2a78d6", lw=1.2, label="weekday row, initial")
    a.plot(d["date"], d["weekend_t0_maint"], color="#eb6834", lw=1.2, ls=":", label="WEEKEND row, maintenance")
    a.plot(d["date"], d["weekend_t0_init"], color="#eb6834", lw=1.2, label="WEEKEND row, initial")
    if tok != "SPYx": a.plot(d["date"], d["event_t0_init"], color="#8a5cd6", lw=1.2, label="EVENT row, initial")
    a.plot(d["date"], d["capacity"], color=COL["ink"], lw=1.6, label="capacity (hour-weighted)")
    a.axhline(meta["flat_class"][tok], color=COL["A"], ls="--", lw=1.2, label="A, flat (C_prog's capacity)")
    a.set_title(f"{tok}: tier-0 weights, monthly mean"); a.set_ylim(0, 1)
ax[0].legend(fontsize=7); fig.suptitle("21  Session-aware weights out of sample, and the flat weight of A", x=0.01, ha="left")
save(fig, "21_weights_over_time.png")"""),
("md", """## 3. Headline at equal capacity (single-asset book)

`C_maint`, `C_prog`, `C_prog_relief` and `C_prog_floor50` with a 1% keeper miss at each protective check; the `_p0`
rows never miss. `hedged_closes` = closes at which the max borrower holds a short. Rates are per
year of trading loans outstanding. `utilisation` = average trading debt over collateral.
`hedge_cost_ex_settle` leaves out the closing legs forced by the end of each monthly cohort (a C_prog hedge that
would otherwise stay open)."""),
("code", """cols = ["regime", "behaviour", "bad_debt_events", "bad_debt_usd", "worst_usd", "bad_debt_per_loan_year", "utilisation",
        "liquidations", "pre_dark_sales", "seized_usd_per_year", "hedges", "hedge_shrinks", "hedged_closes", "hedges_full_not_enough",
        "borrows_capped", "hedge_cost_per_loan_year", "hedge_cost_ex_settle_per_loan_year",
        "margin_over_loans_peak", "margin_over_loans_avg_time", "shorts_liquidated", "keeper_misses", "lender_net_return"]
core = ["A", "A_asset", "A_table", "A_relief", "B", "C_maint", "C_maint_p0", "C_prog", "C_prog_p0", "C_prog_relief",
        "C_prog_relief_p0", "C_prog_floor50"]
print(head.filter(pl.col("regime").is_in(core)).select(cols).sort("behaviour", "regime"))
print(boot)
print(diff)
for r in diff.iter_rows(named=True):
    if not r["distinguishable"] and abs(r["difference"]) > 0:
        print(f"NOT DISTINGUISHABLE at 95%: {r['pair']}: {r['difference']*100:+.3f}% a year [{r['ci95_lo']*100:+.3f}, {r['ci95_hi']*100:+.3f}]")"""),
("code", """grid = rd("flat_grid.csv").filter(pl.col("behaviour") == "max").sort("flat_weight")
fig, ax = plt.subplots(figsize=(6.4, 3.8))
ax.plot(grid["utilisation"] * 100, grid["bad_debt_per_loan_year"] * 100, "o-", color=COL["A"], lw=1.2, ms=3,
        label="A, flat grid 40% to 90%")
for lab in ("A", "A_relief", "B", "C_maint", "C_prog", "C_prog_relief", "C_prog_floor50"):
    r = head.filter((pl.col("regime") == lab) & (pl.col("behaviour") == "max")).row(0, named=True)
    b = boot.filter(pl.col("label") == f"{lab}|max").row(0, named=True)
    ax.errorbar(r["utilisation"] * 100, r["bad_debt_per_loan_year"] * 100,
                yerr=[[100 * (b["bad_debt_per_loan_year"] - b["ci95_lo"])], [100 * (b["ci95_hi"] - b["bad_debt_per_loan_year"])]],
                fmt="s", color=COL[lab], capsize=3, label=f"{lab} (95% year bootstrap)")
ax.set_xlabel("utilisation: trading debt / collateral, %"); ax.set_ylabel("bad debt, % of loans a year")
ax.set_ylim(bottom=-0.05); ax.legend(fontsize=7)
ax.set_title("22  Max borrower: bad debt against how much is lent", loc="left")
save(fig, "22_flat_frontier.png")"""),
("code", """labs = ("A", "B", "C_maint", "C_prog", "C_prog_relief")
yr = rd("yearly.csv").filter(pl.col("label").is_in([f"{r}|max" for r in labs]))
fig, ax = plt.subplots(figsize=(8, 3.2))
yrs = sorted(yr["year"].unique().to_list())
for k, lab in enumerate(labs):
    d = {r["year"]: r for r in yr.filter(pl.col("label") == f"{lab}|max").iter_rows(named=True)}
    ax.bar(np.array(yrs) + (k - 2) * 0.16, [100 * d[y]["bad_debt_usd"] / d[y]["loan_years"] if y in d and d[y]["loan_years"] else 0 for y in yrs],
           width=0.16, color=COL[lab], label=lab)
ax.set_ylabel("bad debt, % of loans"); ax.legend(fontsize=7)
ax.set_title("23  Bad debt by year, max borrower (the blocks of the bootstrap)", loc="left")
save(fig, "23_bad_debt_by_year.png")"""),
("md", """## 4. The weekend question

For every close before a weekend, a holiday or an earnings night: an account whose debt is exactly the weekday
initial limit at that close (no hedge, $50,000). Is it below maintenance under the next row (the program's trigger)
and, if so, what hedge restores the initial level? `gaps_beyond_cushion` counts the intervals whose gap was larger
than `1 - debt / value` (an unhedged borrower at the limit under water). The `C_prog_*` and `C_prog_relief_*`
columns are the max-borrower runs at the same closes (`_before`) and at the close of the reopening day (`_after`)."""),
("code", """wq = rd("weekend_question.csv")
print(wq.select("kind", "token", "checks", "share_hedged_at_limit", "hedged_frac_mean_when_hedged", "full_not_enough",
                "weekday_init_over_v_median", "next_maint_over_v_median", "next_init_over_v_median", "headroom_over_v_median",
                "cushion_to_bad_debt_median", "worst_gap", "gaps_beyond_cushion", "gaps_beyond_next_maint"))
print(wq.select("kind", "token", *[f"{t}_{c}" for t in ("C_prog", "C_prog_relief") for c in ("share_hedged_before",
      "hedged_frac_before", "hedges_grown_before", "trading_debt_over_v_before", "share_hedged_after", "hedged_frac_after")]))
fig, ax = plt.subplots(1, 2, figsize=(11, 3.4))
toks = wq["token"].unique(maintain_order=True).to_list()
for k, kind in enumerate(("weekend/holiday", "earnings")):
    d = {r["token"]: r for r in wq.filter(pl.col("kind") == kind).iter_rows(named=True)}
    x = np.arange(len(toks)) + (k - 0.5) * 0.38
    ax[0].bar(x, [100 * (d[t]["share_hedged_at_limit"] if t in d else np.nan) for t in toks], 0.38,
              color=["#eb6834", "#8a5cd6"][k], label=kind)

for a in ax: a.set_xticks(range(len(toks))); a.set_xticklabels(toks, rotation=25, fontsize=7)
ax[0].set_ylabel("% of pre-dark checks hedged"); ax[0].legend(fontsize=7)
ax[0].set_title("28  At the weekday limit: hedged before the dark?", loc="left")
d = {r["token"]: r for r in wq.filter(pl.col("kind") == "weekend/holiday").iter_rows(named=True)}
x = np.arange(len(toks))
for j, (col, lab) in enumerate((("C_prog_share_hedged_before", "C_prog, Friday close"), ("C_prog_share_hedged_after", "C_prog, Monday close"),
                                ("C_prog_relief_share_hedged_before", "C_prog_relief, Friday close"),
                                ("C_prog_relief_share_hedged_after", "C_prog_relief, Monday close"))):
    ax[1].bar(x + (j - 1.5) * 0.2, [100 * (d[t][col] or 0.0) for t in toks], 0.2,
              color=[COL["C_prog"], COL["C_prog_p0"], COL["C_prog_relief"], COL["C_prog_relief_p0"]][j], label=lab)
ax[1].legend(fontsize=6); ax[1].set_ylabel("% of closes with a short, max borrower")
ax[1].set_title("around weekends, in the runs", loc="left")
save(fig, "28_weekend.png")"""),
("md", "## 5. The worst events, per regime"),
("code", """print(rd("worst_events.csv").select("label", "date", "account", "phase", "reason", "bad_debt_usd", "bad_debt_over_account_loan",
                                   "bad_debt_over_book_loans", "gap", "before"))"""),
("md", """## 6. Named episodes

Fresh $50,000 accounts, max borrower, opened at the open of the trading day before the event so that every regime
starts from the same state; `C_prog_keeper_missed` is the program with the keeper missing every check."""),
("code", """ep = rd("episodes.csv")
for name in ep["episode"].unique(maintain_order=True).to_list():
    print("\\n" + name)
    print(ep.filter(pl.col("episode") == name).select("label", "account", "trading_debt_over_collateral_after_prev_close",
          "hedge_margin_over_collateral", "prev_close_action", "sold_at_prev_close_usd", "hedge_frac", "gap", "open_outcome",
          "seized_at_open_usd", "bad_debt_usd", "short_liquidated", "collateral_after_open_close_usd"))"""),
("code", """agg = (ep.group_by("episode", "label", maintain_order=True)
       .agg(pl.col("bad_debt_usd").sum(), pl.col("collateral_after_open_close_usd").sum(), pl.len().alias("n")))
names = agg["episode"].unique(maintain_order=True).to_list()
labs = ["A", "B", "C_maint", "C_prog", "C_prog_relief", "C_prog_keeper_missed"]
fig, ax = plt.subplots(1, 2, figsize=(12, 3.6))
for k, lab in enumerate(labs):
    d = {r["episode"]: r for r in agg.filter(pl.col("label") == lab).iter_rows(named=True)}
    x = np.arange(len(names)) + (k - 2.5) * 0.14
    ax[0].bar(x, [d[n]["bad_debt_usd"] if n in d else 0.0 for n in names], width=0.14, color=COL[lab], label=lab)
    ax[1].bar(x, [d[n]["collateral_after_open_close_usd"] / (50_000 * d[n]["n"]) * 100 if n in d else np.nan for n in names],
              width=0.14, color=COL[lab])
for a in ax:
    a.set_xticks(range(len(names))); a.set_xticklabels([n.split(":")[0][:28] for n in names], rotation=25, ha="right", fontsize=7)
ax[0].set_ylabel("bad debt, USD"); ax[1].set_ylabel("collateral kept after the event, % of $50k")
ax[0].legend(fontsize=7); fig.suptitle("24  Named episodes, fresh accounts", x=0.01, ha="left")
save(fig, "24_episodes.png")"""),
("md", """## 7. Hedges: cost to the borrower, and the pool

Cost = both perp legs (worst measured pass, interpolated by size, plus the 3.5 bps taker fee) + funding (0 in the
base case [A]) + interest on the hedge margin, as an annual percentage of the trading loan. The margin is pool
USDC: `margin_over_loans_*` is the margin outstanding over the trading loans of the book, per close. C_prog's pool:
lenders' deposits of 2 x the book's collateral at each monthly cohort [A], ordinary borrowing stops at 50%
utilisation, the margin may use any cash that exists."""),
("code", """print(head.filter(pl.col("regime").is_in(["C_maint", "C_maint_p0", "C_prog", "C_prog_p0", "C_prog_relief", "C_prog_floor50"])).select("regime", "behaviour", "hedges",
      "hedge_shrinks", "mean_hedge_notional", "hedge_open_cost", "hedge_close_cost", "hedge_close_cost_settle", "funding_usd",
      "margin_interest_usd", "hedge_cost_per_loan_year", "hedge_cost_ex_settle_per_loan_year", "margin_topups",
      "hedges_margin_limited", "hedges_refused", "borrows_capped", "hedged_closes", "hedge_relief_per_dollar",
      "margin_over_loans_peak", "peak_date", "margin_over_loans_avg_time"))
pools = rd("pool.csv"); print(pools)"""),
("code", """pm = rd("pool_monthly.csv")
oth = rd("sensitivity_other.csv")
pg = oth.filter(pl.col("regime").str.starts_with("pool_")).sort("regime")
fig, ax = plt.subplots(1, 2, figsize=(11, 3.4))
ax[0].plot(pm["date"], pm["margin_over_trading_max"] * 100, color=COL["C_prog"], lw=1.2, label="margin / trading loans, monthly max")
ax[0].plot(pm["date"], pm["utilisation_max"] * 100, color=COL["ink2"], lw=1.2, label="pool utilisation, monthly max")
ax[0].axhline(meta["pool_ceiling"] * 100, color=COL["A"], ls="--", lw=1.0, label="borrowing ceiling")
ax[0].set_ylabel("%"); ax[0].legend(fontsize=7); ax[0].set_title("27  C_prog, max borrower, single-asset book", loc="left")
x = np.arange(pg.height)
ax[1].bar(x, pg["bad_debt_per_loan_year"] * 100, 0.6, color=COL["C_prog"])
for xi, (bd, ut) in enumerate(zip(pg["bad_debt_per_loan_year"], pg["utilisation"])):
    ax[1].text(xi, bd * 100, f"util. {ut:.0%}", ha="center", va="bottom", fontsize=7, color=COL["ink2"])
ax[1].set_ylabel("bad debt, % of loans a year")
ax[1].set_xticks(x); ax[1].set_xticklabels([r.replace("pool_", "").replace("_P", "") for r in pg["regime"]], rotation=25, fontsize=7)
ax[1].set_title("pool: deposits / collateral (m), ceiling (c)", loc="left")
save(fig, "27_pool.png")"""),
("md", "## 8. Sensitivity: keeper misses and the model-risk margin"),
("code", """kp = rd("sensitivity_keeper.csv"); print(kp)
kap = rd("sensitivity_kappa.csv"); print(kap)
fig, ax = plt.subplots(1, 2, figsize=(11, 3.4))
# the mean can lie outside the 5-95% range of the seeds (one seed with a large event): range and mean drawn apart
ax[0].vlines(kp["p_miss"], kp["p05"] * 100, kp["p95"] * 100, color=COL["C_prog"], lw=4, alpha=0.35,
             label="C_prog, 5-95% over 20 seeds")
ax[0].plot(kp["p_miss"], kp["bad_debt_per_loan_year_mean"] * 100, "o-", color=COL["C_prog"], label="C_prog, mean over seeds")
for lab in ("A", "B", "C_maint"):
    v = head.filter((pl.col("regime") == lab) & (pl.col("behaviour") == "max"))["bad_debt_per_loan_year"][0] * 100
    ax[0].axhline(v, color=COL[lab], ls="--", lw=1.2, label=lab)
ax[0].set_xscale("symlog", linthresh=0.01); ax[0].set_xlabel("probability the keeper misses a protective check")
ax[0].set_ylabel("bad debt, % of loans a year"); ax[0].legend(fontsize=7)
ax[0].set_title("25  Keeper misses", loc="left")
for reg in ("A", "B", "C_maint", "C_prog"):
    d = kap.filter(pl.col("regime") == reg).sort("kappa_mult")
    ax[1].plot(d["kappa_mult"], d["bad_debt_per_loan_year"] * 100, "o-", color=COL[reg], label=f"{reg}")
ax[1].set_xlabel("kappa, multiple of the policy values (1 = 500/250 bps unhedged)"); ax[1].set_ylabel("bad debt, % of loans a year")
ax[1].legend(fontsize=7); ax[1].set_title("26  Model-risk margin (A matched to the table)", loc="left")
save(fig, "25_26_sensitivity.png")"""),
("code", """print(oth.select("regime", "bad_debt_events", "bad_debt_usd", "worst_usd", "bad_debt_per_loan_year",
      "liquidations", "pre_dark_sales", "hedges", "hedges_margin_limited", "hedges_refused", "borrows_capped",
      "hedge_cost_per_loan_year", "shorts_liquidated", "keeper_misses", "utilisation"))"""),
("md", "## 9. Two-asset accounts, gaps beyond the calibration window, the intraday experiment"),
("code", """print(rd("pairs.csv").filter(pl.col("regime").is_in(core)).select("regime", "behaviour", "bad_debt_events", "bad_debt_usd",
      "bad_debt_per_loan_year", "liquidations", "hedges", "hedge_cost_per_loan_year", "margin_over_loans_peak"))
print(rd("beyond_window.csv"))
print("intraday (Phoenix minute marks, weekday nights, IN SAMPLE):")
print(rd("intraday_summary.csv"))"""),
("md", """## 10. Limits (details in `docs/backtest.md`)

- Daily grid: no intraday path; weekday nights are treated as dark for every regime (conservative for B and the
  hedges, see the intraday experiment, but it also makes Phoenix liquidate weekday shorts that the program would
  top up overnight); liquidation at the open or the close price, not at the breach; the weekend PRE window is
  evaluated at the close price.
- C_prog leaves out the trading account's cash and its sweep, the pool check of raising a carry floor, open-interest caps, Phoenix
  refusing an order, and the 50-cent withdrawal fee; its lot is $1 of notional, its trade cost the modelled leg
  (the program uses a worst-case allowance).
- Universe of eight tokens whose underlyings exist today (survivorship); pooled samples are also today's names.
- One perp venue (Phoenix) whose own history starts in June 2026; its costs, band and leverage are those of
  Nov-Dec 2026, applied to 2016-2026. Funding is not measured here ([A])."""),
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
