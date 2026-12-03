"""Metrics of a book of accounts: bad debt, forced sales, hedges, pool liquidity, lender return, capacity, the year
block bootstrap, the worst events and the named episodes."""
from __future__ import annotations

import logging
from datetime import date
from typing import Any

import numpy as np
import polars as pl

from .engine import Account

log = logging.getLogger("vigil_risk.backtest.metrics")

BOOT_B = 2000
BOOT_SEED = 20261202
EVENT_COLS = ("label", "account", "cohort", "date", "t", "phase", "kind", "reason", "v_before", "d_before", "seized",
              "repaid", "proceeds", "shortfall", "writeoff", "bad_debt", "amount", "on_margin", "frac", "notional",
              "margin", "open_cost", "close_cost", "absorbed_by_phoenix", "equity_left", "row", "session", "health",
              "d_trade", "v", "traded", "check", "flags", "phi", "excess_after", "margin_limited")
CLOSE_COST_KINDS = ("hedge_release", "hedge_shrink", "hedge_trim")


def events_frame(accounts: list[Account], label: str) -> pl.DataFrame:
    rows = []
    for a in accounts:
        for e in a.events:
            rows.append({c: e.get(c) for c in EVENT_COLS if c != "label"} | {"label": label})
    schema: dict[str, pl.DataType] = {c: pl.Float64 for c in EVENT_COLS}
    schema.update({"label": pl.Utf8, "account": pl.Utf8, "cohort": pl.Utf8, "date": pl.Date, "t": pl.Int64,
                   "phase": pl.Utf8, "kind": pl.Utf8, "reason": pl.Utf8, "row": pl.Utf8, "session": pl.Utf8,
                   "check": pl.Utf8})
    return pl.DataFrame(rows, schema=schema).select(list(EVENT_COLS)) if rows else pl.DataFrame(schema=schema)


def daily_frame(accounts: list[Account], label: str) -> pl.DataFrame:
    rows = [d | {"label": label} for a in accounts for d in a.daily]
    df = pl.DataFrame(rows, schema={"account": pl.Utf8, "t": pl.Int64, "date": pl.Date, "d_trade": pl.Float64,
                                    "m_out": pl.Float64, "v": pl.Float64, "hedged": pl.Boolean,
                                    "h_notional": pl.Float64, "relief": pl.Float64, "label": pl.Utf8})
    # weight of a close-of-day record: calendar days until the next trading date of the account's grid
    return (df.sort("account", "date")
            .with_columns(((pl.col("date").shift(-1).over("account") - pl.col("date")).dt.total_days()
                           .fill_null(1).clip(1, 10).cast(pl.Float64)).alias("dt")))


def is_single(account: str) -> bool:
    return "+" not in account


def summarise(ev: pl.DataFrame, daily: pl.DataFrame, by_account: bool) -> pl.DataFrame:
    """One row per (label[, account]) over the given accounts. Rates are per year of loans outstanding."""
    keys = ["label", "account"] if by_account else ["label"]
    loans = daily.group_by(keys).agg(
        (pl.col("d_trade") * pl.col("dt")).sum().alias("loan_days"),
        ((pl.col("d_trade") + pl.col("m_out")) * pl.col("dt")).sum().alias("all_loan_days"),
        (pl.col("v") * pl.col("dt")).sum().alias("v_days"), pl.col("dt").sum().alias("days"))
    liq = ev.filter(pl.col("kind") == "liquidation")
    bad = liq.filter(pl.col("bad_debt") > 0)
    hed = ev.filter(pl.col("kind") == "hedge")
    rel = ev.filter(pl.col("kind").is_in(list(CLOSE_COST_KINDS)))
    agg = [
        bad.group_by(keys).agg(pl.len().alias("bad_debt_events"), pl.col("bad_debt").sum().alias("bad_debt_usd"),
                               pl.col("bad_debt").max().alias("worst_usd"),
                               pl.col("writeoff").sum().alias("writeoff_usd"),
                               pl.col("shortfall").sum().alias("shortfall_usd")),
        liq.group_by(keys).agg(pl.len().alias("liquidations"),
                               (pl.col("reason").str.starts_with("pre_dark")).sum().alias("pre_dark_sales"),
                               pl.col("seized").sum().alias("seized_usd"),
                               (pl.col("seized") / pl.col("v_before")).mean().alias("mean_seized_share")),
        hed.group_by(keys).agg(pl.len().alias("hedges"), pl.col("open_cost").sum().alias("hedge_open_cost"),
                               pl.col("notional").mean().alias("mean_hedge_notional")),
        rel.group_by(keys).agg(pl.col("close_cost").sum().alias("hedge_close_cost"),
                               pl.col("close_cost").filter(pl.col("check") == "settle").sum()
                               .alias("hedge_close_cost_settle")),
        ev.filter(pl.col("kind") == "interest").group_by(keys).agg(
            pl.col("amount").sum().alias("interest_usd"), pl.col("on_margin").sum().alias("margin_interest_usd")),
        ev.filter(pl.col("kind") == "funding").group_by(keys).agg(pl.col("amount").sum().alias("funding_usd")),
        ev.filter(pl.col("kind") == "short_liquidated").group_by(keys).agg(pl.len().alias("shorts_liquidated")),
        ev.filter(pl.col("kind") == "keeper_miss").group_by(keys).agg(pl.len().alias("keeper_misses")),
        ev.filter(pl.col("kind") == "hedge_shrink").group_by(keys).agg(pl.len().alias("hedge_shrinks")),
        hed.group_by(keys).agg((pl.col("flags").fill_null(0.0).cast(pl.Int64) % 2 == 1).sum()
                               .alias("hedges_full_not_enough"),
                               ((pl.col("flags").fill_null(0.0).cast(pl.Int64) // 2) % 2 == 1).sum()
                               .alias("hedges_margin_limited")),
        ev.filter(pl.col("kind") == "hedge_refused").group_by(keys).agg(pl.len().alias("hedges_refused")),
        ev.filter(pl.col("kind") == "margin_topup").group_by(keys).agg(pl.len().alias("margin_topups")),
        ev.filter(pl.col("kind") == "borrow_capped").group_by(keys).agg(pl.len().alias("borrows_capped")),
        daily.group_by(keys).agg(pl.col("hedged").cast(pl.Int64).sum().alias("hedged_closes"),
                                 (pl.col("relief") * pl.col("dt")).sum().alias("relief_days")),
    ]
    out = loans
    for a in agg:
        out = out.join(a, on=keys, how="left")
    num = [c for c in out.columns if c not in keys]
    out = out.with_columns([pl.col(c).fill_null(0) for c in num])
    hedge_cost = (pl.col("hedge_open_cost") + pl.col("hedge_close_cost") + pl.col("funding_usd")
                  + pl.col("margin_interest_usd"))
    return out.with_columns(
        (pl.col("loan_days") / pl.col("days")).alias("avg_loan_usd"),
        (pl.col("bad_debt_usd") / (pl.col("loan_days") / 365)).alias("bad_debt_per_loan_year"),
        (pl.col("bad_debt_usd") / (pl.col("loan_days") / pl.col("days"))).alias("bad_debt_over_avg_loans"),
        (pl.col("worst_usd") / (pl.col("loan_days") / pl.col("days"))).alias("worst_over_avg_loans"),
        (pl.col("loan_days") / pl.col("v_days")).alias("utilisation"),
        hedge_cost.alias("hedge_cost_usd"),
        (hedge_cost / (pl.col("loan_days") / 365)).alias("hedge_cost_per_loan_year"),
        ((hedge_cost - pl.col("hedge_close_cost_settle")) / (pl.col("loan_days") / 365))
        .alias("hedge_cost_ex_settle_per_loan_year"),
        ((pl.col("interest_usd") - pl.col("bad_debt_usd")) / (pl.col("all_loan_days") / 365))
        .alias("lender_net_return"),
        (pl.col("interest_usd") / (pl.col("all_loan_days") / 365)).alias("lender_gross_return"),
        (pl.col("seized_usd") / (pl.col("days") / 365.25)).alias("seized_usd_per_year"),
        (pl.col("relief_days") / pl.col("v_days")).alias("hedge_relief_per_dollar"),
    ).sort(keys)


def pool_liquidity(daily: pl.DataFrame) -> pl.DataFrame:
    """Hedge margin outstanding over trading loans, book level per close: peak and averages."""
    book = daily.group_by("label", "date").agg(pl.col("m_out").sum(), pl.col("d_trade").sum(), pl.col("dt").max())
    book = (book.filter(pl.col("d_trade") > 0).with_columns((pl.col("m_out") / pl.col("d_trade")).alias("ratio"))
            .sort("label", "date"))
    return book.group_by("label", maintain_order=True).agg(
        pl.col("ratio").max().alias("margin_over_loans_peak"),
        ((pl.col("ratio") * pl.col("dt")).sum() / pl.col("dt").sum()).alias("margin_over_loans_avg_time"),
        pl.col("ratio").filter(pl.col("m_out") > 0).mean().alias("margin_over_loans_avg_hedged_nights"),
        pl.col("date").filter((pl.col("ratio") == pl.col("ratio").max()) & (pl.col("ratio") > 0)).first()
        .alias("peak_date"),                    # the first date of the peak; none when no hedge was ever held
        (pl.col("m_out") > 0).sum().alias("hedged_nights")).sort("label")


def yearly(ev: pl.DataFrame, daily: pl.DataFrame) -> pl.DataFrame:
    """(label, year): bad debt and loan-years, the blocks of the bootstrap."""
    bd = (ev.filter(pl.col("kind") == "liquidation").group_by("label", pl.col("date").dt.year().alias("year"))
          .agg(pl.col("bad_debt").sum().alias("bad_debt_usd")))
    ly = daily.group_by("label", pl.col("date").dt.year().alias("year")).agg(
        ((pl.col("d_trade") * pl.col("dt")).sum() / 365).alias("loan_years"))
    return ly.join(bd, on=["label", "year"], how="left").with_columns(pl.col("bad_debt_usd").fill_null(0.0)).sort(
        "label", "year")


def bootstrap(yr: pl.DataFrame, labels: list[str], pairs: list[tuple[str, str]], b: int = BOOT_B,
              seed: int = BOOT_SEED) -> tuple[pl.DataFrame, pl.DataFrame]:
    """Block bootstrap over calendar years, the same resampled years for every label (paired).

    Returns (per label: rate and 95% interval, bad debt per loan-year; per pair: difference and interval, and
    whether zero lies inside)."""
    years = sorted(yr["year"].unique().to_list())
    mat_bd = np.zeros((len(labels), len(years)))
    mat_ly = np.zeros((len(labels), len(years)))
    for i, lab in enumerate(labels):
        d = {r["year"]: r for r in yr.filter(pl.col("label") == lab).iter_rows(named=True)}
        for j, y in enumerate(years):
            mat_bd[i, j] = d[y]["bad_debt_usd"] if y in d else 0.0
            mat_ly[i, j] = d[y]["loan_years"] if y in d else 0.0
    rng = np.random.default_rng(seed)
    idx = rng.integers(0, len(years), size=(b, len(years)))
    rates = mat_bd[:, idx].sum(axis=2) / mat_ly[:, idx].sum(axis=2)      # (labels, b)
    point = mat_bd.sum(axis=1) / mat_ly.sum(axis=1)
    per = pl.DataFrame({"label": labels, "bad_debt_per_loan_year": point,
                        "ci95_lo": np.quantile(rates, 0.025, axis=1), "ci95_hi": np.quantile(rates, 0.975, axis=1),
                        "years": [len(years)] * len(labels)})
    pos = {lab: i for i, lab in enumerate(labels)}
    rows = []
    for x, y in pairs:
        diff = rates[pos[x]] - rates[pos[y]]
        lo, hi = float(np.quantile(diff, 0.025)), float(np.quantile(diff, 0.975))
        rows.append({"pair": f"{x} - {y}", "difference": float(point[pos[x]] - point[pos[y]]), "ci95_lo": lo,
                     "ci95_hi": hi, "share_of_resamples_below_zero": float((diff < 0).mean()),
                     "distinguishable": not (lo <= 0.0 <= hi)})
    return per, pl.DataFrame(rows)


def book_loans_by_date(daily: pl.DataFrame) -> pl.DataFrame:
    return daily.group_by("label", "date").agg(pl.col("d_trade").sum().alias("book_loans"))


def worst_events(ev: pl.DataFrame, daily: pl.DataFrame, gaps: pl.DataFrame, n: int = 10) -> pl.DataFrame:
    """The n largest bad-debt events per label, with the gap of the day and what happened at the previous close.

    gaps: (account-free) token, date, gap, ret_oc, interval_type, scheduled."""
    bad = ev.filter((pl.col("kind") == "liquidation") & (pl.col("bad_debt") > 0))
    prev_book = (book_loans_by_date(daily).sort("label", "date")
                 .with_columns(pl.col("date").shift(-1).over("label").alias("next_date")))
    out = []
    for (lab,), d in bad.group_by(["label"], maintain_order=True):
        top = d.sort("bad_debt", descending=True).head(n)
        for r in top.iter_rows(named=True):
            acc_ev = ev.filter((pl.col("label") == lab) & (pl.col("account") == r["account"]))
            before = acc_ev.filter((pl.col("t") == r["t"] - 1) & (pl.col("phase") == "close")
                                   if r["phase"] == "open" else (pl.col("t") == r["t"]) & (pl.col("phase") == "close")
                                   & (pl.col("kind") != "liquidation"))
            same = acc_ev.filter((pl.col("t") == r["t"]) & (pl.col("kind") == "short_liquidated"))
            what = [k for k in before["kind"].to_list() if k not in ("interest", "funding")]
            if same.height:
                what.append("short_liquidated")
            toks = r["account"].split("+")
            gp = gaps.filter(pl.col("token").is_in(toks) & (pl.col("date") == r["date"]))
            book = prev_book.filter((pl.col("label") == lab) & (pl.col("next_date") == r["date"]))
            bl = float(book["book_loans"][0]) if book.height else float("nan")
            out.append({"label": lab, "date": r["date"], "account": r["account"], "phase": r["phase"],
                        "reason": r["reason"], "bad_debt_usd": r["bad_debt"], "writeoff_usd": r["writeoff"],
                        "shortfall_usd": r["shortfall"], "debt_before_usd": r["d_before"],
                        "collateral_before_usd": r["v_before"],
                        "bad_debt_over_account_loan": r["bad_debt"] / r["d_before"] if r["d_before"] else None,
                        "bad_debt_over_book_loans": r["bad_debt"] / bl if bl == bl and bl > 0 else None,
                        "gap": ";".join(f"{t} {g:+.1%} {it}{' earnings' if s else ''}" for t, g, it, s in
                                        gp.select("token", "gap", "interval_type", "scheduled").iter_rows())
                        if r["phase"] == "open" else
                        ";".join(f"{t} session {x:+.1%}" for t, x in gp.select("token", "ret_oc").iter_rows()),
                        "before": ",".join(what) or "nothing"})
    return pl.DataFrame(out).sort("label", "bad_debt_usd", descending=[False, True]) if out else pl.DataFrame()


def episode(accounts: dict[str, Account], day: date) -> pl.DataFrame:
    """Rows of one named episode from fresh accounts (runner.run_episode): label -> Account.

    State after the previous close (trading debt and hedge margin over collateral, the action taken), the gap, the
    outcome at the open of `day` and the collateral kept after it (as a share of the $50k brought)."""
    rows = []
    for lab, acc in accounts.items():
        p = acc.paths[0]
        i = p.dates.index(day)
        rec = {d["t"]: d for d in acc.daily}
        prev = rec.get(i - 1)
        ev_close = [e for e in acc.events if e["t"] == i - 1 and e["phase"] == "close"]
        ev_open = [e for e in acc.events if e["t"] == i and e["phase"] == "open" and e["kind"] != "interest"]
        liq_c = [e for e in ev_close if e["kind"] == "liquidation"]
        hed = [e for e in ev_close if e["kind"] == "hedge"]     # regime P may grow twice: the last one counts
        liq_o = [e for e in ev_open if e["kind"] == "liquidation"]
        after = rec.get(i)
        rows.append({
            "label": lab, "account": p.token,
            "debt_over_collateral_open_prev": None,
            "trading_debt_over_collateral_after_prev_close": (prev["d_trade"] / prev["v"]) if prev and prev["v"]
            else None,
            "hedge_margin_over_collateral": (prev["m_out"] / prev["v"]) if prev and prev["v"] else None,
            "prev_close_action": ",".join(e["kind"] + (f":{e['reason']}" if "reason" in e else "")
                                          for e in ev_close) or "none",
            "sold_at_prev_close_usd": sum(e["seized"] for e in liq_c),
            "hedge_frac": hed[-1]["frac"] if hed else 0.0,
            "gap": float(p.gap[i]),
            "open_outcome": ",".join(e["kind"] for e in ev_open) or "none",
            "seized_at_open_usd": sum(e["seized"] for e in liq_o),
            "bad_debt_usd": sum(e["bad_debt"] for e in liq_o) + sum(e["bad_debt"] for e in liq_c),
            "short_liquidated": any(e["kind"] == "short_liquidated" for e in ev_open),
            "collateral_after_open_close_usd": after["v"] if after else 0.0,
        })
    return pl.DataFrame(rows).drop("debt_over_collateral_open_prev")
