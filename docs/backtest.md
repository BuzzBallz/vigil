# Backtest of the risk model: receipt

Labels: **[E]** executed here, **[R]** read on a source, **[I]** inferred, **[A]** assumption, **[D]** decision.

## 00. No new credit from a keeper's hedge (3 Dec 2026)

### 00.1 What changed and why

Section 0 found that the max borrower borrowed against the hedges the keeper placed to protect it (the program
counted a short at the hedged weight in `C_init`, and `C_init` also bounded borrowing): +1.0 to +4.0 points of
capacity per token. **Rule decided on 3 Dec**: a hedge the program placed to protect an account gives no new
borrowing power. The program keeps three measures:

- maintenance: full hedge relief (unchanged);
- the restoring measure: the initial condition with full relief, which is what the hedge targets and what a
  liquidation restores (unchanged);
- **the borrowing measure** (new): the initial credit in which each position's hedged notional earns the hedged
  weight only up to the floor its **owner** set (`set_hedge_floor`), zero when none is set.

Every owner action that adds risk is judged on the borrowing measure. The simulated borrowers set no floor, so they
can borrow only against the unhedged weights. In the backtest (`program.py`, `SimConfig.borrow_measure="floor"`,
`carry_floor`), the borrower draws against that measure. The keeper calls `rebalance_hedge` at **every** check [D],
so a hedge goes at the first check where the restoring measure no longer needs it (sensitivity: reopenings only, as
in section 0). The owner's floor follows the program: the target is the larger of what health needs and the floor,
and growing to the floor needs no breach.

Labels:
- **`C_prog`** is now this rule, the program as it was to ship. (It did: the binary deployed on mainnet on 4 Dec,
  `deploy-4fAngP3K…`, was built after this rule, commit `0c98e4a`.)
- **`C_prog_relief`** is section 0's run (borrowing against the keeper's hedge, **superseded**). It reproduces the
  committed `C_prog` rows exactly: all three borrowers, with and without keeper misses, and the two-asset accounts
  (byte comparison of the CSV rows; also a test at 12 significant digits).
- **`C_prog_floor50`** is a separate experiment: an owner who sets a 50% carry floor on purpose (0.6).

**A re-matched.** C_prog's borrowers draw on no hedge relief, so C_prog's capacity is the weight table's, and A
falls back to the first receipt's match:
- single names: 84.65% (A_relief, matched to C_prog_relief: 87.33%, so 2.68 points lower);
- ETFs: 88.89% (90.04%, 1.15 lower).

Per token (`A_asset`):

| | NVDAx | TSLAx | AAPLx | GOOGLx | METAx | MU-BP | SPYx | QQQx |
|---|---|---|---|---|---|---|---|---|
| A_asset, % | 84.07 | 81.94 | 85.34 | 87.10 | 84.89 | 84.56 | 89.94 | 87.84 |
| change, points | -3.06 | -4.00 | -1.73 | -1.74 | -2.29 | -3.27 | -0.95 | -1.36 |

`A` and `A_table` are now the same runs.

### 00.2 Where the new rule is worse, or not distinguishable (read this first) [E]

Single-asset book, max borrower, 1% keeper miss, 2016-01-04 to 2026-11-30.

1. **Against the superseded run it is not better on bad debt; it is slightly worse, and distinguishably so.**
   0.0398% against 0.0384% a year, a difference of +0.0014 points [+0.000001, +0.0039] (0.1% of resamples below
   zero). The rate rests on 5 events against 4. The extra event is $46 (TSLAx 2020-12-31): a sale before the New
   Year holiday that even a full hedge could not prevent.
2. **The hedge is no cheaper and stays on as often.**
   - Hedge cost: 6.91% of the loan a year (5.02% without the cohort-end legs), against 6.63% (4.67%).
   - Shrinks: 2,115 against 1,043.
   - Shorts liquidated by Phoenix: 196 against 120.
   - The max borrower holds a short at 49.1% of closes (10,767 of 21,936), against 50.0%.

   The rule removes the borrowing, not the hedges (00.4 explains why).
3. **No longer distinguishable from A.** With A back at 84.65%: -0.413% [-1.021, +0.011] (97.0% of resamples
   below zero). Against A_relief, section 0 found -0.754% [-1.527, -0.179].
4. **Sigma republished monthly:** 0.125% a year (10 events, worst $1,663), against 0.041% for the superseded run
   (B: 0.144%).
5. **Unchanged from section 0, against A and B:**
   - hedge cost and pool margin (A and B: none);
   - 78 forced sales before a dark period (A: 0);
   - worst single event $1,202 (MU-BP 2025-04-03; B's worst is $976);
   - NVDA's Friday of 2026-11-20: $862 of bad debt (B $635, A no bad debt now);
   - synthetic 1.5x weekend: $27,406 (B $25,946, A $25,710);
   - keeper missing every check: 0.99% (A 0.45%, B 0.13%);
   - keeper down on the five bad weeks: 0.33%.

Better than the superseded run: 284 liquidations (287), 78 sales before a dark period (86), 315 capped borrows
(481), pool margin peak 31.9% of trading loans (35.3%), mean 6.37% (6.58%).

### 00.3 Headline (single-asset book, max borrower) [E]

| max borrower | bad debt per loan-year [95%] | events, total | worst | forced sales before a dark period | liquidations | seized per account-year | hedges grown (shrunk) | hedge cost, % of loan a year (without cohort-end legs) | closes with a short | pool margin / loans: peak, mean | pool utilisation: peak, mean | borrows capped | shorts liquidated by Phoenix | utilisation | lender net |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| A (= A_table, 84.65% / 88.89%) | 0.453% [0.049, 1.044] | 18, $13,541 | $6,147 | 0 | 1,400 | $243,053 | 0 | 0 | 0% | 0, 0 | | | | 86.6% | 11.55% |
| A_relief (87.33% / 90.04%) | 0.792% [0.236, 1.556] | 47, $22,960 | $7,544 | 0 | 1,412 | $282,728 | 0 | 0 | 0% | 0, 0 | | | | 88.9% | 11.21% |
| B | 0.130% [0.043, 0.245] | 19, $2,979 | $976 | 1,158 | 2,247 | $419,450 | 0 | 0 | 0% | 0, 0 | | | | 88.5% | 11.87% |
| C_maint (first spec) | 0.146% [0.075, 0.233] | 21, $4,208 | $976 | 4 | 1,457 | $298,288 | 1,365 (0) | 2.70% | 6.2% | 19.4%, 0.88% | | | 0 | 89.1% | 11.86% |
| **C_prog (rule of 3 Dec)** | **0.0398% [0.0002, 0.117]** | 5, $1,496 | $1,202 | 78 | 284 | $71,337 | 1,380 (2,115) | 6.91% (5.02%) | 49.1% | 31.9%, 6.37% | 57.6%, 45.3% | 315 | 196 | 89.9% | 11.97% |
| C_prog_relief (superseded) | 0.0384% [0.00005, 0.116] | 4, $1,450 | $1,202 | 86 | 287 | $71,749 | 1,285 (1,043) | 6.63% (4.67%) | 50.0% | 35.3%, 6.58% | 57.6%, 45.7% | 481 | 120 | 90.1% | 11.97% |
| C_prog_floor50 (experiment, 0.6) | 0.0115% [0.000, 0.033] | 2, $440 | $398 | 83 | 251 | $61,178 | 2,146 (915) | 6.90% (4.66%) | 99.9% | 34.9%, 9.43% | 58.8%, 47.6% | 2,200 | 301 | 90.2% | 12.00% |

Without keeper misses:
- C_prog: 0.0397% [0.0002, 0.117], 5 events, 280 liquidations, 80 sales before a dark period, cost 6.98% (5.09%),
  49.4% of closes hedged;
- C_prog_relief: 0.0383% [0.00005, 0.115].

C_prog's pool (m = 2, singles): margin peak $90,849 (2020-04-29), mean $17,999, cash never below 42% of the pool,
no hedge limited by cash.

Other borrowers:
- `frac80`: C_prog and C_prog_relief identical on risk (no bad debt, 1 liquidation, 101 hedges); cost 0.469%
  against 0.468%; a short at 99 closes against 102.
- `frac50`: identical (2 hedges, no bad debt).

Two-asset accounts (max borrower):

| | bad debt | events, total | liquidations | hedge cost | margin peak |
|---|---|---|---|---|---|
| C_prog | 0.0072% | 2, $102 | 106 | 5.22% | 54.7% |
| C_prog_relief | 0.0072% | 2, $102 | 100 | 5.01% | 56.7% |
| A (= A_table) | 0.094% | | | | |
| B | 0.026% | | | | |
| C_maint | 0.020% | | | | |
| C_prog_floor50 | 0 | | 81 | 5.21% | 76.1% |

### 00.4 Why the hedges do not go away

The keeper hedges a max borrower once a breach puts it below maintenance. When hedged, the median hedge is 96.5% of
the position (10th percentile 51%) and lasts a median 12 closes.

A short of `H` on a position `V` changes the restoring excess by `x (w V - H) + x H (w_hedged - w)` over a move
`x`. Above `H / V = w / (w + 1 - w_hedged)` (about 94% at the weekday weights) a **rally lowers it**: the short
loses the whole rise and the collateral gains only its weight. Such a hedge is not released by a recovery, only by a
fall, by a liquidation, or by the borrower's repayment.

Of 921 releases in the run:
- 797 come from the end of a monthly cohort;
- 124 come from the keeper (81 at an open, 43 at a close), against 94 in the superseded run.

So the rule stops the borrowing (the borrowing measure's relief is 0 by construction; it was 2.3 points in the
superseded run) without changing how long the hedges stay on.

### 00.5 The weekend and earnings question [E]

Before the interval: unchanged, as it should be.
- The static check (a borrower exactly at the weekday limit) never triggers before 4,755 weekend and holiday
  closes, and triggers before all 312 earnings nights (0.5).
- In the runs, the max borrower holds a short at the close before a weekend or holiday on 2,648 of 4,755 closes
  (55.7%; superseded 2,681, 56.4%), at 82% to 92% of the position.
- It holds one before 309 of 312 earnings nights (309 superseded).
- Hedges grown at those closes: 621 before weekends (581) and 233 before earnings (229).

After the interval (close of the reopening day): it differs, but only marginally.
- Weekends and holidays: 48.6% of reopening closes hedged (superseded 49.3%).
- Earnings: 71.5% (72.8%).
- By token after weekends: 32.9% (SPYx) to 61.5% (TSLAx), against 33.1% to 62.2%.

The reason is 00.4: what is still hedged after the reopening is mostly a near-full hedge that the rule cannot free
on a rally.

### 00.6 Experiment: a 50% carry floor set by the owner [E]

The owner sets `set_hedge_floor(5,000)` on every position at each cohort.
- The short earns the hedged weight up to half the position, so the max borrower borrows 0.95 x 50% + w x 50%
  (2.65 points of capacity, time-weighted).
- The floor's hedge is placed at the first check, so the cohort's first draw is unhedged.

What it buys (max borrower, against C_prog):
- bad debt 0.0115% against 0.0398%: -0.028% [-0.115, +0.029], **not distinguishable** (2 events against 5);
- against A_table: -0.441% [-1.027, -0.034]; against B: -0.118% [-0.235, -0.029];
- 251 liquidations (284) and $61,178 seized per account-year ($71,337). An account-year is one account held for one year: the
  out-of-sample run holds 87.2 of them.

What it costs (max borrower):
- 6.90% of the loan a year (4.66% without cohort-end legs). The loan is larger (utilisation 90.2% against 89.9%),
  and a short is held at 99.9% of closes;
- pool margin mean 9.4% of loans (peak 34.9%);
- 2,200 borrows capped by the ceiling (315);
- 301 shorts liquidated by Phoenix (196).

For the `frac80` borrower it removes the one liquidation in eleven years and costs **5.48% of the loan a year**
(C_prog: 0.47%), with margin up to 70% of loans. Two-asset accounts: no bad debt, 81 liquidations, 5.21% a year.
The voluntary floor buys borrowing power and a small, not distinguishable reduction of losses, at the price of a
permanent hedge.

### 00.7 Pairwise differences (bad debt per loan-year, max borrower, year block bootstrap, 95%) [E]

| pair | difference | 95% interval | resamples below zero | distinguishable |
|---|---|---|---|---|
| C_prog - A (= A_table) | -0.413% | [-1.021, +0.011] | 97.0% | **no** |
| C_prog - A_asset | -0.408% | [-1.022, +0.011] | 96.5% | **no** |
| C_prog - B | -0.090% | [-0.160, -0.034] | 100% | yes |
| C_prog - C_maint | -0.106% | [-0.170, -0.056] | 100% | yes |
| C_prog - C_prog_relief | +0.0014% | [+0.000001, +0.0039] | 0.1% | yes (worse) |
| C_prog (no miss) - B | -0.090% | [-0.160, -0.034] | 100% | yes |
| C_prog (no miss) - C_maint (no miss) | -0.075% | [-0.122, -0.035] | 100% | yes |
| C_prog (no miss) - C_prog_relief (no miss) | +0.0014% | [+0.000001, +0.0039] | 0% | yes (worse) |
| C_prog_relief - A_relief | -0.754% | [-1.527, -0.179] | 100% | yes |
| C_prog_relief - A_table | -0.414% | [-1.022, +0.009] | 97.1% | no |
| C_prog_floor50 - C_prog | -0.028% | [-0.115, +0.029] | 76.6% | no |
| B - A | -0.323% | [-0.923, +0.102] | 89.0% | no |
| C_maint - A | -0.307% | [-0.855, +0.082] | 91.1% | no |

For `frac80` and `frac50` every difference is zero or not distinguishable.

### 00.8 Sensitivities and episodes (C_prog, max borrower) [E]

**Keeper miss** (20 seeds each):

| miss rate | bad debt, mean | 5-95% over seeds | worst event |
|---|---|---|---|
| 0 | 0.0397% | | |
| 1% | 0.0416% | 0.0371 to 0.0399 | $1,714 |
| 5% | 0.072% | 0.038 to 0.256 | $8,074 |
| 25% | 0.193% | 0.069 to 0.350 | |
| 100% | 0.988% (40 events) | | |

**Other:**
- keeper calls only at reopenings: 0.0395%, cost 6.69%, 49.6% of closes hedged;
- liquidator before the keeper in OPEN: 0.098%, 1,235 liquidations;
- funding paid 20%: cost 15.9%; funding received 16%: cost -0.11%;
- kappa 0 / 0.5 / 1 / 1.5 / 2: 1.57 / 0.206 / 0.040 / 0.030 / 0.033%.

**Pool:**

| deposits / collateral, ceiling | bad debt | utilisation | notes |
|---|---|---|---|
| 1.0, 50% | 0.055% | 50.0% | |
| 1.5, 50% | 0.069% | | |
| 3.0, 50% | 0.0398% | | identical to an unlimited pool |
| 1.0, 90% | 0.087% | | 25 hedges limited by cash, 9 refused; superseded run 0.141% |
| 1.0, 100% | 0.040% | | |

**Named episodes:**
- **Identical to C_prog_relief in every named episode.** Fresh accounts opened the day before have no time to borrow
  against a hedge.
- A, now at 84.65%, reproduces the first receipt's A_class:
  - weekend 2020-03-13 to 16: $48 of bad debt;
  - META 2022-10-27: $6,007;
  - TSLA 2020-09-08: keeps $3,838;
  - NVDA 2024-08-05: keeps $12,219;
  - NVDA 2026-11-23: keeps $9,449, no bad debt;
  - synthetic: $25,710.
- C_prog:
  - $0 and $315,060 kept on the 2020-03 weekend;
  - META $0, keeps $37,189;
  - NVDA 2023 keeps $62,860;
  - TSLA 2020 keeps $40,988;
  - NVDA 2024 keeps $20,664;
  - NVDA 2026-11-23: $862 of bad debt;
  - synthetic $27,406.

### 00.9 Limits of this section

- Everything in 0.9 applies.
- The keeper calling at every check is a decision [D] that matches "released at the first check where the
  restoring measure no longer needs it". At reopenings only, the results barely change (00.8).
- The borrowing measure keeps the hedge account's equity `E` (margin and the short's profit or loss), as the
  program's other measures do [A]. Only the hedged weight is capped at the floor.
- The floor experiment does not model `set_hedge_floor`'s check that the pool can lend the whole margin when the
  floor is raised. Its 2,200 capped borrows show the pool under strain.
- The near-full hedges of 00.4 end at the monthly cohort boundary in this design. In a longer-lived account they
  would last longer, and so would their cost.

### 00.10 Receipts and files [E]

```
cd risk && uv sync
uv run python scripts/run_backtest.py     # stage 1: 91 C_prog runs; stage 2: 77 runs; tables, notebook 03, figures
uv run pytest
```

Two consecutive runs of the final code (3 Dec, about 01:00 and 01:06 Paris):

```
run E  exit 0  real 310 s  backtest_outputs_sha256 0e3240e438795ab60f471eefacf501152fa65c40a247bc8f96d0a29392520819
run F  exit 0  real 381 s  backtest_outputs_sha256 0e3240e438795ab60f471eefacf501152fa65c40a247bc8f96d0a29392520819
diff -r of risk/out/backtest (22 CSV files, summary.md, inputs.json), notebooks/03_backtest.ipynb and
        figures/20 to 28: identical
risk-params.json  SHA-256 d3347e0b9f015cc41c744699d8f0379fb1549d1ad40a3eceb5f4323aba3aa048 before and after
C_prog_relief rows (max, frac80, frac50, with and without misses; pairs) == the committed C_prog rows, byte for byte
$ uv run pytest
162 passed                                                                  (exit 0)
  new: tests/test_backtest_prog.py 8, tests/test_backtest_data.py 1; the 153 earlier tests unchanged
```

New tests:
- `tests/test_backtest_prog.py`, 8:
  - after Tuesday's in-session hedge every draw stays within the unhedged initial credit; positive control: the
    superseded run draws $100+ beyond it after a +1% open;
  - on a stepped rally the keeper only shrinks and the borrower cannot draw while the hedge is needed;
  - with no cost or interest, the weekend hedge goes to zero at Monday's open and the debt never exceeds the
    unhedged limit;
  - a 50% floor allows borrowing up to the floor's relief (43,750 on $50,000) and not beyond (an 80% hedge still
    counts 50%), never shrinks below the floor, and grows to it without a breach;
  - accounting identity, pool reconciliation and determinism on a shared pool, with and without a floor, for two
    borrowers (4);
  - no look-ahead.
- `tests/test_backtest_data.py`, 1: the superseded run reproduces the committed C_prog figures at 12 significant
  digits on the real data; positive control: the new rule does not.

Files changed:
- `risk/src/vigil_risk/backtest/program.py`: borrowing measure, carry floor;
- `risk/src/vigil_risk/backtest/engine.py`: `borrow_measure`, `carry_floor` in the config;
- `risk/scripts/run_backtest.py`, `risk/scripts/make_notebook_03.py`;
- `risk/tests/test_backtest_prog.py`, `risk/tests/test_backtest_data.py`;
- regenerated: `risk/out/backtest/*`, `risk/notebooks/03_backtest.ipynb`, `risk/figures/20` to `28`;
- this file.

What changed in the outputs:
- headline, bootstrap, episodes, pool and weekend tables gain the C_prog_relief, A_relief and C_prog_floor50 rows;
- `weekend_question.csv` has before and after columns for both runs;
- `capacity.csv` adds both reliefs;
- `sensitivity_other.csv` replaces "shrink at every check" with "shrink at reopenings only";
- figures: 22 and 23 add C_prog_relief (22 also A_relief and the floor run), 24 adds C_prog_relief, 28's right panel
  compares the two runs around weekends.

`risk-params.json` is untouched.

---

Section 0 below is the receipt of the superseded run (3 Dec, first part of the day). Where it says **C_prog** it
means **C_prog_relief**, and its **A** (87.33% / 90.04%) is today's **A_relief**.

## 0. C as the program applies it (3 Dec 2026)

### 0.1 What changed and why

The first receipt (sections 1 to 11 below, 2 Dec, kept as history) measured rule C as the first design wrote it:
before a dark period, hedge to the next row's **maintenance** level, release at the reopen, sell before the dark
when no hedge suffices. The program, finished since, does something else (`docs/hedge.md`, `docs/recovery.md`,
`docs/contracts/program-interface.md`): it hedges to the **initial** level after the trade's cost, keeps the hedge
until a shrink leaves a rebuild buffer, posts per-row margin from a pool with finite cash under a 50% borrowing
ceiling, never liquidates outside `OPEN`, and in `OPEN` hedges first and then liquidates at most to the initial
level, trimming the short in the same step. A table of a rule the program does not run cannot back the project's
claims, so the headline regime is now **`C_prog`**, the program's rules on the daily grid
(`risk/src/vigil_risk/backtest/program.py`, section 0.8 rule by rule). The old C is kept as **`C_maint` (first
spec)**; A and B are unchanged.

A is re-matched to **C_prog's** borrowing capacity. C_prog's capacity is the weight table's hour-weighted capacity
(the same as C's) **plus the hedge relief its max borrower actually drew on**: the program counts a short's slice at
the hedged weight in `C_init`, and the max borrower borrows against it. Time-weighted, that relief is +1.7 to +4.0
points per token (NVDAx +3.06, TSLAx +4.00, MU-BP +3.27, METAx +2.29, AAPLx +1.73, GOOGLx +1.74, SPYx +0.95, QQQx
+1.36). A's flat weight therefore rises from 84.65% to **87.33%** (single names) and from 88.89% to **90.04%**
(ETFs). The first receipt's match (to the table alone) is kept as **`A_table`**; it reproduces the first receipt's
`A_class` to the dollar (18 events, $13,541, 0.453%).

Regression [E]: the engine was refactored to run accounts in lock-step on a shared pool; B, C_maint (= old C),
C_maint_p0, A_table and the flat grid reproduce the first receipt's headline rows exactly (events, dollars,
liquidations, costs, margin ratios).

### 0.2 Where C_prog is worse than A or B, or not distinguishable (read this first) [E]

Single-asset book, out of sample 2016-01-04 to 2026-11-30, max borrower, C_prog with a 1% keeper miss, unless
stated.

1. **Hedging costs the max borrower 6.63% of the loan a year** (A and B: 0; C_maint 2.70%): $111.6k of opening
   legs, $110.4k of closing legs, $28.3k of interest on the margin. $74.0k of the closing legs are forced by the end
   of each monthly cohort (a hedge the program would keep is bought back); without them, **4.67%**. With shorts
   paying 20% funding a year: **15.8%** (hedges stay open half the time); receiving 16%: -0.70%. The `frac80`
   borrower pays 0.47% (C_maint 0.12%).
2. **The pool carries far more margin**: margin outstanding peaks at **35.3%** of the book's trading loans
   (2025-04-25) and averages **6.6%** over time (C_maint 19.4% and 0.9%; A and B none). Two-asset accounts: peak
   56.7%, mean 5.5%. Because margin counts as debt, pool utilisation went above the 50% ceiling at 279 of 2,742
   closes (peak 57.6%) and **481 ordinary borrows were capped** by the ceiling (A and B have no pool model).
3. **Forced sales before a dark period: 86** (A 0, C_maint 4; B 1,158): 79 at pre-earnings checks (15:45, in
   `OPEN`) and 7 at the 12:45 check of an early close before a holiday (also `OPEN`), each where even a full hedge
   left the account below maintenance under the next row; 651 hedges in all were full and not enough
   (`FULL_NOT_ENOUGH`).
4. **Its worst single loss is larger than B's**: $1,202 (MU-BP 2025-04-03, a -10.3% session: the keeper hedged at
   the close, the account stayed below maintenance and was liquidated in full; debt $47,430, margin included,
   against $41,986 of collateral), against B's and C_maint's $976.
5. **Named events where it loses more**: NVDA's -12.5% session of 2026-11-20 (before the +33% open): C_prog $862 of
   bad debt, B and C_maint $635, A $297 (the keeper hedges fully, the account is still below maintenance, it is
   liquidated in full and the trim is a second perp leg). The synthetic weekend (1.5 x each name's worst gap):
   C_prog $27,406, B $25,946 (A $33,351, C_maint $30,231): after a gap beyond the full-hedge level the keeper
   policy (hedge first, then liquidate) pays two perp legs before the sale.
6. **Without its keeper it is worse than A and B**: keeper missing every protective check: **0.99%** a year (A
   0.79%, B 0.13%); keeper down on the five named bad weeks: 0.31%, worst event $8,074 (B 0.13%).
7. **If liquidators act before the keeper in `OPEN`** (the program allows it: hedging first is keeper policy, not
   an on-chain rule): 0.096% (14 events), 1,207 liquidations, cost 3.16%: the gain over B shrinks to 0.03 points
   and liquidations come back near A's 1,412.
8. **Phoenix liquidated 120 of its shorts** (weekday hedges carried over an overnight gap on the daily grid) and
   absorbed $3,142 of negative equity [A, as before; to read in Phoenix's rules].
9. **Not distinguishable**: C_prog against `A_table` (the flat weight matched to the table alone, 84.65%):
   -0.41% [-1.02, +0.009], 97% of resamples below zero. Every other max-borrower difference with C_prog is
   distinguishable at 95% (0.2), but C_prog's own rate rests on **4 bad-debt events** in 11 years. For `frac80`
   and `frac50` no regime has bad debt worth measuring (B: one event of $1.50).
10. **The weekend is not hedged for a borrower at the limit** (0.5): at these weights the program's trigger never
    fires before an ordinary weekend or holiday; it does before every earnings night.

### 0.3 Headline: four regimes, equal capacity [E]

Single-asset book (NVDAx, TSLAx, AAPLx, GOOGLx, METAx, MU-BP, SPYx, QQQx; monthly cohorts of $50,000), max borrower.
A: flat initial weight 87.33% (single names) and 90.04% (ETFs), C_prog's capacity, maintenance + 5 points.
`A_table`: 84.65% / 88.89% (the first receipt's match). C_maint and C_prog: 1% keeper miss. C_prog's pool: lenders'
deposits = 2 x the book's collateral at each cohort [A], borrowing ceiling 50%. Bad debt per year of trading loans
outstanding, 95% year block bootstrap (2,000 resamples, paired). Hedge cost = both perp legs + funding (0 [A]) +
interest on the margin, % of the trading loan a year (in brackets: without the cohort-end closing legs). Pool
margin = hedge margin outstanding over the book's trading loans, per close: peak, time average.

| max borrower | bad debt per loan-year [95%] | events, total | worst event | forced sales before a dark period | liquidations | collateral seized per account-year | hedges grown (shrunk) | hedge cost, % of loan a year | pool margin / loans: peak, mean | utilisation | lender net |
|---|---|---|---|---|---|---|---|---|---|---|---|
| A (C_prog's capacity) | 0.792% [0.236, 1.556] | 47, $22,960 | $7,544 | 0 | 1,412 | $282,728 | 0 | 0 | 0, 0 | 88.9% | 11.21% |
| A_table (first receipt) | 0.453% [0.049, 1.044] | 18, $13,541 | $6,147 | 0 | 1,400 | $243,053 | 0 | 0 | 0, 0 | 86.6% | 11.55% |
| B | 0.130% [0.043, 0.245] | 19, $2,979 | $976 | 1,158 | 2,247 | $419,450 | 0 | 0 | 0, 0 | 88.5% | 11.87% |
| C_maint (first spec) | 0.146% [0.075, 0.233] | 21, $4,208 | $976 | 4 | 1,457 | $298,288 | 1,365 (0) | 2.70% | 19.4%, 0.88% | 89.1% | 11.86% |
| **C_prog** | **0.038% [0.000, 0.116]** | 4, $1,450 | $1,202 | 86 | 287 | $71,749 | 1,285 (1,043) | 6.63% (4.67%) | 35.3%, 6.58% | 90.1% | 11.97% |
| C_prog, no keeper miss | 0.038% [0.000, 0.115] | 4, $1,450 | $1,202 | 88 | 284 | $70,654 | 1,301 (1,062) | 6.70% (4.73%) | 35.0%, 6.64% | 90.1% | 11.97% |

C_prog also: 651 full hedges that were not enough, 481 borrows capped by the ceiling, 0 hedges limited by the
pool's cash, 120 shorts liquidated by Phoenix; its max borrower was hedged at 10,974 of 21,936 closes (50%).

Other borrowers: `frac80`: no bad debt in A, C_maint, C_prog (B one event of $1.50); liquidations A 2, B 103 (101
before a dark period), C_maint 2, C_prog 1; hedges C_maint 99, C_prog 101, cost 0.12% and 0.47% a year; C_prog
margin peak 44.8% of loans. `frac50`: no bad debt anywhere; C_prog 2 hedges.

Two-asset accounts (max borrower; pool of their own): bad debt A 0.48% (13 events, $5,413), A_table 0.094%, B
0.026% ($221), C_maint 0.020% ($227), **C_prog 0.007% (2 events, $102)**; liquidations 435 / 856 / 500 / **100**;
hedge cost C_maint 2.06%, **C_prog 5.01%**; margin peak 36.9% and **56.7%**.

### 0.4 Pairwise differences (bad debt per loan-year, max borrower, year block bootstrap) [E]

| pair | difference | 95% interval | resamples below zero | distinguishable |
|---|---|---|---|---|
| C_prog - A | -0.754% | [-1.527, -0.179] | 100% | yes |
| C_prog - A_asset | -0.709% | [-1.454, -0.167] | 99.95% | yes |
| C_prog - A_table | -0.414% | [-1.022, +0.009] | 97.1% | **no** |
| C_prog - B | -0.091% | [-0.162, -0.036] | 100% | yes |
| C_prog - C_maint | -0.107% | [-0.171, -0.057] | 100% | yes |
| C_prog (no miss) - B | -0.092% | [-0.162, -0.036] | 100% | yes |
| C_prog (no miss) - C_maint (no miss) | -0.076% | [-0.123, -0.037] | 100% | yes |
| B - A | -0.662% | [-1.434, -0.094] | 99.4% | yes |
| C_maint - A | -0.646% | [-1.368, -0.107] | 99.6% | yes |

A's re-match moved A from 0.453% to 0.792%: on the flat grid bad debt rises steeply between 85% and 90% (0.47% at
85%, 2.10% at 90%), and C_prog's max borrower lends at 90.1% of its collateral (A 88.9%). C_prog's own rate rests on
four events (2023-09-07 AAPLx $18, 2024-03-18 GOOGLx $2, 2025-04-03 MU-BP $1,202, 2025-06-05 TSLAx $228); a year
bootstrap of a rate built on four events cannot say much about its tail.

### 0.5 The weekend question: does the hedge trigger before an ordinary weekend? [E]

Static check (`weekend_question.csv`): at every close before a closed or earnings interval, an account of $50,000
whose debt is exactly the weekday initial limit at that close, no hedge, the out-of-sample weights of that day.
Hedged = the program's trigger fires (maintenance credit under the pre-dark rows below the debt); fraction = the
program's target (initial level after cost). Headroom = (next-row maintenance credit - debt) / value.
Cushion = 1 - debt / value (the fall at which collateral equals debt).

| token | pre-weekend/holiday checks | hedged | median headroom | median cushion | gaps beyond the cushion | gaps beyond the WEEKEND maintenance | pre-earnings checks | hedged | hedged fraction, mean | full hedge not enough |
|---|---|---|---|---|---|---|---|---|---|---|
| NVDAx | 595 | 0% | +2.50 pts | 11.8% | 1 | 5 | 46 | 100% | 93.6% | 5 |
| TSLAx | 578 | 0% | +3.28 | 14.1% | 0 | 3 | 89 | 100% | 95.6% | 22 |
| AAPLx | 597 | 0% | +1.23 | 11.4% | 0 | 0 | 45 | 100% | 93.9% | 1 |
| GOOGLx | 597 | 0% | +1.92 | 11.2% | 0 | 1 | 45 | 100% | 92.3% | 1 |
| METAx | 597 | 0% | +1.95 | 12.1% | 0 | 0 | 44 | 100% | 96.0% | 4 |
| MU-BP | 597 | 0% | +2.83 | 13.0% | 0 | 2 | 43 | 100% | 95.6% | 8 |
| SPYx | 597 | 0% | +1.50 | 8.3% | 0 | 1 | | | | |
| QQQx | 597 | 0% | +1.47 | 9.7% | 0 | 0 | | | | |

**Answer.** At these weights the hedge **never** triggers before an ordinary weekend or holiday for a borrower at
the weekday limit: on all 4,755 such closes of the eight tokens the `WEEKEND` maintenance row sat 1.2 to 3.3 points
(median) above the weekday initial level. It triggers before **every** earnings night (312 of 312), with a 92% to
96% hedge on average, and a full hedge is not enough on 41 of them.

**What the weekend protection consists of**, for that borrower:
- the weekday haircut itself: the debt stops at 86% to 92% of the collateral (median), so a weekend gap must exceed 8.3%
  (SPY) to 14.1% (TSLA) before the collateral is worth less than the debt. Out of sample, 1 weekend gap of 4,755
  did (NVDA); 12 went below the `WEEKEND` maintenance level, which is where the program would have hedged had it
  known;
- the liquidation at Monday's open, in `OPEN`, at most to the initial level;
- in the program as built, **hedges carried from earlier in-session breaches**: the C_prog max borrower was hedged
  after the close on 38% (SPYx) to 68% (TSLAx) of pre-weekend closes (2,681 of 4,755), at 83% to 93% of its
  collateral on average. 581 of those hedges were grown at that close (a Friday session below the weekday
  maintenance level); the rest were carried, because the max borrower borrows against the hedge relief and the
  shrink rule then never frees it. This protection is a by-product of the borrower being at the limit after a
  breach, not of the weekend rule, and it is paid for (0.2, point 1).

### 0.6 The pool: assumption and sensitivity [E]

[A] Lenders' deposits = m x the book's collateral at each monthly cohort ($400,000 of collateral for the eight
single-asset accounts, so $800,000 at m = 2), reset at each cohort (interest paid out, losses made good). Ordinary
borrowing stops at the ceiling c (utilisation after the loan); hedge margin may use any cash. One pool for the
eight single-asset accounts, one for the three pairs; within a check, accounts act in a fixed order.

| m, c | bad debt per loan-year | events | utilisation | borrows capped | hedges limited by cash | hedges refused (no cash) | liquidations | hedge cost |
|---|---|---|---|---|---|---|---|---|
| 1.0, 50% | 0.055% | 5 | 50.0% | 16,554 | 0 | 0 | 113 | 4.59% |
| 1.5, 50% | 0.069% | 6 | 75.2% | 13,608 | 0 | 0 | 172 | 4.98% |
| **2.0, 50% (headline)** | **0.038%** | 4 | 90.1% | 481 | 0 | 0 | 287 | 6.63% |
| 3.0, 50% | 0.038% | 4 | 90.2% | 0 | 0 | 0 | 289 | 6.72% |
| unlimited | 0.038% | 4 | 90.2% | 0 | 0 | 0 | 289 | 6.72% |
| 1.0, 90% | 0.141% | 9 | 88.2% | 8,215 | 25 | 9 | 245 | 5.55% |
| 1.0, 100% | 0.039% | 4 | 90.1% | 103 | 80 | 110 | 359 | 6.43% |

With the 50% ceiling the cash is never short for margin: the ceiling keeps at least as much cash as trading debt,
and the margin peaked at 35% of trading debt. A smaller pool caps the borrowers instead. Cash runs short only when
the ceiling is raised (90%: 25 partial hedges, 9 refused, bad debt 0.14%, above B). At m = 2 the result equals the
unlimited pool's except for 481 capped draws. Pool liquidity the margin needs (m = 2, single-asset book): peak
$94,343 (2020-04-29), mean $19,206; pool utilisation mean 45.7%, peak 57.6%, cash never below 42% of the pool.

### 0.7 Sensitivities, stress, episodes [E]

**Keeper miss** (C_prog, max borrower; 20 seeds each): p = 0: 0.038%; 1%: 0.040% (5-95% over seeds 0.036 to 0.038;
one seed has a $1,714 event); 5%: 0.071% (0.038 to 0.253); 25%: 0.187% (0.066 to 0.347); 100%: 0.988% (40 events,
1,460 liquidations). A miss is rolled only at a check where the account is unhealthy.

**Model-risk margin kappa** (A matched to the table at each kappa except 1): C_prog 1.47% at 0, 0.20% at 0.5,
0.038% at 1, 0.030% at 1.5, 0.033% at 2 (B 3.51, 0.51, 0.13, 0.051, 0.037; C_maint 2.69, 0.45, 0.115, 0.073,
0.033). At kappa 2, C_prog is not lower than C_maint.

**Other** (max borrower): sigma republished monthly 0.041%; keeper calls at every check (shrinks whenever allowed)
0.040%, cost 6.86%; funding paid 20% 0.039%, cost 15.8%; funding received 16% 0.038%, cost -0.70%; liquidator
before the keeper 0.096%; keeper down on the five bad weeks 0.31%.

**Named episodes** (fresh $50,000 accounts opened the day before; bad debt, collateral kept after the event):

| episode | A | B | C_maint | C_prog | C_prog, keeper missed |
|---|---|---|---|---|---|
| Weekend 2020-03-13 to 16, eight tokens | $402; keeps $58,100 | $0; $106,100 | $703; $90,526 | **$0; $315,060** (TSLAx hedged 74% at Friday's close; the others hedged at Monday's open instead of being sold, MU-BP and SPYx also partly liquidated) | $941; $90,526 |
| META 2022-10-27, -24.5% earnings | $7,348; nothing | $0; $8,209 | $0; $37,189 (78% hedge) | $0; $37,189 (full hedge) | $6,744 |
| NVDA 2023-05-25, +26.1% earnings | keeps $62,860 | $18,174 | $62,860 (61%) | $62,860 (88%) | $62,860 |
| TSLA 2020-09-08, -14.9% Labor Day | $246; nothing | $0; $14,624 | $14,624 | **$40,988** (hedged at Tuesday's open) | $14,624 |
| NVDA 2024-08-05, -14.2% weekend | $2,621 | $8,841 | $8,841 | **$20,664** (hedge, then a partial liquidation) | $8,841 |
| NVDA 2026-11-23, +33.1% (Friday -12.5%) | $297 | $635 | $635 | **$862** | $635 |
| Synthetic 1.5 x each name's worst gap, 2020-03-16 | $33,351 | $25,946 | $30,231 | $27,406 (TSLAx keeps $33,814) | $30,610 |

No gap beyond the calibration window (five weekend up-gaps of SPY and QQQ) created bad debt in any regime.

### 0.8 Rule by rule: what is mirrored, what the daily grid approximates

Code: `risk/src/vigil_risk/backtest/program.py` (regime `P`, labelled `C_prog`). Sources: `docs/hedge.md` and its
addendum, `docs/recovery.md` and its addendum, `docs/health.md`, `docs/contracts/program-interface.md` ("Hedging",
"Recovery: the order of the defences"), and the design's list of how the three defences are built.

| # | Program rule | Mirrored exactly | Approximated on the daily grid, and how |
|---|---|---|---|
| 1 | **Trigger**: `rebalance_hedge` may grow a short only when `C_maint + E < D` under the applicable rows; in `PRE` the next session's rows apply | The condition, per position, evaluated after every earlier position's call (`base` = the other positions' credit `+ E - D`) | Checks exist only at the open (after the gap) and the close. The weekend/holiday `PRE` window (19:45 to 20:00, `EXTENDED`) is evaluated at the **close price**; on an early-close day it is 12:45 to 13:00, in `OPEN`. An earnings window is taken to open before the close [A], so the earnings check is the 15:45 close check with the `EVENT` row added. Weekday nights are dark on the grid (the program would act in reaction time on an externally priced perp) |
| 2 | **Target**: smallest `L` with `f(L) = credit_init(V, L) + base - cost(|L - L0|) >= 0`; none: the whole position (`FULL_NOT_ENOUGH`) | Initial level, the trade's own cost inside `f`, capped at the position, the full-hedge fallback, the binary search | Lot = 1 USD of notional at the check's price (Phoenix lots are base units). `cost` = the backtest's modelled perp leg (worst measured pass, size-interpolated, plus 3.5 bps), where the program uses a worst-case allowance (slippage cap + fee + 10 bps); the account therefore lands within one lot of the initial level, not a few bps above it |
| 3 | **No flapping**: `f(L0) >= 0`: smallest `L` in `[0, L0]` with `f(L) >= cost(L0)`, else `L0`; within one lot nothing moves; target 0 always closes | All of it, at every call | When the keeper calls: at every reopening (an open after a closed or an earnings interval: the boundaries where weights rise), whenever a protective call or a top-up is needed (any call applies the full target rule), and at settlement. Sensitivity `shrink_every_check`: the keeper calls at every check |
| 4 | **Margin**: grow draws `HM_init x N - E_own` from the pool, cash only, not bound by the borrowing ceiling; short cash: smaller target (`MARGIN_LIMITED`), none above `L0`: refused (6081); every call then tops up below `HM_maint x N` to `HM_init x N` (partial when cash is short), returns the excess above `HM_init x N + max((HM_init - HM_maint) x N, 1 USD)` (at most Phoenix's withdrawable and the debt), and `release_all` (no minimum, at most the debt) when the hedge ends at zero with no other short; `E_own` = `E` less the other positions' initial margin; the margin of a set of rows is the largest | All of it. `HM_init` and `HM_maint` are the calibration's `hedge_margin` at the initial and maintenance levels (`Model._table`, the row's own `U` at the day's sigma, plus Phoenix's maintenance fraction, plus the band on `WEEKEND`). Margin is debt; interest accrues on it | Phoenix's withdrawable = `E` less `1 / max leverage` of the notional. The weekday rows' margin is the `OPEN` row's (the `NIGHT` row is not recalibrated out of sample): an overnight gap that the program would follow with top-ups in reaction time hits a weekday short at once, so Phoenix liquidates more shorts here than it would |
| 4b | **Pool** | Ordinary borrowing refused above the utilisation ceiling (50%, launch value) after the loan; hedge margin may use any cash that exists | One shared pool per book (the eight single-asset accounts; the three pairs on their own), accounts in lock-step, actions within a check in account order. Lenders' deposits = 2 x the book's collateral at every monthly cohort, interest paid out and losses made good at each cohort [A]. A flat 12% rate on all debt [A] (the curve is not modelled) |
| 5 | **Liquidation**: `OPEN` only (the last 15 minutes included), any account unhealthy at maintenance, no sweep; repays at most the cap that restores `C_init + E >= D` after the trim of the short to the collateral left, at the trim's cost; at most the debt; seizure = repay x (1 + `liq_bonus_bps`); `rebalance_hedge` in the same transaction trims and returns margin | All of it, with `liq_bonus_bps` read from `risk-params.json` (the build refuses a world whose bonus differs: test). A seizure that cannot restore the initial level takes the whole position; the short is closed, its equity repays the debt (at most), the rest is written off (sweep and write-off) | A two-asset account is seized pro rata in one step (the program liquidates one asset per call, the liquidator picks). The liquidator's sale at basis and AMM cost, with the pool making it whole when that is below the repayment, as in the first receipt (counted as bad debt). Liquidation at the open or close price, not at the breach. Keeper policy: hedge first, then liquidate what remains unhealthy (`liquidator_first` sensitivity: the other order) |
| 6 | **One weekday level** | The weekday row is used for the open, the close and the night alike | It is the `OPEN` row of the `kappa` layer recalibrated out of sample; `EXTENDED` and `NIGHT` cannot be (data from 2024 and 2026), as in the first receipt |
| 7 | **Not modelled** | | The trading account's cash and its sweep (debt not recovered from it), the carry floor, open-interest caps, Phoenix refusing or partly filling an order, stale prices and saturated bands, the 0.50 USD withdrawal fee, the fee to the caller (0 by default) |

**Keeper miss** [D]: rolled only at a check where the account is unhealthy (a protective call); a miss skips
every call at that check, and at a check whose rows fall (pre-earnings, early close) also the liquidation (the
keeper as liquidator of last resort, as in the first receipt); third-party liquidations at plain in-session breaches
still happen. Top-ups, shrinks and margin returns are never missed. Separate random stream per account and check
(seeded), drawn whether used or not.

**End of a monthly cohort**: the borrower repays, a short still open is bought back (an orphaned short, closed) and
its equity repays the debt. Those closing legs are a cost of the cohort design; they are reported apart
(`hedge_cost_ex_settle`).

### 0.9 Limits of this section

- **Daily grid**, as in section 9, with three effects specific to C_prog: the weekend `PRE` check uses the close
  price, not the 19:45 price; a weekday short carries the whole overnight gap at once (the program would top it up
  in reaction time on an externally priced perp), so Phoenix liquidates more shorts here (120) than it would; and
  after a gap beyond the full-hedge level the open check hedges and then liquidates at the same price (two perp
  legs, point 5 of 0.2).
- **Monthly cohorts** buy back every open short at the end of the month (a cost reported apart) and reset the
  borrower; the carried hedges of 0.5 would otherwise last longer.
- **The max borrower borrows against the hedge relief.** The program allows it (`C_init` counts the short at the
  hedged weight); whether real borrowers do so is a behaviour assumption, and it is what keeps C_prog's hedges open
  half the time, raises its capacity (and A's matched weight) by 2.3 points, and drives its cost.
- **Pool [A]**: deposits reset to 2 x the book's collateral each month; a flat 12% rate on all debt (the launch
  curve would charge more above its 80% kink, and utilisation stays below 58% here); one fixed order of accounts
  within a check.
- **Lot of $1 and modelled costs** instead of Phoenix lots and the program's worst-case allowance: the account lands
  within $1 of the initial level instead of a few bps above it.
- **Two-asset accounts** are liquidated pro rata in one step; the program liquidates one asset per call.
- **Not modelled**: the trading account's cash and its sweep, the carry floor, open-interest caps, Phoenix refusing
  or partly filling an order, stale prices and saturated bands, the withdrawal fee, the caller's fee.
- **Four bad-debt events** carry C_prog's rate; its interval is wide relative to its point estimate.
- Phoenix absorbing negative equity of a liquidated short ($3,142 here) is still [A].
- Funding dominates C_prog's cost when it is not zero (15.8% or -0.7% a year): no funding data enters the base case.

### 0.10 Receipts [E]

```
cd risk && uv sync
uv run python scripts/run_backtest.py               # stage 1: 83 C_prog runs; stage 2: 74 runs; tables, notebook 03
uv run pytest
```

Final code, two consecutive runs on 3 Dec 2026 (about 00:24 and 00:29 Paris), each followed by a byte comparison:

```
run E  exit 0  real 277 s  backtest_outputs_sha256 d0bf145f74be55b1ad1105065614a772c003f8c6096b37d1a40b86ec16e4575f
run F  exit 0  real 283 s  backtest_outputs_sha256 d0bf145f74be55b1ad1105065614a772c003f8c6096b37d1a40b86ec16e4575f
diff -r of risk/out/backtest (22 CSV files, summary.md, inputs.json), notebooks/03_backtest.ipynb and
        figures/20 to 28: all identical
risk-params.json  SHA-256 d3347e0b9f015cc41c744699d8f0379fb1549d1ad40a3eceb5f4323aba3aa048 before and after
$ uv run pytest
153 passed                                                                  (exit 0)
  new: tests/test_backtest_prog.py 26, tests/test_backtest_data.py 2; the 125 existing tests unchanged
```

Notebook 02: `scripts/make_notebook_02.py` now fixes the cell ids (`cell-00` ...), as notebook 03's generator does.
Regenerated and executed twice without `regenerate.py` (generator, `nbconvert --execute`, `--check`): both runs
`af129de3dbfbf2004306ee264b0563f2bea8bc59d3ab1dc0a194af0ece6c5255`; content identical to the committed notebook
apart from the ids; figures 10 to 13 byte-identical to the committed ones; `risk-params.json` untouched.

What the new tests pin (`tests/test_backtest_prog.py`, 26; `tests/test_backtest_data.py`, 2 more): the target
restores the initial condition and one lot ($1) less does not (toy weekend: 66.7% of the collateral, against 54%
for rule C to maintenance); a full hedge that is not enough hedges fully and nothing is sold before a weekend
(`EXTENDED`), the first liquidation is at Monday's open; a second call at the same state does nothing; on flat
prices with the keeper calling at every check, a grow never follows a shrink under the same rows and weekday checks
never trade; the shrink keeps `f(L) >= cost(L0)` and one lot less does not, positive control without the buffer;
a pool short of cash gives a partial hedge (`MARGIN_LIMITED`, margin = the cash left), an empty one none (refused)
and more bad debt; the ceiling caps ordinary borrowing and not the margin (utilisation above 50% after a hedge);
margin topped up below the maintenance margin, excess returned above the band, everything returned on release;
in `OPEN` the keeper hedges first and a liquidator-first variant sells; a weekday hedge waits for a reopening to
shrink (positive control: shrink at every check); a rally liquidates the short without bad debt; a liquidation
repays what restores the initial level and seizing $1 less does not; a hedged liquidation trims the short (never
short more than the collateral); every partial liquidation on a random path stops at the initial level; the
accounting identity at every step with three accounts on one shared pool (pool earns the interest and loses
exactly the bad debt; the pool's cash never negative) and a one-cent leak caught; determinism and another seed
differs; no look-ahead with a shared pool (changing an account's future changes neither its past nor the other
account's); lock-step runs give each account what it gets alone; the static weekend check on known weights. Real
data: `liq_bonus_bps` equals `risk-params.json` for the eight tokens and a file that disagrees stops the build;
regime P on NVDAx, SPYx and the pair reconciles, is deterministic, hedges before a dark period, runs two pools;
A's match with zero relief equals the table match and a positive relief raises it.

Figures: `20` to `26` regenerated with the new labels (A matched to C_prog, C_maint, C_prog); `21` adds the
`WEEKEND` maintenance line; `25` now shows C_prog's keeper sensitivity (mean and 5-95% range drawn apart: at 1% the
mean lies above the range, one seed has a $1,714 event); `26` adds C_prog. New: `27_pool.png` (margin and
utilisation over time, pool sensitivity), `28_weekend.png` (the weekend question). New tables: `pool.csv`,
`pool_monthly.csv`, `weekend_question.csv`; `headline.csv`, `by_asset.csv`, `pairs.csv` gain columns (shrinks, full
and margin-limited hedges, refused hedges, capped borrows, top-ups, hedged closes, hedge relief, settlement legs).

### 0.11 Files

- New: `risk/src/vigil_risk/backtest/program.py`, `risk/tests/test_backtest_prog.py`.
- Changed: `risk/src/vigil_risk/backtest/engine.py` (regime `P` in the config, `AssetPath.HMM`, lock-step runner
  `run_accounts`; regimes A, B, C unchanged), `weights.py` (`daily_table_full`: the maintenance-level hedge
  margin), `market.py` (`HMM` through the paths, `risk_params_liq_bonus`), `runner.py` (regime P books on shared
  pools, episodes, `flat_matched`, the bonus check), `metrics.py` (new event columns and counts, settlement legs),
  `risk/scripts/run_backtest.py`, `make_notebook_03.py`, `make_notebook_02.py` (cell ids only);
  `risk/tests/test_backtest_data.py` (two tests added); outputs under `risk/out/backtest/`, `risk/notebooks/02`
  and `03`, `risk/figures/20` to `28`; this file.
- Not touched: `risk/src/vigil_risk/*.py`, the session vectors, `risk/out/risk-params.json`.

---

Sections 1 to 11 below are the first receipt (2 Dec), kept as history. Where they say **C** they mean
**C_maint**, and **A_class** is today's **A_table**.

## 1. Design (written before the code, 2 Dec 2026)

### 1.1 Question

Three regimes on the same history and the same borrowers:

- **A, flat haircut**: one initial weight `w` per asset class at all times, maintenance `w + s`, no action before
  a dark period; liquidation only in `OPEN`. Run for a grid of `w` (40% to 90% by 5 points, which contains Kamino's
  NVDAx 55% and Jupiter Lend's 65% [R, Kamino's reserve metrics (api.kamino.finance/kamino-market/<market>/reserves/metrics) and Jupiter Lend's xStocks risk report (https://static-r2.jup.ag/lend/risk-research/xstocks-risk-report.pdf), both read 1 Dec 2026]) and for the `w` that gives the **same average borrowing
  capacity as C** (one per class: single names, equity ETFs), plus a per-asset match as a stronger competitor.
- **B, session-aware weights, no hedge**: the calibration's weights by row (weekday, `WEEKEND` and closed days,
  `EVENT`), the lower row applying from the pre-close window. An account above the next row's limit before a dark
  period is de-risked in that window by a liquidation (the program has no other way to sell collateral).
- **C, session-aware weights with the hedge before the dark (the product)**: the same weights; before a dark
  period whose weights are lower, the keeper shorts the perp for the smallest hedged notional `H*` that makes the
  account healthy at the next row's maintenance level (rule C); the hedged slice counts at the hedged
  weight; the short is released after the reopen. A sale happens only when the account is below maintenance in
  `OPEN`, or when no hedge can make it healthy.

### 1.2 Out of sample [D]

- **Burn-in 2012-01-04 to 2015-12-31; results on 2016-01-04 to 2026-11-30 only.** (Planned: burn-in to 2014. The
  calibration itself refused a 2015 table: before 1 January 2015 the pooled single-name earnings sample holds 274
  z-scored nights, under the 300 its GPD rule needs at 99%; on 1 January 2016 it holds 383 [E].)
- **Recalibrated every 1 January on an expanding window** (all data strictly before that date) with the
  calibration's own functions: `calibrate.build_samples`, `Model.calibrate` (`tail_quantile`, `gap_z`,
  `whole_z`, the GPD fallback, pooling below 500 intervals, `NIGHT`/floor rules) and `Model._table` for the
  table itself. What is recalibrated: the z-quantiles of the gap rows (`WEEKEND` = weekend and holiday gaps,
  `EVENT` = earnings nights, both tails) and of the whole-session `OPEN` move (open-to-close, both tails, the
  missed-session floor), from `prepared_gaps_z.parquet`, where every z uses the 60-day sd known before the move.
- **sigma known at the time**: the table is evaluated every trading day with the trailing 60-day sd of daily
  close-to-close total returns up to the previous close (`sigma60`, the same column the calibration z-scores
  with). This assumes the table is republished daily [D]; a monthly republication is a sensitivity.
- **Held fixed, and why it cannot leak the future**:
  - exit costs (perp and token curves), basis, liquidation bonus `T`, Phoenix leverage, band and fee, and `kappa`:
    measured or set in Nov-Dec 2026. They are a cost structure, not a forecast of any price path; no gap, earnings
    surprise or volatility enters them.
  - the `OPEN` reaction-time z (15-minute moves, data from 2026): it enters the `OPEN` row only through
    `max(reaction, whole session)`, and the whole-session quantile is about 2.5 times larger; every year records
    whether the fixed reaction sample binds (`fixed_sample_binds`), and a binding year would be reported.
  - **dropped**: the `EXTENDED` and `NIGHT` rows. Their samples start in 2024 (dark window, hourly bars) or June
    2026 (Phoenix candles), so they cannot be recalibrated before then, and holding them fixed would put 2024-2026
    data into 2016 decisions. The weekday level is therefore the `OPEN` row of the `kappa` layer, which is the
    production weekday row for every cell in which `OPEN` binds today (all cells of 12 of 13 tokens; AAPLx's tier 0
    and 1 maintenance are set by `NIGHT` in production, a few bps lower).
  - the Phoenix whole-session `OPEN` blocks (2026) are removed from the `OPEN` floor for the same reason.
- **Earnings schedule** [A]: the backtest treats every night that ends in an SEC 8-K item 2.02 filing
  (`earnings_source = sec_8k_2.02`) as known at the previous close. Regular release dates are announced in advance,
  but these filings also include pre-announcements that were not: a small look-ahead in favour of rule C. Nights
  inferred from volume (ex post) are treated as ordinary nights: the backtest does not know them in advance, while
  the calibration's own pooled sample keeps them as the calibration does.
- **Flat weight matching** uses C's capacity averaged over the whole out-of-sample period: a design choice of the
  comparison (equal usefulness), not a forecast; it gives A one number known only ex post, which can only help A.

### 1.3 Time grid [D]

- **Daily**: one trading day = the gap from the previous close to the open (weekday night, weekend, holiday or
  earnings night), then the `OPEN` session from open to close. Prices are a total-return index (dividends
  reinvested, as the token's multiplier does).
- Check points: the open (after the gap) and the close. At the open: the hedge is marked at the reopen price,
  Phoenix liquidates the short if its equity is below Phoenix's maintenance, then the hedge is shrunk to what the
  current weights need (normally released), the account is liquidated if below maintenance, then the borrower acts.
  At the close: A and B liquidate if below maintenance at the applicable weights (B: the pre-close weights = the
  lower of the current and the next row); C hedges first, then liquidates whatever is still unhealthy.
- **Weekday nights are treated as dark for every regime**: on a daily grid the whole overnight gap hits at once,
  although in B and C the perp is externally priced at night and the program can act in reaction time. This is
  conservative for B and C. The decision before the weekend is taken at the Friday close; the program places the
  weekend hedge at 19:45 on Phoenix's external price and releases it at Sunday 20:00; the daily grid holds it to the
  Monday open (the design's own reading of the `WEEKEND` row, which covers the whole Friday-close to Monday-open gap).
- **Intraday detail** exists only for recent months (Phoenix 1-minute marks from June 2026, stock 5-minute bars
  for 59 days). It is used for a second, separate experiment (section 6): weekday nights on Phoenix's minute path,
  with and without reaction-time action, to measure what the daily grid's "dark weekday night" costs. It is
  in sample (the calibration used the same candles) and labelled so.
- **Capacity is time-weighted on the program's hour clock**: the weekday row from Sunday 20:00 to Friday 20:00,
  `WEEKEND` from 20:00 the evening before a closed day (13:00 after an early close) to 20:00 on the eve of the
  reopening, `EVENT` for the whole earnings interval; capacity = initial credit per dollar of collateral at the
  reference size, averaged over hours.

### 1.4 Borrowers and accounts [D]

- **Accounts**: single-asset accounts on the eight listed tokens whose underlying has the full 2012-2026 history:
  NVDAx, TSLAx, AAPLx, GOOGLx, METAx, MU-BP (single names), SPYx, QQQx (ETFs); two-asset accounts NVDAx + SPYx,
  TSLAx + QQQx, METAx + GOOGLx (half the collateral in each).
- **Monthly cohorts**: a fresh account with **$50,000 of collateral [A]** opens at the first open of every month
  and closes at the first open of the next month (after that open's gap and checks), when the borrower repays and
  takes the collateral back. This keeps the size inside the measured cost range (tiers 0 and 1) whatever the
  price did over 12 years; every gap of the period is lived through by an account.
- **Behaviours**: `max` draws to the initial limit at every open (the worst case for the protocol: it never
  repays voluntarily); `frac80` and `frac50` keep the debt at 80% and 50% of the initial limit at every open
  (borrowing or repaying). Nobody draws at the close (the pre-close window is the program's).
- **Interest**: 12% a year on all debt, hedge margin included (by the health condition, D includes the USDC advanced to the
  hedge account), compounded daily over calendar days [A: the launch curve's rate at the 80% kink].

### 1.5 Mechanics and frictions

- **Health**: `C = sum w_hedged min(V, H) + bracketed w(row, tier) max(V - H, 0)`, healthy iff
  `C_maint + E >= D`; `E` = equity of the hedge account. Tiers are brackets at $10k and $100k.
- **Liquidation** [D]: the liquidator repays `r` and receives collateral worth `r (1 + T)` at the valuation price;
  the seizure is the smallest that restores `C_init + E >= D` at the applicable weights (all of it if impossible);
  an open hedge is closed first. The liquidator sells at `P (1 + b)(1 - c(x))`: `b` a basis draw, `c` the token's
  AMM sale cost at that size. If that is below `r`, the pool makes the liquidator whole and the difference is
  **bad debt (liquidation shortfall)**. When nothing is left to seize, the remaining debt is **bad debt (write-off)**.
- **Liquidation bonus** `T`: the calibration's `liq_bonus_bps` per token (min(ceil($100k `OPEN` sale + 50), 300)).
- **Token sale cost** `c(x)`: `inputs/exit_costs.csv` through `calibrate.ExitBook.token` (`OPEN`, worst run),
  interpolated linearly in log size between $1k, $10k, $100k and $1M, linear in size beyond the last measured size
  [A, as the calibration].
- **Basis** `b`: drawn for every sale from the token's measured net basis distribution in the `open` regime
  (`inputs/basis.csv`, p1 / p50 / p99 after the unit factor), piecewise-linear inverse CDF through those three
  quantiles with tails extended by one more inter-quantile width to u = 0 and u = 1 [A: only three quantiles are
  published]. AAPLx, GOOGLx, METAx have no basis measurement: they take the measured token with the lowest p1 [D].
- **Perp hedge legs**: `ExitBook.perp` (worst pass, fallback rules P1 to P3), interpolated in log size between
  $1k, $10k and $100k, 10 x the $100k cost at $1M (linear) [A, as the calibration], plus the 3.5 bps taker fee
  [R, market list], on every leg. Opening leg: `EXTENDED` for a weekend or holiday (the program hedges at 19:45),
  `OPEN` before an earnings night; closing leg: `OPEN`.
- **Funding while hedged**: 0 in the base case [A]. Phoenix's equity perps are long-heavy and shorts currently
  receive 16 to 20% a year [R, our survey of lenders and of Phoenix funding before the build, 1 Dec 2026, [E] there]; taking no credit for it is conservative for the
  borrower's cost. Sensitivity: shorts pay 20% a year (a flip), shorts receive 16% a year.
- **Hedge margin**: drawn from the pool into the hedge account (D and E rise together): Phoenix maintenance
  (0.5 / max leverage) + the band on `WEEKEND` (1 / max leverage) + the up-move `U` of the next row at the initial
  level (the calibration's `hedge_margin` formula, evaluated with the year's z and the day's sigma). Tracked as pool
  liquidity needed, peak and average, as a fraction of the trading loans outstanding.
- **Phoenix liquidates the short** at the reopen when the hedge account's equity falls below Phoenix's maintenance
  margin on the new notional; equity below zero is absorbed by Phoenix (not by Vigil) [A]. The account is then
  unhedged, with a stock that gained more than the margin lost (rule C's premise).
- **Keeper miss**: at every boundary where C would hedge, the keeper misses with probability `p` [A: 1% in the
  headline; 0, 5%, 25% and 100% as sensitivities, 20 seeds each for 1%, 5% and 25%]; a miss means **no hedge and no pre-close
  liquidation** at that boundary (the keeper is also the liquidator of last resort in v1) [D, conservative].
  Stress: the keeper is down for every boundary of named bad weeks.
- **A gap larger than anything in the calibration window**: reported where it happened out of sample (the z of
  the gap above the largest z of the window in force), and simulated by injecting, on the weekend of 2020-03-13 to
  16, a down gap of 1.5 x the largest down gap of the name's full history (any interval).
- **Randomness**: one seeded generator per account and stream (basis, keeper); draws are taken every day whether
  or not they are used, so the three regimes see the same numbers (common random numbers) and the same seed gives
  the same output.

### 1.6 Metrics

Per regime, behaviour, asset and pooled (the book of the eight single-asset accounts; the pairs reported apart):
bad debt (events, total and worst as a fraction of the loans outstanding, the worst ten with dates and what
happened), borrowing capacity (average and distribution), forced sales (liquidations, with the pre-close ones of B
and C apart: number and value as a share of the collateral), hedges (number, cost to the borrower as an annual
percentage of the trading loan: both legs, fees, funding and interest on the margin), pool liquidity for hedges
(peak and average share of loans), lender return net of losses (annual, on the average loans). Confidence intervals
by block bootstrap over calendar years (2,000 resamples, paired across regimes); a difference whose 95% interval
contains zero is reported as not distinguishable.

**Changes made after the design, while building (2 Dec)** [D]:
- Named episodes and the synthetic beyond-the-window gap run on **fresh $50,000 accounts opened at the open of the
  trading day before the event**, identical for every regime. On the monthly cohorts a max borrower is ground down
  by repeated liquidations (METAx's October 2022 cohort held $1,085 of collateral by the earnings night), so the
  regimes met the event with different account sizes and a per-event comparison would mostly compare history.
- Each episode also shows C with the keeper missing that boundary (`C_keeper_missed`).
- NVDA's +33% open: no account of any regime held a short that weekend (see section 4), so the short against the
  rally is shown as an explicit **counterfactual**: a user-triggered full short (the carry of rule B, tier
  1b) at Friday's close with the program's `WEEKEND` margin.
- Hours on the program's clock are computed in UTC: Python subtracts two datetimes sharing one tzinfo as wall-clock
  times, which miscounted DST weekends by one hour; a test caught it.

Results and the rest of the receipt follow below.

## 2. Where the product is not better (read this first) [E]

Single-asset book, out of sample 2016-01-04 to 2026-11-30, max borrower unless stated.

1. **Bad debt, C against B: not better.** C with a 1% keeper miss 0.146% of loans a year, B 0.130%; C without
   misses 0.115%. Neither difference is distinguishable (C - B +0.016% [-0.036, +0.076]; C_p0 - B -0.015%
   [-0.049, +0.016], year block bootstrap, 95%).
2. **Bad debt, C against A at equal capacity: lower, but not distinguishable at 95%.** 0.146% against 0.453%
   (C - A -0.307% [-0.855, +0.082]; 91% of resamples below zero). The A estimate rests on 18 events, five of them
   META and NVDA earnings nights.
3. **Forced sales, C against A: worse.** C 1,457 liquidations and $298k of collateral seized per account-year, A 1,400 and
   $243k. At equal hour-weighted capacity C's max borrower borrows more where it borrows (it draws at the open on
   the weekday row): realised utilisation 89.1% against 86.6%, and the weekday maintenance cushion (about 5 to 6
   points) is crossed by ordinary session moves.
4. **Hedging costs the max borrower 2.73% of the loan a year** (on top of 12% interest): $34.0k opening legs,
   $42.1k closing legs, $2.7k interest on the margin, over 1,383 hedges (C_p0). 2.12% if shorts keep receiving
   16% funding, 3.46% if they pay 20%. The `frac80` borrower pays 0.12%.
5. **A gap beyond the calibration window is not covered better by B or C.** On the weekend of 2020-03-13 to 16,
   real and synthetic, no B or C account at the weekday limit was above the `WEEKEND` maintenance row (sigma was
   still moderate on Friday), so neither acted before the dark. With the synthetic gap (1.5 x each name's worst
   gap), total bad debt on eight fresh accounts: A $25,710, B $25,946, C $30,231. C is worst because of TSLAx: C
   hedged 4% of it (enough for maintenance), B liquidated it down to the `WEEKEND` initial level.
6. **Rule C hedges only to maintenance**, B liquidates to the next row's initial level: on a weekend gap beyond the
   `WEEKEND` buffer the unhedged residual of C is larger, and C then loses more than B (toy test
   `test_huge_gap_hits_the_unhedged_residual_and_c_hedges_only_to_maintenance`; history: point 5). Hedging to the
   initial level instead: bad debt 0.122% (not lower than 0.115% on history), cost 4.80% a year.
7. **Without its keeper C is worse than A.** Keeper missing every boundary: 1.37% a year (A 0.45%); keeper down on
   five named bad weeks: 0.72%, worst event $7,786 (METAx 2022-02-03, the same event with every boundary missed). C lends more on weekdays than A and relies
   on the pre-dark hedge to make up for it.
8. **With a 1.5 x kappa**, B (0.051%) is below C_maint (0.073%), the hedge sized to maintenance; the program's rule C is at 0.030%.
9. **NVDA's +33% open**: the fresh B and C accounts never reached the weekend: Friday's -12.5% session put them
   below the weekday maintenance and they were liquidated at the close in full, with $635 of bad debt; A (lower
   debt ratio) was liquidated in part, without bad debt. On a daily grid the liquidation happens at the close
   price, not at the breach (a limit of the grid, section 7).

## 3. Command and receipts [E]

```
cd risk && uv sync
uv run python scripts/run_backtest.py               # tables, summary, notebook 03 executed: about 210 s (8 processes)
uv run python scripts/run_backtest.py --no-notebook # tables only
uv run pytest
```

Final code, two consecutive runs on 2 Dec 2026 (about 14:30 UTC), each followed by a byte comparison:

```
run E  exit 0  real 210.90 s  backtest_outputs_sha256 0a3af48cbc8776d0d75fd657d7595d1eea74e98f51f26bddb03de6db193c8f53
run F  exit 0  real 216.90 s  backtest_outputs_sha256 0a3af48cbc8776d0d75fd657d7595d1eea74e98f51f26bddb03de6db193c8f53
diff -r of risk/out/backtest (19 CSV files, summary.md, inputs.json): all files identical
cmp notebooks/03_backtest.ipynb and figures/20 to 25_26: identical
risk-params.json  file SHA-256 d3347e0b9f015cc41c744699d8f0379fb1549d1ad40a3eceb5f4323aba3aa048 before and after
                  hash field   9f3b8e79419e950255239f6961aa9422011d42bc664b5d721a2f962a67607549 (unchanged)
$ uv run pytest
125 passed in 11.14s                                                       (exit 0)
  new: tests/test_backtest_engine.py 18, tests/test_backtest_data.py 7; the 100 existing tests unchanged
```

Earlier runs were not identical, and why [E]: (1) polars' multithreaded group-by summed ~1e9 dollar-day totals in a
varying order (last-bit differences, at most 4.5e-16 relative; every ratio identical): polars is pinned to one
thread in the script, frames are rechunked, and output floats are written at 12 significant digits; (2) the
peak-date of a ratio that is zero everywhere was a tie broken by hash order: it is now the first date of a
positive peak, empty otherwise; (3) nbformat gives cells random ids: the generator fixes them.

What the tests pin: the accounting identity at every step of every run (`Account.check`, plus an independent
reconciliation: the pool earns the interest and loses exactly the bad debt; a repayment that drops one cent
raises, the positive control); no look-ahead (changing everything after day k leaves every event and record up
to k unchanged, in the three regimes; the 2018 model is unchanged when every gap from 2018 on is scrambled, and the
2019 model changes; sigma60 of a day ignores that day's return); determinism (same seed, same events; another seed
differs); the three rules on toy paths with known answers (a -30% weekend gap: bad debt in A, none in B or C, B by
a pre-dark sale, C by a 54% hedge, the smallest for maintenance; a -60% gap: A > C > B > 0, and a hedge to the
initial level lowers C's; a +50% rally: Phoenix liquidates the short, no bad debt; a keeper miss: bad debt); the
equal-capacity match (a flat table's capacity is its weight; the match never lends more than C, within 1 bp; on the
real weights, per class); reproduction of the published `kappa`-layer rows from the out-of-sample functions; the
hour clock (weekend, early close, Thanksgiving, DST, earnings); that inferred earnings nights are not scheduled.

## 4. Headline: three regimes at equal capacity [E]

Single-asset book (NVDAx, TSLAx, AAPLx, GOOGLx, METAx, MU-BP, SPYx, QQQx; monthly cohorts of $50,000).
A_class: flat initial weight 84.65% for single names and 88.89% for the ETFs (C's hour-weighted capacity, rounded
down), maintenance + 5 points. C: 1% keeper miss (C_p0: none). Bad debt per year of trading loans outstanding with
its 95% year block bootstrap interval; worst event as a share of that account's loan.

| max borrower | bad-debt events | bad debt | per loan-year [95%] | worst event | utilisation | liquidations (pre-dark) | seized per account-year | hedges | hedge cost, % of loan a year | pool margin / loans: peak, mean | lender net |
|---|---|---|---|---|---|---|---|---|---|---|---|
| A_class | 18 | $13,541 | 0.453% [0.049, 1.044] | $6,147 (13.9%), METAx 2022-02-03 | 86.6% | 1,400 (0) | $243,053 | 0 | 0 | 0, 0 | 11.55% |
| A_asset | 16 | $13,482 | 0.448% [0.049, 1.040] | $6,273 (14.2%), METAx 2022-02-03 | 86.7% | 1,396 (0) | $241,860 | 0 | 0 | 0, 0 | 11.56% |
| B | 19 | $2,979 | 0.130% [0.043, 0.245] | $976 (2.3%), MU-BP 2025-04-03 | 88.5% | 2,247 (1,158) | $419,450 | 0 | 0 | 0, 0 | 11.87% |
| C | 21 | $4,208 | 0.146% [0.075, 0.233] | $976 (2.3%), MU-BP 2025-04-03 | 89.1% | 1,457 (4) | $298,288 | 1,365 | 2.71% | 19.4%, 0.88% | 11.86% |
| C_p0 | 19 | $3,311 | 0.115% [0.048, 0.202] | $976 (2.3%), MU-BP 2025-04-03 | 89.1% | 1,461 (4) | $298,787 | 1,383 | 2.73% | 19.4%, 0.90% | 11.89% |

Other borrowers: `frac80` (80% of the limit): no bad debt in A, C, C_p0; B one event of $1.50. Liquidations A 2,
B 103 (101 pre-dark, $28,444 seized per account-year), C 2; C hedged 99 times at 0.12% of the loan a year; pool margin peak
24.4%, mean 0.09%. `frac50`: no bad debt anywhere; B 2 liquidations, C 2 hedges.

Two-asset accounts (NVDAx + SPYx, TSLAx + QQQx, METAx + GOOGLx; max borrower): bad debt A_class 0.094% (7
events, $1,077), B 0.026% ($221), C 0.020% ($227); liquidations 428 / 856 / 500; C hedge cost 2.06% a year; pool
margin peak 36.9%, mean 0.83%.

Paired differences (bad debt per loan-year, max borrower; none is distinguishable at 95%):

| pair | difference | 95% interval | resamples below zero |
|---|---|---|---|
| C - A_class | -0.307% | [-0.855, +0.082] | 91% |
| C - A_asset | -0.302% | [-0.855, +0.090] | 89% |
| B - A_class | -0.323% | [-0.923, +0.102] | 89% |
| C - B | +0.016% | [-0.036, +0.076] | 32% |
| C_p0 - B | -0.015% | [-0.049, +0.016] | 82% |

Flat grid (A, max borrower): bad debt per loan-year 0.000% up to a 70% weight, 0.061% at 75%, 0.189% at 80%,
0.466% at 85%, 2.10% at 90%; utilisation follows the weight (75.8%, 80.8%, 85.7%, 90.7%). At C's realised
utilisation (89.1%) the flat grid interpolates linearly to about 1.6% a year, about ten times C; at C's hour-weighted capacity
it is the 0.45% above. Kamino's NVDAx 55% and Jupiter Lend's 65% [R, Kamino's reserve metrics (api.kamino.finance/kamino-market/<market>/reserves/metrics) and Jupiter Lend's xStocks risk report (https://static-r2.jup.ag/lend/risk-research/xstocks-risk-report.pdf), both read 1 Dec 2026] show no bad debt here.

Where C is better: against B on forced sales (1,457 liquidations against 2,247; 4 pre-dark sales against 1,158;
$298k seized per account-year against $419k; for `frac80`, 2 against 103) and on what the borrower keeps through an event
(section 5); against A on bad debt as a point estimate (3.1 times lower) and on lender net return (11.86% against
11.55%).

## 5. Named episodes [E]

Fresh $50,000 accounts opened at the open of the previous trading day, max borrower; collateral kept = value of the
collateral after the event day's open.

| episode | A_class | B | C | C, keeper missed |
|---|---|---|---|---|
| Weekend 2020-03-13 to 16, eight tokens (gaps -10% to -14%) | no pre-weekend action; Monday liquidations; bad debt $48 (TSLAx) | TSLAx liquidated pre-weekend ($26,810); bad debt $0 | TSLAx hedged 4%; bad debt $703 (TSLAx) | bad debt $941 (TSLAx) |
| META 2022-10-27, -24.5% earnings | bad debt $6,007, nothing kept | sold $38,413 the evening before; no bad debt; keeps $8,209 | hedged 78% (margin 36% of collateral); no bad debt, no liquidation; keeps $37,189 | bad debt $6,744 |
| NVDA 2023-05-25, +26.1% earnings | keeps $62,860 | sold $35,930 the evening before; keeps $18,174 | hedged 61%; keeps $62,860 | keeps $62,860 |
| TSLA 2020-09-08, -14.9% Labor Day weekend | liquidated, keeps $3,838 | no pre-weekend action; liquidated, keeps $14,624 | same as B | same as B |
| NVDA 2024-08-05, -14.2% weekend | liquidated, keeps $12,219 | no action; liquidated, keeps $8,841 | same as B | same as B |
| NVDA 2026-11-23, +33.1% weekend | partial liquidation Friday, keeps $9,449 | full liquidation Friday close, bad debt $635 | same as B | no liquidation (the miss also skips it), keeps $57,501 |
| Counterfactual: full short of NVDAx at Friday 2026-11-20's close (`frac80` borrower, carry) | | | margin $6,063 (13.9% of the $43,733 short); Phoenix liquidates the short at the reopen; $8,538 of negative equity absorbed by Phoenix [A]; the lost margin stays in the debt; collateral $57,501; no bad debt | |
| Synthetic: 1.5 x each name's worst gap on 2020-03-16 (eight tokens) | bad debt $25,710 | $25,946 | $30,231 | $30,610 |

No short was ever liquidated by Phoenix in any out-of-sample run (margin = Phoenix maintenance + band + the
99.9% up-move), so the rally case exists only in the toy test and the counterfactual above.

Gaps beyond the calibration window in force (z beyond every z of the pooled sample before that 1 January): five,
all weekend up-gaps of SPY and QQQ (2017-04-24, 2020-11-09, 2026-11-23); none created bad debt in any regime. No
single-name down or earnings gap was beyond its pooled window (that window holds the whole universe's extremes).

## 6. Sensitivity [E]

**Keeper miss** (C, max borrower; 20 seeds each): p = 0: 0.115%; 1%: 0.119% (5-95% over seeds 0.115 to 0.132);
5%: 0.201% (0.121 to 0.417); 25%: 0.424% (0.214 to 0.723); 100%: 1.366%. Worst single event with misses: $7,786.

**Model-risk margin kappa** (multiple of 500/250 unhedged, 300/150 hedged; A re-matched to C's capacity each time):

| kappa | capacity (single names) | A | B | C_p0 |
|---|---|---|---|---|
| 0 | 89.7% | 3.62% | 3.51% | 2.69% |
| 0.5 | 87.2% | 0.82% | 0.51% | 0.45% |
| 1 | 84.7% | 0.45% | 0.13% | 0.115% |
| 1.5 | 82.2% | 0.30% | 0.051% | 0.073% |
| 2 | 79.7% | 0.17% | 0.037% | 0.033% |

**Other** (max borrower): table republished monthly instead of daily: A 0.45%, B 0.14%, C 0.14%; liquidation to
maintenance instead of initial: B 0.57%, C 0.42% (repeated small liquidations); C hedging to the initial level:
0.122%, cost 4.80%; A with a 2.5-point maintenance spread 0.42%, with 10 points 1.85%.

## 7. Second experiment: weekday nights on Phoenix's minute marks (in sample) [E]

635 weekday nights of the eight linked perps (June to November 2026; SPY and QQQ from September), an account at
the weekday initial limit at the close. Daily-grid view (only the open counts): 9 maintenance breaches, 2 losses
(GOOGL, NVDA). Path view (the keeper hedges 15 minutes after the first breach): 15 breaches, 0 losses; worst move
inside a 15-minute reaction window -2.3%. The daily grid's dark weekday night is conservative for B and C.

## 8. Assumptions and decisions

| label | item |
|---|---|
| [E] | Every number in sections 2 and 4 to 7, from `risk/out/backtest/*.csv`; two runs identical (section 3) |
| [E] | The out-of-sample functions at the calibration date reproduce the published `kappa`-layer `OPEN`, `WEEKEND`, `EVENT` rows (tiers and hedged) of all eight tokens exactly (test) |
| [E] | The fixed 2026 reaction-time sample never binds the `OPEN` row in any year (`calibration_oos.csv`) |
| [R] | Phoenix taker fee 3.5 bps, max leverage, band = 1 / leverage (`inputs/perp_markets.csv`); funding sign and size, Kamino 55%, Jupiter Lend 65% (Kamino's reserve metrics and Jupiter Lend's xStocks risk report, read 1 Dec 2026; funding from our survey of Phoenix funding before the build, whose record is not in this repository) |
| [D] | Out of sample from 2016 (burn-in 2012-2015), yearly expanding window, daily sigma; costs, basis, bonus, kappa fixed; `EXTENDED` and `NIGHT` rows dropped; weekday level = `OPEN` row of the `kappa` layer |
| [A] | Every night that ends in an 8-K 2.02 filing is treated as known at the previous close (a small look-ahead in favour of C); nights inferred from volume are ordinary nights |
| [D] | Daily grid; weekday nights dark for every regime; decisions at the close; hedge released at the next open |
| [D] | Liquidation restores the initial level, pro rata, hedge closed first; unprofitable liquidations are made whole by the pool (counted as bad debt) |
| [D] | A keeper miss skips both the hedge and the pre-close liquidation |
| [D] | Monthly cohorts of fresh accounts; episodes on fresh accounts opened the day before |
| [D] | Capacity = hour-weighted initial credit per dollar at $50k on the program's clock; A matched per class on C's out-of-sample average |
| [D] | Basis of AAPLx, GOOGLx, METAx = the measured token with the lowest p1 |
| [A] | $50,000 per account; 12% a year interest on all debt; A's maintenance = initial + 5 points |
| [A] | Funding 0 for the hedger (sensitivity -16% and +20%) |
| [A] | Keeper miss 1% per hedging boundary in the headline |
| [A] | Basis: piecewise-linear inverse CDF through p1, p50, p99, tails extended by one inter-quantile width |
| [A] | Perp cost above $100k and token cost above $1M linear in size (as the calibration) |
| [A] | Negative hedge equity after a reopen is absorbed by Phoenix, not charged to Vigil |

## 9. Limits

- **Daily grid.** No intraday path: liquidation at the open or close price, not at the breach (overstates bad debt
  on large session moves, e.g. NVDA 2026-11-20); weekday nights dark (overstates B and C's risk, section 7); the
  weekend hedge held to Monday's open instead of released Sunday 20:00.
- **Survivorship.** Eight names that exist and are tokenized today; the pooled samples are today's 55 names.
- **One venue for the perp, with a short history.** Phoenix's own candles start June 2026; its costs (one
  afternoon, one evening, one night of depth), band, leverage and fee are applied to 2016-2026. There was no
  Phoenix perp in 2016: the hedge is hypothetical before mid-2026.
- **Costs and basis fixed** at Nov-Dec 2026 measurements; basis from three published quantiles; no funding data.
- **Few events.** The A-versus-C bad-debt difference rests on 18 events in 11 years; every difference in
  section 4 is inside its 95% interval.
- **The max borrower is ground down** within a month by repeated liquidations, so book totals weigh the first days
  of each cohort more; the fresh-account episodes remove this for the named events.
- **Weekend and event rows only**: `EXTENDED` and `NIGHT` are not tested; neither is the `PRE`-window timing
  within the session, corporate actions, issuer freezes or Phoenix open-interest caps.

## 10. What the backtest contradicts or adds to the design and the model

1. **Rule C ("smallest hedged notional that makes the account healthy")**: hedging to maintenance leaves a
   larger unhedged residual than B's liquidation to the initial level; on gaps beyond the `WEEKEND` buffer C loses
   more than B (toy and synthetic stress). Hedging to initial costs 4.80% a year and was not safer on history.
2. **The design's "what hedging really costs is the margin"**: for the borrower the perp legs dominate ($76k of legs
   against $2.7k of interest on margin, max borrower, 11 years). For the pool the margin is small on average
   (0.9% of loans) but peaks at 19% (single-asset book) and 37% (two-asset accounts), on 2021-01-27.
3. **The design's "no bad debt by construction" on a rally**: holds in the counterfactual, but only because Phoenix
   absorbs $8,538 of negative equity on a $43,733 short ([A]); if Phoenix charged it to the hedge account it would
   be Vigil's debt.
4. **Equal capacity is not equal lending**: at the same hour-weighted capacity the session-aware borrower draws
   2.5 points more (it borrows at the open, on the weekday row), which is why C liquidates more than A.
5. **The `WEEKEND` row rarely binds out of sample** for an account at the weekday limit when sigma is moderate
   (March 2020 Friday, August 2024, September 2020): the pre-dark hedge then does nothing and a large weekend gap
   is met like in A.
6. **The burn-in is set by the earnings sample**: the calibration cannot produce an `EVENT` row before 2016 on
   this universe.

## 11. Files

- `risk/src/vigil_risk/backtest/` (package): `__init__.py`, `engine.py`, `market.py`, `weights.py`, `runner.py`,
  `metrics.py`, `intraday.py`. A package and not `vigil_risk/backtest.py`: `calibrate.code_sha256()` hashes
  `vigil_risk/*.py` into risk-params.json's hashed part, so a new top-level module would change the calibration's
  code hash at its next regeneration.
- `risk/scripts/run_backtest.py`, `risk/scripts/make_notebook_03.py`.
- `risk/tests/test_backtest_engine.py` (18 tests), `risk/tests/test_backtest_data.py` (7).
- Outputs: `risk/out/backtest/*.csv`, `summary.md`, `inputs.json`; `risk/notebooks/03_backtest.ipynb` (executed);
  `risk/figures/20_oos_z_by_year.png`, `21_weights_over_time.png`, `22_flat_frontier.png`,
  `23_bad_debt_by_year.png`, `24_episodes.png`, `25_26_sensitivity.png`.
- Not touched: `risk/src/vigil_risk/*.py` (calibration), the session vectors, `risk/out/risk-params.json`.
