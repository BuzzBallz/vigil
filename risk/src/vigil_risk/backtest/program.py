"""Regime P ("C_prog"): the hedge, the margin and the liquidation as the on-chain program applies them, on the
daily grid. Sources: docs/hedge.md (with its addenda), docs/recovery.md (with its addendum), docs/health.md,
docs/contracts/program-interface.md ("Hedging", "Recovery": the order of the defences), and the design's three
defences (hedge, sweep, liquidation).

What is mirrored (program -> here):
  trigger   `rebalance_hedge` may grow a position's short only when the account is unhealthy at maintenance under
            the applicable rows (C_maint + E < D); in the 15-minute PRE window the next session's rows apply.
            Daily grid: the in-session checks are the open (after the gap) and the close (15:45-16:00, OPEN); the
            PRE window before a weekend or a holiday (19:45-20:00, EXTENDED) is evaluated at the close price, the
            last price at which the perp is externally priced before the closure on this grid; an earnings window
            is taken to open inside OPEN [A], so that check is the close check with the EVENT row added.
  target    hedge::hedge_target: f(L) = credit_init(V, L) + base - cost(|L - L0|), base = the other positions'
            initial credit + E - D. f(L0) < 0: the smallest L > L0 with f(L) >= 0, else the whole position
            (FULL_NOT_ENOUGH). f(L0) >= 0: the smallest L in [0, L0] with f(L) >= cost(L0) (the no-flapping
            buffer), else L0. Within one lot nothing moves; a target of 0 always closes. Lot = 1 USD of notional
            at the check's price [approximation: Phoenix lots are base units]. cost = the backtest's modelled perp
            leg at that size and session (the program uses a worst-case allowance: slippage cap + fee + 10 bps).
  margin    the grow draws HM_init(rows) x N less the position's own equity E_own from the pool (pool cash only;
            not bound by the borrowing ceiling); if the pool cannot lend it all the target falls to what the cash
            supports (MARGIN_LIMITED), none above L0: refused (6081). Every call then applies the margin rule:
            below HM_maint x N topped up to HM_init x N; above HM_init x N + max((HM_init - HM_maint) x N, 1 USD)
            the excess returned (at most Phoenix's withdrawable and the debt); a hedge that ends at zero with no
            other short returns everything (release_all, no minimum, at most the debt). E_own = E less the other
            positions' initial margin. Margin of a set of rows: the largest.
  keeper    calls `rebalance_hedge` on every position when the account is unhealthy at maintenance (protective:
            subject to the keeper miss), when a short's margin is below its maintenance level, and at every
            reopening, i.e. an open after a closed or an earnings interval, where weights rise (shrink and
            margin return). `shrink_policy="every"`: at every check.
  liquidate only in OPEN (open and close checks; an early close's PRE window is in OPEN), on any account unhealthy
            at maintenance under the check's rows, no sweep needed; repays the smallest amount that restores the
            initial condition after the trim of the short to the collateral left (the cap), all of it when that
            is impossible; seizure = repay x (1 + liq_bonus_bps) at the valuation price; the trim and the margin
            return run in the same step. Keeper policy: hedge first, then liquidate what is still unhealthy
            (`liquidator_first=True`: the other order). Full seizure: the hedge is closed, its equity repays the
            debt (at most the debt), the rest of the debt is written off (sweep and write-off).
  borrow    rule of 3 Dec (borrow_measure="floor"): an owner action that adds risk is judged on the borrowing
            measure, the initial credit in which a short earns the hedged weight only up to the floor the owner set
            (carry_floor; zero by default): a keeper's hedge gives no new borrowing power. The maintenance and the
            restoring measure (initial, full relief: the hedge target and the liquidation cap) are unchanged.
            borrow_measure="full" is the superseded run (C_prog_relief), where C_init with full relief also bounded
            borrowing. Borrowing is refused above the pool's ceiling (utilisation after the loan, 50%).
  floor     the owner's carry floor: the target is the larger of what health needs and the floor, growing to the
            floor needs no breach (hedge.md, the carry floor); raising a floor's pool check is not modelled.
Not modelled: the trading account's cash and its sweep, the carry floor, open-interest caps, Phoenix refusing an
order (or a partial fill), the stale price and saturated band cases, the 0.50 USD withdrawal fee.
"""
from __future__ import annotations

import logging
import math
from dataclasses import dataclass, field
from datetime import date
from functools import cache
from typing import Any

import numpy as np

from .. import sessions as S
from .engine import (
    BEHAVIOURS,
    BISECT_ITERS,
    INIT,
    MAINT,
    ROW_EVENT,
    ROW_EVENT_WEEKEND,
    ROW_NAMES,
    ROW_WEEKDAY,
    ROW_WEEKEND,
    Account,
    AccountingError,
    AssetPath,
    BacktestError,
    SimConfig,
    Weights,
    account_rng,
    bracket_credit,
    run_accounts,
)

log = logging.getLogger("vigil_risk.backtest.program")

LOT_USD = 1.0               # one lot = 1 USD of notional at the check's price [approximation]
MIN_MARGIN_RETURN = 1.0     # USD: a margin return below it is not made (hedge.md decision 5), except release_all
EPS = 1e-9
SESSION_HOURS = 6.5         # funding over the session while a short is held [A]
CHECK_OPEN, CHECK_CLOSE, CHECK_PREDARK = 0, 1, 2
CHECK_NAMES = ("open", "close", "predark")
FLAG_FULL, FLAG_MARGIN_LIMITED, FLAG_FLOOR = 1, 2, 8
EVENT_ROWS = (ROW_EVENT, ROW_EVENT_WEEKEND)
CLOSED_ROWS = (ROW_WEEKEND, ROW_EVENT_WEEKEND)


@cache
def _early_closes(year: int) -> frozenset[date]:
    return frozenset(S.early_closes(year))


# ===================================================================================================== pool

@dataclass
class SharedPool:
    """The lender pool shared by the accounts of one book. Lenders' deposits are reset to `deposits` at every
    monthly cohort (interest paid out, losses made good) [A], so the pool keeps a fixed size against the book."""
    deposits: float
    ceiling: float = 0.5
    name: str = ""
    accounts: list[Account] = field(default_factory=list)
    base: float = 0.0
    records: list[dict[str, Any]] = field(default_factory=list)

    def cash(self) -> float:
        return self.deposits + sum(a.pool_cash for a in self.accounts) - self.base

    def debt(self) -> float:
        return sum(a.D for a in self.accounts)

    def margin_room(self) -> float:
        """Hedge margin may use any cash that exists (not bound by the ceiling)."""
        return max(self.cash(), 0.0)

    def borrow_room(self) -> float:
        """Ordinary borrowing: the utilisation after the loan may not exceed the ceiling, and the cash must exist."""
        c, d = self.cash(), self.debt()
        return max(min(self.ceiling * (c + d) - d, c), 0.0)

    def rebase(self) -> None:
        self.base = sum(a.pool_cash for a in self.accounts)

    def record(self, t: int) -> None:
        c, d = self.cash(), self.debt()
        m = sum(a.M_out for a in self.accounts)
        self.records.append({"pool": self.name, "t": t, "date": self.accounts[0].paths[0].dates[t], "cash": c,
                             "debt": d, "margin": m, "trading": d - m,
                             "utilisation": d / (c + d) if c + d > 0 else 0.0})


# ===================================================================================================== checks

@dataclass(frozen=True)
class Check:
    t: int
    kind: int                     # CHECK_OPEN | CHECK_CLOSE | CHECK_PREDARK
    rows: tuple[tuple[int, ...], ...]   # per asset: the rows in force
    session: str                  # perp cost session of a trade at this check
    in_open: bool                 # liquidation possible (exit clock OPEN)
    reopen: tuple[bool, ...]      # per asset: weights rise at this check (the keeper calls to shrink)
    protective_col: int           # column of the keeper-miss uniforms


# ===================================================================================================== account

@dataclass
class ProgAccount(Account):
    pool: SharedPool | None = None
    miss_u: np.ndarray | None = None          # (n, 3): open, close, pre-dark checks; drawn whether used or not

    # ------------------------------------------------------------------------------------------- helpers
    def hn(self, a: int) -> float:
        return self.hedge_n[a] * self.px[a]

    def hns(self) -> list[float]:
        return [self.hn(a) for a in range(len(self.paths))]

    def weights_for(self, ck: Check) -> tuple[Weights, list[float], list[float]]:
        tiers, hedged, hmi, hmm = [], [], [], []
        for a, p in enumerate(self.paths):
            rows = list(ck.rows[a])
            tiers.append(np.min(p.W[ck.t, rows], axis=0))
            hedged.append(np.min(p.WH[ck.t, rows], axis=0))
            hmi.append(float(np.max(p.HM[ck.t, rows])))
            assert p.HMM is not None
            hmm.append(float(np.max(p.HMM[ck.t, rows])))
        return Weights(tiers, hedged), hmi, hmm

    @staticmethod
    def credit_vals(w: Weights, level: int, vals: list[float], h: list[float]) -> float:
        c = 0.0
        for a, v in enumerate(vals):
            hh = min(max(h[a], 0.0), max(v, 0.0))
            c += w.hedged[a][level] * hh + bracket_credit(tuple(w.tiers[a][:, level]), max(v - hh, 0.0))  # type: ignore[arg-type]
        return c

    def floor_n(self, a: int) -> float:
        """The owner's floor as a notional in whole lots (set_hedge_floor: ceil(V floor / lot)), at most V."""
        if self.cfg.carry_floor <= 0:
            return 0.0
        v = max(self.values()[a], 0.0)
        vmax = math.floor(v / LOT_USD) * LOT_USD
        return float(min(math.ceil(self.cfg.carry_floor * v / LOT_USD - 1e-9) * LOT_USD, vmax))

    def borrow_h(self) -> list[float]:
        """Hedged notional that earns the hedged weight in the borrowing measure: all of it in the superseded run
        ("full"); since 3 Dec at most the owner's floor ("floor"), zero when the owner set none."""
        h = self.hns()
        if self.cfg.borrow_measure == "full":
            return h
        return [min(hh, self.cfg.carry_floor * max(v, 0.0)) for hh, v in zip(h, self.values(), strict=True)]

    def borrow_excess(self, w: Weights) -> float:
        """The borrowing measure: C_borrow + E - D, on which every owner action that adds risk is judged."""
        return self.credit_vals(w, INIT, self.values(), self.borrow_h()) + self.E - self.D

    def excess(self, w: Weights, level: int, h: list[float] | None = None) -> float:
        return self.credit_vals(w, level, self.values(), self.hns() if h is None else h) + self.E - self.D

    def trade_cost(self, a: int, usd: float, session: str) -> float:
        usd = abs(usd)
        return usd * self.paths[a].costs.perp_leg_cost(session, usd) if usd > 0 else 0.0

    def margin_room(self) -> float:
        return math.inf if self.pool is None else self.pool.margin_room()

    def other_margin(self, a: int, hmi: list[float]) -> float:
        return sum(hmi[b] * self.hn(b) for b in range(len(self.paths)) if b != a)

    def phoenix_im(self) -> float:
        """Phoenix's initial margin on the shorts (1 / max leverage = 2 x the maintenance fraction)."""
        return sum(2.0 * p.costs.mm_short * self.hn(a) for a, p in enumerate(self.paths))

    def misses(self, t: int, col: int) -> bool:
        d = self.paths[0].dates[t]
        if any(lo <= d <= hi for lo, hi in self.cfg.keeper_down):
            return True
        assert self.miss_u is not None
        return bool(self.miss_u[t, col] < self.cfg.p_miss)

    def _lend_margin(self, x: float) -> None:
        self.pool_lend(x)
        self.E += x
        self.M_out += x

    def _return_margin(self, x: float) -> None:
        self.E -= x
        self.pool_receive(x)
        self.M_out = max(self.M_out - x, 0.0)

    def _set_hedge(self, a: int, notional: float) -> None:
        self.hedge_n[a] = notional / self.px[a] if notional > 0 else 0.0
        self.hedge_px[a] = self.px[a]

    # ------------------------------------------------------------------------------------------- the target
    def f_target(self, w: Weights, a: int, n: float, n0: float, session: str) -> float:
        h = self.hns()
        h[a] = n
        return self.credit_vals(w, INIT, self.values(), h) + self.E - self.trade_cost(a, n - n0, session) - self.D

    def hedge_target(self, w: Weights, a: int, session: str, unhealthy: bool,
                     buffer: bool = True) -> tuple[float, int]:
        """(target notional in USD, flags) for position a: the larger of what health needs and the owner's floor
        (hedge::hedge_target, then the floor; growing to the floor needs no breach)."""
        n, flags = self._health_target(w, a, session, unhealthy, buffer)
        fl = self.floor_n(a)
        if fl > n:
            return fl, flags | FLAG_FLOOR
        return n, flags

    def _health_target(self, w: Weights, a: int, session: str, unhealthy: bool,
                       buffer: bool = True) -> tuple[float, int]:
        n0 = self.hn(a)
        v = self.values()[a]
        vmax = float(math.floor(max(v, 0.0) / LOT_USD) * LOT_USD)
        f0 = self.excess(w, INIT)
        if f0 < 0:
            if not unhealthy:                       # below initial but healthy: no permission to grow
                return n0, 0
            lo = math.floor(n0 / LOT_USD) + 1
            hi = int(vmax / LOT_USD)
            if hi < lo:
                return n0, FLAG_FULL
            if self.f_target(w, a, hi * LOT_USD, n0, session) < 0:
                return hi * LOT_USD, FLAG_FULL
            while lo < hi:                          # smallest lot count with f >= 0 (f increasing on [n0, V])
                mid = (lo + hi) // 2
                if self.f_target(w, a, mid * LOT_USD, n0, session) >= 0:
                    hi = mid
                else:
                    lo = mid + 1
            return lo * LOT_USD, 0
        if n0 <= 0:
            return 0.0, 0
        buf = self.trade_cost(a, n0, session) if buffer else 0.0
        if self.f_target(w, a, 0.0, n0, session) >= buf:
            return 0.0, 0
        hi = min(math.floor(n0 / LOT_USD), int(vmax / LOT_USD))
        if hi < 0 or self.f_target(w, a, hi * LOT_USD, n0, session) < buf:
            return n0, 0
        lo = 0
        while lo < hi:                              # smallest lot count with f >= buffer (f increasing on [0, n0])
            mid = (lo + hi) // 2
            if self.f_target(w, a, mid * LOT_USD, n0, session) >= buf:
                hi = mid
            else:
                lo = mid + 1
        return lo * LOT_USD, 0

    # ------------------------------------------------------------------------------------------- rebalance
    def rebalance(self, ck: Check, a: int, w: Weights, hmi: list[float], hmm: list[float], reason: str) -> None:
        """One `rebalance_hedge` call on position a: size (grow or shrink), then the margin rule."""
        unhealthy = self.excess(w, MAINT) < -EPS
        n0 = self.hn(a)
        target, flags = self.hedge_target(w, a, ck.session, unhealthy)
        grow = target > n0 + LOT_USD - EPS
        shrink = (target < n0 - LOT_USD + EPS) or (target == 0.0 and n0 > 0)
        phase = "open" if ck.kind == CHECK_OPEN else "close"
        if grow:
            e_own = self.E - self.other_margin(a, hmi)
            need = max(hmi[a] * target - e_own, 0.0)
            room = self.margin_room()
            if need > room + EPS:
                n_lim = math.floor((room + e_own) / hmi[a] / LOT_USD) * LOT_USD if hmi[a] > 0 else target
                if n_lim <= n0 + LOT_USD - EPS:
                    self.event(ck.t, phase, "hedge_refused", reason="margin_unfundable", check=CHECK_NAMES[ck.kind],
                               notional=target, margin=need, health=self.excess(w, MAINT))
                    return
                target = float(n_lim)
                flags |= FLAG_MARGIN_LIMITED
                need = max(hmi[a] * target - e_own, 0.0)
            if need > 0:
                self._lend_margin(min(need, room))
            cost = self.trade_cost(a, target - n0, ck.session)
            self.E -= cost
            self.W_x += cost
            self._set_hedge(a, target)
            v = self.values()[a]
            self.event(ck.t, phase, "hedge", frac=target / v if v > 0 else 0.0, notional=target,
                       traded=target - n0, margin=self.M_out, open_cost=cost, d_trade=self.D - self.M_out,
                       v=sum(self.values()), row=ROW_NAMES[max(ck.rows[a])], session=ck.session,
                       check=CHECK_NAMES[ck.kind], flags=flags, reason=reason,
                       full=float(bool(flags & FLAG_FULL)), margin_limited=float(bool(flags & FLAG_MARGIN_LIMITED)),
                       excess_after=self.excess(w, INIT))
            return                                  # a grow brings the margin to the initial level itself
        if shrink:
            cost = self.trade_cost(a, n0 - target, ck.session)
            self.E -= cost
            self.W_x += cost
            self._set_hedge(a, target)
            self.event(ck.t, phase, "hedge_release" if target == 0 else "hedge_shrink", close_cost=cost,
                       notional=target, traded=target - n0, check=CHECK_NAMES[ck.kind], session=ck.session,
                       excess_after=self.excess(w, INIT))
        self.margin_step(ck.t, phase, a, hmi, hmm)

    def margin_step(self, t: int, phase: str, a: int, hmi: list[float], hmm: list[float]) -> None:
        others = any(self.hn(b) > 0 for b in range(len(self.paths)) if b != a)
        n = self.hn(a)
        if n <= 0 and not others:                   # hedge::release_all: everything, no minimum, at most the debt
            self.release_all(t, phase)
            return
        e_own = self.E - self.other_margin(a, hmi)
        need_m, need_i = hmm[a] * n, hmi[a] * n
        if n > 0 and e_own < need_m - EPS:
            x = need_i - e_own
            room = self.margin_room()
            lim = x > room + EPS
            x = min(x, room)
            if x > 0:
                self._lend_margin(x)
                self.event(t, phase, "margin_topup", amount=x, margin_limited=float(lim), notional=n)
            elif lim:
                self.event(t, phase, "hedge_refused", reason="topup_unfundable", notional=n)
        elif e_own > need_i + max(need_i - need_m, MIN_MARGIN_RETURN):
            x = min(e_own - need_i, self.E - self.phoenix_im(), self.D)
            if x >= MIN_MARGIN_RETURN:
                self._return_margin(x)
                self.event(t, phase, "margin_return", amount=x, notional=n)

    def release_all(self, t: int, phase: str) -> None:
        if self.E < -EPS:
            raise AccountingError(f"{self.account_id}: negative hedge equity with no position")
        x = min(max(self.E, 0.0), self.D)
        if x > 0:
            self._return_margin(x)
            self.event(t, phase, "margin_return", amount=x, notional=0.0, full=1.0)
        if self.D <= EPS:
            self.M_out = 0.0

    def close_all(self, t: int, phase: str, session: str = "OPEN", check: str = "settle") -> None:
        """Every short bought back (an orphaned short, the end of a cohort), then release_all."""
        cost = 0.0
        for a in range(len(self.paths)):
            n = self.hn(a)
            if n > 0:
                cost += self.trade_cost(a, n, session)
                self._set_hedge(a, 0.0)
        if cost:
            self.E -= cost
            self.W_x += cost
            self.event(t, phase, "hedge_release", close_cost=cost, notional=0.0, check=check)
        self.release_all(t, phase)

    # ------------------------------------------------------------------------------------------- Phoenix
    def phoenix_check(self, t: int, phase: str = "open") -> None:
        """Phoenix liquidates the short when the hedge account's equity is below its maintenance margin (0 bps
        fee); a negative equity is absorbed by Phoenix [A]; the keeper's next call returns what is left."""
        if not self.hedged():
            return
        notional = sum(self.hns())
        mm = max(p.costs.mm_short for p in self.paths)
        if self.E < mm * notional:
            absorbed = max(-self.E, 0.0)
            if absorbed:
                self.W_x -= absorbed
                self.E = 0.0
            self.hedge_n = [0.0] * len(self.paths)
            self.event(t, phase, "short_liquidated", equity_left=self.E, notional=notional,
                       absorbed_by_phoenix=absorbed, margin=self.M_out)
            self.release_all(t, phase)

    # ------------------------------------------------------------------------------------------- liquidation
    def liq_excess(self, w: Weights, vals: list[float], h: list[float], phi: float, session: str = "OPEN") -> float:
        """Initial excess after seizing phi of every position (repaying phi v / (1 + T)) and trimming each short
        to the collateral left, the trim's cost included (the program's cap, recovery.md decision 4)."""
        repaid = sum(phi * v / (1 + p.costs.liq_bonus) for v, p in zip(vals, self.paths, strict=True))
        left = [(1 - phi) * v for v in vals]
        h2 = [min(hh, lv) for hh, lv in zip(h, left, strict=True)]
        trim = sum(self.trade_cost(a, h[a] - h2[a], session) for a in range(len(vals)))
        return self.credit_vals(w, INIT, left, h2) + self.E - trim - (self.D - repaid)

    def liquidate_prog(self, ck: Check, w: Weights, hmi: list[float], hmm: list[float], reason: str) -> None:
        vals, h = self.values(), self.hns()
        v_tot, d0 = sum(vals), self.D
        if self.liq_excess(w, vals, h, 1.0) < 0:
            phi = 1.0
        else:
            lo, hi = 0.0, 1.0
            for _ in range(BISECT_ITERS):
                mid = 0.5 * (lo + hi)
                if self.liq_excess(w, vals, h, mid) >= 0:
                    hi = mid
                else:
                    lo = mid
            phi = hi
        per_dollar = sum(v / (1 + p.costs.liq_bonus) for v, p in zip(vals, self.paths, strict=True))
        if per_dollar > 0 and phi * per_dollar > self.D:          # the cap is at most the debt
            phi = self.D / per_dollar
        phase = "open" if ck.kind == CHECK_OPEN else "close"
        u_col = 0 if phase == "open" else 1
        seized_tot = repaid_tot = shortfall = proceeds_tot = 0.0
        for a, p in enumerate(self.paths):
            s = phi * vals[a]
            if s <= 0:
                continue
            r = s / (1 + p.costs.liq_bonus)
            b = p.costs.basis(float(p.basis_u[ck.t, u_col]))
            c = p.costs.token_sale_cost(s)
            proceeds = s * (1 + b) * (1 - c)
            self.q[a] = self.q[a] * (1 - phi) if phi < 1.0 else 0.0
            self.pool_receive(r)
            self.W_l += -r + proceeds
            self.W_x += s - proceeds
            if proceeds < r:
                sf = r - proceeds
                self.pool_cash -= sf
                self.W_l += sf
                shortfall += sf
            seized_tot += s
            repaid_tot += r
            proceeds_tot += proceeds
        trim = 0.0                                                  # the rebalance in the same transaction
        for a in range(len(self.paths)):
            left = self.values()[a]
            if self.hn(a) > left + EPS:
                c = self.trade_cost(a, self.hn(a) - left, "OPEN")
                trim += c
                self.E -= c
                self.W_x += c
                self._set_hedge(a, left)
        if trim:
            self.event(ck.t, phase, "hedge_trim", close_cost=trim, check=CHECK_NAMES[ck.kind])
        full = phi >= 1.0 - 1e-12 or sum(self.q) <= 0
        writeoff = 0.0
        if full:
            self.q = [0.0] * len(self.paths)
            self.close_all(ck.t, phase, check="liquidation")
            if self.D > 0:
                writeoff = self.D                               # sweep, then write-off: the borrower walks away
                self.D = 0.0
                self.M_out = 0.0
        else:
            for a in range(len(self.paths)):
                self.margin_step(ck.t, phase, a, hmi, hmm)
        self.event(ck.t, phase, "liquidation", reason=reason, v_before=v_tot, d_before=d0, seized=seized_tot,
                   repaid=repaid_tot, proceeds=proceeds_tot, shortfall=shortfall, writeoff=writeoff,
                   bad_debt=shortfall + writeoff, full=full, check=CHECK_NAMES[ck.kind], phi=phi,
                   excess_after=self.excess(w, INIT) if not full else None)

    # ------------------------------------------------------------------------------------------- one check
    def run_check(self, ck: Check) -> None:
        if sum(self.q) <= 0:
            if self.hedged() or self.E > 0:
                self.close_all(ck.t, "open" if ck.kind == CHECK_OPEN else "close", check="no_position")
            return
        w, hmi, hmm = self.weights_for(ck)
        if self.cfg.liquidator_first and ck.in_open and self.excess(w, MAINT) < -EPS:
            self.liquidate_prog(ck, w, hmi, hmm, "maintenance")
            if sum(self.q) <= 0:
                return
        unhealthy = self.excess(w, MAINT) < -EPS
        topup = any(self.hn(a) > 0 and self.E - self.other_margin(a, hmi) < hmm[a] * self.hn(a) - EPS
                    for a in range(len(self.paths)))
        below_floor = any(self.hn(a) < self.floor_n(a) - LOT_USD + EPS for a in range(len(self.paths)))
        missed = False
        if unhealthy or topup or below_floor or any(ck.reopen) or self.cfg.shrink_policy == "every":
            if unhealthy and self.misses(ck.t, ck.protective_col):
                missed = True
                self.event(ck.t, "open" if ck.kind == CHECK_OPEN else "close", "keeper_miss",
                           health=self.excess(w, MAINT), d=self.D, v=sum(self.values()),
                           check=CHECK_NAMES[ck.kind])
            else:
                reason = ("maintenance" if unhealthy else "topup" if topup else "floor" if below_floor
                          else "reopen")
                for a in range(len(self.paths)):
                    self.rebalance(ck, a, w, hmi, hmm, reason)
        if not ck.in_open or self.excess(w, MAINT) >= -EPS:
            return
        falls = any(r != ROW_WEEKDAY for rows in ck.rows for r in rows)
        if missed and falls:                       # the keeper is also the liquidator of last resort [D, as C]
            return
        cur = Weights([p.W[ck.t, ROW_WEEKDAY] for p in self.paths], [p.WH[ck.t, ROW_WEEKDAY] for p in self.paths])
        reason = "maintenance" if self.excess(cur, MAINT) < -EPS else "pre_dark_unhedgeable"
        self.liquidate_prog(ck, w, hmi, hmm, reason)

    # ------------------------------------------------------------------------------------------- the day
    def accrue_funding(self, t: int, hours: float, phase: str = "open") -> None:
        if self.hedged() and self.cfg.funding_short and hours > 0:
            fnd = sum(self.hns()) * self.cfg.funding_short * hours / 8760.0
            self.E -= fnd
            self.W_x += fnd
            self.event(t, phase, "funding", amount=fnd)

    def accrue(self, t: int) -> None:
        days = float(self.paths[0].days[t])
        if self.D > 0 and days > 0:
            i = self.D * ((1 + self.cfg.rate / 365.0) ** days - 1)
            i_margin = i * (min(self.M_out, self.D) / self.D)
            self.D += i
            self.event(t, "open", "interest", amount=i, on_margin=i_margin)
        self.accrue_funding(t, float(self.paths[0].dark_hours[t]))

    def step_open(self, t: int) -> None:
        self.move_prices([p.tr_open[t] for p in self.paths])
        self.accrue(t)
        self.phoenix_check(t)
        k = len(self.paths)
        ck = Check(t, CHECK_OPEN, tuple((ROW_WEEKDAY,) for _ in range(k)), "OPEN", True,
                   tuple(bool(p.dark_row[t] != ROW_WEEKDAY) for p in self.paths), CHECK_OPEN)
        self.run_check(ck)
        self.check(f"open {t}")

    def step_close(self, t: int, last: bool) -> None:
        self.move_prices([p.tr_close[t] for p in self.paths])
        self.accrue_funding(t, SESSION_HOURS, "close")
        self.phoenix_check(t, "close")
        if sum(self.q) <= 0:
            if self.hedged() or self.E > 0:
                self.close_all(t, "close", check="no_position")
            self.check(f"close {t}")
            self.record(t)
            return
        k = len(self.paths)
        nxt = [int(p.dark_row[t + 1]) if not last else ROW_WEEKDAY for p in self.paths]
        no_reopen = tuple(False for _ in range(k))
        # 15:45-16:00, OPEN: the weekday rows, plus an earnings window opening before the close [A]
        rows1 = tuple((ROW_WEEKDAY, r) if r in EVENT_ROWS else (ROW_WEEKDAY,) for r in nxt)
        self.run_check(Check(t, CHECK_CLOSE, rows1, "OPEN", True, no_reopen, CHECK_CLOSE))
        # PRE before a weekend or a holiday: 19:45-20:00 in EXTENDED (no liquidation), or 12:45-13:00 in OPEN
        # on an early-close day; evaluated at the close price
        if any(r in CLOSED_ROWS for r in nxt):
            early = self.paths[0].dates[t] in _early_closes(self.paths[0].dates[t].year)
            rows2 = tuple((ROW_WEEKDAY, r) if r != ROW_WEEKDAY else (ROW_WEEKDAY,) for r in nxt)
            self.run_check(Check(t, CHECK_PREDARK, rows2, "OPEN" if early else "EXTENDED", early, no_reopen,
                                 CHECK_PREDARK))
        self.check(f"close {t}")
        self.record(t)

    def borrower_acts(self, t: int) -> None:
        f = BEHAVIOURS[self.cfg.behaviour]
        w = self.weights_at(t, [ROW_WEEKDAY])
        limit = self.credit_vals(w, INIT, self.values(), self.borrow_h()) + self.E   # the borrowing measure
        target = limit if f is None else f * limit
        if target > self.D:
            x = target - self.D
            if self.pool is not None:
                room = self.pool.borrow_room()
                if x > room + EPS:
                    self.event(t, "open", "borrow_capped", amount=x - room, d=self.D, v=sum(self.values()))
                    x = room
            if x > 0:
                self.pool_lend(x)
                self.X += x
        elif f is not None and self.D > target:
            y = self.D - target
            self.X -= y
            self.pool_receive(y)

    def settle(self, t: int) -> None:
        """End of the cohort: the short closed (orphaned once the collateral leaves), its equity repays the debt,
        the borrower repays the rest and takes the collateral and what stays in the hedge account."""
        if self.hedged() or self.E > 0:
            self.close_all(t, "open")
        self.X -= self.D
        self.pool_receive(self.D)
        self.M_out = 0.0
        self.X += sum(self.values()) + self.E
        self.E = 0.0
        self.q = [0.0] * len(self.paths)
        self.check(f"settle {t}")

    def record(self, t: int) -> None:
        w = self.weights_at(t, [ROW_WEEKDAY])
        h = self.hns()
        vals = self.values()
        hb = self.borrow_h()                       # relief in the borrowing measure: what the owner may draw on
        relief = (self.credit_vals(w, INIT, vals, hb) - self.credit_vals(w, INIT, vals, [0.0] * len(h))
                  if any(hb) else 0.0)
        self.daily.append({"account": self.account_id, "t": t, "date": self.paths[0].dates[t],
                           "d_trade": self.D - self.M_out, "m_out": self.M_out, "v": sum(vals),
                           "hedged": self.hedged(), "h_notional": sum(h), "relief": relief})


# ===================================================================================================== runners

def prog_factory(pool: SharedPool | None):
    def make(paths: tuple[AssetPath, ...], cfg: SimConfig, account_id: str, seed: int) -> ProgAccount:
        rng = account_rng(seed, account_id)
        keeper_u = rng.random(len(paths[0].dates))           # the stream of regime C, kept for symmetry
        miss = np.random.default_rng([seed, int.from_bytes(account_id.encode()[:8].ljust(8, b"\0"), "little"),
                                      11]).random((len(paths[0].dates), 3))
        acc = ProgAccount(paths, cfg, account_id, keeper_u, pool=pool, miss_u=miss)
        if pool is not None:
            pool.accounts.append(acc)
        return acc
    return make


def run_prog(specs: list[tuple[tuple[AssetPath, ...], str]], cfg: SimConfig, seed: int, start: date,
             end: date | None = None, pool_name: str = "book") -> list[ProgAccount]:
    """Regime P on several accounts in lock-step, sharing one pool of cfg.pool_mult x v0 x len(specs) [A]."""
    if cfg.regime != "P":
        raise BacktestError("run_prog runs regime P only")
    pool = None if cfg.pool_mult is None else SharedPool(cfg.pool_mult * cfg.v0 * len(specs), cfg.pool_ceiling,
                                                         pool_name)
    on_close = pool.record if pool is not None else None
    on_cohort = (lambda s: pool.rebase()) if pool is not None else None
    accs = run_accounts(specs, cfg, seed, start, end, factory=prog_factory(pool), on_close=on_close,
                        on_cohort=on_cohort)
    return [a for a in accs if isinstance(a, ProgAccount)]


# ===================================================================================================== the weekend question

def static_pre_dark(token: str, dates: tuple[date, ...], dark_row: np.ndarray, W: np.ndarray, WH: np.ndarray,
                    costs: Any, v: float) -> list[dict[str, Any]]:
    """For every close followed by a closed or an earnings interval: an account of value v whose debt is exactly
    the weekday initial limit at that close, no hedge. Is it below maintenance under the pre-dark rows (the
    program's trigger), and what hedge restores the initial condition (the program's target, lots of 1 USD)?"""
    out = []
    for t in range(len(dates) - 1):
        r = int(dark_row[t + 1])
        if r == ROW_WEEKDAY:
            continue
        cur_t, nxt_t = W[t, ROW_WEEKDAY], W[t, r]
        pre_t = np.minimum(cur_t, nxt_t)
        pre_h = np.minimum(WH[t, ROW_WEEKDAY], WH[t, r])
        d = bracket_credit(tuple(cur_t[:, INIT]), v)
        c_maint = bracket_credit(tuple(pre_t[:, MAINT]), v)
        c_init = bracket_credit(tuple(pre_t[:, INIT]), v)
        session = "OPEN" if r in EVENT_ROWS else "EXTENDED"
        trig = c_maint < d - EPS
        frac = 0.0
        full = False
        if trig:
            def f(n: float, pre_h: np.ndarray = pre_h, pre_t: np.ndarray = pre_t, session: str = session,
                  d: float = d) -> float:
                c = pre_h[INIT] * n + bracket_credit(tuple(pre_t[:, INIT]), v - n)
                return c - (n * costs.perp_leg_cost(session, n) if n > 0 else 0.0) - d
            lo, hi = 1, math.floor(v)
            if f(hi) < 0:
                frac, full = hi / v, True
            else:
                while lo < hi:
                    mid = (lo + hi) // 2
                    if f(mid) >= 0:
                        hi = mid
                    else:
                        lo = mid + 1
                frac = lo / v
        out.append({"token": token, "date": dates[t], "next_row": ROW_NAMES[r],
                    "kind": "earnings" if r in EVENT_ROWS else "weekend/holiday",
                    "debt_over_v": d / v, "next_maint_over_v": bracket_credit(tuple(nxt_t[:, MAINT]), v) / v,
                    "next_init_over_v": bracket_credit(tuple(nxt_t[:, INIT]), v) / v,
                    "headroom_over_v": (c_maint - d) / v, "init_gap_over_v": (c_init - d) / v,
                    "triggered": trig, "hedge_frac": frac, "full_not_enough": full})
    return out
