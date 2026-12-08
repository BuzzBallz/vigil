# Risk calibration: receipts

Labels: **[E]** executed here, **[R]** read on a source, **[I]** inferred, **[A]** assumption, **[D]** decision.
v2 (below) is the current calibration; v1 is kept further down as history.

**On mainnet since [E].** TSLAx's v2 table was written on mainnet on 4 Dec 2026 as risk-parameters
version 2, hash `9f3b8e79…7549` (`set-weights-2R5PiXci…`); TSLAx is the only token listed there.
On 7 Dec the admin lowered TSLAx's weights for four and a half minutes (version 3,
`set-weights-5kAhqnqg…`) so that one liquidation could be staged, then restored them as version 4
(`set-weights-2p2YZMTa…`, hash `f83edbee…0d1c`), a file that differs from v2 by its version number
only. The pool reads version 4. Source: `docs/launch-facts.md`, sections 3 and 8.

# v2, 2 Dec 2026

`risk_params_hash` = **`9f3b8e79419e950255239f6961aa9422011d42bc664b5d721a2f962a67607549`**, `params_version` 2,
format `vigil-risk-params/2`, calibration date 2026-11-30 [E]. This is v2 final: it includes the two last decisions
of 2 Dec (one weekday level; no double count in `OPEN`'s token path, v2.2 rows 10 and 11). The earlier v2 draft
(hash `7bef5a0b…`) was never committed or loaded.

## v2.1 Commands and receipts [E]

**Final run, 2 Dec 2026 about 11:00 UTC.** The night measurement job finished after the runs listed below
(25 passes instead of 23, the last two in the pre-market). Stage 1 (`scripts/build_inputs.py`) was run again and
the table regenerated twice, once into a scratch file and once in place: both gave the hash above. Against the
previous run (`3c97c828…`), only the hashed list of input files changed (`inputs/exit_costs.csv`); **no weight,
bonus or margin cell changed** [E]. The run times and hashes below are those of the earlier runs.

```
cd risk && uv sync
uv run python scripts/regenerate.py                    # tables, risk-params.json, notebook 02: about 94 s
uv run python scripts/regenerate.py --no-notebook      # tables and risk-params.json only: 84 s
uv run pytest
```

Two full runs of the final code on 2 Dec:

```
run D  risk_params_hash 9f3b8e79419e950255239f6961aa9422011d42bc664b5d721a2f962a67607549   real 93.50   exit 0
run E  risk_params_hash 9f3b8e79419e950255239f6961aa9422011d42bc664b5d721a2f962a67607549   real 93.90   exit 0
```

Files D and E differ only in `unhashed.generated_at_utc`. On the v2 draft, a run with
`--no-notebook --out <scratch dir outside the repo>` also succeeded with the same hash as its in-repo runs. The v1 run took about 10 minutes; the sensitivity runs
live in the notebook only, and the notebook now rebuilds the model from the prepared tables that `regenerate.py`
saves (`out/prepared_*.parquet`, `moves_z.parquet`), so it executes in about 5 s.

```
$ uv run pytest
100 passed in 2.59s                                      (exit 0)
  test_calibrate.py 51, test_moves.py 20, test_universe.py 3, test_gaps.py 8, test_sessions.py 15,
  test_session_vectors.py 3
$ uv run python scripts/export_session_vectors.py --check   (exit 0)
```

**Gap dataset rebuilt without our internal measurement files [E].** `universe.load_universe` now reads the committed
`risk/inputs/universe.csv` (55 underlyings; written by `build_inputs.py` from the `overlap.json` of our first read-only measurements of 1 Dec 2026, which is not in this repository) and falls back
to `overlap.json` only when the CSV is absent. `dataset.build_all(fetch=False)` was run into a scratch directory
with every HTTP call replaced by one that raises: 49 s, no network call, and `gaps`, `intraday_5m`, `intraday_1h`,
`dark_1h`, `earnings` and `coverage` (minus its fetch timestamp) are **equal** to the tables the calibration uses.
Still missing for a fresh clone: the raw caches are git-ignored (`risk/data/raw/yahoo`, `sec`, `phoenix`, about
1 GB with the candles), so they must be fetched once (`scripts/fetch_all.py`, `scripts/fetch_phoenix.py`); Yahoo
and Phoenix serve data relative to the fetch time, so a new fetch gives new tables and a new hash.

**`--out` outside the repository** no longer crashes: `repo_relative` returns the path as given when it is not under
the repository (test `test_repo_relative_never_raises_outside_the_repository`).

**Stage 1 snapshot.** `build_inputs.py` was re-run for v2. A token-quote job among our internal measurements had added one
run since v1 (`exit_20261202T100758Z.json`, 05:07 ET, pre-market), so the token table now has 10 runs, one of them
in `EXTENDED` pre-market. Two consecutive stage-1 runs give byte-identical CSV files.

## v2.2 What changed from v1, and why [D, 2 Dec]

| # | v1 | v2 [D, 2 Dec] | Why |
|---|---|---|---|
| 1 | One exit per row: token sale in `OPEN`, perp elsewhere | Where the perp is externally priced (`OPEN`, `EXTENDED`, `NIGHT`) the de-risking action is the perp hedge within the reaction time; the token is then sold patiently. `OPEN` takes the cheaper of the perp path and the direct token sale, per tier. `WEEKEND`, `EVENT`: R_gap + the perp cost of the first external session after the interval (`WEEKEND` -> `NIGHT`, `EVENT` -> `OPEN`) | The token sale is not a size-limited emergency exit |
| 2 | Hedged: beta + lambda_perp($100k) + shortfall | beta + lambda_perp round trip (2 x the worst $100k cost + fee) + T + shortfall + kappa_h; one pair per row | The exit is patient, so size-free; the shortfall definition is kept (v2.4) |
| 3 | No terminal term | T = `liq_bonus_bps` = min(ceil(token $100k sale in `OPEN` + 50), 300), in every haircut, published per token | The bonus the program will pay the liquidator; it replaces any separate token-exit term |
| 4 | All 14 escrow-tested tokens get a table | Listing rule: $100k `OPEN` sale measured and at most 250 bps, else `listed: false`, no table | Mechanical breadth |
| 5 | R = reaction-time quantile only | R(s, initial) = max(q99.9 reaction, q99 whole session); R(s, maintenance) = max(q99 reaction, q95 whole session), for `OPEN`, `EXTENDED`, `NIGHT`; `NIGHT` >= `EXTENDED` kept; the separate "NIGHT whole window" table is gone | Initial weights survive the keeper missing one whole session at 99% |
| 6 | No policy margin | kappa, a **policy parameter, not a measurement**: unhedged 500 / 250 bps, hedged 300 / 150 bps (initial / maintenance) | Model risk |
| 7 | Perp $1M from our first read-only measurements of 1 Dec 2026 where fully filled, else 10 x $100k | Perp: worst pass + 3.5 bps fee for $1k, $10k, $100k; above $100k always 10 x the $100k cost, **[A] linear in size, to be measured** | Nothing above $100k was measured outside `OPEN` |
| 8 | sigma = 60-day sd | Unchanged; the notebook adds the same table with the sd that leaves out the single largest move (sensitivity only) | NVDA's window holds the +33% open of 2026-11-23 |
| 9 | ETFs: `EVENT` = `WEEKEND`; beta | Unchanged | |
| 10 | Distinct `OPEN`, `EXTENDED`, `NIGHT` rows | **One weekday level**: in the final (hashed) table the three rows all take, cell by cell (each tier, each level, the hedged pair), the lowest of the three. The unequalised rows are the `kappa` layer of `unhashed.layers`, with the reason in `equalisation_reason`; `WEEKEND` and `EVENT` are untouched | The cash session moves most per minute and per session, so `OPEN` below `EXTENDED` is not an error; but the three rows rest on different sources and sample lengths (14 years of open-to-close; Phoenix blocks and 2 years of hourly bars; the dark window), so the table must not claim a difference the data cannot support, and distinct rows would hedge accounts near the limit every morning and unhedge them every evening |
| 11 | `OPEN` token path R + lambda_token(k) + T + kappa | R(`OPEN`, L) + **max(T, lambda_token(k) + 50 bps)** + kappa_u(L) | The bonus and the token's own cost are the same money at the clip size |

## v2.3 Results [E]

**Listing.** 13 of the 14 tokens are listed: AAPLx, ANT-BP, CRCLx, GOOGLx, METAx, MU-BP, NVDA-BP, NVDAx, QQQx,
SPCX-BP, SPYx, TSLA-BP, TSLAx. **NVDAon is not listed**: its $100k sale in `OPEN` was not measured (no AMM route).
Liquidation bonus (bps): AAPLx 287, ANT-BP 95, CRCLx 145, GOOGLx 209, METAx 240, MU-BP 145, NVDA-BP 91, NVDAx 84,
QQQx 172, SPCX-BP 82, SPYx 115, TSLA-BP 158, TSLAx 164.

**Final table (hashed).** Weights in bps, initial / maintenance; tier 0 below $10k, tier 2 above $100k.
"weekday" is the common `OPEN` = `EXTENDED` = `NIGHT` row. All 13 tokens and tier 1:
`risk/out/calibration_summary.md`.

| token | row | tier 0 init / maint | tier 2 init / maint | hedged init / maint |
|---|---|---|---|---|
| NVDAx | weekday | 8276 / 8984 | 7930 / 8638 | 9415 / 9604 |
| NVDAx | WEEKEND | 5781 / 8470 | 5548 / 8238 | 9314 / 9576 |
| NVDAx | EVENT | 2114 / 5399 | 1847 / 5132 | 7873 / 9260 |
| TSLAx | weekday | 8602 / 9147 | 8425 / 8970 | 9363 / 9539 |
| TSLAx | WEEKEND | 7788 / 8929 | 7618 / 8759 | 9299 / 9505 |
| TSLAx | EVENT | 4608 / 6812 | 4508 / 6712 | 8849 / 9349 |
| SPYx | weekday | 9060 / 9442 | 8788 / 9171 | 9452 / 9610 |
| SPYx | WEEKEND | 8499 / 9199 | 8360 / 9059 | 9412 / 9586 |
| SPYx | EVENT | 8494 / 9194 | 8309 / 9009 | 9442 / 9607 |
| QQQx | weekday | 8821 / 9277 | 8447 / 8903 | 9365 / 9528 |
| QQQx | WEEKEND | 7864 / 8964 | 7624 / 8724 | 9312 / 9498 |
| QQQx | EVENT | 7862 / 8962 | 7580 / 8680 | 9349 / 9524 |
| AAPLx | weekday | 8901 / 9258 | 8507 / 8882 | 9225 / 9388 |
| AAPLx | WEEKEND | 8134 / 8987 | 7911 / 8764 | 9172 / 9351 |
| AAPLx | EVENT | 7122 / 8201 | 6846 / 7925 | 9054 / 9304 |
| SPCX-BP | weekday | 8564 / 9157 | 8308 / 8901 | 9443 / 9621 |
| SPCX-BP | WEEKEND | 7630 / 8798 | 7476 / 8644 | 9363 / 9587 |
| SPCX-BP | EVENT | 3874 / 6398 | 3750 / 6274 | 8824 / 9424 |
| ANT-BP | weekday | 7274 / 8380 | 6978 / 8084 | 9345 / 9580 |
| ANT-BP | WEEKEND | 5109 / 7650 | 4901 / 7442 | 9161 / 9537 |
| ANT-BP | EVENT | 0 / 1709 | 0 / 1527 | 0 / 3962 |

**Which weekday row is the lowest** (`weekday_binding_rows` per token) [E]: **`OPEN` binds every cell** (3 tiers x 2
levels and the hedged pair) for 12 of the 13 listed tokens. AAPLx is the exception: `NIGHT` binds tier 0 and tier
1 at maintenance (its token sale makes `OPEN` cheaper there), `OPEN` binds the other six cells.

**Layers** (all in `unhashed.layers`): `model` (reaction-time R, no floor, no kappa) -> `floor` (whole-session
floor) -> `kappa` (floor and kappa, weekday rows unequalised) -> `final` (weekday rows equalised, hashed).
Tier 0 initial weight of the weekday rows, `OPEN` / `EXTENDED` / `NIGHT`:

| token | model | floor | kappa | final |
|---|---|---|---|---|
| NVDAx | 9472 / 9346 / 9354 | 8776 / 9232 / 9240 | 8276 / 8732 / 8740 | 8276 |
| TSLAx | 9550 / 9436 / 9443 | 9102 / 9363 / 9370 | 8602 / 8863 / 8870 | 8602 |
| SPYx | 9727 / 9715 / 9718 | 9560 / 9655 / 9637 | 9060 / 9155 / 9137 | 9060 |
| QQQx | 9581 / 9615 / 9605 | 9321 / 9522 / 9478 | 8821 / 9022 / 8978 | 8821 |
| AAPLx | 9592 / 9472 / 9466 | 9401 / 9441 / 9435 | 8901 / 8941 / 8935 | 8901 |
| SPCX-BP | 9585 / 9446 / 9455 | 9064 / 9360 / 9369 | 8564 / 8860 / 8869 | 8564 |
| ANT-BP | 9076 / 8910 / 8915 | 7774 / 8697 / 8702 | 7274 / 8197 / 8202 | 7274 |

`WEEKEND` and `EVENT` move only through kappa (500 / 250 bps lower from `floor` to `kappa`, identical in `final`).

**Unequalised rows with kappa** (the `kappa` layer, unhashed):

| token | row | tier 0 init / maint | tier 2 init / maint | hedged init / maint |
|---|---|---|---|---|
| NVDAx | OPEN | 8276 / 8984 | 7930 / 8638 | 9415 / 9604 |
| NVDAx | EXTENDED | 8732 / 9252 | 8431 / 8950 | 9438 / 9619 |
| NVDAx | NIGHT | 8740 / 9260 | 8508 / 9027 | 9438 / 9619 |
| NVDAx | WEEKEND | 5781 / 8470 | 5548 / 8238 | 9314 / 9576 |
| NVDAx | EVENT | 2114 / 5399 | 1847 / 5132 | 7873 / 9260 |
| TSLAx | OPEN | 8602 / 9147 | 8425 / 8970 | 9363 / 9539 |
| TSLAx | EXTENDED | 8863 / 9286 | 8627 / 9051 | 9378 / 9550 |
| TSLAx | NIGHT | 8870 / 9294 | 8700 / 9123 | 9378 / 9550 |
| TSLAx | WEEKEND | 7788 / 8929 | 7618 / 8759 | 9299 / 9505 |
| TSLAx | EVENT | 4608 / 6812 | 4508 / 6712 | 8849 / 9349 |
| SPYx | OPEN | 9060 / 9442 | 8788 / 9171 | 9452 / 9610 |
| SPYx | EXTENDED | 9155 / 9462 | 8987 / 9293 | 9458 / 9613 |
| SPYx | NIGHT | 9137 / 9461 | 8997 / 9321 | 9458 / 9613 |
| SPYx | WEEKEND | 8499 / 9199 | 8360 / 9059 | 9412 / 9586 |
| SPYx | EVENT | 8494 / 9194 | 8309 / 9009 | 9442 / 9607 |
| QQQx | OPEN | 8821 / 9277 | 8447 / 8903 | 9365 / 9528 |
| QQQx | EXTENDED | 9022 / 9361 | 8868 / 9206 | 9376 / 9535 |
| QQQx | NIGHT | 8978 / 9345 | 8739 / 9105 | 9376 / 9534 |
| QQQx | WEEKEND | 7864 / 8964 | 7624 / 8724 | 9312 / 9498 |
| QQQx | EVENT | 7862 / 8962 | 7580 / 8680 | 9349 / 9524 |
| AAPLx | OPEN | 8901 / 9276 | 8507 / 8882 | 9225 / 9388 |
| AAPLx | EXTENDED | 8941 / 9265 | 8774 / 9098 | 9233 / 9394 |
| AAPLx | NIGHT | 8935 / 9258 | 8711 / 9035 | 9233 / 9394 |
| AAPLx | WEEKEND | 8134 / 8987 | 7911 / 8764 | 9172 / 9351 |
| AAPLx | EVENT | 7122 / 8201 | 6846 / 7925 | 9054 / 9304 |
| SPCX-BP | OPEN | 8564 / 9157 | 8308 / 8901 | 9443 / 9621 |
| SPCX-BP | EXTENDED | 8860 / 9312 | 8715 / 9167 | 9459 / 9631 |
| SPCX-BP | NIGHT | 8869 / 9322 | 8715 / 9167 | 9459 / 9631 |
| SPCX-BP | WEEKEND | 7630 / 8798 | 7476 / 8644 | 9363 / 9587 |
| SPCX-BP | EVENT | 3874 / 6398 | 3750 / 6274 | 8824 / 9424 |
| ANT-BP | OPEN | 7274 / 8380 | 6978 / 8084 | 9345 / 9580 |
| ANT-BP | EXTENDED | 8197 / 8951 | 7994 / 8749 | 9396 / 9610 |
| ANT-BP | NIGHT | 8202 / 8956 | 7994 / 8749 | 9396 / 9610 |
| ANT-BP | WEEKEND | 5109 / 7650 | 4901 / 7442 | 9161 / 9537 |
| ANT-BP | EVENT | 0 / 1709 | 0 / 1527 | 0 / 3962 |

**Model only** (reaction-time R, no floor, no kappa; unhashed, for the paper):

| token | row | tier 0 init / maint | tier 2 init / maint | hedged init / maint |
|---|---|---|---|---|
| NVDAx | OPEN | 9472 / 9676 | 9127 / 9330 | 9771 / 9776 |
| NVDAx | EXTENDED | 9346 / 9659 | 9045 / 9357 | 9771 / 9778 |
| NVDAx | NIGHT | 9354 / 9666 | 9122 / 9434 | 9771 / 9778 |
| NVDAx | WEEKEND | 6281 / 8720 | 6048 / 8488 | 9711 / 9749 |
| NVDAx | EVENT | 2614 / 5649 | 2347 / 5382 | 9105 / 9562 |
| TSLAx | OPEN | 9550 / 9681 | 9373 / 9504 | 9701 / 9705 |
| TSLAx | EXTENDED | 9436 / 9637 | 9201 / 9402 | 9700 / 9706 |
| TSLAx | NIGHT | 9443 / 9644 | 9273 / 9474 | 9700 / 9706 |
| TSLAx | WEEKEND | 8288 / 9179 | 8118 / 9009 | 9655 / 9673 |
| TSLAx | EVENT | 5108 / 7062 | 5008 / 6962 | 9434 / 9571 |
| SPYx | OPEN | 9727 / 9812 | 9455 / 9540 | 9763 / 9764 |
| SPYx | EXTENDED | 9715 / 9760 | 9546 / 9591 | 9764 / 9765 |
| SPYx | NIGHT | 9718 / 9763 | 9578 / 9623 | 9764 / 9765 |
| SPYx | WEEKEND | 8999 / 9449 | 8860 / 9309 | 9742 / 9748 |
| SPYx | EVENT | 8994 / 9444 | 8809 / 9259 | 9756 / 9760 |
| QQQx | OPEN | 9581 / 9714 | 9207 / 9340 | 9683 / 9687 |
| QQQx | EXTENDED | 9615 / 9685 | 9460 / 9531 | 9685 / 9688 |
| QQQx | NIGHT | 9605 / 9676 | 9366 / 9437 | 9685 / 9688 |
| QQQx | WEEKEND | 8364 / 9214 | 8124 / 8974 | 9651 / 9661 |
| QQQx | EVENT | 8362 / 9212 | 8080 / 8930 | 9669 / 9679 |
| AAPLx | OPEN | 9592 / 9647 | 9197 / 9253 | 9543 / 9546 |
| AAPLx | EXTENDED | 9472 / 9557 | 9305 / 9391 | 9543 / 9547 |
| AAPLx | NIGHT | 9466 / 9551 | 9242 / 9328 | 9543 / 9547 |
| AAPLx | WEEKEND | 8634 / 9237 | 8411 / 9014 | 9503 / 9513 |
| AAPLx | EVENT | 7622 / 8451 | 7346 / 8175 | 9432 / 9477 |
| SPCX-BP | OPEN | 9585 / 9738 | 9330 / 9482 | 9783 / 9787 |
| SPCX-BP | EXTENDED | 9446 / 9680 | 9301 / 9535 | 9783 / 9788 |
| SPCX-BP | NIGHT | 9455 / 9689 | 9301 / 9535 | 9783 / 9788 |
| SPCX-BP | WEEKEND | 8130 / 9048 | 7976 / 8894 | 9738 / 9759 |
| SPCX-BP | EVENT | 4374 / 6648 | 4250 / 6524 | 9517 / 9664 |
| ANT-BP | OPEN | 9076 / 9456 | 8780 / 9160 | 9764 / 9774 |
| ANT-BP | EXTENDED | 8910 / 9494 | 8707 / 9291 | 9763 / 9777 |
| ANT-BP | NIGHT | 8915 / 9499 | 8707 / 9291 | 9763 / 9777 |
| ANT-BP | WEEKEND | 5609 / 7900 | 5401 / 7692 | 9649 / 9727 |
| ANT-BP | EVENT | 0 / 1959 | 0 / 1777 | 0 / 6438 |

Where the whole-session floor binds [E]: in **every** `OPEN`, `EXTENDED` and `NIGHT` cell, at both levels, for
every listed token. The `NIGHT` >= `EXTENDED` rule binds on top for every single name (not for SPYx, QQQx). In z
units (single names, pooled): reaction q99.9 `OPEN` 0.86, `EXTENDED` 0.93, `NIGHT` 0.37; whole-session q99 `OPEN`
2.20, `EXTENDED` 1.15, `NIGHT` 0.97.

Whole-interval data behind the floor (pooled over the group; the row takes the worse source) [E]:

| Row | Window | Sources and sample sizes (single names; ETFs) | Source that binds |
|---|---|---|---|
| `OPEN` | 09:30 to the close | official open-to-close, 2012-01-04 to 2026-11-30: 119,761; 7,416. Phoenix mark 09:30 to 16:00 blocks: 3,347; 114 | open-to-close |
| `EXTENDED` | pre-market, the longer window | Phoenix mark 04:00 to 09:30 blocks (June to December 2026): 3,390; 116. Stock hourly bars 04:00 to 09:00, 2 years: 20,944; 988 | Phoenix (single names), stock bars (ETFs) |
| `NIGHT` | 20:00 to 04:00 | stock "dark" window, last post print to first pre print, 2 years: 16,642; 775. Phoenix mark 20:00 to 04:00 blocks: 3,437; 118 | dark window |

A Phoenix block counts when it covers at least 90% of its window (early closes and data gaps drop out). The ETF
Phoenix whole-block samples (114 to 118) are too small for a 95% or 99% quantile and are not used.

**Findings [E]**
- **No invariant violation**: every listed final table passes the validator (the program's write invariants).
- **Before equalisation, `OPEN` is below `EXTENDED` in every cell** for all 13 listed tokens (the `kappa` layer).
  Cause: the `OPEN` floor is the q99 of a whole 6.5-hour session (2.20 z) against 1.15 z for the pre-market; even in
  the model layer the regular session's 15-minute moves are larger at 99% (NVDA 240 bps against 170). Decision 10
  turns this into one weekday level set by the lowest row, which is `OPEN` almost everywhere.
- **Equalisation keeps every write invariant** [E]: all 13 final tables pass the validator (initial <= maintenance,
  non-increasing with size, hedged >= tier 0 per row); the cellwise minimum of three valid rows is valid, which a
  property test also checks on 300 random tables.
- **ANT-BP `EVENT`**: initial weight 0 in all tiers, hedged initial 0 (U above 100% with a 968 bps daily sigma).
- **Hedge margin across earnings** (initial level): 7,816 bps of notional for NVDAx.
- **Every tier 2 cell rests on [A]** (perp cost above $100k = 10 x the $100k cost): `assumed_cells` per token.
- **Fitted (GPD) cells**: `WEEKEND` both levels and `EVENT` initial for long-history single names; `EVENT` initial
  only for CRCLx, SPCX-BP, ANT-BP; SPYx and QQQx also the reaction-time cells of `OPEN` (initial), `EXTENDED`,
  `NIGHT` (initial) and the `EXTENDED` and `NIGHT` whole-session initial cells (ETF samples of 775 to 3,658).
- **sigma sensitivity** (notebook section 6): without its single largest move NVDA's sd falls from 517 to 304 bps a
  day; NVDAx tier 0 initial weights would rise `OPEN` 8270 -> 8739, `WEEKEND` 5781 -> 7247, `EVENT` 2114 -> 5092.

## v2.4 Model, as built [D]

```
unhedged, perp path (OPEN, EXTENDED, NIGHT):  h = R(s, L) + lambda_perp(s, k) + beta + T + kappa_u(L)
OPEN:                                          h = min(perp path, R(OPEN, L) + max(T, lambda_token(k) + 50 bps)
                                                   + kappa_u(L))
WEEKEND, EVENT:                                h = R_gap(L) + lambda_perp(NIGHT for WEEKEND, OPEN for EVENT, k)
                                                   + beta + T + kappa_u(L)
hedged:                                        h0 = beta + 2 (worst $100k perp cost + fee) + T + kappa_h(L)
                                               w_hedged = (1 - h0 - U) / (1 - U), 0 when U >= 1 - h0
                                               shortfall = U h0 / (1 - U)
weight = 10,000 - ceil(h in bps), floor 0
final:  OPEN, EXTENDED, NIGHT rows := cellwise minimum of the three (tiers, levels, hedged); WEEKEND, EVENT as is
```

- **shortfall [D, accepted 2 Dec as the working definition].** The short is margined to survive the L-level up-move
  U of the interval in which no top-up can happen: `hedge_margin` = Phoenix maintenance (1 / (2 x max leverage)) +
  the band on `WEEKEND` (1 / max leverage) + U, published per row and level. Over that up-move the short's loss
  U x H hits the hedge account's equity in full while the long's gain is credited at w_hedged, so health falls by
  (1 - w_hedged) U H; charging it gives the closed form above (in v2, h0 carries T and kappa_h, so the shortfall
  is charged on every other hedged haircut). A rally beyond U is the (1 - L) tail: Phoenix may liquidate the
  short, the stock has gained more than the margin lost (rule C's premise), no bad debt; the slice is unhedged again.
  U for the reaction rows carries the same whole-session floor as R (up side); `NIGHT` >= `EXTENDED`.
- **lambda_perp** per session: tier 0 = max(c($1k), c($10k)); tier 1 = the secant that covers the total cost at
  $100k; tier 2 = 10 x c($100k) [A]; non-decreasing; + 3.5 bps fee. Fallbacks for unmeasured cells as v1 (P1
  impact + worst $1k, P2 worst other session, P3 worst market). No perp pass was ever run in the pre-market, so
  `EXTENDED` is the post-market only.
- **lambda_token** (`OPEN` path only): v1's bracket secants on the AMM quote curve ($1k, $10k, $100k, $1M); no route
  at a size = no exit (the path then loses to the perp path). The token path carries no beta (the token itself is
  sold) and max(T, lambda_token(k) + 50 bps): the bonus and the token's own cost are the same money at the clip size
  [D, 2 Dec]. In the final data T is the larger term at tier 0 for every token.
- **Listing**: AMM-only quote (Jupiter Metis), worst `OPEN` run, versus multiplier x mark.
- **beta, sigma, gap rows, pooling, estimator, rounding, canonical form, validator**: as v1 (sections 4 and below).
- **Layers**: `model` (reaction R, no kappa), `floor` (floored R, no kappa), `kappa` (floored R and kappa, weekday
  rows unequalised), `final` (weekday rows equalised). Only `final` is hashed and validated; the four are in
  `unhashed.layers` with each layer's `OPEN` < `EXTENDED` cells, `weekday_binding_rows` and `equalisation_reason`.

## v2.5 Hashed content [D]

Format `vigil-risk-params/2`: as v1, plus `whole_interval_levels_bps`, `policy` (kappa, liquidation-bonus rule,
listing rule, the [A] perp rule, the exit session after `WEEKEND` and `EVENT`, the weekday equalisation and the
`OPEN` token-path formula), and per token `listed`
(`"true"` / `"false"`; booleans are not allowed in the canonical form), `listing_reason`, `token_100k_open_bps`,
`liq_bonus_bps`, `lambda_perp_round_trip_bps`, `floor_bound`, `weekday_binding_rows`, `assumed_cells`, and
components (R, R_model, U_up, shortfall, hedge_margin, lambda_perp, lambda_token and the chosen path for `OPEN`).
61 input files are hashed (v1: 59; added `intraday_1h.parquet` and `universe.csv`). The schema
(`docs/contracts/risk-params.schema.json`) requires the tables for listed tokens and forbids them for unlisted ones.

## v2.6 Points to settle

1. **One weekday level** is set by `OPEN` for 12 of 13 tokens, i.e. by the whole-session floor on the cash session;
   `EXTENDED` and `NIGHT` therefore lend less than their own data supports (NVDAx tier 0 initial 8276 against 8732
   and 8740 unequalised).
2. The floor makes initial weights survive a missed **whole session** at 99%, but the `WEEKEND` and `EVENT` rows have
   no floor (they already cover their whole interval).
3. The hedged pair is equalised too, so the weekday hedged weight is the lowest of the three rows' (`OPEN`'s up-move
   floor is the largest).
4. `EVENT` exits on `OPEN` (the earnings gap is measured to the open); an after-close release could be exited on
   the perp in the post-market, which is not measured for earnings nights.
5. kappa and the 250 bps listing threshold are policy; the paper must say so wherever a weight is quoted.
6. Above $100k every perp cost is [A] linear; our first measurements (1 Dec 2026) measured $1M in `OPEN` only (NVDA 94.5% filled, SPY 19 bps).
7. NVDAon (unlisted) has an RFQ quote of 1 bps at $1M; the listing rule counts the AMM only.

## v2.7 Files changed for v2

- `risk/src/vigil_risk/calibrate.py` (rewritten: exit paths, floor, kappa, weekday equalisation, `OPEN` token path
  without the double count, listing, liquidation bonus, layers,
  `repo_relative` fix, prepared-table save and load), `moves.py` (whole-session blocks on Phoenix candles, hourly
  pre-market moves), `universe.py` (committed CSV, fallback), `exit_costs.py` (writes `universe.csv`).
- `risk/scripts/regenerate.py`, `risk/scripts/make_notebook_02.py`.
- `risk/inputs/universe.csv` (new), `risk/inputs/exit_costs.csv` (re-curated, one more token run).
- `risk/tests/test_calibrate.py` (51 tests), `risk/tests/test_universe.py` (new, 3).
- `risk/out/risk-params.json` (v2), `risk/out/*.md`, `risk/notebooks/02_calibration.ipynb` (executed, checked for
  absolute paths), `risk/figures/10_components_initial.png`, `11_weekly_clock.png`, `12_layers.png` (replaces
  `12_night_variants.png`), `13_level_sensitivity.png`.
- `docs/contracts/risk-params.schema.json` (format 2), this file.

---

# v1 (history), 2 Dec 2026: superseded by v2 above

What this is: the code under `risk/` that turns the measured data into the per-asset weight tables the program
stores (`set_weight_table`), and the file an admin loads, `risk/out/risk-params.json`, with the 32-byte hash the
pool records as `risk_params_hash`. The model is the risk model of our design:

```
w(a, s, k, L)     = 1 - [ R(a, s, L) + lambda(a, s, k) + beta(a) ]
w_hedged(a, s, L) = 1 - [ beta(a) + lambda_perp(a) + shortfall(a, s, L) ]
```

L is the level (maintenance at the 99% quantile, initial at 99.9%), k the size tier (brackets: below $10,000,
$10,000 to $100,000, above). Weights are basis points; risk is rounded up, weights down.

## 1. Commands

```
cd risk && uv sync
uv run python scripts/fetch_phoenix.py      # once: Phoenix 1-minute candles, 52 equity perps (read-only GETs)
uv run python scripts/build_inputs.py       # once, needs our internal measurement files (not in this repository): writes risk/inputs/*.csv
uv run python scripts/regenerate.py         # the one command: everything below, from cached data, no network
uv run pytest
```

`regenerate.py` reads the gap dataset's tables (`risk/out/gaps.parquet`, `intraday_5m.parquet`, `dark_1h.parquet`), the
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
simulated in our read-only mainnet measurements of 1 to 2 Dec 2026): AAPLx, CRCLx, GOOGLx, METAx, NVDAx, QQQx, SPYx, TSLAx (xStocks); ANT, MU, NVDA, SPCX, TSLA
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
| Close-to-open gaps | 2012-01-04 to 2026-11-30 | 145,768 intervals, 55 underlyings; single names pooled: 26,096 weekend + holiday (z), 1,896 earnings nights (z) |
| Stock 5-minute bars, pre / regular / post | 2026-10-05 to 2026-12-01 (59 days) | single names, 15-minute moves: 47,564 regular, 21,302 post, 39k pre |
| Stock "dark" window, last post print to first pre print | 2024-12-03 to 2026-12-01 | 16,642 single-name weekday nights |
| **Phoenix 1-minute mark candles, every equity perp** | 2026-06-10 16:26 UTC to 2026-12-02 09:40 UTC | 52 markets, **3,672 market-nights**, 1 to 121 nights per market; 2,099,132 moves (5, 15, 60 minutes) |
| Perp sale depth | OPEN: Tue 1 Dec 13:31 to 15:55 ET; EXTENDED: 16:25 to 19:42 ET; NIGHT: 20:10 to 03:43 ET | one afternoon, one evening, one night |
| Token sale quotes (Jupiter Metis AMM and Ultra) | 2 runs in OPEN (1 Dec 13:53, 13:59 ET), 7 runs 16:42 to 03:08 ET | 14 tokens x 4 sizes per run |
| Token-to-index basis | 91 days, hourly (our first measurements, 1 Dec 2026) | 10 of the 14 tokens |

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
  the square root of time (the design's risk model).
- [D] Which sample feeds which row (the design's risk-model table and exit clock):
  - `OPEN`: 15-minute moves in the regular session, pooled over the group; the worse of the stock's 5-minute
    bars and Phoenix's candles.
  - `EXTENDED`: 15-minute moves, pooled over the group; the worst of pre and post, stock and Phoenix.
  - `NIGHT` (default variant): 15-minute moves at night on Phoenix's candles, pooled over the group, never below
    the `EXTENDED` risk (the design's rule). The floor binds for every asset at both levels.
  - `NIGHT` (whole-window variant, `weight_table_night_whole_window`): the stock's whole 20:00 to 04:00 move
    (dark window, weekday nights), pooled, same floor. Both tables are in the hashed file; switching is loading the
    other table, no recalibration.
  - `WEEKEND`: the whole closed-period gap, Friday close to Monday open and holiday closures, earnings excluded
    (`closed_long_ex_earn`).
  - `EVENT`: earnings nights (reported 8-K 2.02 and inferred), pooled over the group always (no name has more
    than 65). Groups with no earnings (ETFs): the `WEEKEND` sample.
- [D] Reaction time is 15 minutes, the long end of the design's "5 to 15 minutes", equal to the `PRE` window.
- [D] Pooling: reaction-time rows always use the group's pooled sample (per-name intraday samples cover 59 days
  of stock bars or at most 121 Phoenix nights). Gap rows use the name's own sample when it has at least 500 gap
  intervals and the sample supports the level, else the group's (the design's rule). Short histories among the 14 tokens:
  SPCX (117 intervals), CRCL (373), ANT (6), all pooled.
- [D] Estimator: empirical quantile when at least 10 observations lie beyond it, else the GPD tail fit of
  `tails.py` (threshold at the worst 10%, at least 30 exceedances), else the next sample in the chain. Every cell
  records its sample and method (`samples`, `fitted_cells` in the file). The initial R is never below the
  maintenance R.
- [D] sigma for a name with fewer than 40 daily returns: the larger of its own sd (at least 5 returns) and the
  group's 90th percentile of current sigmas. Applies to ANT only (6 returns, own sd 968 bps a day).

**lambda (exit cost)**
- [D] Exit actually used per row: `OPEN` the token's AMM sale in `OPEN` (liquidation is `OPEN`-only);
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
- [D] Tiers are brackets (decision of 2 Dec). lambda per tier is the smallest constant that keeps the bracketed deduction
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
  (91 days, from our first measurements of 1 Dec 2026; k is the unit factor estimated there). Used at both levels (no 0.1% quantile was measured).
  Not measured for AAPLx, GOOGLx, METAx, NVDAon: the worst measured value (98 bps).

**shortfall (proposal) [D]**
- The short is margined to survive the L-level up-move U of the interval in which no top-up can happen:
  margin = Phoenix maintenance (half of 1 / max leverage) + band (1 / max leverage, `WEEKEND` only, the design's "the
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
  margin lost (rule C's premise), so no bad debt; H drops and the health check applies the unhedged weight to the slice.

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
- The hedged slice's own token exit at liquidation (the design's w_hedged has no token term).

## 7. Points where the design's risk model was silent, ambiguous or contradicted by the data

1. **shortfall** is undefined; the proposal above is a [D] to review.
2. **w_hedged has a size argument** (lambda_perp(a, x)) but the on-chain row has one hedged pair: $100k used.
3. **w_hedged omits the token's own exit cost** although a liquidated hedged slice still sells the token in `OPEN`.
4. **Pooling rule** covers names under 500 intervals; silent on long names per row and on intraday samples (59
   days): reaction rows pooled for all, gap rows own when supported.
5. **sigma without 60 days of history** (ANT): not covered; rule above.
6. **"Current" sigma** makes the weights swing with one event: NVDA's sd includes 2026-11-23. The design does not
   say whether an event inside the window should count.
7. **`EVENT` for ETFs**: no earnings distribution; `WEEKEND` used.
8. **`OPEN` exit**: the design's "token sale in `OPEN`" makes `OPEN` the lowest row above $100k, against the intuition
   that `OPEN` is the safest session; the `PRE` overlay then bites at 09:15.
9. **`NIGHT` "provisional until three nights agree"**: depth exists for one night; the reaction-time risk is
   floored anyway.
10. **Band plus gap** for the weekend margin is read literally (added), although the band move is inside the gap.
11. **The design quotes $100k at night at 13 to 15 bps**; the worst pass was 25 bps (NVDA), used here.
12. **beta at 99.9%**: only the 1% quantile was measured.
13. **`EXTENDED` pre-market perp depth** was never measured (fallback P2).
14. The design's risk-model table quotes the pre/post-market 15-minute q99 for the `OPEN` row as well; `OPEN` is measured here on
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
