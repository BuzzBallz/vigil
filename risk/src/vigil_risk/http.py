"""Shared HTTP client: generic User-Agent, per-host spacing, retry with backoff 1s, 2s, 4s, 8s then stop.

Only public GET endpoints are called. No personal data is sent in any header, URL or body.
"""
from __future__ import annotations

import logging
import time
from typing import Any
from urllib.parse import urlparse

import httpx

log = logging.getLogger("vigil_risk.http")

USER_AGENT = "Mozilla/5.0 (compatible; vigil-risk-research/0.1)"
BACKOFF_S: tuple[float, ...] = (1.0, 2.0, 4.0, 8.0)
_SPACING_S: dict[str, float] = {
    "query1.finance.yahoo.com": 0.4,
    "query2.finance.yahoo.com": 0.4,
    "data.sec.gov": 0.25,
    "efts.sec.gov": 0.25,
    "api.nasdaq.com": 1.0,
    "perp-api.phoenix.trade": 0.25,
}
_last_call: dict[str, float] = {}


class FetchError(RuntimeError):
    """Raised when a GET fails after every retry, or with a non-retryable status."""


def _wait_for_host(host: str) -> None:
    gap = _SPACING_S.get(host, 0.0) - (time.monotonic() - _last_call.get(host, 0.0))
    if gap > 0:
        time.sleep(gap)
    _last_call[host] = time.monotonic()


def get_json(url: str, params: dict[str, str | int] | None = None, timeout_s: float = 45.0) -> Any:
    """GET a JSON document. Retries on 429, 5xx and network errors with 1s, 2s, 4s, 8s, then raises.

    A 4xx other than 429 is not retried: it is returned to the caller as FetchError with the body head,
    because Yahoo answers 400/404 for a range it does not serve, and that is information, not a glitch.
    """
    host = urlparse(url).netloc
    headers = {"User-Agent": USER_AGENT, "Accept": "application/json"}
    attempts = len(BACKOFF_S) + 1
    last_err: str = ""
    for attempt in range(attempts):
        _wait_for_host(host)
        try:
            resp = httpx.get(url, params=params, headers=headers, timeout=timeout_s, follow_redirects=True)
        except httpx.HTTPError as exc:  # network level
            last_err = f"{type(exc).__name__}: {exc}"
            log.warning("GET %s attempt %d network error: %s", url, attempt + 1, last_err)
        else:
            if resp.status_code == 200:
                try:
                    return resp.json()
                except ValueError as exc:
                    last_err = f"invalid JSON: {exc}"
                    log.warning("GET %s attempt %d: %s", url, attempt + 1, last_err)
            elif resp.status_code == 429 or resp.status_code >= 500:
                last_err = f"HTTP {resp.status_code}"
                log.warning("GET %s attempt %d: %s, backing off", url, attempt + 1, last_err)
            else:
                raise FetchError(f"GET {url} params={params} -> HTTP {resp.status_code}: {resp.text[:300]}")
        if attempt < len(BACKOFF_S):
            time.sleep(BACKOFF_S[attempt])
    raise FetchError(f"GET {url} params={params} failed after {attempts} attempts: {last_err}")
