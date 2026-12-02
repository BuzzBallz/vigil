"""Tail statistics of the down side of a return sample.

Sign convention: inputs are returns (a down gap is negative). Quantiles are reported as returns, so
`q99` is the 1% lower quantile (a negative number); ES99 is the mean of the returns at or below q99.

Empirical quantiles use numpy's default (linear) estimator and are reported only when the sample reaches the
level: n * (1 - p) >= 1, i.e. n >= 100 for 99%, n >= 1000 for 99.9%. Beyond that the field is null and only the
GPD estimate is given.

GPD (peaks over threshold) on losses L = -r:
  threshold rule  u = the empirical 90% quantile of L (the worst 10% of intervals), with at least
                  MIN_EXCEEDANCES = 30 exceedances; smaller samples are not fitted.
  fit             maximum likelihood, location fixed at 0, on y = L - u for L > u (scipy.stats.genpareto).
  tail quantile   VaR_p = u + sigma/xi * ((N/N_u * (1-p))^(-xi) - 1)       (xi != 0; the xi -> 0 limit otherwise)
  tail ES         ES_p  = (VaR_p + sigma - xi*u) / (1 - xi)                   (xi < 1)
  intervals       iid nonparametric bootstrap of the whole sample (threshold re-chosen in each resample),
                  B = 500 by default, percentile 95% intervals. Gaps are close to serially independent but
                  their volatility clusters; the iid bootstrap therefore understates the width somewhat.
"""
from __future__ import annotations

import logging
import math
import warnings
from dataclasses import asdict, dataclass

import numpy as np
from scipy.stats import genpareto

log = logging.getLogger("vigil_risk.tails")

LEVELS: tuple[float, ...] = (0.95, 0.99, 0.995, 0.999)
THRESHOLD_Q = 0.90
MIN_EXCEEDANCES = 30


def _label(p: float) -> str:
    return f"q{str(round(p * 100, 1)).replace('.0', '').replace('.', '')}"


def empirical_down_quantiles(r: np.ndarray, levels: tuple[float, ...] = LEVELS) -> dict[str, float | None]:
    r = np.asarray(r, dtype=float)
    r = r[np.isfinite(r)]
    out: dict[str, float | None] = {}
    for p in levels:
        out[_label(p)] = float(np.quantile(r, 1 - p)) if r.size * (1 - p) >= 1 else None
    return out


def expected_shortfall(r: np.ndarray, p: float = 0.99) -> float | None:
    """Mean of the returns at or below the (1-p) quantile; None when n*(1-p) < 1."""
    r = np.asarray(r, dtype=float)
    r = r[np.isfinite(r)]
    if r.size * (1 - p) < 1:
        return None
    q = np.quantile(r, 1 - p)
    return float(r[r <= q].mean())


@dataclass(frozen=True)
class GPDFit:
    n: int
    threshold_loss: float
    n_exceed: int
    xi: float
    sigma: float

    def var(self, p: float) -> float:
        """Loss quantile at level p (a positive number = a down move)."""
        zeta = self.n_exceed / self.n
        tail = (1 - p) / zeta
        if tail >= 1:
            raise ValueError(f"level {p} is inside the body (below the threshold)")
        if abs(self.xi) < 1e-8:
            return self.threshold_loss - self.sigma * math.log(tail)
        return self.threshold_loss + self.sigma / self.xi * (tail ** (-self.xi) - 1)

    def es(self, p: float) -> float:
        if self.xi >= 1:
            return math.inf
        v = self.var(p)
        return (v + self.sigma - self.xi * self.threshold_loss) / (1 - self.xi)


def fit_gpd_down(r: np.ndarray, threshold_q: float = THRESHOLD_Q,
                 min_exceed: int = MIN_EXCEEDANCES) -> GPDFit | None:
    r = np.asarray(r, dtype=float)
    r = r[np.isfinite(r)]
    losses = -r
    if losses.size == 0:
        return None
    u = float(np.quantile(losses, threshold_q))
    exc = losses[losses > u] - u
    if exc.size < min_exceed:
        return None
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", RuntimeWarning)
        try:
            xi, _loc, sigma = genpareto.fit(exc, floc=0)
        except (ValueError, RuntimeError) as exc_err:  # optimizer failure: report, do not hide
            log.warning("GPD fit failed (n=%d, n_u=%d): %s", losses.size, exc.size, exc_err)
            return None
    if not (np.isfinite(xi) and np.isfinite(sigma) and sigma > 0):
        log.warning("GPD fit returned non-finite parameters xi=%s sigma=%s", xi, sigma)
        return None
    return GPDFit(n=int(losses.size), threshold_loss=u, n_exceed=int(exc.size), xi=float(xi), sigma=float(sigma))


@dataclass(frozen=True)
class TailSummary:
    n: int
    median_abs: float | None
    q95: float | None
    q99: float | None
    q995: float | None
    q999: float | None
    es99: float | None
    worst: float | None
    gpd_threshold: float | None
    gpd_n_exceed: int | None
    gpd_xi: float | None
    gpd_xi_lo: float | None
    gpd_xi_hi: float | None
    gpd_q99: float | None
    gpd_q99_mild: float | None
    gpd_q99_severe: float | None
    gpd_q999: float | None
    gpd_q999_mild: float | None
    gpd_q999_severe: float | None
    gpd_es99: float | None

    def as_dict(self) -> dict[str, float | int | None]:
        return asdict(self)


def summarize(r: np.ndarray, n_boot: int = 500, seed: int = 20261201) -> TailSummary:
    """Empirical and GPD down-tail summary. GPD quantiles are reported as returns (negative)."""
    r = np.asarray(r, dtype=float)
    r = r[np.isfinite(r)]
    n = int(r.size)
    if n == 0:
        return TailSummary(0, *([None] * 19))  # type: ignore[arg-type]
    eq = empirical_down_quantiles(r)
    fit = fit_gpd_down(r)
    gq99 = gq999 = ges = None
    xi_ci: tuple[float | None, float | None] = (None, None)
    q99_ci: tuple[float | None, float | None] = (None, None)
    q999_ci: tuple[float | None, float | None] = (None, None)
    if fit is not None:
        gq99, gq999, ges = -fit.var(0.99), -fit.var(0.999), -fit.es(0.99)
        if n_boot > 0:
            rng = np.random.default_rng(seed)
            xs, a, b = [], [], []
            for _ in range(n_boot):
                f = fit_gpd_down(rng.choice(r, size=n, replace=True))
                if f is None:
                    continue
                xs.append(f.xi)
                a.append(-f.var(0.99))
                b.append(-f.var(0.999))
            if len(xs) >= max(50, n_boot // 2):
                xi_ci = (float(np.quantile(xs, 0.025)), float(np.quantile(xs, 0.975)))
                q99_ci = (float(np.quantile(a, 0.025)), float(np.quantile(a, 0.975)))
                q999_ci = (float(np.quantile(b, 0.025)), float(np.quantile(b, 0.975)))
            else:
                log.warning("bootstrap: only %d of %d resamples fitted; no interval", len(xs), n_boot)
    return TailSummary(
        n=n, median_abs=float(np.median(np.abs(r))), q95=eq["q95"], q99=eq["q99"], q995=eq["q995"],
        q999=eq["q999"], es99=expected_shortfall(r, 0.99), worst=float(r.min()),
        gpd_threshold=None if fit is None else -fit.threshold_loss,
        gpd_n_exceed=None if fit is None else fit.n_exceed,
        gpd_xi=None if fit is None else fit.xi, gpd_xi_lo=xi_ci[0], gpd_xi_hi=xi_ci[1],
        gpd_q99=gq99, gpd_q99_mild=q99_ci[1], gpd_q99_severe=q99_ci[0],  # 95% CI: mild = less negative bound
        gpd_q999=gq999, gpd_q999_mild=q999_ci[1], gpd_q999_severe=q999_ci[0], gpd_es99=ges)
