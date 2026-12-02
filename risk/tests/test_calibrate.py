"""Calibration v2: canonical form and hash, invariants, exit paths, floor and kappa layers, listing, liquidation
bonus, monotonicity, pooling, exit-cost fallbacks, schema.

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


def make_samples(seed: int = 1, own_scale: float = 1.3, whole_scale: dict[str, float] | None = None) -> C.SampleSet:
    rng = np.random.default_rng(seed)
    ws = {"OPEN": 1.0, "EXTENDED": 0.8, "NIGHT": 0.6, **(whole_scale or {})}
    z: dict[str, np.ndarray] = {}
    for grp in ("single_name", "etf_equity"):
        react = _t(rng, 20_000, scale=0.4)       # one reaction-time sample for every row: rows differ by the floor
        for row, pairs in C.REACTION_SOURCES.items():
            for src, ph in pairs:
                z[f"react|{grp}|{row}|{src}:{ph}"] = react
        for row, pairs in C.WHOLE_SOURCES.items():
            for src, ph in pairs:
                z[f"whole|{grp}|{row}|{src}:{ph}"] = _t(rng, 5_000, scale=ws[row])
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
               beta_p1: float = -40.0, samples: C.SampleSet | None = None, **kw: Any) -> C.Model:
    sig = sigmas or {"LONG": 0.02, "SHORT": 0.03, "SPYQ": 0.01}
    sigma_now = pl.DataFrame({"ticker": list(sig), "sigma": list(sig.values()),
                              "sigma_date": [date(2026, 11, 30)] * len(sig), "n_returns": [800] * len(sig),
                              "sd_all": list(sig.values()),
                              "sigma_drop_max": [0.8 * v for v in sig.values()]})
    basis = pl.DataFrame({"token": ["LONGx", "SHORTx"], "regime": ["open", "open"], "n": [100, 100],
                          "p1_bps": [beta_p1, beta_p1], "p50_bps": [0.0, 0.0], "p99_bps": [40.0, 40.0],
                          "unit_factor_k": [1.0, 1.0]})
    pm = pl.DataFrame({"symbol": ["LONG", "SHORT", "SPYQ"], "max_leverage": [20.0, 10.0, 20.0],
                       "taker_fee_bps": [3.5, 3.5, 3.5], "calendar": ["x", "x", "x"]})
    ex = exits if exits is not None else exit_rows(["LONG", "SHORT", "SPYQ"], ["LONGx", "SHORTx", "SPYQx"])
    return C.Model(samples or make_samples(), C.ExitBook(ex), basis, pm, sigma_now,
                   n_gaps or {"LONG": 3000, "SHORT": 120, "SPYQ": 3000},
                   {"LONG": "single_name", "SHORT": "single_name", "SPYQ": "etf_equity"}, levels, **kw)


LONG = C.Collateral("LONGx", "Issuer", "Xsc9qvGR1efVDFGLrVsmkzv3qi45LTBjeUKSPmx9qEh", 8, "T22", "LONG", "LONG", "1")
SHORT = C.Collateral("SHORTx", "Issuer", "XsDoVfqeBukxuZHWhdvWHBhgEHjGNst4MLodqsJHzoB", 8, "T22", "SHORT", "SHORT",
                     "1")
SPYQ = C.Collateral("SPYQx", "Issuer", "XsoCS1TfEyfFhfvj8EtZ528L3CaKBDBRqRapnBbDF2W", 8, "T22", "SPYQ", "SPYQ", "1")


def cells(table: dict[str, Any]) -> list[int]:
    return [p[lvl] for r in table["rows"] for p in [*r["tiers"], r["hedged"]] for lvl in ("initial", "maintenance")]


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
    a, b = unhedged(lo.tables["final"]), unhedged(hi.tables["final"])
    assert all(y <= x for x, y in zip(a, b, strict=True))
    assert sum(y < x for x, y in zip(a, b, strict=True)) >= len(a) // 2   # and they really move


def test_weights_fall_when_the_quantile_level_rises() -> None:
    lo = make_model(levels={"maintenance": 0.95, "initial": 0.99}).calibrate(LONG)
    hi = make_model(levels={"maintenance": 0.99, "initial": 0.999}).calibrate(LONG)
    for variant in ("model", "final"):
        a, b = unhedged(lo.tables[variant]), unhedged(hi.tables[variant])
        assert all(y <= x for x, y in zip(a, b, strict=True))
        assert any(y < x for x, y in zip(a, b, strict=True))


def test_initial_never_above_maintenance_and_rounding_never_raises_a_weight() -> None:
    res = make_model().calibrate(LONG)
    for variant in C.COMPUTED_LAYERS:
        for r in res.tables[variant]["rows"]:
            for k, pair in enumerate(r["tiers"]):
                assert pair["initial"] <= pair["maintenance"]
                for lvl in ("initial", "maintenance"):
                    exact = 1e4 * (1 - res.risk_float[variant][r["row"]]["tiers"][k][lvl]["haircut"])
                    assert pair[lvl] <= exact + 1e-9          # rounded down (or floored at 0)
    assert C.risk_to_weight(0.012300000001) == 10_000 - 124 and C.risk_to_weight(0.0123) == 10_000 - 123
    assert C.risk_to_weight(1.5) == 0


def test_night_row_is_never_below_extended_risk() -> None:
    res = make_model().calibrate(LONG)
    for layer in res.R:
        for lvl in ("maintenance", "initial"):
            assert res.R[layer]["NIGHT"][lvl] >= res.R[layer]["EXTENDED"][lvl]


# ------------------------------------------------------------------------------------------- pooling

def test_pooling_applies_to_short_histories() -> None:
    m = make_model()
    short = m.calibrate(SHORT)
    long_ = m.calibrate(LONG)
    for lvl in ("maintenance", "initial"):
        assert short.choice[f"WEEKEND.gap.{lvl}"].key == "gap|single_name|closed_long_ex_earn"
        assert long_.choice[f"WEEKEND.gap.{lvl}"].key == "gap|LONG|closed_long_ex_earn"   # positive control
        assert short.choice[f"EVENT.gap.{lvl}"].key == "gap|single_name|earnings"
    # the short name's own (wild) sample would have given a very different number
    own = C.tail_quantile(m.s.get("gap|SHORT|closed_long_ex_earn"), 0.99, "down")
    assert own is None or abs(own.value - short.choice["WEEKEND.gap.maintenance"].z) > 0.1


def test_names_crossing_500_intervals_switch_to_their_own_sample() -> None:
    m499 = make_model(n_gaps={"LONG": 499, "SHORT": 120, "SPYQ": 3000}).calibrate(LONG)
    m500 = make_model(n_gaps={"LONG": 500, "SHORT": 120, "SPYQ": 3000}).calibrate(LONG)
    assert m499.choice["WEEKEND.gap.maintenance"].key.startswith("gap|single_name|")
    assert m500.choice["WEEKEND.gap.maintenance"].key == "gap|LONG|closed_long_ex_earn"


def test_group_without_earnings_uses_the_weekend_sample_for_event() -> None:
    res = make_model().calibrate(SPYQ)
    assert "no earnings in group" in res.choice["EVENT.gap.maintenance"].key
    assert res.R["final"]["EVENT"]["initial"] == pytest.approx(res.R["final"]["WEEKEND"]["initial"])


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


def test_perp_cost_above_100k_is_ten_times_the_100k_cost() -> None:
    ex = exit_rows(["P"], ["T"])               # the table even holds a measured $1M perp cost of 60 bps: not used
    c = C.ExitBook(ex).perp("P", "OPEN", 1_000_000)
    assert c.rule.startswith("[A] linear") and c.bps == pytest.approx(150.0)   # 10 x 15
    lam, raw = C.perp_tier_lambdas({1_000: 2.0, 10_000: 5.0, 100_000: 15.0}, fee_bps=3.5)
    assert raw[2] == pytest.approx(0.015) and lam[2] == pytest.approx(0.015 + 3.5e-4)
    assert lam[0] <= lam[1] <= lam[2]


def test_impact_only_cell_adds_the_worst_1k_cost() -> None:
    ex = exit_rows(["P", "Q"], ["T"], drop={("perp", "P", "NIGHT", 100_000)}).with_columns(
        pl.when((pl.col("asset") == "P") & (pl.col("session") == "NIGHT") & (pl.col("size_usd") == 100_000))
        .then(12.0).otherwise(pl.col("impact_vs_1k_bps")).alias("impact_vs_1k_bps"))
    c = C.ExitBook(ex).perp("P", "NIGHT", 100_000)
    assert c.rule == "P1 impact + worst $1k vs mark" and c.bps == pytest.approx(12.0 + 2.0)


def test_open_takes_the_cheaper_of_the_perp_and_the_token_path() -> None:
    ex = exit_rows(["LONG", "SHORT", "SPYQ"], ["LONGx", "SHORTx", "SPYQx"],
                   drop={("token", "LONGx", s, 1_000_000) for s in EC.SESSIONS})       # no $1M token route
    m = make_model(exits=ex)
    assert m.exits.token("LONGx", "OPEN", 1_000_000) == C.Cost(10_000.0, "T2 no exit measured")
    res = m.calibrate(LONG)
    rf = res.risk_float["kappa"]["OPEN"]["tiers"]
    assert rf[0]["initial"]["path"] == "token"           # deep token, small slice: the token sale is cheaper
    assert rf[2]["initial"]["path"] == "perp"            # no $1M token route: the perp path
    assert res.tables["final"]["rows"][0]["tiers"][2]["initial"] > 0     # so tier 2 keeps a weight
    for k in range(3):
        for lvl in ("initial", "maintenance"):
            perp = res.R["final"]["OPEN"][lvl] + res.lam_perp["OPEN"][k] + res.beta + res.liq_bonus_bps / 1e4 \
                + m.kappa_u[lvl]
            tok = res.R["final"]["OPEN"][lvl] + max(res.liq_bonus_bps / 1e4, res.lam_token[k] + 0.005) + m.kappa_u[lvl]
            assert rf[k][lvl]["haircut"] == pytest.approx(min(perp, tok))


def test_token_path_counts_the_bonus_and_the_token_cost_once() -> None:
    """R + max(T, lambda_token + 50 bps) + kappa: never T + lambda_token."""
    for c100, tier0_cost in ((40.0, 10.0), (240.0, 10.0), (20.0, 200.0)):
        ex = exit_rows(["LONG", "SHORT", "SPYQ"], ["LONGx", "SHORTx", "SPYQx"],
                       cost={("token", "LONGx"): [tier0_cost, tier0_cost, c100, 400]})
        m = make_model(exits=ex)
        res = m.calibrate(LONG)
        T = res.liq_bonus_bps / 1e4
        for lvl in ("initial", "maintenance"):
            h = res.risk_float["kappa"]["OPEN"]["tiers"][0][lvl]
            tok = res.R["final"]["OPEN"][lvl] + max(T, res.lam_token[0] + 0.005) + m.kappa_u[lvl]
            assert tok < res.R["final"]["OPEN"][lvl] + T + res.lam_token[0] + m.kappa_u[lvl]   # the v2 double count
            if h["path"] == "token":
                assert h["haircut"] == pytest.approx(tok)
        if tier0_cost == 200.0:                       # the token's own cost exceeds the bonus: it is what counts
            assert res.lam_token[0] + 0.005 > T


def test_weekend_and_event_exit_on_the_next_external_session() -> None:
    res = make_model(exits=exit_rows(["LONG", "SHORT", "SPYQ"], ["LONGx", "SHORTx", "SPYQx"],
                                     cost={("perp", "LONG"): [1, 2, 7, 70]})).calibrate(LONG)
    for row, nxt in (("WEEKEND", "NIGHT"), ("EVENT", "OPEN")):
        h = res.risk_float["kappa"][row]["tiers"][1]["maintenance"]
        assert h["path"] == f"perp in {nxt}"
        expect = res.R["final"][row]["maintenance"] + res.lam_perp[nxt][1] + res.beta + res.liq_bonus_bps / 1e4 \
            + C.KAPPA_U["maintenance"]
        assert h["haircut"] == pytest.approx(expect)


def test_liquidation_bonus_is_the_100k_open_sale_plus_50_capped_at_300() -> None:
    for cost, expect in ((40.0, 90), (40.2, 91), (249.0, 299), (250.0, 300)):
        ex = exit_rows(["LONG", "SHORT", "SPYQ"], ["LONGx", "SHORTx", "SPYQx"],
                       cost={("token", "LONGx"): [5, 10, cost, 400]})
        res = make_model(exits=ex).calibrate(LONG)
        assert res.listed and res.liq_bonus_bps == expect


def test_unlisted_tokens_get_no_table() -> None:
    cases = {"not measured": exit_rows(["LONG", "SHORT", "SPYQ"], ["LONGx", "SHORTx", "SPYQx"],
                                       drop={("token", "LONGx", "OPEN", 100_000)}),
             "above 250": exit_rows(["LONG", "SHORT", "SPYQ"], ["LONGx", "SHORTx", "SPYQx"],
                                    cost={("token", "LONGx"): [5, 10, 250.5, 400]})}
    for why, ex in cases.items():
        res = make_model(exits=ex).calibrate(LONG)
        assert not res.listed and res.tables == {}, why
        prep = C.Prepared(pl.DataFrame(), pl.DataFrame(), pl.DataFrame(), date(2026, 11, 30),
                          pl.DataFrame({"ticker": ["LONG"], "n_nights": [1]}), {})
        entry = C.asset_entry(res, prep, C.LEVELS)
        assert entry["listed"] == "false" and "weight_table" not in entry and "liq_bonus_bps" not in entry
    ok = make_model(exits=exit_rows(["LONG", "SHORT", "SPYQ"], ["LONGx", "SHORTx", "SPYQx"],
                                    cost={("token", "LONGx"): [5, 10, 250.0, 400]})).calibrate(LONG)
    assert ok.listed and "final" in ok.tables                                   # positive control at the edge


def test_floor_and_kappa_only_ever_lower_weights() -> None:
    for seed in range(8):
        m = make_model(samples=make_samples(seed=seed, whole_scale={"NIGHT": 0.1 + 0.3 * seed}))
        for c in (LONG, SHORT, SPYQ):
            res = m.calibrate(c)
            model, floor, kappa, final = (cells(res.tables[x]) for x in C.LAYERS)
            assert all(b <= a for a, b in zip(model, floor, strict=True))
            assert all(b <= a for a, b in zip(floor, kappa, strict=True))
            assert all(b <= a for a, b in zip(kappa, final, strict=True))
            assert any(b < a for a, b in zip(floor, kappa, strict=True))        # kappa always costs something


def test_floor_uses_the_whole_interval_quantiles() -> None:
    s = make_samples(whole_scale={"OPEN": 3.0})
    res = make_model(samples=s).calibrate(LONG)
    sig = res.sigma
    for lvl, p_react, p_whole in (("initial", 0.999, 0.99), ("maintenance", 0.99, 0.95)):
        react = C.reaction_z(s, "single_name", "OPEN", p_react, "down").z
        whole = C.whole_z(s, "single_name", "OPEN", p_whole, "down").z
        assert whole > react                                                   # the floor binds here
        assert res.R["final"]["OPEN"][lvl] == pytest.approx(whole * sig)
        assert res.R["model"]["OPEN"][lvl] == pytest.approx(react * sig)
        assert f"OPEN.{lvl}" in res.floor_bound


def test_weekday_rows_are_identical_and_the_lowest_of_the_unequalised_rows() -> None:
    for seed, ws in ((0, {"OPEN": 4.0, "EXTENDED": 0.5}), (1, {"OPEN": 0.2, "EXTENDED": 0.5}),
                     (2, {"NIGHT": 3.0}), (3, {})):
        res = make_model(samples=make_samples(seed=seed, whole_scale=ws)).calibrate(LONG)
        final = {r["row"]: r for r in res.tables["final"]["rows"]}
        raw = {r["row"]: r for r in res.tables["kappa"]["rows"]}
        C.validate_weight_table(res.tables["final"])
        body = {r: (final[r]["tiers"], final[r]["hedged"]) for r in C.WEEKDAY_ROWS}
        assert body["OPEN"] == body["EXTENDED"] == body["NIGHT"]
        for row in C.WEEKDAY_ROWS:
            for k in range(3):
                for lvl in ("initial", "maintenance"):
                    assert final[row]["tiers"][k][lvl] == min(raw[r]["tiers"][k][lvl] for r in C.WEEKDAY_ROWS)
                    assert all(final[row]["tiers"][k][lvl] <= raw[r]["tiers"][k][lvl] for r in C.WEEKDAY_ROWS)
            for lvl in ("initial", "maintenance"):
                assert final[row]["hedged"][lvl] == min(raw[r]["hedged"][lvl] for r in C.WEEKDAY_ROWS)
        for row in ("WEEKEND", "EVENT"):
            assert final[row] == raw[row]                                     # untouched
        b = res.weekday_binding["tier0.initial"]
        assert final["OPEN"]["tiers"][0]["initial"] == raw[b.split("+")[0]]["tiers"][0]["initial"]
    bad = make_model(samples=make_samples(whole_scale={"OPEN": 4.0, "EXTENDED": 0.5})).calibrate(LONG)
    assert bad.weekday_binding["tier0.initial"] == "OPEN"                      # OPEN's floor is the lowest here
    assert bad.open_below_extended_by_layer["kappa"] and not bad.open_below_extended_by_layer["final"]


def test_equalisation_keeps_every_write_invariant_on_random_valid_tables() -> None:
    rng = np.random.default_rng(9)
    for _ in range(300):
        rows = []
        for row in C.ROWS:
            m0 = int(rng.integers(2000, 10_001))
            tiers, prev_m, prev_i = [], m0, int(rng.integers(0, m0 + 1))
            for _k in range(3):
                mm = int(rng.integers(0, prev_m + 1))
                ii = int(rng.integers(0, min(mm, prev_i) + 1))
                tiers.append({"initial": ii, "maintenance": mm})
                prev_m, prev_i = mm, ii
            hm = int(rng.integers(tiers[0]["maintenance"], 10_001))
            hi = int(rng.integers(tiers[0]["initial"], hm + 1))
            rows.append({"row": row, "tiers": tiers, "hedged": {"initial": hi, "maintenance": hm}})
        t = {"size_thresholds_usd": [10_000_000_000, 100_000_000_000], "rows": rows}
        C.validate_weight_table(t)
        eq, _ = C.equalise_weekday(t)
        C.validate_weight_table(eq)


def test_hedged_is_never_below_unhedged_tier0_in_the_final_tables() -> None:
    for seed in range(6):
        res = make_model(samples=make_samples(seed=seed)).calibrate(LONG)
        for r in res.tables["final"]["rows"]:
            for lvl in ("initial", "maintenance"):
                assert r["hedged"][lvl] >= r["tiers"][0][lvl]


def test_sigma_without_the_largest_move_is_a_sensitivity_mode() -> None:
    base = make_model()
    alt = base.with_options(sigma_mode="own60_drop_max")
    a, b = base.calibrate(LONG), alt.calibrate(LONG)
    assert b.sigma == pytest.approx(0.8 * a.sigma) and "without the largest move" in b.sigma_rule
    assert all(y >= x for x, y in zip(unhedged(a.tables["final"]), unhedged(b.tables["final"]), strict=True))


def test_repo_relative_never_raises_outside_the_repository(tmp_path: Path) -> None:
    assert C.repo_relative(tmp_path / "x.json") == str(tmp_path / "x.json")
    assert C.repo_relative(C.SCHEMA) == "docs/contracts/risk-params.schema.json"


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
    ex = exit_rows(["LONG", "SHORT", "SPYQ"], ["LONGx", "SHORTx", "SPYQx"],
                   drop={("token", "SPYQx", "OPEN", 100_000)})           # one unlisted token in the file
    m = make_model(exits=ex)
    prep = C.Prepared(pl.DataFrame(), pl.DataFrame(), pl.DataFrame(), date(2026, 11, 30),
                      pl.DataFrame({"ticker": ["LONG"], "n_nights": [100]}), {"gaps_last": "2026-11-30"})
    hashed, results, _ = C.run(prep, ex, m.basis, pl.DataFrame(list(m.perp_markets.values())), [LONG, SHORT, SPYQ],
                               {"risk/inputs/x.csv": "0" * 64}, model=m)
    assert {t: r.listed for t, r in results.items()} == {"LONGx": True, "SHORTx": True, "SPYQx": False}
    hx = C.write_params(hashed, {"generated_at_utc": "now", "layers": C.layers_unhashed(results)},
                        tmp / "risk-params.json")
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
    unl = [a for a in doc["hashed"]["assets"] if a["listed"] == "false"][0]
    assert "weight_table" not in unl
    bad = tmp_path / "bad.json"
    bad.write_text(json.dumps(doc))
    with pytest.raises(C.RiskParamsInvariantError, match="schema"):
        C.validate_schema(bad)
    doc2 = json.loads(path.read_text())
    unl = [a for a in doc2["hashed"]["assets"] if a["listed"] == "false"][0]
    unl["weight_table"] = doc2["hashed"]["assets"][0]["weight_table"]        # an unlisted token with a table
    bad.write_text(json.dumps(doc2))
    with pytest.raises(C.RiskParamsInvariantError, match="schema"):
        C.validate_schema(bad)


@pytest.mark.skipif(not OUT_FILE.exists(), reason="risk-params.json not generated yet")
def test_published_file_hash_tables_and_schema() -> None:
    hx = C.verify_params(OUT_FILE)
    C.validate_schema(OUT_FILE)
    doc = json.loads(OUT_FILE.read_text())
    assert hx == doc["hash"]["hex"] and doc["hashed"]["params_version"] == 2
    listed = {a["token"] for a in doc["hashed"]["assets"] if a["listed"] == "true"}
    assert listed >= {"NVDAx", "TSLAx", "SPYx", "QQQx"}
    for t, lay in doc["unhashed"]["layers"].items():                     # layers only ever lower weights
        final = {a["token"]: a for a in doc["hashed"]["assets"]}[t]["weight_table"]
        assert lay["final"] == final
        chain = [cells(lay[x]) for x in C.LAYERS]
        for hi, lo in zip(chain, chain[1:]):
            assert all(b <= a for a, b in zip(hi, lo, strict=True))
        rows = {r["row"]: r for r in final["rows"]}
        body = {r: (rows[r]["tiers"], rows[r]["hedged"]) for r in C.WEEKDAY_ROWS}
        assert body["OPEN"] == body["EXTENDED"] == body["NIGHT"]
    raw = OUT_FILE.read_text()
    assert "/Users/" not in raw and "/private/" not in raw
