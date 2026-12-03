"""Regime P (C as the program applies it) on hand-built toy paths where the answer is known: the hedge target, no
flapping, the margin and the pool, the liquidation cap, the order of the defences; the accounting identity at
every step (Account.check), no look-ahead, determinism, the lock-step runner."""
from __future__ import annotations

import copy
from dataclasses import replace
from datetime import date

import numpy as np
import pytest

from vigil_risk.backtest import engine as E
from vigil_risk.backtest import program as PG
from vigil_risk.sessions import trading_days

WEEKDAY = (0.80, 0.85)
WEEKEND = (0.50, 0.60)
HEDGED = (0.95, 0.97)
HM = {E.ROW_WEEKDAY: 0.05, E.ROW_WEEKEND: 0.30, E.ROW_EVENT: 0.40, E.ROW_EVENT_WEEKEND: 0.40}
START = date(2024, 2, 1)                  # a Thursday
FRIDAY = date(2024, 2, 2)
MONDAY = date(2024, 2, 5)
TUESDAY = date(2024, 2, 6)
WEDNESDAY = date(2024, 2, 7)
CRASH_MONDAY = date(2024, 2, 12)


def costs(bonus: float = 0.02, basis: float = 0.0, perp: float = 5e-4) -> E.AssetCosts:
    return E.AssetCosts(token="TOYx", liq_bonus=bonus, fee=3.5e-4, mm_short=0.025,
                        token_curve=((1_000.0, 0.001), (1_000_000.0, 0.001)),
                        perp_curves={s: ((1_000.0, perp), (100_000.0, perp)) for s in ("OPEN", "EXTENDED")},
                        basis_knots=((0.0, basis), (1.0, basis)))


def toy(gaps: dict[date, float] | None = None, rets: dict[date, float] | None = None,
        weekend: tuple[float, float] = WEEKEND, hedged_weekend: tuple[float, float] = HEDGED,
        end: date = date(2024, 3, 6), hmm_scale: float = 0.7, seed: int = 1, cost: E.AssetCosts | None = None,
        token: str = "TOYx") -> E.AssetPath:
    dates = tuple(trading_days(START, end))
    n = len(dates)
    gap = np.array([(gaps or {}).get(d, 0.0) for d in dates])
    ret = np.array([(rets or {}).get(d, 0.0) for d in dates])
    row = np.array([0] + [E.ROW_WEEKEND if (b - a).days > 1 else E.ROW_WEEKDAY
                          for a, b in zip(dates, dates[1:])], dtype=np.int64)
    W = np.zeros((n, E.N_ROWS, 3, 2))
    WH = np.zeros((n, E.N_ROWS, 2))
    hm = np.zeros((n, E.N_ROWS))
    for r in range(E.N_ROWS):
        W[:, r, :, 0], W[:, r, :, 1] = WEEKDAY if r == E.ROW_WEEKDAY else weekend
        WH[:, r] = HEDGED if r == E.ROW_WEEKDAY else hedged_weekend
        hm[:, r] = HM[r]
    days = np.array([0] + [(b - a).days for a, b in zip(dates, dates[1:])], dtype=float)
    rng = np.random.default_rng(seed)
    c = cost or costs()
    return E.AssetPath(token, dates, gap, ret, row, days, days * 24 - 6.5, W, WH, hm, rng.random((n, 2)),
                       replace(c, token=token), HMM=hm * hmm_scale)


def run(path: E.AssetPath | tuple[E.AssetPath, ...], behaviour: str = "max", **kw: object) -> PG.ProgAccount:
    paths = path if isinstance(path, tuple) else (path,)
    cfg = E.SimConfig(regime="P", behaviour=behaviour, **kw)  # type: ignore[arg-type]
    return PG.run_prog([(paths, "toy")], cfg, seed=7, start=START)[0]


def kinds(acc: E.Account, *kind: str) -> list[dict[str, object]]:
    return [e for e in acc.events if e["kind"] in kind]


def bad_debt(acc: E.Account) -> float:
    return sum(float(e.get("bad_debt", 0.0) or 0.0) for e in acc.events)


def state_at_close(path: E.AssetPath, day: date, behaviour: str = "max", **kw: object) -> tuple[PG.ProgAccount, int]:
    """A fresh account that borrowed at the open of `day` and saw the session move: before any close check."""
    cfg = E.SimConfig(regime="P", behaviour=behaviour, **kw)  # type: ignore[arg-type]
    acc = PG.prog_factory(None)((path,), cfg, "unit", 7)
    t = path.dates.index(day)
    acc.px = [path.tr_open[t]]
    acc.open_new(t, "unit")
    acc.borrower_acts(t)
    acc.move_prices([path.tr_close[t]])
    return acc, t


def predark(t: int, session: str = "EXTENDED") -> PG.Check:
    return PG.Check(t, PG.CHECK_PREDARK, ((E.ROW_WEEKDAY, E.ROW_WEEKEND),), session, False, (False,),
                    PG.CHECK_PREDARK)


# ------------------------------------------------------------------------------------------- the target

def test_the_target_restores_the_initial_condition_and_one_lot_less_does_not() -> None:
    path = toy()
    acc, t = state_at_close(path, FRIDAY)
    ck = predark(t)
    w, hmi, hmm = acc.weights_for(ck)
    assert acc.excess(w, E.MAINT) < 0                       # 0.60 V of maintenance credit against 0.80 V of debt
    n, flags = acc.hedge_target(w, 0, ck.session, unhealthy=True)
    assert flags == 0 and n == float(int(n))
    assert acc.f_target(w, 0, n, 0.0, ck.session) >= 0
    assert acc.f_target(w, 0, n - 1.0, 0.0, ck.session) < 0
    # 0.95 h + 0.50 (V - h) - cost = 0.80 V: h about 0.667 V (rule C to maintenance gave 0.54 V)
    assert n / acc.values()[0] == pytest.approx(0.30 / 0.45, abs=0.005)
    acc.rebalance(ck, 0, w, hmi, hmm, "maintenance")
    assert 0 <= acc.excess(w, E.INIT) < (HEDGED[0] - WEEKEND[0]) * 1.0      # within one lot of the initial level
    assert acc.M_out == pytest.approx(HM[E.ROW_WEEKEND] * n)                 # the margin at the initial level
    acc.check("unit")


def test_a_full_hedge_that_is_not_enough_hedges_fully_and_nothing_is_sold_before_a_weekend() -> None:
    """Weekend rows so low that even a full hedge is short: the program hedges fully (FULL_NOT_ENOUGH) and,
    outside OPEN (19:45, EXTENDED), cannot liquidate; the first liquidation is at Monday's open."""
    path = toy({CRASH_MONDAY: -0.05}, weekend=(0.20, 0.30), hedged_weekend=(0.60, 0.70), end=date(2024, 2, 20))
    acc = run(path)
    fri = [e for e in kinds(acc, "hedge") if e["date"] == FRIDAY]
    assert fri and fri[-1]["full"] == 1.0 and fri[-1]["frac"] == pytest.approx(1.0, abs=1e-4)
    assert not [e for e in kinds(acc, "liquidation") if e["date"].weekday() == 4]
    assert all(e["phase"] == "open" for e in kinds(acc, "liquidation"))


def test_hedge_to_initial_before_the_weekend_then_a_30_percent_gap_without_bad_debt() -> None:
    path = toy({CRASH_MONDAY: -0.30})
    acc = run(path)
    h = [e for e in kinds(acc, "hedge") if e["check"] == "predark"]
    assert h and all(e["session"] == "EXTENDED" and e["row"] == "WEEKEND" for e in h)
    assert bad_debt(acc) == 0
    assert not kinds(acc, "keeper_miss")


# ------------------------------------------------------------------------------------------- no flapping

def test_a_second_call_at_the_same_state_does_nothing() -> None:
    path = toy()
    acc, t = state_at_close(path, FRIDAY)
    ck = predark(t)
    w, hmi, hmm = acc.weights_for(ck)
    acc.rebalance(ck, 0, w, hmi, hmm, "maintenance")
    before = (list(acc.hedge_n), acc.E, acc.D, len(acc.events))
    acc.rebalance(ck, 0, w, hmi, hmm, "maintenance")
    assert (list(acc.hedge_n), acc.E, acc.D, len(acc.events)) == before


def test_a_hedge_is_not_unwound_and_rebuilt_at_consecutive_checks() -> None:
    """Flat prices, the keeper calling at every check: between a shrink and the next grow the rows must have
    fallen (a pre-dark check); a grow never follows a shrink under the same rows."""
    path = toy(end=date(2024, 4, 3))
    acc = run(path, shrink_policy="every")
    trades = [e for e in acc.events if e["kind"] in ("hedge", "hedge_shrink", "hedge_release")]
    assert len(kinds(acc, "hedge")) >= 4 and kinds(acc, "hedge_shrink", "hedge_release")
    for a, b in zip(trades, trades[1:]):
        if a["kind"] != "hedge" and b["kind"] == "hedge":
            assert b["check"] == "predark", (a, b)
    # the checks between two closures never trade: only the pre-dark check and the reopening do
    for e in trades:
        assert e["check"] in ("predark", "settle") or path.dark_row[path.dates.index(e["date"])] != E.ROW_WEEKDAY, e


def test_the_shrink_keeps_the_cost_of_rebuilding_as_a_buffer() -> None:
    """At the Monday reopen the shrink target L satisfies f(L) >= cost(L0) and L - 1 lot does not; positive
    control: without the buffer the target is lower."""
    path = toy()
    acc, t = state_at_close(path, FRIDAY, behaviour="frac80")
    acc.borrower_acts(t)
    acc.D += 0.0
    ck = predark(t)
    w, hmi, hmm = acc.weights_for(ck)
    acc.D = 0.78 * acc.values()[0]                     # force a debt above the weekend maintenance credit
    acc.pool_cash = -acc.D
    acc.X = acc.D - acc.cfg.v0
    acc.wealth0 = acc.wealth()
    acc.exog = 0.0
    acc.rebalance(ck, 0, w, hmi, hmm, "maintenance")
    n0 = acc.hn(0)
    assert n0 > 0
    mon = path.dates.index(MONDAY)
    acc.move_prices([path.tr_open[mon]])
    ckm = PG.Check(mon, PG.CHECK_OPEN, ((E.ROW_WEEKDAY,),), "OPEN", True, (True,), PG.CHECK_OPEN)
    wm, _, _ = acc.weights_for(ckm)
    buf = acc.trade_cost(0, n0, "OPEN")
    n, _ = acc.hedge_target(wm, 0, "OPEN", unhealthy=False)
    n_nobuf, _ = acc.hedge_target(wm, 0, "OPEN", unhealthy=False, buffer=False)
    assert n < n0
    assert acc.f_target(wm, 0, n, n0, "OPEN") >= buf
    if n >= 1:
        assert acc.f_target(wm, 0, n - 1.0, n0, "OPEN") < buf
    assert n_nobuf <= n


# ------------------------------------------------------------------------------------------- margin and pool

def test_a_short_pool_gives_a_partial_hedge_and_an_empty_one_none() -> None:
    path = toy({CRASH_MONDAY: -0.30})
    full = run(path)
    # deposits 0.85 x 50k, no ceiling: 40k lent, about 2.5k of cash left for a margin of 0.30 x 33k
    part = run(path, pool_mult=0.85, pool_ceiling=1.0)
    hf = next(e for e in kinds(full, "hedge") if e["date"] == FRIDAY)
    hp = next(e for e in kinds(part, "hedge") if e["date"] == FRIDAY)
    assert hf["margin_limited"] == 0.0 and hp["margin_limited"] == 1.0
    assert 0 < hp["frac"] < hf["frac"]
    assert hp["margin"] <= 0.05 * 50_000 + 1e-6
    empty = run(path, pool_mult=0.80, pool_ceiling=1.0)       # every dollar lent: no margin, no hedge
    assert not [e for e in kinds(empty, "hedge") if e["date"] == FRIDAY]
    assert [e for e in kinds(empty, "hedge_refused") if e["date"] == FRIDAY]
    assert bad_debt(empty) > bad_debt(part) >= bad_debt(full) == 0


def test_the_borrowing_ceiling_caps_ordinary_borrowing_but_not_the_margin() -> None:
    path = toy()
    acc = run(path, pool_mult=1.0, pool_ceiling=0.5)          # 50k of deposits, 25k may be lent
    assert kinds(acc, "borrow_capped")
    assert max(d["d_trade"] for d in acc.daily) <= 0.5 * 50_000 * 1.01      # interest accrues above the cap
    edge = run(path, pool_mult=1.6, pool_ceiling=0.5)         # 80k: the 40k limit fits under the ceiling exactly
    assert kinds(edge, "hedge") and edge.pool is not None
    assert max(r["utilisation"] for r in edge.pool.records) > 0.5 + 0.05   # the margin went beyond the ceiling
    roomy = run(path, pool_mult=4.0, pool_ceiling=0.5)
    assert not kinds(roomy, "borrow_capped")


def test_margin_is_topped_up_after_a_rally_excess_returned_and_all_of_it_on_release() -> None:
    path = toy(hmm_scale=0.6)                                 # weekend margin 30% initial, 18% maintenance
    acc, t = state_at_close(path, FRIDAY)
    ck = predark(t)
    w, hmi, hmm = acc.weights_for(ck)
    acc.rebalance(ck, 0, w, hmi, hmm, "maintenance")
    n = acc.hn(0)
    acc.move_prices([acc.px[0] * 1.15])                       # the short loses 15% of its notional: E below 18%
    acc.margin_step(t, "close", 0, hmi, hmm)
    top = kinds(acc, "margin_topup")
    assert top and acc.E == pytest.approx(hmi[0] * acc.hn(0))
    acc.move_prices([acc.px[0] * 0.80])                       # now it gains: E far above 30% + the band
    acc.margin_step(t, "close", 0, hmi, hmm)
    ret = kinds(acc, "margin_return")
    assert ret and acc.E == pytest.approx(hmi[0] * acc.hn(0))
    acc.check("unit")
    d_before = acc.D
    cost = acc.trade_cost(0, acc.hn(0), "OPEN")
    e_before = acc.E
    acc.close_all(t, "close", check="unit")                   # released: everything comes back, at most the debt
    assert acc.E == pytest.approx(0.0) and acc.M_out == pytest.approx(0.0)
    assert acc.D == pytest.approx(d_before - (e_before - cost))
    assert n > 0
    acc.check("unit")


# ------------------------------------------------------------------------------------------- the order of the defences

def test_in_open_the_keeper_hedges_first_and_a_liquidator_first_sells() -> None:
    path = toy(rets={TUESDAY: -0.10})
    keeper = run(path)
    assert [e for e in kinds(keeper, "hedge") if e["date"] == TUESDAY]
    assert not [e for e in kinds(keeper, "liquidation") if e["date"] == TUESDAY]
    liq = run(path, liquidator_first=True)
    tl = [e for e in kinds(liq, "liquidation") if e["date"] == TUESDAY]
    assert tl and tl[0]["reason"] == "maintenance"


def test_a_weekday_hedge_waits_for_a_reopening_to_shrink() -> None:
    path = toy(rets={TUESDAY: -0.10}, gaps={WEDNESDAY: 0.01})
    acc = run(path)
    assert [e for e in kinds(acc, "hedge") if e["date"] == TUESDAY]
    wed = [e for e in kinds(acc, "hedge_shrink", "hedge_release") if e["date"] == WEDNESDAY]
    assert not wed                                            # Wednesday's open is not a reopening
    every = run(path, shrink_policy="every")
    assert [e for e in kinds(every, "hedge_shrink", "hedge_release") if e["date"] == WEDNESDAY]


def test_rally_against_the_hedge_liquidates_the_short_and_creates_no_bad_debt() -> None:
    path = toy({CRASH_MONDAY: +0.50})
    acc = run(path)
    sl = kinds(acc, "short_liquidated")
    assert len(sl) == 1 and sl[0]["date"] == CRASH_MONDAY and sl[0]["absorbed_by_phoenix"] > 0
    assert bad_debt(acc) == 0


# ------------------------------------------------------------------------------------------- liquidation

def test_a_liquidation_repays_what_restores_the_initial_condition_and_not_a_dollar_more() -> None:
    path = toy(rets={TUESDAY: -0.12})
    acc, t = state_at_close(path, TUESDAY)
    ck = PG.Check(t, PG.CHECK_CLOSE, ((E.ROW_WEEKDAY,),), "OPEN", True, (False,), PG.CHECK_CLOSE)
    w, hmi, hmm = acc.weights_for(ck)
    assert acc.excess(w, E.MAINT) < 0
    before = copy.deepcopy(acc)
    acc.liquidate_prog(ck, w, hmi, hmm, "maintenance")
    ev = kinds(acc, "liquidation")[-1]
    assert not ev["full"]
    assert 0 <= ev["excess_after"] < 0.01
    vals, h = before.values(), before.hns()
    phi = float(ev["phi"])
    assert before.liq_excess(w, vals, h, phi) >= 0
    one_dollar = 1.0 / sum(vals)
    assert before.liq_excess(w, vals, h, phi - one_dollar) < 0      # a dollar less seized does not restore it
    acc.check("unit")


def test_a_hedged_liquidation_trims_the_short_to_the_collateral_left() -> None:
    """Tuesday's -10% session: hedged at the close (61%); Wednesday's -40% gap: even a full hedge is short, so the
    account is liquidated at the open and the short is cut to the collateral left in the same step."""
    path = toy(gaps={WEDNESDAY: -0.40}, rets={TUESDAY: -0.10})
    acc = run(path)
    wed = [e for e in acc.events if e["date"] == WEDNESDAY]
    assert [e for e in wed if e["kind"] == "hedge" and e["full"] == 1.0]
    liq = [e for e in wed if e["kind"] == "liquidation"]
    assert liq and [e for e in wed if e["kind"] == "hedge_trim"]
    if not liq[0]["full"]:
        assert 0 <= liq[0]["excess_after"] < 0.01
    for d in acc.daily:
        assert d["h_notional"] <= d["v"] + 1e-6                 # never short more than the collateral


@pytest.mark.parametrize("behaviour", ["max", "frac80"])
def test_every_liquidation_on_a_random_path_stops_at_the_initial_level(behaviour: str) -> None:
    rng = np.random.default_rng(4)
    dates = trading_days(START, date(2024, 9, 5))
    g = {d: float(x) for d, x in zip(dates, rng.standard_t(3, len(dates)) * 0.04, strict=True)}
    r = {d: float(x) for d, x in zip(dates, rng.standard_t(3, len(dates)) * 0.03, strict=True)}
    acc = run(toy(g, r, end=date(2024, 9, 5), cost=costs(basis=-0.01)), behaviour, liquidator_first=True)
    liqs = kinds(acc, "liquidation")
    assert liqs
    for e in liqs:
        if not e["full"]:
            assert -1e-6 <= e["excess_after"] < 0.01, e


# ------------------------------------------------------------------------------------------- accounting, determinism, look-ahead

def random_paths(seed: int, n_assets: int = 1) -> tuple[E.AssetPath, ...]:
    rng = np.random.default_rng(seed)
    dates = trading_days(START, date(2024, 7, 5))
    out = []
    for k in range(n_assets):
        g = {d: float(x) for d, x in zip(dates, rng.standard_t(3, len(dates)) * 0.04, strict=True)}
        r = {d: float(x) for d, x in zip(dates, rng.standard_t(3, len(dates)) * 0.03, strict=True)}
        out.append(toy(g, r, end=date(2024, 7, 5), hmm_scale=0.7, cost=costs(basis=-0.01), token=f"T{k}x",
                       seed=seed + k))
    return tuple(out)


@pytest.mark.parametrize("behaviour", ["max", "frac50"])
@pytest.mark.parametrize("pool", [None, 1.0])
def test_money_reconciles_on_a_shared_pool(behaviour: str, pool: float | None) -> None:
    """Three accounts (two single, one pair) in lock-step on one pool: Account.check ran after every step; the
    pool earns the interest and loses exactly the bad debt."""
    specs = [(random_paths(1), "a1"), (random_paths(2), "a2"), (random_paths(3, 2), "a3")]
    cfg = E.SimConfig(regime="P", behaviour=behaviour, p_miss=0.2, funding_short=0.2, pool_mult=pool,
                      pool_ceiling=0.9)
    accs = PG.run_prog(specs, cfg, seed=7, start=START)
    for acc in accs:
        interest = sum(e["amount"] for e in kinds(acc, "interest"))
        assert interest > 0
        assert acc.pool_cash + acc.D == pytest.approx(interest - bad_debt(acc), abs=1e-6)
        assert acc.wealth() - acc.wealth0 == pytest.approx(acc.exog, abs=1e-6)
        if behaviour == "max":
            assert kinds(acc, "hedge")
    if pool is not None:
        recs = accs[0].pool.records if accs[0].pool else []
        assert recs and all(r["cash"] >= -1e-6 for r in recs)       # margin never used cash that did not exist


def test_a_flow_that_loses_a_cent_is_caught(monkeypatch: pytest.MonkeyPatch) -> None:
    orig = PG.ProgAccount._return_margin

    def leaky(self: PG.ProgAccount, x: float) -> None:
        orig(self, x)
        self.E -= 0.01

    monkeypatch.setattr(PG.ProgAccount, "_return_margin", leaky)
    with pytest.raises(E.AccountingError):
        run(toy({CRASH_MONDAY: -0.30}))


def test_same_seed_same_numbers_and_another_seed_differs() -> None:
    paths = random_paths(5)
    cfg = E.SimConfig(regime="P", behaviour="max", p_miss=0.5)
    r1 = PG.run_prog([(paths, "x")], cfg, seed=11, start=START)[0]
    r2 = PG.run_prog([(paths, "x")], cfg, seed=11, start=START)[0]
    r3 = PG.run_prog([(paths, "x")], cfg, seed=12, start=START)[0]
    assert r1.events == r2.events and r1.daily == r2.daily
    assert [e["kind"] for e in r1.events] != [e["kind"] for e in r3.events]


@pytest.mark.parametrize("pool", [None, 1.2])
def test_changing_the_future_never_changes_past_decisions(pool: float | None) -> None:
    base = random_paths(9)[0]
    k = 50
    rng = np.random.default_rng(1)
    gap2, ret2, W2, H2 = base.gap.copy(), base.ret_oc.copy(), base.W.copy(), base.HM.copy()
    gap2[k + 1:] = rng.normal(-0.1, 0.1, len(gap2) - k - 1)
    ret2[k + 1:] = -0.05
    W2[k + 1:] *= 0.5
    H2[k + 1:] *= 2.0
    shifted = replace(base, gap=gap2, ret_oc=ret2, W=W2, HM=H2, HMM=H2 * 0.7)
    other = random_paths(4)[0]
    cfg = E.SimConfig(regime="P", behaviour="max", p_miss=0.3, pool_mult=pool, pool_ceiling=0.9)
    a1 = PG.run_prog([((base,), "x"), ((replace(other, dates=base.dates),), "y")], cfg, seed=3, start=START)
    a2 = PG.run_prog([((shifted,), "x"), ((replace(other, dates=base.dates),), "y")], cfg, seed=3, start=START)
    for x1, x2 in zip(a1, a2, strict=True):
        assert [e for e in x1.events if e["t"] <= k] == [e for e in x2.events if e["t"] <= k]
        assert [d for d in x1.daily if d["t"] <= k] == [d for d in x2.daily if d["t"] <= k]
    assert a1[0].events != a2[0].events


def test_lock_step_runner_gives_each_account_what_it_gets_alone() -> None:
    """For regimes without a shared pool, running accounts together changes nothing."""
    p1, p2 = random_paths(1)[0], random_paths(2)[0]
    cfg = E.SimConfig(regime="C", behaviour="max", p_miss=0.2)
    together = E.run_accounts([((p1,), "a"), ((p2,), "b")], cfg, seed=5, start=START)
    alone = [E.run_account((p1,), cfg, "a", 5, START), E.run_account((p2,), cfg, "b", 5, START)]
    assert [a.events for a in together] == [a.events for a in alone]
    assert [a.daily for a in together] == [a.daily for a in alone]


# ------------------------------------------------------------------------------------------- the weekend question

def test_static_pre_dark_trigger_and_fraction() -> None:
    path = toy()
    rows = PG.static_pre_dark("TOYx", path.dates, path.dark_row, path.W, path.WH, path.costs, 50_000.0)
    assert rows and all(r["kind"] == "weekend/holiday" for r in rows)
    assert all(r["triggered"] for r in rows)                 # weekend maintenance 0.60 < weekday initial 0.80
    assert rows[0]["hedge_frac"] == pytest.approx(0.30 / 0.45, abs=0.005)
    high = toy(weekend=(0.80, 0.86))                          # weekend maintenance above the weekday initial level
    rows2 = PG.static_pre_dark("TOYx", high.dates, high.dark_row, high.W, high.WH, high.costs, 50_000.0)
    assert not any(r["triggered"] for r in rows2) and all(r["hedge_frac"] == 0 for r in rows2)


# ------------------------------------------------------------------------------------------- rule of 3 Dec: no new credit
# from a keeper's hedge (borrow_measure="floor")

NEW = {"borrow_measure": "floor", "shrink_policy": "every"}


def free_costs() -> E.AssetCosts:
    return costs(bonus=0.02, basis=0.0, perp=0.0).__class__(**{**costs().__dict__, "fee": 0.0,
                                                               "perp_curves": {s: ((1_000.0, 0.0), (100_000.0, 0.0))
                                                                               for s in ("OPEN", "EXTENDED")}})


def unhedged_limit(acc: PG.ProgAccount, t: int) -> float:
    w = acc.weights_at(t, [E.ROW_WEEKDAY])
    return acc.credit_vals(w, E.INIT, acc.values(), [0.0] * len(acc.paths))


def debts_after_borrowing(path: E.AssetPath, **kw: object) -> list[dict[str, float]]:
    """At every borrower action: date, debt before and after, the unhedged initial credit, the hedge equity E,
    the short, by replaying the run (no interest, so the debt moves only by borrowing)."""
    cfg = E.SimConfig(regime="P", behaviour="max", rate=0.0, **kw)  # type: ignore[arg-type]
    acc = PG.prog_factory(None)((path,), cfg, "replay", 7)
    out: list[dict[str, float]] = []
    orig = PG.ProgAccount.borrower_acts

    def spy(self: PG.ProgAccount, t: int) -> None:
        d0 = self.D
        orig(self, t)
        out.append({"date": self.paths[0].dates[t], "d_before": d0, "d_after": self.D,
                    "unhedged": unhedged_limit(self, t), "E": self.E, "hedge": self.hn(0)})

    PG.ProgAccount.borrower_acts = spy  # type: ignore[method-assign]
    try:
        E.run_accounts([((path,), "replay")], cfg, 7, START, factory=lambda *a: acc)
    finally:
        PG.ProgAccount.borrower_acts = orig  # type: ignore[method-assign]
    return out


def test_no_new_credit_from_a_keeper_hedge_and_it_is_released_at_the_next_check() -> None:
    """Tuesday's -10% session: the keeper hedges at the close (both rules). Under the rule of 3 Dec every draw
    leaves the debt within the unhedged initial credit (+ E, which holds only the margin here); positive control,
    the superseded run: after a +1% open the borrower draws beyond it, against the keeper's hedge. With a +15%
    open the unhedged credit covers the debt again and the hedge goes to zero at that check."""
    path = toy(rets={TUESDAY: -0.10}, gaps={WEDNESDAY: 0.01}, cost=free_costs(), hmm_scale=0.6)
    for r in debts_after_borrowing(path, **NEW):
        if r["d_after"] > r["d_before"] + 1e-9:
            assert r["d_after"] <= r["unhedged"] + r["E"] + 1e-6, r
    old = debts_after_borrowing(path)
    wo = next(r for r in old if r["date"] == WEDNESDAY)
    assert wo["hedge"] > 0 and wo["d_after"] > wo["d_before"] + 100.0
    assert wo["d_after"] > wo["unhedged"] + wo["E"] + 100.0       # borrowed against the keeper's hedge
    # a rally in +2% steps (each open and close, Wednesday to Friday), which the 5% weekday margin survives with
    # top-ups: the keeper shrinks the hedge at every check as the unhedged credit recovers, never regrows it, and the
    # borrower cannot draw while the debt needs the hedge (the short's own losses on the rally must be recovered
    # before it is released: at Friday's close it is still 14k of 51k)
    thu, fri = date(2024, 2, 8), date(2024, 2, 9)
    steps = {WEDNESDAY: 0.02, thu: 0.02, fri: 0.02}
    rally = toy(rets={TUESDAY: -0.10, **steps}, gaps=steps, cost=free_costs())
    acc = run(rally, rate=0.0, **NEW)
    assert not kinds(acc, "short_liquidated")
    tr = [e for e in acc.events if e["kind"] in ("hedge", "hedge_shrink", "hedge_release")
          and TUESDAY <= e["date"] <= fri and e.get("check") != "predark"]
    assert tr[0]["kind"] == "hedge" and len(tr) >= 6 and all(e["kind"] == "hedge_shrink" for e in tr[1:])
    for r in debts_after_borrowing(rally, **NEW):
        if WEDNESDAY <= r["date"] <= fri:
            assert r["d_after"] == r["d_before"] and r["hedge"] > 0


def test_after_the_weights_rise_the_weekend_hedge_goes_to_zero_and_debt_stays_at_the_unhedged_limit() -> None:
    path = toy(cost=free_costs())                                # flat prices, no trading cost, no interest
    rows = debts_after_borrowing(path, **NEW)
    acc = run(path, rate=0.0, **NEW)
    fridays = [e["date"] for e in kinds(acc, "hedge") if e["check"] == "predark"]
    assert fridays
    for fri in fridays:
        mon = path.dates[path.dates.index(fri) + 1]
        assert [e for e in kinds(acc, "hedge_release") if e["date"] == mon and e["check"] == "open"]
        assert next(r for r in rows if r["date"] == mon)["hedge"] == 0.0
    assert all(r["d_after"] <= r["unhedged"] + 1e-6 for r in rows)


def test_a_carry_floor_gives_borrowing_power_up_to_the_floor_and_not_beyond() -> None:
    path = toy(cost=free_costs())
    rows = debts_after_borrowing(path, carry_floor=0.5, **NEW)
    # a cohort's first draw comes before any hedge exists; from its second day the floor's hedge earns the
    # hedged weight: 0.95 x 25k + 0.80 x 25k = 43,750 against 40,000 unhedged
    hedged = [r for r in rows if r["hedge"] > 0]
    assert len(hedged) >= len(rows) - 2
    assert all(r["hedge"] >= 0.5 * 50_000 - 1.0 for r in hedged)
    assert all(r["d_after"] - r["E"] == pytest.approx(0.95 * 25_000 + 0.80 * 25_000, abs=1e-6) for r in hedged)
    # and not beyond the floor: a hedge of 80% still counts only 50% for borrowing
    acc, t = state_at_close(path, MONDAY, carry_floor=0.5, **NEW)
    v = acc.values()[0]
    acc._set_hedge(0, 0.8 * v)
    w = acc.weights_at(t, [E.ROW_WEEKDAY])
    expect = acc.credit_vals(w, E.INIT, [v], [0.5 * v]) + acc.E
    full = acc.credit_vals(w, E.INIT, [v], [0.8 * v]) + acc.E
    acc.borrower_acts(t)
    assert acc.D == pytest.approx(expect, abs=1e-6) and acc.D < full - 1_000.0
    acc.check("unit")
    # the keeper keeps the floor: no shrink below it, a grow to it without any breach
    ck = PG.Check(t, PG.CHECK_OPEN, ((E.ROW_WEEKDAY,),), "OPEN", True, (True,), PG.CHECK_OPEN)
    wk, _, _ = acc.weights_for(ck)
    n, _ = acc.hedge_target(wk, 0, "OPEN", unhealthy=False)
    assert n >= acc.floor_n(0) == pytest.approx(0.5 * v, abs=1.0)    # never below the floor
    acc._set_hedge(0, 0.0)
    n2, flags2 = acc.hedge_target(wk, 0, "OPEN", unhealthy=False)  # healthy, no hedge: grows to the floor
    assert n2 == acc.floor_n(0) and flags2 & PG.FLAG_FLOOR


@pytest.mark.parametrize("floor", [0.0, 0.5])
@pytest.mark.parametrize("behaviour", ["max", "frac80"])
def test_rule_of_3_dec_reconciles_on_a_shared_pool_and_is_deterministic(floor: float, behaviour: str) -> None:
    specs = [(random_paths(1), "a1"), (random_paths(2), "a2"), (random_paths(3, 2), "a3")]
    cfg = E.SimConfig(regime="P", behaviour=behaviour, p_miss=0.2, funding_short=0.2, pool_mult=1.2,
                      pool_ceiling=0.9, carry_floor=floor, **NEW)
    accs = PG.run_prog(specs, cfg, seed=7, start=START)       # Account.check ran after every step
    again = PG.run_prog(specs, cfg, seed=7, start=START)
    assert [a.events for a in accs] == [a.events for a in again]
    for acc in accs:
        interest = sum(e["amount"] for e in kinds(acc, "interest"))
        assert acc.pool_cash + acc.D == pytest.approx(interest - bad_debt(acc), abs=1e-6)
        assert acc.wealth() - acc.wealth0 == pytest.approx(acc.exog, abs=1e-6)
        if floor == 0:
            assert all(d["relief"] == 0.0 for d in acc.daily)  # no borrowing power from any hedge
        else:
            assert any(d["relief"] > 0 for d in acc.daily)


def test_rule_of_3_dec_never_looks_ahead() -> None:
    base = random_paths(9)[0]
    k = 50
    rng = np.random.default_rng(1)
    gap2 = base.gap.copy()
    gap2[k + 1:] = rng.normal(-0.1, 0.1, len(gap2) - k - 1)
    shifted = replace(base, gap=gap2)
    cfg = E.SimConfig(regime="P", behaviour="max", p_miss=0.3, pool_mult=1.2, pool_ceiling=0.9, **NEW)
    a1 = PG.run_prog([((base,), "x")], cfg, seed=3, start=START)[0]
    a2 = PG.run_prog([((shifted,), "x")], cfg, seed=3, start=START)[0]
    assert [e for e in a1.events if e["t"] <= k] == [e for e in a2.events if e["t"] <= k]
    assert a1.events != a2.events
