# Working paper (R06)

`vigil-paper.tex` derives the risk model, reports the calibration and the out-of-sample backtest, and lists what
the evidence does and does not support. `vigil-paper.pdf` is the compiled copy.

## Build

```
paper/build.sh            # regenerate generated/, run the tests, compile the PDF (tectonic)
paper/build.sh --check    # fail if generated/ is not what the risk/ outputs give; no PDF
```

Python 3.11 or later as `python3` (stdlib only) and `tectonic`.

## Where the numbers come from

No number in the paper is typed by hand when it can be generated. `scripts/make_tables.py` reads only committed
outputs of `risk/`:

| Input                                                            | Gives                                                   |
| ---------------------------------------------------------------- | ------------------------------------------------------- |
| `risk/out/risk-params.json`                                      | weight tables, components, listing, bonus, policy, hash |
| `risk/out/backtest/*.csv`, `inputs.json`                         | headline, bootstrap intervals, sensitivities, episodes  |
| `risk/out/gap_stats.md`                                          | pooled tail statistics                                  |
| `risk/inputs/exit_costs.csv`, `perp_markets.csv`, `universe.csv` | perp exit costs, leverage, universe size                |

It writes `generated/numbers.tex` (one macro per figure), `generated/tab_*.tex`, and `generated/inputs.sha256` (the
SHA-256 of every input it read).

Before writing, it recomputes the model, floor and kappa layers of every listed token from the float components with
the formulas of the paper's section 3, then the equalised weekday rows, and compares every cell with the published
tables (hashed and unhashed), and the published hedge margins with the margin formula. One difference stops it.
`tests/test_make_tables.py` checks that `generated/` is current, that a changed weight, basis, hedge margin or kappa
is caught, the closed forms, and that every macro and table the paper names exists.

When `risk/` is recalibrated or the backtest re-run, run `paper/build.sh` and commit `generated/` and the PDF with
the new outputs.

Figures are included from `risk/figures/` as the notebooks write them.
