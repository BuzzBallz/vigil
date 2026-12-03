"""Tests of the paper's generator: the committed tables are current, and the formula check catches a change.

Run from paper/ (as build.sh does): python3 -m unittest discover -s tests
or from the repository root: python3 -m unittest discover -s paper/tests
"""

from __future__ import annotations

import copy
import json
import re
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))

import make_tables as mt  # noqa: E402


class GeneratedFilesAreCurrent(unittest.TestCase):
    def test_committed_tables_match_the_inputs(self) -> None:
        problems = mt.check(mt.generate(), mt.GENERATED)
        self.assertEqual(problems, [], "run paper/build.sh and commit paper/generated/")


class FormulaCheck(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.params = json.loads((mt.OUT / "risk-params.json").read_text(encoding="utf-8"))

    def test_published_tables_reproduce(self) -> None:
        derived = mt.verify_calibration(self.params)
        listed = [a["token"] for a in self.params["hashed"]["assets"] if a["listed"] == "true"]
        self.assertEqual(sorted(derived), sorted(listed))

    def test_a_changed_published_weight_is_caught(self) -> None:
        params = copy.deepcopy(self.params)
        asset = next(a for a in params["hashed"]["assets"] if a["token"] == "NVDAx")
        asset["weight_table"]["rows"][3]["tiers"][0]["initial"] += 1  # WEEKEND, tier 0, initial
        with self.assertRaises(mt.GenerationError):
            mt.verify_calibration(params)

    def test_a_changed_component_is_caught(self) -> None:
        params = copy.deepcopy(self.params)
        params["unhashed"]["components_float"]["SPYx"]["beta"] += 0.001  # 10 bps more basis
        with self.assertRaises(mt.GenerationError):
            mt.verify_calibration(params)

    def test_a_changed_hedge_margin_is_caught(self) -> None:
        params = copy.deepcopy(self.params)
        asset = next(a for a in params["hashed"]["assets"] if a["token"] == "NVDAx")
        asset["components_bps"]["EVENT"]["hedge_margin"]["initial"] += 500
        with self.assertRaises(mt.GenerationError):
            mt.verify_calibration(params)

    def test_a_changed_kappa_is_caught(self) -> None:
        params = copy.deepcopy(self.params)
        params["hashed"]["policy"]["kappa_hedged_bps"]["initial"] += 1
        with self.assertRaises(mt.GenerationError):
            mt.verify_calibration(params)


class ClosedForms(unittest.TestCase):
    def test_hedged_weight_and_shortfall(self) -> None:
        h0, u = 0.03, 0.2
        haircut, shortfall = mt.hedged_haircut(h0, u)
        self.assertAlmostEqual(1 - haircut, (1 - h0 - u) / (1 - u))
        self.assertAlmostEqual(shortfall, h0 * u / (1 - u))
        self.assertEqual(mt.hedged_haircut(0.5, 0.6)[0], 1.0)  # U >= 1 - h0: weight 0

    def test_weight_rounds_the_haircut_up(self) -> None:
        self.assertEqual(mt.risk_to_weight(0.12340001), 10_000 - 1_235)
        self.assertEqual(mt.risk_to_weight(0.1234), 10_000 - 1_234)
        self.assertEqual(mt.risk_to_weight(1.5), 0)


class Formatting(unittest.TestCase):
    def test_rates_keep_three_significant_figures(self) -> None:
        self.assertEqual(mt.rate(0.00452559673292), "0.453")
        self.assertEqual(mt.rate(0.000397813614218), "0.0398")
        self.assertEqual(mt.rate(0.0156568785606), "1.57")
        self.assertEqual(mt.rate(0.0), "0")

    def test_differences_keep_a_sign_and_small_ones_two_figures(self) -> None:
        self.assertEqual(mt.signed_rate(-0.0041277831187), "-0.413")
        self.assertEqual(mt.signed_rate(0.000105336455836), "+0.011")
        self.assertEqual(mt.signed_rate(0.0000139552126313), "+0.0014")
        self.assertEqual(mt.signed_rate(-0.000900538989628), "-0.090")


class RallyThreshold(unittest.TestCase):
    """Section 6 of the paper: over a move x the restoring excess changes by x (w V - H) + x H (w_h - w)."""

    @staticmethod
    def change(x: float, v: float, h: float, w: float, wh: float) -> float:
        # Credit w_h H + w (V - H) after every value scales by (1 + x), minus the short's loss x H.
        before = wh * h + w * (v - h)
        after = wh * h * (1 + x) + w * (v - h) * (1 + x) - x * h
        return after - before

    def test_the_formula_is_the_change_of_the_excess(self) -> None:
        for h in (0.0, 0.3, 0.9, 1.0):
            self.assertAlmostEqual(self.change(0.1, 1.0, h, 0.85, 0.95),
                                   0.1 * (0.85 - h) + 0.1 * h * (0.95 - 0.85))

    def test_a_rally_lowers_the_excess_only_above_the_threshold(self) -> None:
        w, wh = 0.85, 0.95
        t = mt.rally_threshold(w, wh)
        self.assertAlmostEqual(t, 0.85 / 0.90)
        self.assertLess(self.change(0.05, 1.0, t + 0.01, w, wh), 0)  # above: a rise lowers it
        self.assertGreater(self.change(0.05, 1.0, t - 0.01, w, wh), 0)  # positive control: below it rises

    def test_weights_out_of_range_are_refused(self) -> None:
        with self.assertRaises(mt.GenerationError):
            mt.rally_threshold(1.2, 0.9)


class BacktestClaims(unittest.TestCase):
    """Each statement the paper makes in words about the backtest stops the build when the outputs change it."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.params = json.loads((mt.OUT / "risk-params.json").read_text(encoding="utf-8"))
        cls.data = mt.load_backtest()

    def run_with(self, data: dict) -> dict[str, str]:
        return mt.backtest_outputs(mt.Macros(), self.params, data)

    def test_the_claims_hold_on_the_committed_outputs(self) -> None:
        m = mt.Macros()
        files = mt.backtest_outputs(m, self.params, copy.deepcopy(self.data))
        self.assertIn("tab_relief.tex", files)
        self.assertEqual(m.items["BadC"], "0.0398\\%")
        self.assertEqual(m.items["DiffCB"], "-0.090\\%")
        self.assertEqual(m.items["NWeekendCloses"], "4,755")
        self.assertEqual(m.items["NEarningsNights"], "312")
        self.assertEqual(m.items["HedgedShareC"], "49.1\\%")
        self.assertEqual(m.items["HedgedShareCrelief"], "50.0\\%")
        self.assertEqual(m.items["ReliefPointsCrelief"], "2.3")

    def test_a_distinguishable_flat_difference_is_caught(self) -> None:
        data = copy.deepcopy(self.data)
        data["diffs"]["C_prog|max - A|max"]["distinguishable"] = "true"
        with self.assertRaisesRegex(mt.GenerationError, "not distinguishable"):
            self.run_with(data)

    def test_borrowing_against_the_hedge_is_caught(self) -> None:
        data = copy.deepcopy(self.data)
        data["head"]["C_prog|max"]["hedge_relief_per_dollar"] = "0.01"
        with self.assertRaisesRegex(mt.GenerationError, "stops the borrowing"):
            self.run_with(data)

    def test_hedges_that_go_away_are_caught(self) -> None:
        data = copy.deepcopy(self.data)
        total = 0
        for r in data["by_asset"]:
            if r["label"] == "C_prog|max" and "+" not in r["account"]:
                r["hedged_closes"] = str(int(float(r["hedged_closes"])) // 2)
                total += int(r["hedged_closes"])
        data["head"]["C_prog|max"]["hedged_closes"] = str(total)
        with self.assertRaisesRegex(mt.GenerationError, "stay on as often"):
            self.run_with(data)

    def test_a_headline_that_is_not_the_single_asset_book_is_caught(self) -> None:
        data = copy.deepcopy(self.data)
        data["head"]["C_prog|max"]["hedged_closes"] = "1"
        with self.assertRaisesRegex(mt.GenerationError, "single-asset book"):
            self.run_with(data)

    def test_a_weekend_trigger_at_the_limit_is_caught(self) -> None:
        data = copy.deepcopy(self.data)
        row = next(r for r in data["weekend"] if r["kind"] == "weekend/holiday")
        row["share_hedged_at_limit"] = "0.01"
        with self.assertRaisesRegex(mt.GenerationError, "never triggers"):
            self.run_with(data)

    def test_a_keeper_free_run_better_than_flat_is_caught(self) -> None:
        data = copy.deepcopy(self.data)
        row = next(r for r in data["keeper"] if r["p_miss"] == "1.0")
        row["bad_debt_per_loan_year_mean"] = "0.001"
        with self.assertRaisesRegex(mt.GenerationError, "without its keeper"):
            self.run_with(data)

    def test_an_episode_where_relief_differs_is_caught(self) -> None:
        data = copy.deepcopy(self.data)
        row = next(r for r in data["episodes"] if r["label"] == "C_prog_relief")
        row["bad_debt_usd"] = str(float(row["bad_debt_usd"]) + 1)
        with self.assertRaisesRegex(mt.GenerationError, "identical in every named episode"):
            self.run_with(data)

    def test_a_synthetic_weekend_where_c_loses_less_is_caught(self) -> None:
        data = copy.deepcopy(self.data)
        for r in data["episodes"]:
            if r["label"] in ("C_prog", "C_prog_relief") and r["episode"] == mt.EPISODE_SYNTHETIC:
                r["bad_debt_usd"] = "0"
        with self.assertRaisesRegex(mt.GenerationError, "synthetic weekend"):
            self.run_with(data)

    def test_a_monthly_table_that_does_not_lose_more_is_caught(self) -> None:
        data = copy.deepcopy(self.data)
        data["other"]["sigma_monthly_P|max"]["bad_debt_per_loan_year"] = "0.0001"
        with self.assertRaisesRegex(mt.GenerationError, "republished monthly"):
            self.run_with(data)


class PaperSource(unittest.TestCase):
    """Every generated input and number the paper names exists, so a typo fails here and not in LaTeX."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.tex = (mt.PAPER / "vigil-paper.tex").read_text(encoding="utf-8")
        cls.files = mt.generate()

    def test_inputs_exist(self) -> None:
        for name in re.findall(r"\\input\{generated/([^}]+)\}", self.tex):
            self.assertIn(name, self.files)

    def test_macros_are_defined(self) -> None:
        defined = set(re.findall(r"\\newcommand\{\\([A-Za-z]+)\}", self.files["numbers.tex"]))
        defined |= set(re.findall(r"\\(?:newcommand|DeclareRobustCommand)\{\\([A-Za-z]+)\}", self.tex))
        latex = {"MakeLowercase", "DeclareRobustCommand", "Big", "Delta"}
        used = set(re.findall(r"\\([A-Z][A-Za-z]+)", self.tex)) - latex
        self.assertEqual(sorted(used - defined), [])

    def test_no_marker_left(self) -> None:
        self.assertIsNone(re.search(r"\b(TODO|FIXME|XXX|TBD)\b", self.tex))

    @staticmethod
    def deployment_claims(tex: str) -> list[str]:
        """Sentences that mention a deployment without a negation."""
        text = re.sub(r"\s+", " ", re.sub(r"(?<!\\)%.*", "", tex))
        sentences = re.split(r"(?<=[.;])\s", text)
        return [s for s in sentences if re.search(r"\bdeploy", s, re.I) and not re.search(r"\bnot\b|\bno\b", s)]

    def test_the_paper_never_says_the_program_is_deployed(self) -> None:
        self.assertEqual(self.deployment_claims(self.tex), [])
        # Positive control: an unqualified claim is found.
        self.assertEqual(len(self.deployment_claims("The program is deployed on mainnet.")), 1)

    def test_the_night_measurement_is_cited_by_its_public_copy(self) -> None:
        self.assertIn("evidence/night-20261202/", self.tex)
        self.assertNotRegex(self.tex, r"research/|wave2|night_run")


if __name__ == "__main__":
    unittest.main()
