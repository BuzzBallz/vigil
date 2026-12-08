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


class BacktestUnitsAndConcentration(unittest.TestCase):
    """The units of the headline table, where the dollars fall, and C against C_relief year by year."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.params = json.loads((mt.OUT / "risk-params.json").read_text(encoding="utf-8"))
        cls.data = mt.load_backtest()

    def run_with(self, data: dict) -> mt.Macros:
        m = mt.Macros()
        mt.backtest_outputs(m, self.params, data)
        return m

    def test_the_figures_hold_on_the_committed_outputs(self) -> None:
        m = self.run_with(copy.deepcopy(self.data))
        self.assertEqual(m.items["AccountYears"], "87.2")
        self.assertEqual(m.items["ReliefEventUsd"], "\\$46")
        self.assertEqual(m.items["ReliefEventDate"], "31 December 2020")
        self.assertEqual(m.items["ConcCYear"], "2025")
        self.assertEqual(m.items["ConcAYears"], "2018 and 2022")
        self.assertEqual(m.items["NPairs"], "13")
        self.assertEqual(m.items["FundingPayRate"], "20\\%")
        self.assertEqual(m.items["SynthMult"], "1.5")

    def test_a_seized_rate_that_is_not_per_account_year_is_caught(self) -> None:
        data = copy.deepcopy(self.data)
        data["head"]["C_prog|max"]["seized_usd_per_year"] = str(2 * float(data["head"]["C_prog|max"]
                                                                          ["seized_usd_per_year"]))
        with self.assertRaisesRegex(mt.GenerationError, "per account-year"):
            self.run_with(data)

    def test_a_second_year_where_c_and_c_relief_differ_is_caught(self) -> None:
        data = copy.deepcopy(self.data)
        row = next(r for r in data["yearly"] if r["label"] == "C_prog_relief|max" and r["year"] == "2016")
        row["bad_debt_usd"] = str(float(row["bad_debt_usd"]) + 100)
        with self.assertRaisesRegex(mt.GenerationError, "every year but one"):
            self.run_with(data)

    def test_c_lending_more_than_c_relief_is_caught(self) -> None:
        data = copy.deepcopy(self.data)
        for r in data["yearly"]:
            if r["label"] == "C_prog|max":
                r["loan_years"] = str(float(r["loan_years"]) * 2)
        with self.assertRaisesRegex(mt.GenerationError, "lends less"):
            self.run_with(data)

    def test_dollars_spread_over_the_years_are_caught(self) -> None:
        data = copy.deepcopy(self.data)
        for r in data["yearly"]:
            if r["label"] == "A|max":
                r["bad_debt_usd"] = "100"
        with self.assertRaisesRegex(mt.GenerationError, "most of C's dollars"):
            self.run_with(data)

    def test_monthly_weights_of_other_tokens_are_caught(self) -> None:
        data = copy.deepcopy(self.data)
        data["monthly"][0]["token"] = "XYZx"
        with self.assertRaisesRegex(mt.GenerationError, "book's tokens"):
            self.run_with(data)


class ModelClaims(unittest.TestCase):
    """Each statement about the calibration's components, their uncertainty and the rally beyond U."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.params = json.loads((mt.OUT / "risk-params.json").read_text(encoding="utf-8"))
        cls.derived = mt.verify_calibration(cls.params)

    def run_with(self, params: dict, derived: dict | None = None) -> mt.Macros:
        m = mt.Macros()
        mt.model_outputs(params, self.derived if derived is None else derived, m)
        return m

    def test_the_claims_hold_on_the_committed_outputs(self) -> None:
        m = self.run_with(copy.deepcopy(self.params))
        self.assertEqual(m.items["NvdaWeekendRShare"], "84\\%")
        self.assertEqual(m.items["NvdaEventRShare"], "92\\%")
        self.assertEqual(m.items["SpyWeekendRShare"], "54\\%")
        self.assertEqual(m.items["NvdaWeekendWLo"], "3,250")
        self.assertEqual(m.items["NvdaWeekendWHi"], "7,359")
        self.assertEqual(m.items["NRallyCells"], "130")
        self.assertEqual(m.items["SigmaWindowDays"], "60")

    def shift(self, name: str, rows: tuple[str, ...], key: str, delta: float) -> tuple[dict, dict]:
        """Add delta to one component of a token and to the kappa-layer tier-0 initial haircut of the given rows."""
        params, derived = copy.deepcopy(self.params), copy.deepcopy(self.derived)
        cf = params["unhashed"]["components_float"][name]
        if key == "beta":
            cf["beta"] += delta
        for row in rows:
            if key == "R":
                cf["R"]["kappa"][row]["initial"] += delta
            cell = derived[name]["layers"]["kappa"][row]["tiers"][0]["initial"]
            derived[name]["layers"]["kappa"][row]["tiers"][0]["initial"] = mt.Cell(cell.haircut + delta, cell.weight,
                                                                                    cell.path)
        return params, derived

    def test_a_term_larger_than_r_for_nvdax_is_caught(self) -> None:
        params, derived = self.shift("NVDAx", ("EXTENDED", "NIGHT", "WEEKEND", "EVENT"), "beta", 0.1)
        with self.assertRaisesRegex(mt.GenerationError, "largest term"):
            self.run_with(params, derived)

    def test_an_r_above_kappa_for_spyx_is_caught(self) -> None:
        params, derived = self.shift("SPYx", ("OPEN",), "R", 0.1)
        with self.assertRaisesRegex(mt.GenerationError, "larger than R on every weekday row"):
            self.run_with(params, derived)

    def test_a_night_below_extended_is_caught(self) -> None:
        params = copy.deepcopy(self.params)
        params["unhashed"]["components_float"]["TSLAx"]["R"]["floor"]["NIGHT"]["initial"] = 0.0
        with self.assertRaisesRegex(mt.GenerationError, "NIGHT is never below EXTENDED"):
            self.run_with(params)

    def test_a_tier_two_cost_that_is_not_ten_times_is_caught(self) -> None:
        params = copy.deepcopy(self.params)
        params["unhashed"]["components_float"]["AAPLx"]["lambda_perp"]["OPEN"][2] += 0.001
        with self.assertRaisesRegex(mt.GenerationError, "ten times"):
            self.run_with(params)

    def test_another_token_path_constant_is_caught(self) -> None:
        params = copy.deepcopy(self.params)
        params["hashed"]["policy"]["open_token_path"] = "R(OPEN) + max(T, lambda_token(tier) + 60 bps) + kappa_u"
        with self.assertRaisesRegex(mt.GenerationError, "adds 50 bps"):
            self.run_with(params)

    def test_a_bootstrap_r_that_is_not_the_component_is_caught(self) -> None:
        params = copy.deepcopy(self.params)
        params["unhashed"]["bootstrap_headline"]["NVDAx"]["WEEKEND.initial"]["R_bps"] += 1
        with self.assertRaises(mt.GenerationError):
            self.run_with(params)

    def test_an_empirical_nvdax_weekend_is_caught(self) -> None:
        params = copy.deepcopy(self.params)
        params["unhashed"]["bootstrap_headline"]["NVDAx"]["WEEKEND.initial"]["method"] = "empirical"
        with self.assertRaisesRegex(mt.GenerationError, "GPD fit on its own gaps"):
            self.run_with(params)

    def test_a_margin_too_thin_for_a_rally_beyond_u_is_caught(self) -> None:
        params = copy.deepcopy(self.params)
        hedged = params["unhashed"]["components_float"]["SPYx"]["haircuts"]["kappa"]["WEEKEND"]["hedged"]
        hedged["initial"]["hedge_margin"] = 5.0
        with self.assertRaisesRegex(mt.GenerationError, "no bad debt at the tier-1 exit cost"):
            self.run_with(params)


class WeekendEvidence(unittest.TestCase):
    """What the paper says about the weekend of 5 to 7 Dec 2026, against its analysis file."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.analysis = json.loads(mt.WEEKEND_EVIDENCE.read_text(encoding="utf-8"))

    def run_with(self, analysis: dict) -> mt.Macros:
        m = mt.Macros()
        mt.weekend_outputs(m, analysis)
        return m

    def test_the_figures_match_the_evidence_readme(self) -> None:
        m = self.run_with(copy.deepcopy(self.analysis))
        self.assertEqual((m.items["NWeekendPasses"], m.items["NMeasurePasses"]), ("36", "50"))
        self.assertEqual(m.items["WeekendBandBps"], "500")
        self.assertEqual((m.items["WeekendDevMedian"], m.items["WeekendDevWorst"]), ("225", "263"))
        self.assertEqual((m.items["WeekendCostMedian"], m.items["WeekendCostWorst"]), ("9", "39"))
        self.assertEqual((m.items["WeekendFilledMarkets"], m.items["WeekendMarkets"]), ("11", "12"))

    def test_an_externally_priced_weekend_pass_is_caught(self) -> None:
        analysis = copy.deepcopy(self.analysis)
        p = next(p for p in analysis["passes"] if p["session"] == "WEEKEND")
        p["markets"]["SPY"]["internal"] = False
        with self.assertRaisesRegex(mt.GenerationError, "internal band"):
            self.run_with(analysis)

    def test_a_mark_outside_the_band_is_caught(self) -> None:
        analysis = copy.deepcopy(self.analysis)
        p = next(p for p in analysis["passes"] if p["session"] == "WEEKEND")
        p["markets"]["TSLA"]["mark_vs_last_known_index_bps"] = 600.0
        with self.assertRaisesRegex(mt.GenerationError, "inside the band"):
            self.run_with(analysis)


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
    def sentences(tex: str) -> list[str]:
        """The paper's sentences, comments removed and whitespace collapsed."""
        text = re.sub(r"\s+", " ", re.sub(r"(?<!\\)%.*", "", tex))
        return re.split(r"(?<=[.;])\s", text)

    @classmethod
    def says_not_deployed(cls, tex: str) -> list[str]:
        return [x for x in cls.sentences(tex) if re.search(r"\b(not|never|no longer) (been )?deployed\b", x, re.I)
                or re.search(r"\bnot deployed\b|Not deployed", x)]

    def test_the_paper_no_longer_says_the_program_is_not_deployed(self) -> None:
        self.assertEqual(self.says_not_deployed(self.tex), [])
        # Positive control: the sentence the paper used to carry is found.
        self.assertEqual(len(self.says_not_deployed("Text. The program is not deployed. More.")), 1)

    def test_the_paper_states_the_deploy_and_the_single_guarded_position(self) -> None:
        text = " ".join(self.sentences(self.tex))
        self.assertRegex(text, r"deployed on Solana mainnet on 4 December 2026 \(slot 477,396,866\)")
        self.assertRegex(text, r"carried one guarded position")
        self.assertIn("docs/launch-facts.md", text)

    def test_the_paper_says_one_wallet_played_every_role_and_the_liquidation_was_staged(self) -> None:
        text = " ".join(self.sentences(self.tex))
        self.assertRegex(text, r"One wallet played the lender, the borrower, the administrator and the liquidator")
        self.assertRegex(text, r"the one liquidation was staged")
        self.assertRegex(text, r"the keeper has never sent a transaction")

    def test_the_paper_says_it_has_not_been_audited(self) -> None:
        self.assertRegex(" ".join(self.sentences(self.tex)), r"has not been audited")
        self.assertNotRegex(self.tex, r"hardening pass")

    def test_the_night_measurement_is_cited_by_its_public_copy(self) -> None:
        self.assertIn("evidence/night-20261202/", self.tex)
        # A path into the private notes, not a public URL that happens to contain "risk-research/".
        private = r"(?<![\w-])research/|wave2|night_run"
        self.assertNotRegex(self.tex, private)
        self.assertRegex("see research/wave2/x.md", private)  # positive control


if __name__ == "__main__":
    unittest.main()
