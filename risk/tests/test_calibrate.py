"""Calibration v1: canonical form and hash, invariants, monotonicity, pooling, exit-cost fallbacks, schema.

Most tests run the real model code on a small synthetic world (Student-t samples, a hand-written exit table) so
they are fast and do not need the cached market data; the last ones check the produced risk-params.json when it
exists.
"""
from __future__ import annotations

import copy
import json
from datetime import date
from pathlib import Path
from typing import Any

import numpy as np
import polars as pl
import pytest

from vigil_risk import calibrate as C
from vigil_risk import exit_costs as EC

OUT_FILE = Path(__file__).resolve().parents[1] / "out" / "risk-params.json"
SIZES = EC.SIZES_USD


# ------------------------------------------------------------------------------------------- synthetic world

def _t(rng: np.random.Generator, n: int, df: float = 3.0, scale: float = 1.0) -> np.ndarray:
    return scale * rng.standard_t(df, size=n)


def make_samples(seed: int = 1, own_scale: float = 1.3) -> C.SampleSet:
    rng = np.random.default_rng(seed)
    z: dict[str, np.ndarray] = {}
    for grp in ("single_name", "etf_equity"):
        for row, pairs in C.REACTION_SOURCES.items():
            for src, ph in pairs:
                z[f"react|{grp}|{row}|{src}:{ph}"] = _t(rng, 20_000, scale=0.4 if row != "NIGHT_WHOLE" else 1.0)
        z[f"gap|{grp}|closed_long_ex_earn"] = _t(rng, 20_000, scale=1.2)
    z["gap|single_name|earnings"] = _t(rng, 2_000, df=4.0, scale=4.0)
    z["gap|LONG|closed_long_ex_earn"] = _t(rng, 800, scale=1.2 * own_scale)
    z["gap|SHORT|closed_long_ex_earn"] = _t(rng, 60, scale=5.0)
    return C.SampleSet(z)


def exit_rows(perps: list[str], tokens: list[str], cost: dict[tuple[str, str], list[float | None]] | None = None,
              drop: set[tuple[str, str, str, int]] | None = None) -> pl.DataFrame:
    rows = []
    base_perp = {1_000: 2.0, 10_000: 5.0, 100_000: 15.0, 1_000_000: 60.0}
    base_tok = {1_000: 5.0, 10_000: 10.0, 100_000: 40.0, 1_000_000: 400.0}
    for inst, assets, base in (("perp", perps, base_perp), ("token", tokens, base_tok)):
        for a in assets:
            for s in EC.SESSIONS:
                for x in SIZES:
                    measured = s != "WEEKEND" and not (drop and (inst, a, s, x) in drop)
                    v = base[x] if measured else None
                    if cost and (inst, a) in cost and measured:
                        v = cost[(inst, a)][SIZES.index(x)]
                    rows.append({"instrument": inst, "asset": a, "session": s, "size_usd": x, "cost_bps": v,
                                 "cost_rfq_bps": None, "impact_vs_1k_bps": None,
                                 "fill_min": 1.0 if v is not None else None, "n_runs": 1 if v is not None else 0,
                                 "first_utc": None, "last_utc": None, "source": "synthetic"})
    return pl.DataFrame(rows, schema=EC.EXIT_SCHEMA)


def make_model(sigmas: dict[str, float] | None = None, levels: dict[str, float] | None = None,
               exits: pl.DataFrame | None = None, n_gaps: dict[str, int] | None = None,
               beta_p1: float = -40.0, samples: C.SampleSet | None = None) -> C.Model:
    sig = sigmas or {"LONG": 0.02, "SHORT": 0.03, "SPYQ": 0.01}
    sigma_now = pl.DataFrame({"ticker": list(sig), "sigma": list(sig.values()),
                              "sigma_date": [date(2026, 11, 30)] * len(sig), "n_returns": [800] * len(sig),
                              "sd_all": list(sig.values())})
    basis = pl.DataFrame({"token": ["LONGx", "SHORTx"], "regime": ["open", "open"], "n": [100, 100],
                          "p1_bps": [beta_p1, beta_p1], "p50_bps": [0.0, 0.0], "p99_bps": [40.0, 40.0],
                          "unit_factor_k": [1.0, 1.0]})
    pm = pl.DataFrame({"symbol": ["LONG", "SHORT", "SPYQ"], "max_leverage": [20.0, 10.0, 20.0],
                       "taker_fee_bps": [3.5, 3.5, 3.5], "calendar": ["x", "x", "x"]})
    ex = exits if exits is not None else exit_rows(["LONG", "SHORT", "SPYQ"], ["LONGx", "SHORTx", "SPYQx"])
    return C.Model(samples or make_samples(), C.ExitBook(ex), basis, pm, sigma_now,
                   n_gaps or {"LONG": 3000, "SHORT": 120, "SPYQ": 3000},
                   {"LONG": "single_name", "SHORT": "single_name", "SPYQ": "etf_equity"}, levels)


LONG = C.Collateral("LONGx", "Issuer", "Xsc9qvGR1efVDFGLrVsmkzv3qi45LTBjeUKSPmx9qEh", 8, "T22", "LONG", "LONG", "1")
SHORT = C.Collateral("SHORTx", "Issuer", "XsDoVfqeBukxuZHWhdvWHBhgEHjGNst4MLodqsJHzoB", 8, "T22", "SHORT", "SHORT",
                     "1")
SPYQ = C.Collateral("SPYQx", "Issuer", "XsoCS1TfEyfFhfvj8EtZ528L3CaKBDBRqRapnBbDF2W", 8, "T22", "SPYQ", "SPYQ", "1")


def unhedged(table: dict[str, Any]) -> list[int]:
    return [p[lvl] for r in table["rows"] for p in r["tiers"] for lvl in ("initial", "maintenance")]


# ------------------------------------------------------------------------------------------- canonical form

def test_canonical_form_is_sorted_compact_and_round_trips() -> None:
    obj = {"b": [3, {"z": 1, "a": "x"}], "a": -5}
    raw = C.canonical_bytes(obj)
    assert raw == b'{"a":-5,"b":[3,{"a":"x","z":1}]}'
    assert C.canonical_bytes(json.loads(raw)) == raw


@pytest.mark.parametrize("bad", [{"a": 1.5}, {"a": True}, {"a": None}, {"a": "é"}, {"a": 2**53}, {1: 2}])
def test_canonical_form_rejects_non_integer_content(bad: dict[Any, Any]) -> None:
    with pytest.raises(C.CalibrationError):
        C.canonical_bytes(bad)


def test_hash_ignores_unhashed_part_and_tracks_hashed_part(tmp_path: Path) -> None:
    hashed = {"format": C.FORMAT, "x": [1, 2, 3]}
    h1 = C.write_params(hashed, {"generated_at_utc": "2026-01-01T00:00:00+00:00"}, tmp_path / "a.json")
    h2 = C.write_params(hashed, {"generated_at_utc": "2027-06-30T12:00:00+00:00", "y": 0.5}, tmp_path / "b.json")
    assert h1 == h2 == C.params_hash(json.loads((tmp_path / "a.json").read_text())["hashed"])
    changed = copy.deepcopy(hashed)
    changed["x"][2] = 4
    assert C.params_hash(changed) != h1                      # positive control: content changes the hash
    doc = json.loads((tmp_path / "a.json").read_text())
    assert bytes(doc["hash"]["bytes32"]).hex() == h1 and len(doc["hash"]["bytes32"]) == 32


# ------------------------------------------------------------------------------------------- validator

def valid_table() -> dict[str, Any]:
    rows = []
    for i, row in enumerate(C.ROWS):
        rows.append({"row": row, "tiers": [{"initial": 9000 - 100 * i - 10 * k, "maintenance": 9500 - 100 * i - 10 * k}
                                           for k in range(3)],
                     "hedged": {"initial": 9800, "maintenance": 9850}})
    return {"size_thresholds_usd": [10_000_000_000, 100_000_000_000], "rows": rows}


def test_validator_accepts_a_valid_table() -> None:
    C.validate_weight_table(valid_table())


@pytest.mark.parametrize("mutate, needle", [
    (lambda t: t["rows"][1]["tiers"][0].update(initial=9999), "initial"),                    # init > maint
    (lambda t: t["rows"][2]["tiers"][2].update(maintenance=9999, initial=9000), "tier2"),   # increases with size
    (lambda t: t["rows"][0]["hedged"].update(initial=8000), "hedged"),                       # hedged < tier 0
    (lambda t: t["rows"][3]["hedged"].update(maintenance=10_001), "10000"),                  # above one
    (lambda t: t["rows"][3]["tiers"][1].update(initial=-1), "10000"),                        # negative
    (lambda t: t["rows"][3]["tiers"][1].update(initial=True), "10000"),                      # bool is not a u16
    (lambda t: t["rows"][4]["tiers"][1].update(initial=9000.5), "10000"),                    # float
    (lambda t: t.update(size_thresholds_usd=[5, 5]), "thresholds"),
    (lambda t: t.update(size_thresholds_usd=[0, 5]), "thresholds"),
    (lambda t: t["rows"].reverse(), "rows"),
    (lambda t: t["rows"][0]["tiers"].pop(), "three tiers"),
])
def test_validator_rejects_each_invariant(mutate: Any, needle: str) -> None:
    t = valid_table()
    mutate(t)
    with pytest.raises(C.RiskParamsInvariantError, match=needle):
        C.validate_weight_table(t)


def _independent_ok(t: dict[str, Any]) -> bool:
    """The program's invariants restated independently of the validator, for the property test."""
    for r in t["rows"]:
        cells = r["tiers"] + [r["hedged"]]
        if any(not (0 <= c[lv] <= 10_000) or c["initial"] > c["maintenance"] for c in cells for lv in c):
            return False
        for lv in ("initial", "maintenance"):
            if not r["tiers"][0][lv] >= r["tiers"][1][lv] >= r["tiers"][2][lv] or r["hedged"][lv] < r["tiers"][0][lv]:
                return False
    return True


def test_validator_matches_an_independent_predicate_on_random_tables() -> None:
    rng = np.random.default_rng(5)
    seen = {True: 0, False: 0}
    for _ in range(400):
        t = valid_table()
        for _ in range(int(rng.integers(0, 3))):
            r = t["rows"][int(rng.integers(0, 5))]
            cell = r["hedged"] if rng.random() < 0.3 else r["tiers"][int(rng.integers(0, 3))]
            cell[str(rng.choice(["initial", "maintenance"]))] = int(rng.integers(-50, 10_100))
        ok = _independent_ok(t)
        seen[ok] += 1
        if ok:
            C.validate_weight_table(t)
        else:
            with pytest.raises(C.RiskParamsInvariantError):
                C.validate_weight_table(t)
    assert seen[True] > 20 and seen[False] > 20      # both branches exercised


def test_model_never_returns_a_table_the_chain_would_refuse() -> None:
    """Property: over perturbed inputs (sigma, costs, basis, levels), every produced table passes the
    validator; the model may raise, but it never hands back an invalid table."""
    rng = np.random.default_rng(11)
    produced = 0
    for i in range(40):
        costs = {("perp", "LONG"): sorted(rng.uniform(-5, 80, 4).tolist()),
                 ("token", "LONGx"): rng.uniform(-10, 3000, 4).tolist()}      # token curve not even monotone
        lv = sorted(rng.uniform(0.9, 0.999, 2).tolist())
        m = make_model(sigmas={"LONG": float(rng.uniform(0.002, 0.12)), "SHORT": 0.03, "SPYQ": 0.01},
                       levels={"maintenance": lv[0], "initial": lv[1]},
                       exits=exit_rows(["LONG", "SHORT", "SPYQ"], ["LONGx", "SHORTx", "SPYQx"], cost=costs),
                       beta_p1=float(rng.uniform(-300, 50)), samples=make_samples(seed=i))
        res = m.calibrate(LONG)
        for table in res.tables.values():
            try:
                C.validate_weight_table(table)
            except C.RiskParamsInvariantError:
                assert not _independent_ok(table)
                continue
            assert _independent_ok(table)
            produced += 1
    assert produced > 0


# ------------------------------------------------------------------------------------------- monotonicity

def test_weights_fall_when_sigma_rises() -> None:
    lo = make_model(sigmas={"LONG": 0.015, "SHORT": 0.03, "SPYQ": 0.01}).calibrate(LONG)
    hi = make_model(sigmas={"LONG": 0.030, "SHORT": 0.03, "SPYQ": 0.01}).calibrate(LONG)
    a, b = unhedged(lo.tables["reaction"]), unhedged(hi.tables["reaction"])
    assert all(y <= x for x, y in zip(a, b, strict=True))
    assert sum(y < x for x, y in zip(a, b, strict=True)) >= len(a) // 2   # and they really move


def test_weights_fall_when_the_quantile_level_rises() -> None:
    lo = make_model(levels={"maintenance": 0.95, "initial": 0.99}).calibrate(LONG)
    hi = make_model(levels={"maintenance": 0.99, "initial": 0.999}).calibrate(LONG)
    for variant in ("reaction", "whole_window"):
        a, b = unhedged(lo.tables[variant]), unhedged(hi.tables[variant])
        assert all(y <= x for x, y in zip(a, b, strict=True))
        assert any(y < x for x, y in zip(a, b, strict=True))


def test_initial_never_above_maintenance_and_rounding_never_raises_a_weight() -> None:
    res = make_model().calibrate(LONG)
    for variant, table in res.tables.items():
        for r in table["rows"]:
            for k, pair in enumerate(r["tiers"]):
                assert pair["initial"] <= pair["maintenance"]
                for lvl in ("initial", "maintenance"):
                    exact = 1e4 * (1 - res.risk_float[variant][r["row"]]["tiers"][k][lvl])
                    assert pair[lvl] <= exact + 1e-9          # rounded down (or floored at 0)
    assert C.risk_to_weight(0.012300000001) == 10_000 - 124 and C.risk_to_weight(0.0123) == 10_000 - 123
    assert C.risk_to_weight(1.5) == 0


def test_night_row_is_never_below_extended_risk() -> None:
    res = make_model().calibrate(LONG)
    for lvl in ("maintenance", "initial"):
        assert res.R["NIGHT"][lvl] >= res.R["EXTENDED"][lvl]
        assert res.R["NIGHT_WHOLE"][lvl] >= res.R["EXTENDED"][lvl]


# ------------------------------------------------------------------------------------------- pooling

def test_pooling_applies_to_short_histories() -> None:
    m = make_model()
    short = m.calibrate(SHORT)
    long_ = m.calibrate(LONG)
    for lvl in ("maintenance", "initial"):
        assert short.R_choice["WEEKEND"][lvl].key == "gap|single_name|closed_long_ex_earn"
        assert long_.R_choice["WEEKEND"][lvl].key == "gap|LONG|closed_long_ex_earn"   # positive control
        assert short.R_choice["EVENT"][lvl].key == "gap|single_name|earnings"
    # the short name's own (wild) sample would have given a very different number
    own = C.tail_quantile(m.s.get("gap|SHORT|closed_long_ex_earn"), 0.99, "down")
    assert own is None or abs(own.value - short.R_choice["WEEKEND"]["maintenance"].z) > 0.1


def test_names_crossing_500_intervals_switch_to_their_own_sample() -> None:
    m499 = make_model(n_gaps={"LONG": 499, "SHORT": 120, "SPYQ": 3000}).calibrate(LONG)
    m500 = make_model(n_gaps={"LONG": 500, "SHORT": 120, "SPYQ": 3000}).calibrate(LONG)
    assert m499.R_choice["WEEKEND"]["maintenance"].key.startswith("gap|single_name|")
    assert m500.R_choice["WEEKEND"]["maintenance"].key == "gap|LONG|closed_long_ex_earn"


def test_group_without_earnings_uses_the_weekend_sample_for_event() -> None:
    res = make_model().calibrate(SPYQ)
    assert "no earnings in group" in res.R_choice["EVENT"]["maintenance"].key
    assert res.R["EVENT"]["initial"] == pytest.approx(res.R["WEEKEND"]["initial"])


def test_fitted_tail_is_used_where_the_sample_cannot_support_the_level() -> None:
    x = np.random.default_rng(3).standard_t(3, 2_000)
    assert C.tail_quantile(x, 0.99, "down").method == "empirical"      # 20 beyond: empirical
    assert C.tail_quantile(x, 0.999, "down").method == "gpd"           # 2 beyond: fitted
    assert C.tail_quantile(x[:100], 0.999, "down") is None             # too small to fit: refused
    up = C.tail_quantile(x, 0.99, "up")
    assert up.value == pytest.approx(C.tail_quantile(-x, 0.99, "down").value)


# ------------------------------------------------------------------------------------------- exit fallbacks

def test_measured_cell_is_used_as_is() -> None:
    book = C.ExitBook(exit_rows(["P"], ["T"]))
    assert book.perp("P", "NIGHT", 100_000) == C.Cost(15.0, "P0 measured")
    assert book.token("T", "OPEN", 10_000) == C.Cost(10.0, "T0 measured")


def test_unmeasured_session_takes_the_worst_measured_session() -> None:
    ex = exit_rows(["P"], ["T"], cost={("perp", "P"): [1, 2, 50, 100]}, drop={("perp", "P", "NIGHT", 100_000)})
    ex = ex.with_columns(pl.when((pl.col("asset") == "P") & (pl.col("session") == "OPEN") & (pl.col("size_usd") == 100_000))
                         .then(77.0).otherwise(pl.col("cost_bps")).alias("cost_bps"))
    c = C.ExitBook(ex).perp("P", "NIGHT", 100_000)
    assert c.rule == "P2 worst other session" and c.bps == 77.0
    w = C.ExitBook(ex).perp("P", "WEEKEND", 10_000)
    assert w.rule == "P2 worst other session"


def test_unmeasured_market_takes_the_worst_market() -> None:
    ex = exit_rows(["P", "Q"], ["T"], cost={("perp", "Q"): [1, 2, 90, 100]},
                   drop={("perp", "P", s, x) for s in EC.SESSIONS for x in SIZES})
    c = C.ExitBook(ex).perp("P", "NIGHT", 100_000)
    assert c.rule == "P3 worst of all markets" and c.bps == 90.0


def test_partial_fill_at_1m_falls_back_to_linear_depth() -> None:
    ex = exit_rows(["P"], ["T"]).with_columns(
        pl.when((pl.col("instrument") == "perp") & (pl.col("size_usd") == 1_000_000)).then(0.6)
        .otherwise(pl.col("fill_min")).alias("fill_min"))
    c = C.ExitBook(ex).perp("P", "OPEN", 1_000_000)
    assert c.rule == "P4 linear depth from $100k" and c.bps == pytest.approx(150.0)   # 10 x 15


def test_impact_only_cell_adds_the_worst_1k_cost() -> None:
    ex = exit_rows(["P", "Q"], ["T"], drop={("perp", "P", "NIGHT", 100_000)}).with_columns(
        pl.when((pl.col("asset") == "P") & (pl.col("session") == "NIGHT") & (pl.col("size_usd") == 100_000))
        .then(12.0).otherwise(pl.col("impact_vs_1k_bps")).alias("impact_vs_1k_bps"))
    c = C.ExitBook(ex).perp("P", "NIGHT", 100_000)
    assert c.rule == "P1 impact + worst $1k vs mark" and c.bps == pytest.approx(12.0 + 2.0)


def test_token_never_measured_is_no_exit_and_zeroes_the_tier() -> None:
    ex = exit_rows(["LONG", "SHORT", "SPYQ"], ["LONGx", "SHORTx", "SPYQx"],
                   drop={("token", "LONGx", s, 1_000_000) for s in EC.SESSIONS})
    m = make_model(exits=ex)
    assert m.exits.token("LONGx", "OPEN", 1_000_000) == C.Cost(10_000.0, "T2 no exit measured")
    res = m.calibrate(LONG)
    open_row = res.tables["reaction"]["rows"][0]
    assert open_row["tiers"][2] == {"initial": 0, "maintenance": 0}
    assert "reaction.OPEN.tier2.maintenance" in res.zero_cells


def test_tier_lambdas_cover_the_cost_at_every_measured_size() -> None:
    costs = {1_000: 30.0, 10_000: 12.0, 100_000: 80.0, 1_000_000: 900.0}
    lam, _ = C.tier_lambdas(costs)
    t0, t1 = C.THRESHOLDS_USD

    def deduction(x: float) -> float:
        return lam[0] * min(x, t0) + lam[1] * max(min(x, t1) - t0, 0) + lam[2] * max(x - t1, 0)

    for x, c in costs.items():
        assert deduction(x) >= x * c / 1e4 - 1e-9
    assert lam[0] <= lam[1] <= lam[2]
    with_fee, _ = C.tier_lambdas(costs, fee_bps=3.5)
    assert all(b == pytest.approx(a + 3.5e-4) for a, b in zip(lam, with_fee, strict=True))


# ------------------------------------------------------------------------------------------- determinism, schema

def _synthetic_hashed(tmp: Path) -> tuple[dict[str, Any], str]:
    m = make_model()
    assets = []
    for c in (LONG, SHORT, SPYQ):
        res = m.calibrate(c)
        for t in res.tables.values():
            C.validate_weight_table(t)
        prep = C.Prepared(pl.DataFrame(), pl.DataFrame(), pl.DataFrame(), date(2026, 11, 30),
                          pl.DataFrame({"ticker": ["LONG"], "n_nights": [100]}), {})
        assets.append(C.asset_entry(res, prep, m.levels))
    hashed = {"format": C.FORMAT, "params_version": 1, "calibration_date": "2026-11-30", "data_window": {},
              "units": {}, "levels_bps": {"maintenance": 9900, "initial": 9990},
              "size_thresholds_usd": [10_000_000_000, 100_000_000_000], "row_order": list(C.ROWS),
              "reaction_minutes": 15, "default_night_variant": "reaction", "night_variants": {},
              "code": {"package": "vigil-risk", "source_sha256": C.code_sha256()},
              "inputs": [{"path": "risk/inputs/x.csv", "sha256": "0" * 64}], "assets": assets}
    hx = C.write_params(hashed, {"generated_at_utc": "now"}, tmp / "risk-params.json")
    return hashed, hx


def test_calibration_is_deterministic(tmp_path: Path) -> None:
    (tmp_path / "a").mkdir()
    (tmp_path / "b").mkdir()
    h1, x1 = _synthetic_hashed(tmp_path / "a")
    h2, x2 = _synthetic_hashed(tmp_path / "b")
    assert C.canonical_bytes(h1) == C.canonical_bytes(h2) and x1 == x2


def test_schema_validates_the_synthetic_file_and_rejects_a_bad_one(tmp_path: Path) -> None:
    _synthetic_hashed(tmp_path)
    path = tmp_path / "risk-params.json"
    C.validate_schema(path)
    doc = json.loads(path.read_text())
    doc["hashed"]["assets"][0]["weight_table"]["rows"][0]["tiers"][0]["initial"] = 10_001
    bad = tmp_path / "bad.json"
    bad.write_text(json.dumps(doc))
    with pytest.raises(C.RiskParamsInvariantError, match="schema"):
        C.validate_schema(bad)


@pytest.mark.skipif(not OUT_FILE.exists(), reason="risk-params.json not generated yet")
def test_published_file_hash_tables_and_schema() -> None:
    hx = C.verify_params(OUT_FILE)
    C.validate_schema(OUT_FILE)
    doc = json.loads(OUT_FILE.read_text())
    assert hx == doc["hash"]["hex"]
    assert {a["token"] for a in doc["hashed"]["assets"]} >= {"NVDAx", "TSLAx", "SPYx", "QQQx"}
    raw = OUT_FILE.read_text()
    assert "/Users/" not in raw and "/private/" not in raw
