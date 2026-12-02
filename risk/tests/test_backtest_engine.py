"""Backtest engine on hand-built toy paths where the answer is known: the accounting identity (with a mutation as
positive control), each regime's rule, the hedge against a rally, the keeper miss, determinism, no look-ahead."""
from __future__ import annotations

from dataclasses import replace
from datetime import date

import numpy as np
import pytest

from vigil_risk.backtest import engine as E
from vigil_risk.sessions import trading_days

WEEKDAY = (0.80, 0.85)
WEEKEND = (0.50, 0.60)
HEDGED = (0.95, 0.97)
HM_WEEKEND = 0.30


def costs(bonus: float = 0.02, basis: float = 0.0) -> E.AssetCosts:
    return E.AssetCosts(token="TOYx", liq_bonus=bonus, fee=3.5e-4, mm_short=0.025,
                        token_curve=((1_000.0, 0.001), (1_000_000.0, 0.001)),
                        perp_curves={s: ((1_000.0, 5e-4), (100_000.0, 5e-4)) for s in ("OPEN", "EXTENDED")},
                        basis_knots=((0.0, basis), (1.0, basis)))


def toy_path(gaps: dict[date, float] | None = None, rets: dict[date, float] | None = None,
             weekend: tuple[float, float] = WEEKEND, flat: tuple[float, float] | None = None,
             start: date = date(2024, 2, 1), end: date = date(2024, 3, 6), seed: int = 1,
             cost: E.AssetCosts | None = None) -> E.AssetPath:
    dates = tuple(trading_days(start, end))
    n = len(dates)
    gap = np.array([(gaps or {}).get(d, 0.0) for d in dates])
    ret = np.array([(rets or {}).get(d, 0.0) for d in dates])
    row = np.array([0] + [E.ROW_WEEKEND if (b - a).days > 1 else E.ROW_WEEKDAY
                          for a, b in zip(dates, dates[1:])], dtype=np.int64)
    W = np.zeros((n, E.N_ROWS, 3, 2))
    WH = np.zeros((n, E.N_ROWS, 2))
    HM = np.zeros((n, E.N_ROWS))
    for r in range(E.N_ROWS):
        lv = flat or (WEEKDAY if r == E.ROW_WEEKDAY else weekend)
        W[:, r, :, 0], W[:, r, :, 1] = lv
        WH[:, r] = HEDGED if flat is None else (0.0, 0.0)
        HM[:, r] = HM_WEEKEND if r != E.ROW_WEEKDAY else 0.05
    days = np.array([0] + [(b - a).days for a, b in zip(dates, dates[1:])], dtype=float)
    hours = days * 24 - 6.5
    rng = np.random.default_rng(seed)
    return E.AssetPath("TOYx", dates, gap, ret, row, days, hours, W, WH, HM, rng.random((n, 2)), cost or costs())


CRASH_MONDAY = date(2024, 2, 12)        # the gap from Friday 9 Feb close to Monday 12 Feb open


def run(path: E.AssetPath, regime: str, behaviour: str = "max", **kw: object) -> E.Account:
    cfg = E.SimConfig(regime=regime, behaviour=behaviour, **kw)  # type: ignore[arg-type]
    return E.run_account((path,), cfg, "toy", seed=7, start=date(2024, 2, 1))


def bad_debt(acc: E.Account) -> float:
    return sum(e.get("bad_debt", 0.0) for e in acc.events)


def kinds(acc: E.Account, kind: str) -> list[dict[str, object]]:
    return [e for e in acc.events if e["kind"] == kind]


# ------------------------------------------------------------------------------------------- accounting

def pool_wealth(acc: E.Account) -> float:
    return acc.pool_cash + acc.D


@pytest.mark.parametrize("regime", ["A", "B", "C"])
@pytest.mark.parametrize("behaviour", ["max", "frac50"])
def test_money_reconciles_with_the_events_on_a_random_path(regime: str, behaviour: str) -> None:
    rng = np.random.default_rng(3)
    dates = trading_days(date(2024, 2, 1), date(2024, 6, 5))
    g = {d: float(x) for d, x in zip(dates, rng.standard_t(3, len(dates)) * 0.04, strict=True)}
    r = {d: float(x) for d, x in zip(dates, rng.standard_t(3, len(dates)) * 0.03, strict=True)}
    path = toy_path(g, r, end=date(2024, 6, 5), cost=costs(basis=-0.01))
    acc = run(path, regime, behaviour, p_miss=0.2, funding_short=0.2)   # Account.check ran after every step
    interest = sum(e["amount"] for e in kinds(acc, "interest"))
    assert interest > 0
    # independent reconciliation: the pool earns interest and loses exactly the bad debt
    assert pool_wealth(acc) == pytest.approx(interest - bad_debt(acc), abs=1e-6)
    total = acc.wealth() - acc.wealth0
    assert total == pytest.approx(acc.exog, abs=1e-6)


def test_a_flow_that_loses_a_cent_is_caught(monkeypatch: pytest.MonkeyPatch) -> None:
    """Positive control of the identity: a repayment that drops one cent raises AccountingError."""
    orig = E.Account.pool_receive

    def leaky(self: E.Account, x: float) -> None:
        orig(self, x)
        self.pool_cash -= 0.01 if x > 0 else 0.0

    monkeypatch.setattr(E.Account, "pool_receive", leaky)
    path = toy_path({CRASH_MONDAY: -0.30})
    with pytest.raises(E.AccountingError):
        run(path, "B")


# ------------------------------------------------------------------------------------------- the three rules

def test_weekend_gap_beyond_the_buffer_bad_debt_in_a_not_in_b_or_c() -> None:
    path = toy_path({CRASH_MONDAY: -0.30})
    a = run(replace(path, W=toy_path(flat=WEEKDAY).W, WH=toy_path(flat=WEEKDAY).WH), "A")
    b, c = run(path, "B"), run(path, "C")
    assert bad_debt(a) > 0.08 * 50_000                       # 0.8 V of debt against 0.7 V of collateral
    assert bad_debt(b) == 0 and bad_debt(c) == 0
    assert [e["reason"] for e in kinds(b, "liquidation")] == ["pre_dark"] * len(kinds(b, "liquidation"))
    assert kinds(b, "liquidation")
    # C is liquidated only at the Monday open, in OPEN, after the hedge paid: below the weekday maintenance, solvent
    assert [(e["date"], e["reason"], e["bad_debt"]) for e in kinds(c, "liquidation")] == [
        (CRASH_MONDAY, "maintenance", 0.0)]
    h = kinds(c, "hedge")
    assert len(h) >= 1 and all(e["row"] == "WEEKEND" and e["session"] == "EXTENDED" for e in h)
    # H* is the smallest hedge for maintenance: 0.97 phi + 0.60 (1 - phi) = 0.80 -> phi about 0.54
    assert h[0]["frac"] == pytest.approx(0.2 / 0.37, abs=0.02)


def test_huge_gap_hits_the_unhedged_residual_and_c_hedges_only_to_maintenance() -> None:
    """A -60% weekend gap: A, B and C all take bad debt. B liquidated down to the next row's INITIAL level, C
    hedged only to its MAINTENANCE level (rule C), so C's residual is larger: here C loses more than B."""
    path = toy_path({CRASH_MONDAY: -0.60})
    flat = toy_path(flat=WEEKDAY)
    a = run(replace(path, W=flat.W, WH=flat.WH), "A")
    b, c = run(path, "B"), run(path, "C")
    assert bad_debt(a) > bad_debt(c) > bad_debt(b) > 0
    c_init = run(path, "C", hedge_target="initial")         # a hedge to the initial level closes the gap with B
    assert bad_debt(c_init) < bad_debt(c)


def test_rally_against_the_hedge_liquidates_the_short_and_creates_no_bad_debt() -> None:
    path = toy_path({CRASH_MONDAY: +0.50})
    c = run(path, "C")
    liq = kinds(c, "short_liquidated")
    assert len(liq) == 1 and liq[0]["date"] == CRASH_MONDAY
    assert liq[0]["absorbed_by_phoenix"] > 0                 # the 50% rally exceeded the 30% margin
    assert bad_debt(c) == 0 and not kinds(c, "liquidation")


def test_keeper_miss_leaves_the_account_unprotected() -> None:
    path = toy_path({CRASH_MONDAY: -0.30})
    c = run(path, "C", p_miss=1.0)
    assert not kinds(c, "hedge") and kinds(c, "keeper_miss") and bad_debt(c) > 0
    down = run(path, "C", keeper_down=((date(2024, 2, 5), date(2024, 2, 9)),))
    assert bad_debt(down) == pytest.approx(bad_debt(c), rel=0.02)   # other weekends: hedge costs only
    assert bad_debt(run(path, "C", keeper_down=((date(2024, 2, 12), date(2024, 2, 16)),))) == 0


def test_borrower_behaviours_draw_the_limit_or_a_fraction_of_it() -> None:
    path = toy_path()
    for beh, f in (("max", 1.0), ("frac80", 0.8), ("frac50", 0.5)):
        acc = run(path, "A", beh)
        first = acc.daily[0]
        assert first["d_trade"] == pytest.approx(f * 0.8 * 50_000, rel=1e-9)


def test_regime_a_never_acts_before_the_dark_and_b_c_only_where_weights_fall() -> None:
    path = toy_path()
    flat = toy_path(flat=WEEKDAY)
    a = run(replace(path, W=flat.W, WH=flat.WH), "A")
    assert not kinds(a, "liquidation") and not kinds(a, "hedge")
    c = run(path, "C")
    fridays = {e["date"].weekday() for e in kinds(c, "hedge")}
    assert fridays == {4}                                     # hedged only before weekends
    assert len(kinds(c, "hedge_release")) == len(kinds(c, "hedge"))


# ------------------------------------------------------------------------------------------- determinism, look-ahead

def test_same_seed_same_numbers_and_another_seed_differs() -> None:
    rng = np.random.default_rng(5)
    dates = trading_days(date(2024, 2, 1), date(2024, 6, 5))
    g = {d: float(x) for d, x in zip(dates, rng.standard_t(3, len(dates)) * 0.05, strict=True)}
    path = toy_path(g, end=date(2024, 6, 5), cost=E.AssetCosts(**{**costs().__dict__, "basis_knots":
                                                                    ((0.0, -0.02), (1.0, 0.02))}))
    cfg = E.SimConfig(regime="C", behaviour="max", p_miss=0.5)
    r1 = E.run_account((path,), cfg, "x", seed=11, start=date(2024, 2, 1))
    r2 = E.run_account((path,), cfg, "x", seed=11, start=date(2024, 2, 1))
    r3 = E.run_account((path,), cfg, "x", seed=12, start=date(2024, 2, 1))
    assert r1.events == r2.events and r1.daily == r2.daily
    assert [e["kind"] for e in r1.events] != [e["kind"] for e in r3.events]


@pytest.mark.parametrize("regime", ["A", "B", "C"])
def test_changing_the_future_never_changes_past_decisions(regime: str) -> None:
    rng = np.random.default_rng(9)
    dates = trading_days(date(2024, 2, 1), date(2024, 6, 5))
    g = {d: float(x) for d, x in zip(dates, rng.standard_t(3, len(dates)) * 0.05, strict=True)}
    base = toy_path(g, end=date(2024, 6, 5))
    k = 40
    gap2, ret2, W2 = base.gap.copy(), base.ret_oc.copy(), base.W.copy()
    gap2[k + 1:] = rng.normal(-0.1, 0.1, len(gap2) - k - 1)
    ret2[k + 1:] = -0.05
    W2[k + 1:] *= 0.5
    shifted = replace(base, gap=gap2, ret_oc=ret2, W=W2)
    for p, q in ((base, shifted),):
        a1 = run(p, regime, p_miss=0.3)
        a2 = run(q, regime, p_miss=0.3)
        past1 = [e for e in a1.events if e["t"] <= k]
        past2 = [e for e in a2.events if e["t"] <= k]
        assert past1 == past2
        assert [d for d in a1.daily if d["t"] <= k] == [d for d in a2.daily if d["t"] <= k]
        assert a1.events != a2.events                       # the future did change something


def test_inconsistent_inputs_are_refused() -> None:
    p = toy_path()
    with pytest.raises(E.BacktestError):
        replace(p, gap=p.gap[:-1])
    bad = p.W.copy()
    bad[0, 0, 0, 0] = 0.99                                    # initial above maintenance
    with pytest.raises(E.BacktestError):
        replace(p, W=bad)
