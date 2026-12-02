"""Tests of the paper's generator: the committed tables are current, and the formula check catches a change.

Run from the repository root: python3 -m unittest discover -s paper/tests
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
        latex = {"MakeLowercase", "DeclareRobustCommand", "Big"}
        used = set(re.findall(r"\\([A-Z][A-Za-z]+)", self.tex)) - latex
        self.assertEqual(sorted(used - defined), [])

    def test_no_marker_left(self) -> None:
        self.assertIsNone(re.search(r"\b(TODO|FIXME|XXX|TBD)\b", self.tex))


if __name__ == "__main__":
    unittest.main()
