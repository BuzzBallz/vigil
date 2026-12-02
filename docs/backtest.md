# Backtest of the risk model (R05): receipt

Labels: **[E]** executed here, **[R]** read on a source, **[I]** inferred, **[A]** assumption, **[D]** decision.

## 1. Design (written before the code, 2 Dec 2026)

### 1.1 Question

Three regimes on the same history and the same borrowers:

- **A, flat haircut**: one initial weight `w` per asset class at all times, maintenance `w + s`, no action before
  a dark period; liquidation only in `OPEN`. Run for a grid of `w` (40% to 90% by 5 points, which contains Kamino's
  NVDAx 55% and Jupiter Lend's 65% [R, spec section 2]) and for the `w` that gives the **same average borrowing
  capacity as C** (one per class: single names, equity ETFs), plus a per-asset match as a stronger competitor.
- **B, session-aware weights, no hedge**: the calibration's weights by row (weekday, `WEEKEND` and closed days,
  `EVENT`), the lower row applying from the pre-close window. An account above the next row's limit before a dark
  period is de-risked in that window by a liquidation (the program has no other way to sell collateral).
- **C, session-aware weights with the hedge before the dark (the product)**: the same weights; before a dark
  period whose weights are lower, the keeper shorts the perp for the smallest hedged notional `H*` that makes the
  account healthy at the next row's maintenance level (rule C, spec 4.4); the hedged slice counts at the hedged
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
- **Earnings schedule**: an `EVENT` night is known in advance only when it comes from an SEC 8-K item 2.02 filing
  (`earnings_source = sec_8k_2.02`); nights inferred from volume (ex post) are treated as unscheduled: the backtest
  does not know them in advance, while the calibration's own pooled sample keeps them as the calibration does.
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
  Monday open (the spec's own reading of the `WEEKEND` row, which covers the whole Friday-close to Monday-open gap).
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
- **Interest**: 12% a year on all debt, hedge margin included (spec 4.3: D includes the USDC advanced to the
  hedge account), compounded daily over calendar days [A: the launch curve's rate at the 80% kink, spec 4.7].

### 1.5 Mechanics and frictions

- **Health** (spec 4.3): `C = sum w_hedged min(V, H) + bracketed w(row, tier) max(V - H, 0)`, healthy iff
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
  receive 16 to 20% a year [R, spec section 2, [E] there]; taking no credit for it is conservative for the
  borrower's cost. Sensitivity: shorts pay 20% a year (a flip), shorts receive 16% a year.
- **Hedge margin**: drawn from the pool into the hedge account (D and E rise together): Phoenix maintenance
  (0.5 / max leverage) + the band on `WEEKEND` (1 / max leverage) + the up-move `U` of the next row at the initial
  level (the calibration's `hedge_margin` formula, evaluated with the year's z and the day's sigma). Tracked as pool
  liquidity needed, peak and average, as a fraction of the trading loans outstanding.
- **Phoenix liquidates the short** at the reopen when the hedge account's equity falls below Phoenix's maintenance
  margin on the new notional; equity below zero is absorbed by Phoenix (not by Vigil) [A]. The account is then
  unhedged, with a stock that gained more than the margin lost (spec 4.4).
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
  rally is shown as an explicit **counterfactual**: a user-triggered full short (the carry of spec 4.4 rule B, tier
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
3. **Forced sales, C against A: worse.** C 1,457 liquidations and $298k of collateral seized a year, A 1,400 and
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
8. **With a 1.5 x kappa**, B (0.051%) is below C (0.073%).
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

| max borrower | bad-debt events | bad debt | per loan-year [95%] | worst event | utilisation | liquidations (pre-dark) | seized a year | hedges | hedge cost, % of loan a year | pool margin / loans: peak, mean | lender net |
|---|---|---|---|---|---|---|---|---|---|---|---|
| A_class | 18 | $13,541 | 0.453% [0.049, 1.044] | $6,147 (13.9%), METAx 2022-02-03 | 86.6% | 1,400 (0) | $243,053 | 0 | 0 | 0, 0 | 11.55% |
| A_asset | 16 | $13,482 | 0.448% [0.049, 1.040] | $6,273 (14.2%), METAx 2022-02-03 | 86.7% | 1,396 (0) | $241,860 | 0 | 0 | 0, 0 | 11.56% |
| B | 19 | $2,979 | 0.130% [0.043, 0.245] | $976 (2.3%), MU-BP 2025-04-03 | 88.5% | 2,247 (1,158) | $419,450 | 0 | 0 | 0, 0 | 11.87% |
| C | 21 | $4,208 | 0.146% [0.075, 0.233] | $976 (2.3%), MU-BP 2025-04-03 | 89.1% | 1,457 (4) | $298,288 | 1,365 | 2.71% | 19.4%, 0.88% | 11.86% |
| C_p0 | 19 | $3,311 | 0.115% [0.048, 0.202] | $976 (2.3%), MU-BP 2025-04-03 | 89.1% | 1,461 (4) | $298,787 | 1,383 | 2.73% | 19.4%, 0.90% | 11.89% |

Other borrowers: `frac80` (80% of the limit): no bad debt in A, C, C_p0; B one event of $1.50. Liquidations A 2,
B 103 (101 pre-dark, $28,444 seized a year), C 2; C hedged 99 times at 0.12% of the loan a year; pool margin peak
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
it is the 0.45% above. Kamino's NVDAx 55% and Jupiter Lend's 65% [R, spec section 2] show no bad debt here.

Where C is better: against B on forced sales (1,457 liquidations against 2,247; 4 pre-dark sales against 1,158;
$298k seized a year against $419k; for `frac80`, 2 against 103) and on what the borrower keeps through an event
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
| [R] | Phoenix taker fee 3.5 bps, max leverage, band = 1 / leverage (`inputs/perp_markets.csv`); funding sign and size (spec section 2); Kamino 55%, Jupiter Lend 65% (spec section 2) |
| [D] | Out of sample from 2016 (burn-in 2012-2015), yearly expanding window, daily sigma; costs, basis, bonus, kappa fixed; `EXTENDED` and `NIGHT` rows dropped; weekday level = `OPEN` row of the `kappa` layer |
| [D] | Only 8-K 2.02 earnings nights are known in advance |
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

## 10. What the backtest contradicts or adds to the spec and the model

1. **Spec 4.4 rule C ("smallest hedged notional that makes the account healthy")**: hedging to maintenance leaves a
   larger unhedged residual than B's liquidation to the initial level; on gaps beyond the `WEEKEND` buffer C loses
   more than B (toy and synthetic stress). Hedging to initial costs 4.80% a year and was not safer on history.
2. **Spec 5 "what hedging really costs is the margin"**: for the borrower the perp legs dominate ($76k of legs
   against $2.7k of interest on margin, max borrower, 11 years). For the pool the margin is small on average
   (0.9% of loans) but peaks at 19% (single-asset book) and 37% (two-asset accounts), on 2021-01-27.
3. **Spec 4.4 "no bad debt by construction" on a rally**: holds in the counterfactual, but only because Phoenix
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
