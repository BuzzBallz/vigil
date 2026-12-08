# Working paper (R06)

`vigil-paper.tex` derives the risk model, reports the calibration and the out-of-sample backtest, and lists what
the evidence does and does not support. `vigil-paper.pdf` is the compiled copy.

Revised on 3 Dec 2026 for the rule that a hedge the program placed gives no borrowing power (three measures of
health: maintenance, restoring, borrowing). The backtest's headline is that rule (`C_prog` in
`risk/out/backtest/`); the rule it replaced (`C_prog_relief`) and the first specification's rule (`C_maint`) are
comparisons; the paper shows `C_maint` as C<sub>spec</sub>, the first specification's rule.

Revised on 8 Dec 2026 for the guarded launch (the program was deployed on mainnet on 4 Dec and carried one position
at minimal size until 7 Dec, one wallet in every role, a staged liquidation; it has not been audited, and
`docs/launch-facts.md` is the page of record), the weekend measurement (`evidence/weekend-20261205/`), the bootstrap
intervals of the calibrated moves, and the corrections of a mathematical review.

## Build

```
paper/build.sh            # regenerate generated/, run the tests, compile the PDF (tectonic)
paper/build.sh --check    # fail if generated/ is not what the risk/ outputs give; no PDF
```

Python 3.11 or later as `python3` (stdlib only) and `tectonic`.

## Where the numbers come from

No number in the paper is typed by hand when it can be generated. `scripts/make_tables.py` reads only committed
outputs of `risk/`, and the analysis of the weekend measurement:

| Input                                                            | Gives                                                   |
| ---------------------------------------------------------------- | ------------------------------------------------------- |
| `risk/out/risk-params.json`                                      | weight tables, components, listing, bonus, policy, hash |
| `risk/out/backtest/*.csv`, `inputs.json`                         | headline, differences, sensitivities, pool, episodes    |
| `risk/out/gap_stats.md`                                          | pooled tail statistics                                  |
| `risk/inputs/exit_costs.csv`, `perp_markets.csv`, `universe.csv` | perp exit costs, leverage, universe size                |
| `evidence/weekend-20261205/analysis.json`                        | the weekend's band, mark and depth                      |

It writes `generated/numbers.tex` (one macro per figure), `generated/tab_*.tex`, and `generated/inputs.sha256` (the
SHA-256 of every input it read).

Before writing, it recomputes the model, floor and kappa layers of every listed token from the float components with
the formulas of the paper's section 3, then the equalised weekday rows, and compares every cell with the published
tables (hashed and unhashed), and the published hedge margins with the margin formula. One difference stops it.

It also stops when a statement the paper makes in words no longer holds on its sources: which differences are
distinguishable, that the hedge never triggers before an ordinary weekend at the limit and always before an earnings
night, that the program's rule draws no hedge relief while its hedges stay on as often as the superseded rule's, that
the two rules agree in every named episode and differ in dollars by one event in one year, that the units of the
headline table are what the captions say, where the dollars concentrate, which terms dominate the haircut, the
estimator's floors, the tier-2 perp cost, that a rally beyond U leaves no bad debt at the tier-1 exit cost, NVDAx's
weekend R and its bootstrap interval, what the weekend measurement found, and the comparisons the limits make
(without its keeper, with the table republished monthly, with a smaller pool, on the synthetic weekend).

`tests/test_make_tables.py` checks that `generated/` is current, that a changed weight, basis, hedge margin or kappa
is caught, that each of those statements is caught when an output is altered to contradict it, the closed forms
(hedged weight, rounding, the rally threshold), the number formats, that every macro and table the paper names
exists, that the paper no longer says the program is not deployed and states the deploy, the single guarded position,
the single wallet, the staged liquidation and the absence of an audit, and that it cites the night measurement by its
public copy (`evidence/night-20261202/`). Run them from `paper/` with `python3 -m unittest discover -s tests`.

When `risk/` is recalibrated or the backtest re-run, run `paper/build.sh` and commit `generated/` and the PDF with
the new outputs.

Figures are included from `risk/figures/` as the notebooks write them.
