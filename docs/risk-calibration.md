# Risk calibration v1 (R04): receipt, 2 Dec 2026

What this is: the code under `risk/` that turns the measured data into the per-asset weight tables the program
stores (`set_weight_table`), and the file an admin loads, `risk/out/risk-params.json`, with the 32-byte hash the
pool records as `risk_params_hash`. The model is spec section 5:

```
w(a, s, k, L)     = 1 - [ R(a, s, L) + lambda(a, s, k) + beta(a) ]
w_hedged(a, s, L) = 1 - [ beta(a) + lambda_perp(a) + shortfall(a, s, L) ]
```

L is the level (maintenance at the 99% quantile, initial at 99.9%), k the size tier (brackets: below $10,000,
$10,000 to $100,000, above). Weights are basis points; risk is rounded up, weights down.

Labels: **[E]** executed here, **[R]** read on a source, **[I]** inferred, **[A]** assumption, **[D]** decision.

## 1. Commands

```
cd risk && uv sync
uv run python scripts/fetch_phoenix.py      # once: Phoenix 1-minute candles, 52 equity perps (read-only GETs)
uv run python scripts/build_inputs.py       # once, needs the internal research folder: writes risk/inputs/*.csv
uv run python scripts/regenerate.py         # the one command: everything below, from cached data, no network
uv run pytest
```

`regenerate.py` reads the R01 tables (`risk/out/gaps.parquet`, `intraday_5m.parquet`, `dark_1h.parquet`), the
Phoenix candle cache (`risk/data/raw/phoenix/1m/*.json.gz`) and the curated measurements (`risk/inputs/*.csv`), and
writes `risk/out/risk-params.json`, `phoenix_night_stats.md`, `up_gap_stats.md`, `exit_costs.md`,
`calibration_summary.md`, the intermediate parquet tables, `risk/notebooks/02_calibration.ipynb` (executed) and
`risk/figures/10_*.png` to `13_*.png`. It validates every table against the program's invariants, re-reads the
file, recomputes the hash and validates it against `docs/contracts/risk-params.schema.json`; any failure stops it.
It takes about 10 minutes, most of it the notebook's sensitivity runs. The last line it prints is the hash.

## 2. Results [E]

`risk_params_hash` = `4f5fd154fa9ce2b1287862f28491ffc54be235f83896eb5dcf98ad461e93b099`, `params_version` 1,
calibration date 2026-11-30. Two consecutive runs of `scripts/regenerate.py` on 2 Dec (both exit 0) printed the
same line:

```
run1: risk_params_hash 4f5fd154fa9ce2b1287862f28491ffc54be235f83896eb5dcf98ad461e93b099
run2: risk_params_hash 4f5fd154fa9ce2b1287862f28491ffc54be235f83896eb5dcf98ad461e93b099
```

and the two files differ only in `unhashed.generated_at_utc`. 14 collateral tokens (the mints whose PDA escrow was
simulated in wave 2): AAPLx, CRCLx, GOOGLx, METAx, NVDAx, QQQx, SPYx, TSLAx (xStocks); ANT, MU, NVDA, SPCX, TSLA
(Backpack, suffixed `-BP`); NVDAon (Ondo).

Headline weights (bps of value; initial / maintenance; tiers below $10k, $10k to $100k, above $100k; the last
column is the price-move risk R alone). SPCX-BP and ANT-BP are the short-history names (117 and 6 gap intervals).

| token | row | tier0 init / maint | tier1 init / maint | tier2 init / maint | hedged init / maint | R init / maint (bps) |
|---|---|---|---|---|---|---|
| NVDAx | OPEN | 9488 / 9691 | 9457 / 9661 | 6063 / 6266 | 9897 / 9899 | 444 / 240 |
| NVDAx | EXTENDED | 9430 / 9743 | 9418 / 9730 | 9096 / 9409 | 9897 / 9900 | 483 / 170 |
| NVDAx | NIGHT | 9438 / 9750 | 9426 / 9738 | 9181 / 9493 | 9897 / 9900 | 483 / 170 |
| NVDAx | WEEKEND | 6357 / 8796 | 6345 / 8784 | 2950 / 5390 | 9870 / 9887 | 3556 / 1117 |
| NVDAx | EVENT | 2690 / 5725 | 2678 / 5713 | 0 / 2318 | 9597 / 9802 | 7223 / 4188 |
| NVDAx | NIGHT (whole window) | 9087 / 9417 | 9074 / 9405 | 8830 / 9160 | 9890 / 9895 | 834 / 504 |
| TSLAx | OPEN | 9622 / 9753 | 9522 / 9653 | 6702 / 6833 | 9899 / 9901 | 286 / 155 |
| TSLAx | EXTENDED | 9600 / 9801 | 9591 / 9792 | 9339 / 9540 | 9899 / 9901 | 311 / 110 |
| TSLAx | NIGHT | 9607 / 9808 | 9598 / 9799 | 9419 / 9620 | 9899 / 9901 | 311 / 110 |
| TSLAx | WEEKEND | 8442 / 9333 | 8342 / 9233 | 5521 / 6413 | 9884 / 9890 | 1466 / 575 |
| TSLAx | EVENT | 5258 / 7212 | 5157 / 7111 | 2337 / 4291 | 9809 / 9855 | 4651 / 2697 |
| TSLAx | NIGHT (whole window) | 9381 / 9594 | 9372 / 9584 | 9193 / 9406 | 9895 / 9898 | 537 / 324 |
| SPYx | OPEN | 9756 / 9841 | 9699 / 9784 | 7056 / 7141 | 9903 / 9903 | 158 / 73 |
| SPYx | EXTENDED | 9830 / 9875 | 9820 / 9866 | 9643 / 9689 | 9903 / 9904 | 85 / 40 |
| SPYx | NIGHT | 9833 / 9878 | 9824 / 9869 | 9679 / 9724 | 9903 / 9904 | 85 / 40 |
| SPYx | WEEKEND | 9111 / 9561 | 9054 / 9503 | 6411 / 6861 | 9894 / 9897 | 804 / 354 |
| SPYx | EVENT | 9111 / 9561 | 9054 / 9503 | 6411 / 6861 | 9900 / 9902 | 804 / 354 |
| SPYx | NIGHT (whole window) | 9670 / 9752 | 9661 / 9742 | 9516 / 9597 | 9902 / 9903 | 248 / 166 |
| QQQx | OPEN | 9648 / 9781 | 9551 / 9684 | 5569 / 5702 | 9893 / 9894 | 247 / 114 |
| QQQx | EXTENDED | 9787 / 9857 | 9776 / 9847 | 9616 / 9687 | 9894 / 9895 | 133 / 62 |
| QQQx | NIGHT | 9777 / 9848 | 9767 / 9837 | 9512 / 9583 | 9894 / 9895 | 133 / 62 |
| QQQx | WEEKEND | 8521 / 9371 | 8424 / 9274 | 4442 / 5292 | 9882 / 9886 | 1374 / 524 |
| QQQx | EVENT | 8521 / 9371 | 8424 / 9274 | 4442 / 5292 | 9888 / 9892 | 1374 / 524 |
| QQQx | NIGHT (whole window) | 9524 / 9650 | 9513 / 9640 | 9259 / 9385 | 9891 / 9893 | 386 / 260 |
| SPCX-BP | OPEN | 9572 / 9724 | 9547 / 9699 | 9169 / 9321 | 9889 / 9890 | 333 / 180 |
| SPCX-BP | EXTENDED | 9528 / 9762 | 9528 / 9762 | 9366 / 9600 | 9889 / 9891 | 362 / 128 |
| SPCX-BP | NIGHT | 9537 / 9771 | 9531 / 9765 | 9366 / 9600 | 9889 / 9891 | 362 / 128 |
| SPCX-BP | WEEKEND | 8203 / 9121 | 8193 / 9111 | 7815 / 8733 | 9866 / 9876 | 1686 / 769 |
| SPCX-BP | EVENT | 4477 / 6751 | 4467 / 6741 | 4089 / 6363 | 9752 / 9828 | 5412 / 3138 |
| SPCX-BP | NIGHT (whole window) | 9273 / 9521 | 9267 / 9515 | 9103 / 9350 | 9883 / 9888 | 625 / 377 |
| ANT-BP | OPEN | 9095 / 9475 | 9053 / 9433 | 8493 / 8873 | 9896 / 9900 | 829 / 449 |
| ANT-BP | EXTENDED | 9005 / 9589 | 9002 / 9587 | 8780 / 9364 | 9896 / 9902 | 902 / 318 |
| ANT-BP | NIGHT | 9010 / 9594 | 9002 / 9586 | 8780 / 9364 | 9896 / 9902 | 902 / 318 |
| ANT-BP | WEEKEND | 5699 / 7990 | 5674 / 7965 | 5114 / 7404 | 9845 / 9880 | 4209 / 1918 |
| ANT-BP | EVENT | 0 / 2075 | 0 / 2049 | 0 / 1489 | 0 / 8433 | 13510 / 7833 |
| ANT-BP | NIGHT (whole window) | 8353 / 8971 | 8344 / 8963 | 8122 / 8741 | 9881 / 9893 | 1560 / 942 |

All 14 tokens: `risk/out/calibration_summary.md`. Bootstrap 95% intervals of R (sample quantile only, B = 200)
for the headline cells, in `unhashed.bootstrap_headline`; for example NVDAx `WEEKEND` initial R 3,556 bps
[1,978, 6,086] (tier 0 weight 3,826 to 7,935), maintenance 1,116 [858, 1,435]; `EVENT` initial 7,223 [6,086,
8,586]; SPYx `WEEKEND` initial 803 [475, 1,415]; TSLAx `WEEKEND` initial 1,466 [820, 2,192]; SPCX-BP `WEEKEND`
initial 1,686 [1,524, 1,819] (pooled, empirical).

**Fitted cells** (R from a GPD tail, not an empirical quantile), per token in `fitted_cells`:
- every long-history single name (AAPL, GOOGL, META, MU, NVDA, TSLA tokens): `WEEKEND` both levels (own sample of
  about 810 weekend and holiday gaps), `EVENT` initial;
- SPYx, QQQx: also `OPEN` initial, `EXTENDED` both, `NIGHT` initial, the whole-window `NIGHT` both, `EVENT` both
  (the ETF group's intraday and night samples are 970 to 3,658 moves);
- CRCLx, SPCX-BP, ANT-BP (pooled): `EVENT` initial only.

## 3. Inputs and sample sizes [E]

| Input | Window | Size |
|---|---|---|
| Close-to-open gaps (R01) | 2012-01-04 to 2026-11-30 | 145,768 intervals, 55 underlyings; single names pooled: 26,096 weekend + holiday (z), 1,896 earnings nights (z) |
| Stock 5-minute bars, pre / regular / post (R01) | 2026-10-05 to 2026-12-01 (59 days) | single names, 15-minute moves: 47,564 regular, 21,302 post, 39k pre |
| Stock "dark" window, last post print to first pre print (R01) | 2024-12-03 to 2026-12-01 | 16,642 single-name weekday nights |
| **Phoenix 1-minute mark candles, every equity perp** | 2026-06-10 16:26 UTC to 2026-12-02 09:40 UTC | 52 markets, **3,672 market-nights**, 1 to 121 nights per market; 2,099,132 moves (5, 15, 60 minutes) |
| Perp sale depth | OPEN: Tue 1 Dec 13:31 to 15:55 ET; EXTENDED: 16:25 to 19:42 ET; NIGHT: 20:10 to 03:43 ET | one afternoon, one evening, one night |
| Token sale quotes (Jupiter Metis AMM and Ultra) | 2 runs in OPEN (1 Dec 13:53, 13:59 ET), 7 runs 16:42 to 03:08 ET | 14 tokens x 4 sizes per run |
| Token-to-index basis | 91 days, hourly (wave 1) | 10 of the 14 tokens |

**The Phoenix night sample is short and is one regime.** Nights per linked market: NVDA 121, AAPL 121, SPCX 119,
TSLA 116, MU 116, GOOGL 116, META 113, CRCL 104, SPY 59, QQQ 59, ANT 8; five markets (CRDO, CRM, SHAZ, SNOW, SOXL)
have one night, because their own candles start on 1 Dec. Every NIGHT number below rests on June to December 2026
only, and on one night (Tue 1 to Wed 2 Dec) for night depth.

Granularity [E]: the candle history serves 1m at the finest; `1s` and `5s` returned no bar for any window probed
(1 hour to 90 days back) on both `/v1/candles` and `/v1/candles_v2`. Each market's daily series starts with bars
tagged `externalSource` (a backfill from another venue); only Phoenix's own bars are used (first own day NVDA
2026-06-10). The price used is `markClose`. 169 HTTP 429 answers during the fetch were retried with the shared
backoff (1, 2, 4, 8 s) and logged; no request failed.

### Night against pre- and post-market, same dates [E]

On the 2,878 market-nights where Phoenix has the post-market of D, the night of D and the pre-market of D+1
(single names pooled, 15-minute moves, 99.9% lower quantile):

| Phase | Phoenix raw | Phoenix z | Stock prints, same dates, z |
|---|---|---|---|
| Post-market (16:00 to 20:00) | -341 bps | -0.84 | -1.02 |
| Night (20:00 to 04:00) | -150 bps | -0.36 | (no prints) |
| Pre-market (04:00 to 09:30) | -213 bps | -0.51 | -0.55 |

ETFs (SPY, QQQ): post -0.81 z, night -0.50 z, pre -0.47 z. The night is the calmest of the three phases in this
sample, for single names by a factor of 1.4 to 2.3 in z. Full tables: `risk/out/phoenix_night_stats.md`.

## 4. Modelling choices

**R (price-move risk)**
- [D] Every R is a quantile of z = move / sigma, multiplied by the asset's sigma at the calibration date
  (2026-11-30 close). sigma = sd of the last 60 daily close-to-close total returns (at least 40). Not scaled by
  the square root of time (spec 5).
- [D] Which sample feeds which row (spec 5 table and 4.5):
  - `OPEN`: 15-minute moves in the regular session, pooled over the group; the worse of the stock's 5-minute
    bars and Phoenix's candles.
  - `EXTENDED`: 15-minute moves, pooled over the group; the worst of pre and post, stock and Phoenix.
  - `NIGHT` (default variant): 15-minute moves at night on Phoenix's candles, pooled over the group, never below
    the `EXTENDED` risk (spec rule). The floor binds for every asset at both levels.
  - `NIGHT` (whole-window variant, `weight_table_night_whole_window`): the stock's whole 20:00 to 04:00 move
    (dark window, weekday nights), pooled, same floor. Both tables are in the hashed file; switching is loading the
    other table, no recalibration.
  - `WEEKEND`: the whole closed-period gap, Friday close to Monday open and holiday closures, earnings excluded
    (`closed_long_ex_earn`).
  - `EVENT`: earnings nights (reported 8-K 2.02 and inferred), pooled over the group always (no name has more
    than 65). Groups with no earnings (ETFs): the `WEEKEND` sample.
- [D] Reaction time is 15 minutes, the long end of spec 5's "5 to 15 minutes", equal to the `PRE` window.
- [D] Pooling: reaction-time rows always use the group's pooled sample (per-name intraday samples cover 59 days
  of stock bars or at most 121 Phoenix nights). Gap rows use the name's own sample when it has at least 500 gap
  intervals and the sample supports the level, else the group's (spec 5). Short histories among the 14 tokens:
  SPCX (117 intervals), CRCL (373), ANT (6), all pooled.
- [D] Estimator: empirical quantile when at least 10 observations lie beyond it, else the GPD tail fit of
  `tails.py` (threshold at the worst 10%, at least 30 exceedances), else the next sample in the chain. Every cell
  records its sample and method (`samples`, `fitted_cells` in the file). The initial R is never below the
  maintenance R.
- [D] sigma for a name with fewer than 40 daily returns: the larger of its own sd (at least 5 returns) and the
  group's 90th percentile of current sigmas. Applies to ANT only (6 returns, own sd 968 bps a day).

**lambda (exit cost)**
- [D] Exit actually used per row: `OPEN` the token's AMM sale in `OPEN` (liquidation is `OPEN`-only, spec 4.4);
  `EXTENDED`, `NIGHT` the perp sale in that session plus Phoenix's 3.5 bps taker fee [R, market list]; `WEEKEND`
  the worse of the token sale in `OPEN` and the perp sale in `EXTENDED` (the exit after the reopen); `EVENT` the
  worst of those and the night perp sale (the exit after the jump).
- [D] AMM only (Jupiter Metis). Ultra (AMM + RFQ) quotes are recorded in the table but not used: an RFQ fill is
  discretionary, cannot be reached by a program, and was measured on one afternoon.
- [D] Token cost is measured against multiplier x mark (a token worth 1.0075 shares is not a 75 bps gain).
- [D] Each cell is the worst run in its session. Empty cells are never interpolated; fallback rules, in order:
  P1 impact over a $1k sale + the worst $1k cost of any market that session; P2 the market's worst other session;
  P3 the worst market; P4 for $1M not fully filled: linear depth, 10 x the $100k cost, at least any partial or
  other-session $1M figure; T1 the token's worst other session; T2 no measured exit: the whole slice (weight 0).
  The rule used is written per row in `lambda_rules`.
- [D] Tiers are brackets (spec 4.4). lambda per tier is the smallest constant that keeps the bracketed deduction
  above the total cost at every measured size ($1k, $10k, $100k, $1M), then made non-decreasing. It bound once:
  SPCX perp in `EXTENDED` (secant 16 bps under the 20 bps of tier 0). Above $1M no cost is measured: per-asset caps
  must keep positions under $1M.
- [D] Thresholds $10,000 and $100,000: they sit on measured sizes, so every bracket's lambda is a secant between
  two measurements. The data does not argue for others: the cost jump is between $100k and $1M for every market
  and token.
- [D] `lambda_perp` of the hedged slice: the worst average cost of a $100k perp sale over `OPEN`, `EXTENDED`,
  `NIGHT`, plus the fee (one hedged pair per row on chain, no tiers).

**beta (basis)**
- [D] beta = the 1% lower quantile of token / (k x index) - 1, worst over open, overnight and weekend, as a cost
  (91 days, wave 1; k is the unit factor estimated there). Used at both levels (no 0.1% quantile was measured).
  Not measured for AAPLx, GOOGLx, METAx, NVDAon: the worst measured value (98 bps).

**shortfall (proposal) [D]**
- The short is margined to survive the L-level up-move U of the interval in which no top-up can happen:
  margin = Phoenix maintenance (half of 1 / max leverage) + band (1 / max leverage, `WEEKEND` only, spec 4.4 "the
  band plus the reopen gap upward") + U. The file publishes it per row and level as `hedge_margin`.
- Over that up-move the short's loss U x H hits the hedge account's equity E in full while the long's gain is
  credited at w_hedged, so health falls by (1 - w_hedged) x U x H. Charging that in the weight:

  ```
  w_hedged  = (1 - beta - lambda_perp - U) / (1 - U)        (0 when U >= 1 - beta - lambda_perp)
  shortfall = U (beta + lambda_perp) / (1 - U)
  ```

- U comes from the up tails: reaction-time up-moves for `OPEN`, `EXTENDED`, `NIGHT` (floored at `EXTENDED`), the
  closed-period up-gap plus the band for `WEEKEND`, the earnings up-gap for `EVENT`.
- A rally beyond U is the (1 - L) tail: Phoenix may liquidate the short, but the stock has gained more than the
  margin lost (spec 4.4), so no bad debt; H drops and the health check applies the unhedged weight to the slice.

**Hash, file, validator [D]**
- Canonical form of the hashed part: JSON, keys sorted, no whitespace, ASCII, integers only (|n| < 2^53), no
  floats, booleans or nulls; identical to RFC 8785 for this subset. SHA-256 of it is `risk_params_hash`.
- Hashed: format, `params_version` (1), calibration date, data windows, levels, thresholds (micro-USD), source hash
  of `vigil_risk/*.py`, SHA-256 of all 59 input files, and per token: mint, issuer, underlying, perp, group,
  sigma, sample sizes, samples and methods, integer components, both tables. Not hashed: run time, bootstrap
  intervals, float components.
- The validator restates `registry.rs` `validate_weight_table` and the state types: two thresholds, above zero,
  strictly increasing, u64; five rows in storage order, three tiers each and a hedged pair; every weight an
  integer in [0, 10,000]; initial <= maintenance in every cell including hedged; non-increasing with the tier;
  hedged >= tier 0 of the same row and level. It raises on any violation; nothing is clipped. The only floor is a
  risk of 10,000 bps or more, written as weight 0 and listed in `zero_weight_cells`.

## 5. Findings

- **No invariant violation** for any of the 14 tokens, either table [E].
- **The `NIGHT` floor binds everywhere**: Phoenix's 15-minute night moves (0.37 z at 99.9%, single names) are below
  the `EXTENDED` ones (0.93 z, the stock's post-market), so `NIGHT` = `EXTENDED` risk plus the night perp cost.
- **The current sigma dominates the gap rows.** NVDA's 60-day sd is 517 bps a day (it holds the +33% open of
  2026-11-23); with it the `WEEKEND` initial R is 3,556 bps and `EVENT` initial R 7,223 bps (weight 27% at tier 0).
- **`OPEN` is below `NIGHT` above $100k** for every token: the AMM cannot absorb $1M (NVDAx $1M sale 3,091 bps)
  while the perp's $1M is extrapolated. Weight 0 above $100k in `OPEN`, `WEEKEND`, `EVENT` for AAPLx, METAx,
  TSLA-BP (no $1M AMM route).
- **NVDAon** passes the escrow test but its AMM pool held about $2.4k: weight 0 in `OPEN`, `WEEKEND`, `EVENT`. Its
  RFQ quote was 1 bps at $1M; listing rule 3 accepts "a standing RFQ quote", which was measured once.
- **ANT-BP** (6 daily returns): `EVENT` initial weights 0, hedged `EVENT` initial 0 (U above 100%).
- **Hedge margin across earnings** at the initial level: 7,816 bps of notional for NVDAx, 6,002 for SPCX-BP.

## 6. What the model does not capture

- Jumps inside `OPEN` or `EXTENDED` beyond 15 minutes of reaction (keeper latency, congestion, a failed CPI).
- Night depth and night perp costs from one calm night (sells only, simulated); no pre-market or weekend depth.
- Token exits outside the AMM routes Jupiter saw; RFQ availability at night or at weekends.
- Basis tails beyond the 1% quantile; basis under stress; issuer actions (freeze, pause, seizure).
- Correlation across assets (each table is per asset); concentration of one borrower in several tokens.
- Regime change in sigma: the table uses today's 60-day sd; it must be recalibrated as sigma moves.
- Size above $1M; Phoenix open-interest caps; the liquidation bonus the liquidator needs.
- The hedged slice's own token exit at liquidation (spec 5's w_hedged has no token term).

## 7. Points where spec 5 was silent, ambiguous or contradicted by the data

1. **shortfall** is undefined; the proposal above is a [D] to review.
2. **w_hedged has a size argument** (lambda_perp(a, x)) but the on-chain row has one hedged pair: $100k used.
3. **w_hedged omits the token's own exit cost** although a liquidated hedged slice still sells the token in `OPEN`.
4. **Pooling rule** covers names under 500 intervals; silent on long names per row and on intraday samples (59
   days): reaction rows pooled for all, gap rows own when supported.
5. **sigma without 60 days of history** (ANT): not covered; rule above.
6. **"Current" sigma** makes the weights swing with one event: NVDA's sd includes 2026-11-23. The spec does not
   say whether an event inside the window should count.
7. **`EVENT` for ETFs**: no earnings distribution; `WEEKEND` used.
8. **`OPEN` exit**: the spec's "token sale in `OPEN`" makes `OPEN` the lowest row above $100k, against the intuition
   that `OPEN` is the safest session; the `PRE` overlay then bites at 09:15.
9. **`NIGHT` "provisional until three nights agree"**: depth exists for one night; the reaction-time risk is
   floored anyway.
10. **Band plus gap** for the weekend margin is read literally (added), although the band move is inside the gap.
11. **Spec 4.5 quotes $100k at night at 13 to 15 bps**; the worst pass was 25 bps (NVDA), used here.
12. **beta at 99.9%**: only the 1% quantile was measured.
13. **`EXTENDED` pre-market perp depth** was never measured (fallback P2).
14. Spec 5's table quotes the pre/post-market 15-minute q99 for the `OPEN` row as well; `OPEN` is measured here on
    regular-session moves.

## 8. Tests [E]

```
$ cd risk && uv run pytest
86 passed in 2.78s                          (exit 0)
  tests/test_calibrate.py      40   canonical form and round trip, hash stability, unhashed part outside the
                                    hash, validator on each invariant and against an independent predicate
                                    (400 random tables), model never returns a refused table (40 perturbed
                                    runs), weights fall with sigma and with the level, initial <= maintenance,
                                    rounding never raises a weight, NIGHT floor, pooling below 500 intervals
                                    and the switch at 500, fitted tail where the sample is short, every exit
                                    fallback rule (P1 to P4, T2) against a measured control, bracket lambdas
                                    cover the cost, determinism, schema accepts the file and rejects a bad one,
                                    the published file's hash, tables, schema and absence of absolute paths
  tests/test_moves.py          20   exit clock against the program's rules and the pinned session vectors,
                                    minute moves never straddle a session or a gap, sigma without look-ahead,
                                    up-gap tables equal the negated down machinery
  tests/test_gaps.py 8, test_sessions.py 15, test_session_vectors.py 3   unchanged, green
$ uv run python scripts/export_session_vectors.py --check     (exit 0)
```

`vigil_risk/sessions.py` and the exported vectors are unchanged.

## 9. Files

- Code: `risk/src/vigil_risk/{calibrate,moves,exit_clock,exit_costs,phoenix_candles,upgaps,report}.py`
  (new), `http.py` (one host spacing entry for perp-api.phoenix.trade).
- Scripts: `risk/scripts/{regenerate,fetch_phoenix,build_inputs,make_notebook_02}.py`.
- Curated inputs (committed): `risk/inputs/{collateral,basis,perp_markets,exit_costs}.csv`.
- Outputs: `risk/out/risk-params.json`, `risk/out/{phoenix_night_stats,up_gap_stats,exit_costs,calibration_summary}.md`,
  `risk/notebooks/02_calibration.ipynb`, `risk/figures/1{0,1,2,3}_*.png`.
- Contract: `docs/contracts/risk-params.schema.json`.
- Tests: `risk/tests/test_calibrate.py`, `risk/tests/test_moves.py`.
