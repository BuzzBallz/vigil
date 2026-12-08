"""Deterministic daily engine of the backtest: one account, three regimes, explicit money flows.

Parties and their wealth (USD):
  borrower   W_b = sum_a q_a P_a + E - D + X     (collateral, hedge-account equity, debt, cash outside the protocol)
  pool       W_p = cash + D                      (D: every loan, hedge margin included)
  liquidator W_l                                (profit or loss of the liquidators)
  external   W_x                                (AMM and perp venues, fees, funding, the perp counterparty,
                                                 basis, Phoenix's absorption of a negative hedge equity)
Every action is a transfer between parties, so sum(W) changes only by sum_a q_a dP_a over each price move (and by
the hedge PnL, which the perp counterparty mirrors). `Account.check()` asserts it after every step and raises
`AccountingError`; the tests also recompute it independently.

Day t of a path: the gap from close t-1 to open t, then the session from open t to close t.
  open t   mark and release the hedge (Phoenix liquidates the short first if its equity is below Phoenix's
           maintenance on the new notional), accrue interest, liquidate if below maintenance at the weekday row,
           then the borrower acts (draws to the limit, or keeps a fraction of it).
  close t  A: liquidate if below maintenance (flat weights).
           B: the pre-close weights are the lower of the weekday row and the next interval's row; liquidate if
              below maintenance at them (a "pre_dark" forced sale when the account was healthy at the weekday row).
           C: if the next row's weights are lower, the keeper (unless it misses) shorts the perp for the smallest
              hedge fraction that makes the account healthy at maintenance of the pre-close weights; if no hedge
              can, it liquidates. On a weekday night it liquidates only a plain breach.
Weights arrive precomputed per day (`AssetPath.W`, `WH`, `HM`) from information available before the open of that
day; decisions at close t use the weights of day t (sigma up to close t-1) and the row of interval t+1, which the
calendar and the earnings schedule give in advance.
"""
from __future__ import annotations

import logging
import math
from collections.abc import Callable
from dataclasses import dataclass, field
from datetime import date
from typing import Any

import numpy as np

log = logging.getLogger("vigil_risk.backtest.engine")

ROW_WEEKDAY, ROW_WEEKEND, ROW_EVENT, ROW_EVENT_WEEKEND = 0, 1, 2, 3
ROW_NAMES: tuple[str, ...] = ("weekday", "WEEKEND", "EVENT", "EVENT+WEEKEND")
N_ROWS = 4
INIT, MAINT = 0, 1
THRESHOLDS_USD: tuple[float, float] = (10_000.0, 100_000.0)
REGIMES: tuple[str, ...] = ("A", "B", "C", "P")   # P: C as the program applies it (module `program`)
BEHAVIOURS: dict[str, float | None] = {"max": None, "frac80": 0.8, "frac50": 0.5}
TOL = 1e-6          # USD tolerance of the accounting identity (relative to $50k accounts)
BISECT_ITERS = 60


class AccountingError(RuntimeError):
    """Money was created or destroyed: the parties' wealth no longer reconciles with the price moves."""


class BacktestError(ValueError):
    """Inputs of the engine are inconsistent."""


# ===================================================================================================== costs

def _interp_log(curve: tuple[tuple[float, float], ...], usd: float) -> float:
    """Cost fraction at `usd` from (size, cost) knots: linear in log size between knots, the first cost below the
    first knot, linear in size beyond the last knot ([A], as the calibration), capped at 1."""
    if usd <= 0:
        return 0.0
    if usd <= curve[0][0]:
        return min(curve[0][1], 1.0)
    for (x0, c0), (x1, c1) in zip(curve, curve[1:]):
        if usd <= x1:
            w = (math.log(usd) - math.log(x0)) / (math.log(x1) - math.log(x0))
            return min(c0 + w * (c1 - c0), 1.0)
    xl, cl = curve[-1]
    return min(cl * usd / xl, 1.0)


@dataclass(frozen=True)
class AssetCosts:
    """Frictions of one collateral token, all fractions. Fixed over the backtest (measured Nov-Dec 2026)."""
    token: str
    liq_bonus: float                                         # T, fraction of the repaid amount
    fee: float                                               # perp taker fee per leg
    mm_short: float                                          # Phoenix maintenance margin of the short (0.5 / lev)
    token_curve: tuple[tuple[float, float], ...]             # OPEN AMM sale: (usd, cost)
    perp_curves: dict[str, tuple[tuple[float, float], ...]]  # session -> (usd, cost before fee)
    basis_knots: tuple[tuple[float, float], ...]             # inverse CDF of the net basis: (u, b)

    def __post_init__(self) -> None:
        for name, curve in (("token", self.token_curve), *self.perp_curves.items()):
            xs = [x for x, _ in curve]
            if not curve or xs != sorted(xs) or any(x <= 0 for x in xs):
                raise BacktestError(f"{self.token}: bad {name} cost curve {curve}")
        us = [u for u, _ in self.basis_knots]
        if us[0] != 0.0 or us[-1] != 1.0 or us != sorted(us):
            raise BacktestError(f"{self.token}: basis knots must span u = 0 to 1")

    def token_sale_cost(self, usd: float) -> float:
        return _interp_log(self.token_curve, usd)

    def perp_leg_cost(self, session: str, usd: float) -> float:
        return _interp_log(self.perp_curves[session], usd) + self.fee

    def basis(self, u: float) -> float:
        us = [k[0] for k in self.basis_knots]
        bs = [k[1] for k in self.basis_knots]
        return float(np.interp(u, us, bs))


# ===================================================================================================== paths

@dataclass(frozen=True)
class AssetPath:
    """One asset on a daily grid. Index t: the interval ending at open t and the session of day t.

    W[t, row, tier, level]  unhedged weights (fractions) usable at open t and close t (sigma before open t)
    WH[t, row, level]       hedged weights; HM[t, row] hedge margin (fraction of notional) for a short held over row,
                            initial level; HMM[t, row] the same at the maintenance level (the program's top-up
                            trigger; defaults to HM when not given)
    dark_row[t]             row of the interval ending at open t (0 weekday, 1 WEEKEND, 2 EVENT, 3 EVENT+WEEKEND)
    days[t]                 calendar days from date t-1 to date t (interest); dark_hours[t] hours from close t-1
                            to open t (funding)
    basis_u[t, 0 | 1]       uniforms for a sale at open t / close t (drawn whether used or not)
    """
    token: str
    dates: tuple[date, ...]
    gap: np.ndarray
    ret_oc: np.ndarray
    dark_row: np.ndarray
    days: np.ndarray
    dark_hours: np.ndarray
    W: np.ndarray
    WH: np.ndarray
    HM: np.ndarray
    basis_u: np.ndarray
    costs: AssetCosts
    HMM: np.ndarray | None = None
    tr_open: np.ndarray = field(init=False)
    tr_close: np.ndarray = field(init=False)

    def __post_init__(self) -> None:
        n = len(self.dates)
        if self.HMM is None:
            object.__setattr__(self, "HMM", self.HM.copy())
        shapes = {"gap": (n,), "ret_oc": (n,), "dark_row": (n,), "days": (n,), "dark_hours": (n,),
                  "W": (n, N_ROWS, 3, 2), "WH": (n, N_ROWS, 2), "HM": (n, N_ROWS), "HMM": (n, N_ROWS),
                  "basis_u": (n, 2)}
        for k, s in shapes.items():
            if getattr(self, k).shape != s:
                raise BacktestError(f"{self.token}: {k} has shape {getattr(self, k).shape}, expected {s}")
        for k in ("gap", "ret_oc", "W", "WH", "HM", "HMM"):
            if not np.isfinite(getattr(self, k)).all():
                raise BacktestError(f"{self.token}: non-finite values in {k}")
        if (self.W < 0).any() or (self.W > 1).any() or (self.W[..., INIT] > self.W[..., MAINT] + 1e-12).any():
            raise BacktestError(f"{self.token}: weights outside [0, 1] or initial above maintenance")
        if ((self.gap <= -1) | (self.ret_oc <= -1)).any():
            raise BacktestError(f"{self.token}: a return at or below -100%")
        if list(self.dates) != sorted(set(self.dates)):
            raise BacktestError(f"{self.token}: dates not strictly increasing")
        tro = np.empty(n)
        trc = np.empty(n)
        level = 1.0
        for t in range(n):
            tro[t] = level * (1.0 + (self.gap[t] if t > 0 else 0.0))
            trc[t] = tro[t] * (1.0 + self.ret_oc[t])
            level = trc[t]
        object.__setattr__(self, "tr_open", tro)
        object.__setattr__(self, "tr_close", trc)


# ===================================================================================================== config

@dataclass(frozen=True)
class SimConfig:
    regime: str                        # A | B | C
    behaviour: str                     # max | frac80 | frac50
    rate: float = 0.12                 # annual interest on all debt [A]
    funding_short: float = 0.0         # annual funding paid by the short (negative = received) [A]
    p_miss: float = 0.0                # keeper miss probability per hedging boundary [A]
    liq_target: str = "initial"        # level a liquidation restores [D]
    hedge_target: str = "maintenance"  # level the pre-dark hedge restores (rule C: healthy = maintenance) [D]
    v0: float = 50_000.0               # collateral of a new account [A]
    keeper_down: tuple[tuple[date, date], ...] = ()   # every boundary missed inside these date ranges (stress)
    # regime P only (module `program`)
    pool_mult: float | None = None     # lenders' deposits = pool_mult x v0 x accounts of the book; None: unlimited [A]
    pool_ceiling: float = 0.5          # ordinary borrowing stops at this utilisation (launch value of the rate curve)
    liquidator_first: bool = False     # in OPEN a liquidator acts before the keeper's hedge (sensitivity)
    shrink_policy: str = "reopen"      # the keeper calls rebalance at reopenings ("reopen") or at every check
    borrow_measure: str = "full"       # "floor": an owner action is judged on the borrowing measure, where a short
                                       # earns the hedged weight only up to the owner's floor (rule of 3 Dec);
                                       # "full": the superseded run, full hedge relief also for borrowing
    carry_floor: float = 0.0           # the owner's floor, share of each position's value (set_hedge_floor)

    def __post_init__(self) -> None:
        if self.regime not in REGIMES or self.behaviour not in BEHAVIOURS:
            raise BacktestError(f"regime {self.regime} / behaviour {self.behaviour}")
        if (self.liq_target not in ("initial", "maintenance") or self.hedge_target not in ("initial", "maintenance")
                or not 0.0 <= self.p_miss <= 1.0):
            raise BacktestError("liq_target or p_miss out of range")
        if self.shrink_policy not in ("reopen", "every") or not 0.0 < self.pool_ceiling <= 1.0 \
                or (self.pool_mult is not None and self.pool_mult <= 0):
            raise BacktestError("shrink_policy, pool_ceiling or pool_mult out of range")
        if self.borrow_measure not in ("full", "floor") or not 0.0 <= self.carry_floor <= 1.0:
            raise BacktestError("borrow_measure or carry_floor out of range")


# ===================================================================================================== account

def bracket_credit(w_tiers: tuple[float, float, float], x: float) -> float:
    t0, t1 = THRESHOLDS_USD
    return (w_tiers[0] * min(x, t0) + w_tiers[1] * min(max(x - t0, 0.0), t1 - t0)
            + w_tiers[2] * max(x - t1, 0.0))


@dataclass
class Weights:
    """The weights in force at one check: per asset, tiers x levels and hedged per level."""
    tiers: list[np.ndarray]     # per asset: (3, 2)
    hedged: list[np.ndarray]    # per asset: (2,)


@dataclass
class Account:
    paths: tuple[AssetPath, ...]
    cfg: SimConfig
    account_id: str
    keeper_u: np.ndarray                                # one uniform per day (close), drawn whether used or not
    q: list[float] = field(default_factory=list)
    px: list[float] = field(default_factory=list)
    D: float = 0.0
    E: float = 0.0
    M_out: float = 0.0
    X: float = 0.0
    hedge_n: list[float] = field(default_factory=list)
    hedge_px: list[float] = field(default_factory=list)
    hedge_row: int = ROW_WEEKDAY
    pool_cash: float = 0.0
    W_l: float = 0.0
    W_x: float = 0.0
    exog: float = 0.0
    wealth0: float = 0.0
    events: list[dict[str, Any]] = field(default_factory=list)
    daily: list[dict[str, Any]] = field(default_factory=list)
    open_episode: int = -1
    cohort: str = ""

    def __post_init__(self) -> None:
        k = len(self.paths)
        self.q, self.px = [0.0] * k, [p.tr_close[0] for p in self.paths]
        self.hedge_n, self.hedge_px = [0.0] * k, [0.0] * k
        self.wealth0 = self.wealth()

    # ------------------------------------------------------------------------------------------- bookkeeping
    def values(self) -> list[float]:
        return [q * p for q, p in zip(self.q, self.px, strict=True)]

    def wealth(self) -> float:
        wb = sum(self.values()) + self.E - self.D + self.X
        return wb + (self.pool_cash + self.D) + self.W_l + self.W_x

    def check(self, where: str) -> None:
        err = self.wealth() - self.wealth0 - self.exog
        if abs(err) > TOL * max(1.0, abs(self.wealth0) + abs(self.exog)) * 1e3:
            raise AccountingError(f"{self.account_id} {where}: wealth off by {err:.6f} USD")

    def move_prices(self, new_px: list[float]) -> None:
        for a, p in enumerate(new_px):
            d = p - self.px[a]
            self.exog += self.q[a] * d
            if self.hedge_n[a]:
                pnl = -self.hedge_n[a] * d                  # the short's PnL; the counterparty mirrors it
                self.E += pnl
                self.W_x -= pnl
        self.px = list(new_px)

    def pool_lend(self, x: float) -> None:
        self.pool_cash -= x
        self.D += x

    def pool_receive(self, x: float) -> None:
        self.pool_cash += x
        self.D -= x

    def event(self, t: int, phase: str, kind: str, **kw: Any) -> None:
        self.events.append({"account": self.account_id, "cohort": self.cohort, "date": self.paths[0].dates[t],
                            "t": t, "phase": phase, "kind": kind, "regime": self.cfg.regime,
                            "behaviour": self.cfg.behaviour, **kw})

    # ------------------------------------------------------------------------------------------- weights
    def weights_at(self, t: int, rows: list[int]) -> Weights:
        """Cellwise minimum of the given rows of day t (the pre-close window takes min(current, next))."""
        tiers, hedged = [], []
        for p in self.paths:
            tiers.append(np.min(p.W[t, rows], axis=0))
            hedged.append(np.min(p.WH[t, rows], axis=0))
        return Weights(tiers, hedged)

    def credit(self, w: Weights, level: int, hedge_frac: list[float] | None = None) -> float:
        c = 0.0
        for a, v in enumerate(self.values()):
            h = self.hedge_n[a] * self.px[a] if hedge_frac is None else hedge_frac[a] * v
            h = min(max(h, 0.0), v)
            c += w.hedged[a][level] * h + bracket_credit(tuple(w.tiers[a][:, level]), v - h)  # type: ignore[arg-type]
        return c

    def health(self, w: Weights, level: int) -> float:
        return self.credit(w, level) + self.E - self.D

    # ------------------------------------------------------------------------------------------- hedge
    def hedged(self) -> bool:
        return any(n != 0.0 for n in self.hedge_n)

    def release_hedge(self, t: int, session: str = "OPEN") -> None:
        """Close every short at the current price (closing leg cost) and return the hedge equity to the pool."""
        if not self.hedged():
            return
        cost = 0.0
        for a, p in enumerate(self.paths):
            if self.hedge_n[a]:
                notional = self.hedge_n[a] * self.px[a]
                cost += notional * p.costs.perp_leg_cost(session, notional)
                self.hedge_n[a] = 0.0
        self.E -= cost
        self.W_x += cost
        self._return_equity()
        self.event(t, "open", "hedge_release", close_cost=cost)

    def _return_equity(self) -> None:
        e = self.E
        if e < 0:                       # only after Phoenix absorbed it, never here; kept as a guard
            raise AccountingError(f"{self.account_id}: negative hedge equity returned")
        repay = min(e, self.D)
        self.pool_receive(repay)
        self.X += e - repay
        self.E = 0.0
        self.M_out = 0.0

    def phoenix_check(self, t: int) -> None:
        """At the reopen: Phoenix liquidates the short if equity < maintenance on the new notional (0 bps fee)."""
        if not self.hedged():
            return
        notional = sum(self.hedge_n[a] * self.px[a] for a in range(len(self.paths)))
        mm = max(p.costs.mm_short for p in self.paths)
        if self.E < mm * notional:
            absorbed = max(-self.E, 0.0)
            if absorbed:
                self.W_x -= absorbed     # Phoenix (external) absorbs a negative equity [A]
                self.E = 0.0
            self.hedge_n = [0.0] * len(self.paths)
            self.event(t, "open", "short_liquidated", equity_left=self.E, notional=notional,
                       absorbed_by_phoenix=absorbed, margin=self.M_out)
            self._return_equity()

    def place_hedge(self, t: int, frac: list[float], row: int, session: str) -> float:
        """Short frac[a] of each asset's value; margin HM[t, row] x notional drawn from the pool. Returns cost."""
        cost = margin = 0.0
        for a, p in enumerate(self.paths):
            if frac[a] <= 0:
                continue
            notional = frac[a] * self.q[a] * self.px[a]
            self.hedge_n[a] = notional / self.px[a]
            self.hedge_px[a] = self.px[a]
            margin += notional * float(p.HM[t, row])
            cost += notional * p.costs.perp_leg_cost(session, notional)
        self.pool_lend(margin)
        self.M_out += margin
        self.E += margin - cost
        self.W_x += cost
        self.hedge_row = row
        return cost

    def hedge_health(self, t: int, frac: list[float], w: Weights, row: int, session: str) -> float:
        """Health at the hedge target level if frac were hedged now (margin raises D and E equally; the open cost
        lowers E)."""
        level = MAINT if self.cfg.hedge_target == "maintenance" else INIT
        cost = 0.0
        for a, p in enumerate(self.paths):
            notional = frac[a] * self.q[a] * self.px[a]
            if notional > 0:
                cost += notional * p.costs.perp_leg_cost(session, notional)
        return self.credit(w, level, hedge_frac=frac) + self.E - cost - self.D

    # ------------------------------------------------------------------------------------------- liquidation
    def liquidate(self, t: int, phase: str, w: Weights, reason: str) -> None:
        """Smallest pro-rata seizure restoring health at the target level; all of it if impossible."""
        if self.hedged():
            self.release_hedge(t, "OPEN")
        level = INIT if self.cfg.liq_target == "initial" else MAINT
        vals = self.values()
        v_tot = sum(vals)
        d0 = self.D
        bonus = [p.costs.liq_bonus for p in self.paths]

        def gap_after(phi: float) -> float:
            repaid = sum(phi * v / (1 + b) for v, b in zip(vals, bonus, strict=True))
            c = sum(bracket_credit(tuple(w.tiers[a][:, level]), (1 - phi) * v)   # type: ignore[arg-type]
                    for a, v in enumerate(vals))
            return c + self.E - (self.D - repaid)

        if gap_after(1.0) < 0:
            phi = 1.0
        else:
            lo, hi = 0.0, 1.0
            for _ in range(BISECT_ITERS):
                mid = 0.5 * (lo + hi)
                if gap_after(mid) >= 0:
                    hi = mid
                else:
                    lo = mid
            phi = hi
        u_col = 0 if phase == "open" else 1
        seized_tot = repaid_tot = shortfall = proceeds_tot = 0.0
        for a, p in enumerate(self.paths):
            s = phi * vals[a]
            if s <= 0:
                continue
            r = min(s / (1 + bonus[a]), self.D)
            b = p.costs.basis(float(p.basis_u[t, u_col]))
            c = p.costs.token_sale_cost(s)
            proceeds = s * (1 + b) * (1 - c)
            self.q[a] -= phi * self.q[a] if phi < 1.0 else self.q[a]
            self.pool_receive(r)                 # the liquidator repays r
            self.W_l += -r + proceeds            # receives shares worth s, sells them for `proceeds`
            self.W_x += s - proceeds             # sale cost and basis
            if proceeds < r:                     # unprofitable: the pool makes the liquidator whole
                sf = r - proceeds
                self.pool_cash -= sf
                self.W_l += sf
                shortfall += sf
            seized_tot += s
            repaid_tot += r
            proceeds_tot += proceeds
        writeoff = 0.0
        if phi >= 1.0 and not self.hedged() and self.D > 0:
            writeoff = self.D
            self.D = 0.0                         # the pool writes the debt off: the borrower walks away
        self.event(t, phase, "liquidation", reason=reason, v_before=v_tot, d_before=d0, seized=seized_tot,
                   repaid=repaid_tot, proceeds=proceeds_tot, shortfall=shortfall, writeoff=writeoff,
                   bad_debt=shortfall + writeoff, full=phi >= 1.0)

    # ------------------------------------------------------------------------------------------- borrower
    def borrower_acts(self, t: int) -> None:
        f = BEHAVIOURS[self.cfg.behaviour]
        w = self.weights_at(t, [ROW_WEEKDAY])
        limit = self.credit(w, INIT) + self.E
        target = limit if f is None else f * limit
        if target > self.D:
            x = target - self.D
            self.pool_lend(x)
            self.X += x
        elif f is not None and self.D > target:
            y = self.D - target
            self.X -= y
            self.pool_receive(y)

    def accrue(self, t: int) -> None:
        days = float(self.paths[0].days[t])
        if self.D > 0 and days > 0:
            i = self.D * ((1 + self.cfg.rate / 365.0) ** days - 1)
            i_margin = i * (self.M_out / self.D) if self.D else 0.0
            self.D += i                          # borrower pays, pool earns
            self.event(t, "open", "interest", amount=i, on_margin=i_margin)
        if self.hedged() and self.cfg.funding_short:
            hours = float(self.paths[0].dark_hours[t])
            notional = sum(self.hedge_n[a] * self.hedge_px[a] for a in range(len(self.paths)))
            fnd = notional * self.cfg.funding_short * hours / 8760.0
            self.E -= fnd
            self.W_x += fnd
            self.event(t, "open", "funding", amount=fnd)

    # ------------------------------------------------------------------------------------------- the day
    def keeper_misses(self, t: int) -> bool:
        d = self.paths[0].dates[t]
        if any(a <= d <= b for a, b in self.cfg.keeper_down):
            return True
        return bool(self.keeper_u[t] < self.cfg.p_miss)

    def step_open(self, t: int) -> None:
        self.move_prices([p.tr_open[t] for p in self.paths])
        self.accrue(t)
        if self.hedged():
            self.phoenix_check(t)
            self.release_hedge(t, "OPEN")
        self.check(f"open {t} after hedge")
        if sum(self.q) > 0:
            w = self.weights_at(t, [ROW_WEEKDAY])
            if self.health(w, MAINT) < -1e-9:
                self.liquidate(t, "open", w, "maintenance")
        self.check(f"open {t}")

    def step_close(self, t: int, last: bool) -> None:
        self.move_prices([p.tr_close[t] for p in self.paths])
        if sum(self.q) <= 0:                   # fully liquidated earlier in the cohort: nothing left to manage
            self.check(f"close {t}")
            self.record(t)
            return
        cur = self.weights_at(t, [ROW_WEEKDAY])
        nxt_rows = [int(p.dark_row[t + 1]) for p in self.paths] if not last else [ROW_WEEKDAY] * len(self.paths)
        nxt_row = max(nxt_rows)          # the asset's own row is used below; this one names the hedge row
        pre = Weights([np.minimum(cur.tiers[a], p.W[t, nxt_rows[a]]) for a, p in enumerate(self.paths)],
                      [np.minimum(cur.hedged[a], p.WH[t, nxt_rows[a]]) for a, p in enumerate(self.paths)])
        regime = self.cfg.regime
        if regime == "A" or regime == "B":
            if self.health(pre, MAINT) < -1e-9:
                reason = "maintenance" if self.health(cur, MAINT) < -1e-9 else "pre_dark"
                self.liquidate(t, "close", pre, reason)
        else:
            falling = [nxt_rows[a] != ROW_WEEKDAY for a in range(len(self.paths))]
            if self.health(pre, MAINT) < -1e-9:
                if any(falling) and self.keeper_misses(t):
                    self.event(t, "close", "keeper_miss", health=self.health(pre, MAINT), d=self.D,
                               v=sum(self.values()))
                elif any(falling):
                    self._hedge_or_liquidate(t, pre, falling, nxt_rows, cur)
                else:
                    self.liquidate(t, "close", pre, "maintenance")
        self.check(f"close {t}")
        self.record(t)

    def _hedge_or_liquidate(self, t: int, pre: Weights, falling: list[bool], rows: list[int], cur: Weights) -> None:
        session = "OPEN" if all(r in (ROW_EVENT,) for r, f in zip(rows, falling, strict=True) if f) else "EXTENDED"
        row = max(r for r, f in zip(rows, falling, strict=True) if f)

        def fr(x: float) -> list[float]:
            return [x if f else 0.0 for f in falling]

        if self.hedge_health(t, fr(1.0), pre, row, session) < 0:
            reason = "maintenance" if self.health(cur, MAINT) < -1e-9 else "pre_dark_unhedgeable"
            self.liquidate(t, "close", pre, reason)
            return
        lo, hi = 0.0, 1.0
        for _ in range(BISECT_ITERS):
            mid = 0.5 * (lo + hi)
            if self.hedge_health(t, fr(mid), pre, row, session) >= 0:
                hi = mid
            else:
                lo = mid
        d_before = self.D
        notional = sum(hi * v for v, f in zip(self.values(), falling, strict=True) if f)
        cost = self.place_hedge(t, fr(hi), row, session)
        self.event(t, "close", "hedge", frac=hi, notional=notional, margin=self.M_out, open_cost=cost,
                   d_trade=d_before, v=sum(self.values()), row=ROW_NAMES[row], session=session)

    def record(self, t: int) -> None:
        self.daily.append({"account": self.account_id, "t": t, "date": self.paths[0].dates[t],
                           "d_trade": self.D - self.M_out, "m_out": self.M_out, "v": sum(self.values()),
                           "hedged": self.hedged(),
                           "h_notional": sum(n * p for n, p in zip(self.hedge_n, self.px, strict=True)),
                           "relief": 0.0})

    # ------------------------------------------------------------------------------------------- episodes
    def open_new(self, t: int, cohort: str) -> None:
        """A fresh account: v0 of collateral brought from outside at the open of day t, split equally."""
        if any(self.q) or self.D or self.E or self.hedged():
            raise BacktestError(f"{self.account_id}: opening over a live account")
        self.cohort = cohort
        k = len(self.paths)
        for a in range(k):
            self.q[a] = self.cfg.v0 / k / self.px[a]
        self.X -= self.cfg.v0                    # the shares come from the borrower's own wallet
        self.check(f"open_new {t}")

    def settle(self, t: int) -> None:
        """End of the cohort at the open of day t: the borrower repays and takes the collateral back."""
        self.X -= self.D
        self.pool_receive(self.D)
        self.X += sum(self.values())
        self.q = [0.0] * len(self.paths)
        self.check(f"settle {t}")


def month_starts(dates: tuple[date, ...], first: int) -> list[int]:
    """`first`, then the indices of the first trading day of each later month."""
    out = [first]
    for i in range(first + 1, len(dates)):
        if dates[i].month != dates[i - 1].month:
            out.append(i)
    return out


def run_account(paths: tuple[AssetPath, ...], cfg: SimConfig, account_id: str, seed: int,
                start: date, end: date | None = None) -> Account:
    """Simulate monthly cohorts on `paths` (aligned dates) from the first month start on or after `start`."""
    return run_accounts([(paths, account_id)], cfg, seed, start, end)[0]


AccountFactory = Callable[[tuple[AssetPath, ...], SimConfig, str, int], Account]


def _default_factory(paths: tuple[AssetPath, ...], cfg: SimConfig, account_id: str, seed: int) -> Account:
    return Account(paths, cfg, account_id, account_rng(seed, account_id).random(len(paths[0].dates)))


def account_rng(seed: int, account_id: str) -> np.random.Generator:
    return np.random.default_rng([seed, int.from_bytes(account_id.encode()[:8].ljust(8, b"\0"), "little"), 7])


def run_accounts(specs: list[tuple[tuple[AssetPath, ...], str]], cfg: SimConfig, seed: int, start: date,
                 end: date | None = None, factory: AccountFactory = _default_factory,
                 on_close: Callable[[int], None] | None = None,
                 on_cohort: Callable[[int], None] | None = None) -> list[Account]:
    """Monthly cohorts of several accounts in lock-step on one calendar (every account's paths share the dates):
    at each check every account acts in the order given, so accounts can share a pool (regime P). With one account
    this is the single-account simulation. `on_close(t)` runs after every account's close of day t and
    `on_cohort(s)` after every account opened its cohort at s (the pool's records and monthly rebase)."""
    if not specs:
        return []
    for paths, account_id in specs:
        if len({p.dates for p in paths}) != 1:
            raise BacktestError(f"{account_id}: paths not aligned")
    dates = specs[0][0][0].dates
    if any(paths[0].dates != dates for paths, _ in specs):
        raise BacktestError("accounts run in lock-step must share one calendar")
    accs = [factory(paths, cfg, account_id, seed) for paths, account_id in specs]
    first = next((i for i, d in enumerate(dates) if d >= start), None)
    if first is None:
        raise BacktestError(f"{specs[0][1]}: no date on or after {start}")
    last_i = len(dates) - 1 if end is None else max(i for i, d in enumerate(dates) if d <= end)
    starts = [i for i in month_starts(dates, first) if i < last_i]
    if not starts:
        return accs
    for acc in accs:
        acc.px = [p.tr_open[starts[0]] for p in acc.paths]   # nothing is held yet: no wealth moves
    for k, s in enumerate(starts):
        e = starts[k + 1] if k + 1 < len(starts) else last_i   # the previous cohort was settled at this open
        for acc in accs:
            acc.open_new(s, f"{dates[s].isoformat()[:7]}")
        if on_cohort:
            on_cohort(s)
        for acc in accs:
            acc.borrower_acts(s)
            acc.check(f"borrow {s}")
        for acc in accs:
            acc.step_close(s, last=(s == last_i))
        if on_close:
            on_close(s)
        for t in range(s + 1, e + 1):
            for acc in accs:
                acc.step_open(t)
            if t == e:
                for acc in accs:
                    acc.settle(t)
                break
            for acc in accs:
                acc.borrower_acts(t)
                acc.check(f"borrow {t}")
            for acc in accs:
                acc.step_close(t, last=(t == last_i))
            if on_close:
                on_close(t)
    return accs
