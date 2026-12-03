"""Backtest on the cached data: the out-of-sample machinery reproduces the published calibration, the yearly
recalibration and sigma never see the future, the hour clock, the equal-capacity match, determinism of a book.

Skipped when the prepared tables (written by scripts/regenerate.py, git-ignored) are absent."""
from __future__ import annotations

import json
from dataclasses import replace
from datetime import date
from pathlib import Path

import numpy as np
import polars as pl
import pytest

from vigil_risk import calibrate as C
from vigil_risk.backtest import engine as E
from vigil_risk.backtest import market as MK
from vigil_risk.backtest import runner as RN
from vigil_risk.backtest import weights as WT
from vigil_risk.stats import add_group_columns

OUT = Path(__file__).resolve().parents[1] / "out"
HAVE = (OUT / "prepared_gaps_z.parquet").exists() and (OUT / "moves_z.parquet").exists() \
    and (OUT / "risk-params.json").exists()
need_data = pytest.mark.skipif(not HAVE, reason="prepared tables not generated (scripts/regenerate.py)")


@pytest.fixture(scope="module")
def inputs() -> MK.Inputs:
    return MK.load_inputs()


@pytest.fixture(scope="module")
def fixed(inputs: MK.Inputs) -> dict[str, np.ndarray]:
    return WT.fixed_move_samples(inputs.gz, inputs.moves_z)


def ym(inputs: MK.Inputs, fixed: dict[str, np.ndarray], year: int, gz: pl.DataFrame | None = None) -> WT.YearModel:
    return WT.year_model(year, inputs.gz if gz is None else gz, fixed, inputs.exits, inputs.basis,
                         inputs.perp_markets, inputs.collateral, inputs.groups)


# ------------------------------------------------------------------------------------------- reproduction

@need_data
def test_oos_machinery_at_the_calibration_date_reproduces_the_published_rows(inputs: MK.Inputs,
                                                                             fixed: dict[str, np.ndarray]) -> None:
    """With every gap (cutoff after the last date) and today's sigma, daily_table gives exactly the published
    kappa-layer OPEN, WEEKEND and EVENT rows (tiers and hedged) of risk-params.json for the eight tokens."""
    full = ym(inputs, fixed, 2027)
    doc = json.loads((OUT / "risk-params.json").read_text())
    sig = {r["ticker"]: r["sigma"] for r in C.load_prepared(OUT).sigma_now.iter_rows(named=True)}
    for tok, und in MK.TOKENS.items():
        W, WH, _ = WT.daily_table(full, tok, sig[und])
        rows = {r["row"]: r for r in doc["unhashed"]["layers"][tok]["kappa"]["rows"]}
        for i, name in ((E.ROW_WEEKDAY, "OPEN"), (E.ROW_WEEKEND, "WEEKEND"), (E.ROW_EVENT, "EVENT")):
            got = [[round(W[i, k, lv] * 1e4) for lv in (E.INIT, E.MAINT)] for k in range(3)]
            want = [[rows[name]["tiers"][k][lv] for lv in ("initial", "maintenance")] for k in range(3)]
            assert got == want, (tok, name)
            assert [round(WH[i, E.INIT] * 1e4), round(WH[i, E.MAINT] * 1e4)] == [
                rows[name]["hedged"]["initial"], rows[name]["hedged"]["maintenance"]], (tok, name)
    # positive control: a different sigma does not reproduce them
    W2, _, _ = WT.daily_table(full, "NVDAx", sig["NVDA"] * 1.1)
    assert round(W2[E.ROW_WEEKEND, 0, E.INIT] * 1e4) != doc["unhashed"]["layers"]["NVDAx"]["kappa"]["rows"][3][
        "tiers"][0]["initial"]


# ------------------------------------------------------------------------------------------- no look-ahead

@need_data
def test_yearly_recalibration_ignores_everything_from_its_cutoff_on(inputs: MK.Inputs,
                                                                    fixed: dict[str, np.ndarray]) -> None:
    cut = date(2018, 1, 1)
    base = ym(inputs, fixed, 2018)
    rng = np.random.default_rng(1)
    future = inputs.gz.filter(pl.col("date") >= cut)
    scrambled = pl.concat([inputs.gz.filter(pl.col("date") < cut),
                           future.with_columns((pl.col("z_gap") * rng.uniform(2, 5, future.height)).alias("z_gap"),
                                               (pl.col("z_oc") * -3.0).alias("z_oc"))])
    other = ym(inputs, fixed, 2018, gz=scrambled)
    for tok in MK.TOKENS:
        assert base.results[tok].R == other.results[tok].R and base.results[tok].U == other.results[tok].U
    # positive control: the next year's model, which may see 2018, does change
    later = ym(inputs, fixed, 2019, gz=scrambled)
    assert any(later.results[t].R != base.results[t].R for t in MK.TOKENS)


@need_data
def test_sigma_of_a_day_uses_only_returns_before_it(inputs: MK.Inputs) -> None:
    raw = pl.read_parquet(OUT / "gaps.parquet").filter(pl.col("ticker") == "NVDA")
    d = date(2020, 3, 16)
    full = add_group_columns(raw).filter(pl.col("date") <= d)
    altered = raw.with_columns(pl.when(pl.col("date") >= d).then(pl.col("ret_cc") * 10).otherwise(pl.col("ret_cc"))
                               .alias("ret_cc"))
    alt = add_group_columns(altered).filter(pl.col("date") <= d)
    assert full["sigma60"].to_list() == alt["sigma60"].to_list()   # sigma60 of day d ignores day d's own return
    nxt = add_group_columns(altered).filter(pl.col("date") > d).head(1)["sigma60"][0]
    assert nxt != add_group_columns(raw).filter(pl.col("date") > d).head(1)["sigma60"][0]


@need_data
def test_only_scheduled_earnings_are_known_in_advance(inputs: MK.Inputs) -> None:
    g = MK.build_grid(inputs.gz, "GOOGL", RN.OOS_START)
    inferred = inputs.gz.filter((pl.col("ticker") == "GOOGL") & (pl.col("earnings_source") == "inferred_volume")
                                & (pl.col("date") >= RN.OOS_START))["date"].to_list()
    dates = g.frame["date"].to_list()
    for d in inferred:
        assert g.dark_row[dates.index(d)] in (E.ROW_WEEKDAY, E.ROW_WEEKEND)
    assert (g.dark_row >= E.ROW_EVENT).sum() == g.frame["scheduled"].sum() > 0


# ------------------------------------------------------------------------------------------- hour clock, capacity

def test_hour_clock_of_a_weekend_an_early_close_and_a_holiday() -> None:
    h = MK.dark_hours(date(2024, 3, 1), date(2024, 3, 4), closed=True, event=False)   # Fri -> Mon
    assert (h[E.ROW_WEEKDAY], h[E.ROW_WEEKEND]) == (17.5, 48.0)
    h = MK.dark_hours(date(2024, 11, 29), date(2024, 12, 2), closed=True, event=False)  # early close 13:00
    assert (h[E.ROW_WEEKDAY], h[E.ROW_WEEKEND]) == (13.5, 55.0)
    h = MK.dark_hours(date(2024, 11, 27), date(2024, 11, 29), closed=True, event=False)  # Thanksgiving
    assert (h[E.ROW_WEEKDAY], h[E.ROW_WEEKEND]) == (17.5, 24.0)
    h = MK.dark_hours(date(2024, 3, 8), date(2024, 3, 11), closed=True, event=False)   # DST: one hour shorter
    assert h.sum() == 64.5 and h[E.ROW_WEEKEND] == 47.0
    h = MK.dark_hours(date(2024, 5, 22), date(2024, 5, 23), closed=False, event=True)
    assert h[E.ROW_EVENT] == 17.5 and h.sum() == 17.5


def test_flat_table_capacity_is_its_weight_and_the_match_never_lends_more() -> None:
    n = 30
    hours = np.zeros((n, E.N_ROWS))
    hours[:, E.ROW_WEEKDAY], hours[::5, E.ROW_WEEKEND] = 24.0, 48.0
    W, _, _ = WT.flat_tables(n, 0.73, 0.05)
    assert WT.time_average(WT.capacity_series(W, hours, 50_000), hours) == pytest.approx(0.73)
    rng = np.random.default_rng(2)
    Ws = np.zeros((n, E.N_ROWS, 3, 2))
    Ws[..., E.INIT] = rng.uniform(0.3, 0.9, (n, E.N_ROWS, 1))
    Ws[..., E.MAINT] = Ws[..., E.INIT] + 0.05
    target = WT.time_average(WT.capacity_series(Ws, hours, 50_000), hours)
    w = WT.match_flat_weight(target)
    Wf, _, _ = WT.flat_tables(n, w, 0.05)
    got = WT.time_average(WT.capacity_series(Wf, hours, 50_000), hours)
    assert got <= target and target - got < 1e-4


@need_data
def test_equal_capacity_match_on_the_real_weights(inputs: MK.Inputs) -> None:
    w = RN.build_world(inputs)
    flat = RN.flat_by_class(w)
    for cls in (MK.SINGLE_NAMES, MK.ETFS):
        c = RN.capacity_average(w, cls)
        assert c - 1e-4 < flat[cls[0]] <= c
        assert {flat[t] for t in cls} == {flat[cls[0]]}
    # determinism of a book on real data, and every account reconciled (Account.check runs every step)
    cfg = E.SimConfig(regime="C", behaviour="max", p_miss=0.05)
    acc = [("NVDAx", ("NVDAx",)), ("NVDAx+SPYx", ("NVDAx", "SPYx"))]
    a1 = RN.run_book(w, cfg, accounts=acc)
    a2 = RN.run_book(w, cfg, accounts=acc)
    assert [x.events for x in a1] == [x.events for x in a2]
    assert any(e["kind"] == "hedge" for e in a1[0].events)
    with pytest.raises(ValueError):
        RN.run_book(w, cfg, flat=flat, accounts=acc)          # flat weights only go with regime A
    shifted = replace(cfg, regime="B")
    assert [x.events for x in RN.run_book(w, shifted, accounts=acc)] != [x.events for x in a1]


# ------------------------------------------------------------------------------------------- regime P on the real data

@need_data
def test_liquidation_bonus_is_the_one_risk_params_publishes(inputs: MK.Inputs,
                                                            monkeypatch: pytest.MonkeyPatch) -> None:
    w = RN.build_world(inputs)
    published = MK.risk_params_liq_bonus()
    assert {t: round(c.liq_bonus * 1e4) for t, c in w.costs.items()} == {t: published[t] for t in MK.TOKENS}
    # positive control: a file that says otherwise stops the world from being built
    monkeypatch.setattr(MK, "risk_params_liq_bonus", lambda: {**published, "NVDAx": published["NVDAx"] + 1})
    with pytest.raises(E.BacktestError):
        RN.build_world(inputs, year_models=w.year_models)


@need_data
def test_regime_p_on_real_data_reconciles_and_a_matches_its_capacity(inputs: MK.Inputs) -> None:
    w = RN.build_world(inputs)
    cfg = E.SimConfig(regime="P", behaviour="max", p_miss=0.01, pool_mult=2.0, pool_ceiling=0.5)
    acc = [("NVDAx", ("NVDAx",)), ("SPYx", ("SPYx",)), ("NVDAx+SPYx", ("NVDAx", "SPYx"))]
    a1 = RN.run_book(w, cfg, accounts=acc)                   # Account.check ran after every step
    a2 = RN.run_book(w, cfg, accounts=acc)
    assert [x.events for x in a1] == [x.events for x in a2]
    for x in a1:
        interest = sum(e["amount"] for e in x.events if e["kind"] == "interest")
        bad = sum(float(e.get("bad_debt") or 0.0) for e in x.events)
        assert x.pool_cash + x.D == pytest.approx(interest - bad, abs=1e-4)
    assert any(e["kind"] == "hedge" and e.get("check") == "predark" for e in a1[0].events)
    pools = {id(x.pool): x.pool for x in a1 if getattr(x, "pool", None) is not None}
    assert len(pools) == 2                                    # singles and pairs on their own pools
    # A's match: zero relief gives the table match; a positive relief a higher flat weight
    zero = {t: 0.0 for t in MK.TOKENS}
    assert RN.flat_matched(w, zero) == RN.flat_by_class(w)
    more = RN.flat_matched(w, {t: 0.02 for t in MK.TOKENS})
    assert all(more[t] > RN.flat_by_class(w)[t] for t in MK.TOKENS)


@need_data
def test_c_prog_relief_reproduces_the_committed_c_prog_rows(inputs: MK.Inputs) -> None:
    """The superseded run (borrowing against the keeper's hedge) is the C_prog committed on 3 Dec: the single-asset
    book, max borrower, 1% keeper miss, pool 2 x collateral, ceiling 50%, gives the committed figures to 12
    significant digits (headline.csv, label C_prog|max then). Positive control: the rule of 3 Dec does not."""
    from vigil_risk.backtest import metrics as MT
    w = RN.build_world(inputs)
    singles = [(t, (t,)) for t in MK.TOKENS]

    def head(**kw: object) -> dict[str, float]:
        cfg = E.SimConfig(regime="P", behaviour="max", p_miss=0.01, pool_mult=2.0, pool_ceiling=0.5, **kw)  # type: ignore[arg-type]
        accs = RN.run_book(w, cfg, accounts=singles)
        return MT.summarise(MT.events_frame(accs, "x"), MT.daily_frame(accs, "x"), by_account=False).row(0, named=True)

    r = head()
    committed = {"bad_debt_events": 4, "bad_debt_usd": 1449.97808875, "liquidations": 287, "pre_dark_sales": 86,
                 "seized_usd": 6256134.12251, "hedges": 1285, "hedge_shrinks": 1043,
                 "hedge_open_cost": 111586.812324, "hedge_close_cost": 110434.175994,
                 "margin_interest_usd": 28349.3661236, "shorts_liquidated": 120, "borrows_capped": 481,
                 "keeper_misses": 20, "hedged_closes": 10974, "loan_days": 1378742786.94,
                 "relief_days": 35053791.0875}
    for k, v in committed.items():
        assert float(r[k]) == pytest.approx(v, rel=1e-11), k
    new = head(borrow_measure="floor", shrink_policy="every")
    assert new["relief_days"] == 0.0 and new["hedged_closes"] != committed["hedged_closes"]
