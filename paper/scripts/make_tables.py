"""Generate every number and table of the working paper from the risk package's committed outputs.

Reads only files under `risk/` (the calibration's `risk-params.json`, the backtest's CSV files, the gap statistics
and the exit-cost inputs) and writes LaTeX into `paper/generated/`. Nothing in the paper's text is typed by hand
when it can come from here.

Before writing anything it re-derives the published weight table from the published components with the formulas
the paper states (section "Model"), cell by cell and layer by layer, and stops on the first difference. So a
formula in the paper that drifts from the calibration code fails this script, not a reader.

It also stops when a statement the paper makes in words about the backtest (which differences are distinguishable,
when the hedge triggers, that the program's rule draws no hedge relief while its hedges stay on, the comparisons of
the limits) no longer holds on the backtest outputs (`require`).

Usage (stdlib only, any Python 3.11+):
    python3 paper/scripts/make_tables.py            # write paper/generated/
    python3 paper/scripts/make_tables.py --check    # exit 1 if paper/generated/ is not what the inputs give
"""

from __future__ import annotations

import argparse
import csv
import hashlib
import json
import math
import re
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable, Iterable

PAPER = Path(__file__).resolve().parents[1]
REPO = PAPER.parent
RISK = REPO / "risk"
OUT = RISK / "out"
BT = OUT / "backtest"
INPUTS = RISK / "inputs"
GENERATED = PAPER / "generated"

BPS = 10_000
ROWS = ("OPEN", "EXTENDED", "NIGHT", "WEEKEND", "EVENT")
WEEKDAY = ("OPEN", "EXTENDED", "NIGHT")
LEVELS = ("initial", "maintenance")
COMPUTED_LAYERS = ("model", "floor", "kappa")
TOKEN_PATH_ADD = 50 / BPS
# Worst cost rate of trading one lot in `rebalance_hedge` (program `hedge.rs`: slippage cap 100 bps, rebalance fee
# 0, Phoenix taker allowance 10 bps, the values the program's tests and the launch runbook use). The target search
# is exact when hedging a dollar gains more initial credit than this in every row.
HEDGE_COST_BPS = 110
# Hours of the two intervals the square-root-of-time rule would scale between: weekday night 16:00 to 09:30
# (17.5 h) and weekend Friday 16:00 to Monday 09:30 (65.5 h).
OVERNIGHT_HOURS = 17.5
WEEKEND_HOURS = 65.5

# Tokens shown in the main text's weight table (all listed tokens are in the appendix).
EXCERPT = ("NVDAx", "TSLAx", "SPYx", "QQQx", "AAPLx", "SPCX-BP", "ANT-BP")
DECOMPOSED = ("NVDAx", "SPYx")
MARKETS_SHOWN_ORDER = ("NVDA", "TSLA", "SPY", "QQQ", "AAPL", "GOOGL", "META", "MU", "CRCL", "SPCX", "ANT")


class GenerationError(RuntimeError):
    """An input is missing or inconsistent, or a formula of the paper does not reproduce the published table."""


# --------------------------------------------------------------------------------------------------- reading


def read_json(path: Path) -> Any:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError as error:
        raise GenerationError(f"missing input {path.relative_to(REPO)}") from error


def read_csv(path: Path) -> list[dict[str, str]]:
    try:
        with path.open(newline="", encoding="utf-8") as handle:
            return list(csv.DictReader(handle))
    except FileNotFoundError as error:
        raise GenerationError(f"missing input {path.relative_to(REPO)}") from error


def by_key(rows: Iterable[dict[str, str]], key: str) -> dict[str, dict[str, str]]:
    out: dict[str, dict[str, str]] = {}
    for row in rows:
        if row[key] in out:
            raise GenerationError(f"duplicate {key} {row[key]!r}")
        out[row[key]] = row
    return out


def markdown_table(path: Path, heading: str) -> list[dict[str, str]]:
    """The first pipe table after a `## heading` line of a generated Markdown file, as dicts."""
    lines = path.read_text(encoding="utf-8").splitlines()
    try:
        start = lines.index(f"## {heading}")
    except ValueError as error:
        raise GenerationError(f"no section {heading!r} in {path.relative_to(REPO)}") from error
    section = lines[start + 1:]
    end = next((i for i, ln in enumerate(section) if ln.startswith("## ")), len(section))
    table = [ln for ln in section[:end] if ln.startswith("|")]
    if len(table) < 3:
        raise GenerationError(f"section {heading!r} of {path.relative_to(REPO)} has no table")
    header = [c.strip() for c in table[0].strip("|").split("|")]
    rows = []
    for ln in table[2:]:
        cells = [c.strip() for c in ln.strip("|").split("|")]
        rows.append(dict(zip(header, cells, strict=True)))
    return rows


def md_number(text: str) -> float:
    return float(text.replace(",", ""))


def f(row: dict[str, str], key: str) -> float:
    value = row[key]
    if value in ("", "NaN"):
        raise GenerationError(f"empty {key} in {row}")
    return float(value)


# --------------------------------------------------------------------------------------------------- formatting


def thousands(n: float, digits: int = 0) -> str:
    return f"{n:,.{digits}f}"


def pct(x: float, digits: int = 3) -> str:
    return f"{x * 100:.{digits}f}\\%"


def pct_plain(x: float, digits: int = 1) -> str:
    return f"{x * 100:.{digits}f}"


def usd(x: float) -> str:
    return f"\\${x:,.0f}"


def tex_escape(text: str) -> str:
    return (text.replace("\\", "\\textbackslash{}").replace("&", "\\&").replace("%", "\\%")
            .replace("$", "\\$").replace("#", "\\#").replace("_", "\\_").replace("{", "\\{")
            .replace("}", "\\}").replace("~", "\\textasciitilde{}").replace("^", "\\textasciicircum{}"))


def tok(name: str) -> str:
    return f"\\tok{{{tex_escape(name)}}}"


MACRO_NAME = re.compile(r"^[A-Za-z]+$")


class Macros:
    """Collects `\\newcommand` definitions; every name is letters only and defined once."""

    def __init__(self) -> None:
        self.items: dict[str, str] = {}

    def __setitem__(self, name: str, value: str | int) -> None:
        if not MACRO_NAME.match(name):
            raise GenerationError(f"macro name {name!r} is not letters only")
        if name in self.items:
            raise GenerationError(f"macro {name} defined twice")
        self.items[name] = str(value)

    def render(self) -> str:
        body = "\n".join(f"\\newcommand{{\\{k}}}{{{v}}}" for k, v in sorted(self.items.items()))
        return f"% Generated by paper/scripts/make_tables.py. Do not edit.\n{body}\n"


def table(spec: str, header: list[str], rows: list[list[str]], groups: list[int] | None = None) -> str:
    """A booktabs tabular; `groups` lists row indexes before which a \\midrule goes."""
    out = [f"\\begin{{tabular}}{{{spec}}}", "\\toprule", " & ".join(header) + " \\\\", "\\midrule"]
    for i, row in enumerate(rows):
        if groups and i in groups and i != 0:
            out.append("\\midrule")
        out.append(" & ".join(row) + " \\\\")
    out += ["\\bottomrule", "\\end{tabular}"]
    return "% Generated by paper/scripts/make_tables.py. Do not edit.\n" + "\n".join(out) + "\n"


# --------------------------------------------------------------------------------------------------- calibration


def risk_to_weight(risk: float) -> int:
    """The calibration's rounding (`calibrate.risk_to_weight`): risk rounded up to a whole bp, floor 0."""
    if not math.isfinite(risk) or risk < 0:
        raise GenerationError(f"invalid risk {risk}")
    return max(BPS - math.ceil(risk * BPS), 0)


def hedged_haircut(h0: float, u: float) -> tuple[float, float]:
    """(haircut, shortfall) of the hedged slice: w_h = (1 - h0 - U) / (1 - U), floor 0."""
    w = max(0.0, (1 - h0 - u) / (1 - u)) if u < 1 else 0.0
    return 1 - w, (1 - w) - h0


@dataclass(frozen=True)
class Cell:
    haircut: float
    weight: int
    path: str


def derive_tables(asset: dict[str, Any], comp: dict[str, Any], policy: dict[str, Any],
                  max_leverage: float) -> dict[str, Any]:
    """Re-derive the model, floor and kappa layers of one token from its float components (paper, section 3).

    The band is 1 / max leverage exactly, as in the calibration; the hashed `band_bps` is that figure rounded up.
    """
    exit_after: dict[str, str] = policy["exit_after"]
    ku_pol = {lvl: policy["kappa_unhedged_bps"][lvl] / BPS for lvl in LEVELS}
    kh_pol = {lvl: policy["kappa_hedged_bps"][lvl] / BPS for lvl in LEVELS}
    T = asset["liq_bonus_bps"] / BPS
    band = 1.0 / max_leverage
    if math.ceil(band * BPS - 1e-9) != asset["band_bps"]:
        raise GenerationError(f"{asset['token']}: band {asset['band_bps']} bps is not 1 / {max_leverage}")
    beta = comp["beta"]
    lam_rt = comp["lambda_round_trip"]
    lam_tok = comp["lambda_token"]
    lam_perp = comp["lambda_perp"]
    if comp["liq_bonus_bps"] != asset["liq_bonus_bps"]:
        raise GenerationError(f"{asset['token']}: bonus differs between hashed and float components")
    layers: dict[str, Any] = {}
    for layer in COMPUTED_LAYERS:
        R = comp["R"][layer]
        U = comp["U"][layer]
        ku = ku_pol if layer == "kappa" else {lvl: 0.0 for lvl in LEVELS}
        kh = kh_pol if layer == "kappa" else {lvl: 0.0 for lvl in LEVELS}
        rows: dict[str, Any] = {}
        for row in ROWS:
            tiers = []
            for k in range(3):
                pair = {}
                for lvl in LEVELS:
                    # Same order of additions as the calibration, so the floats are bit-identical.
                    if row in WEEKDAY:
                        perp_h = R[row][lvl] + lam_perp[row][k] + beta + T + ku[lvl]
                        h, path = perp_h, "perp"
                        if row == "OPEN":
                            tok_h = R[row][lvl] + max(T, lam_tok[k] + TOKEN_PATH_ADD) + ku[lvl]
                            if tok_h < perp_h:
                                h, path = tok_h, "token"
                    else:
                        h = R[row][lvl] + lam_perp[exit_after[row]][k] + beta + T + ku[lvl]
                        path = f"perp in {exit_after[row]}"
                    pair[lvl] = Cell(h, risk_to_weight(h), path)
                tiers.append(pair)
            hedged = {}
            for lvl in LEVELS:
                u = U[row][lvl] + (band if row == "WEEKEND" else 0.0)
                h0 = beta + lam_rt + T + kh[lvl]
                h, shortfall = hedged_haircut(h0, u)
                hedged[lvl] = Cell(h, risk_to_weight(h), f"u={u!r} shortfall={shortfall!r}")
            rows[row] = {"tiers": tiers, "hedged": hedged}
        layers[layer] = rows
    return layers


def equalise_weekday(rows: dict[str, Any]) -> dict[str, dict[str, Any]]:
    """Final table: OPEN, EXTENDED and NIGHT take the cellwise minimum of the three (paper, section 5)."""
    out = {row: {"tiers": [{lvl: rows[row]["tiers"][k][lvl].weight for lvl in LEVELS} for k in range(3)],
                 "hedged": {lvl: rows[row]["hedged"][lvl].weight for lvl in LEVELS}} for row in ROWS}
    for k in range(3):
        for lvl in LEVELS:
            low = min(out[r]["tiers"][k][lvl] for r in WEEKDAY)
            for r in WEEKDAY:
                out[r]["tiers"][k][lvl] = low
    for lvl in LEVELS:
        low = min(out[r]["hedged"][lvl] for r in WEEKDAY)
        for r in WEEKDAY:
            out[r]["hedged"][lvl] = low
    return out


def published_rows(table_json: dict[str, Any]) -> dict[str, dict[str, Any]]:
    return {r["row"]: {"tiers": r["tiers"], "hedged": r["hedged"]} for r in table_json["rows"]}


def verify_calibration(params: dict[str, Any]) -> dict[str, dict[str, Any]]:
    """Check every published cell against the paper's formulas; returns the derived layers per listed token."""
    hashed, unhashed = params["hashed"], params["unhashed"]
    policy = hashed["policy"]
    leverage = {r["symbol"]: float(r["max_leverage"]) for r in read_csv(INPUTS / "perp_markets.csv")}
    derived: dict[str, dict[str, Any]] = {}
    checked = 0
    for asset in hashed["assets"]:
        name = asset["token"]
        if asset["listed"] != "true":
            if "weight_table" in asset:
                raise GenerationError(f"{name}: unlisted token carries a weight table")
            continue
        comp = unhashed["components_float"][name]
        layers = derive_tables(asset, comp, policy, leverage[asset["perp"]])
        for layer in COMPUTED_LAYERS:
            published = published_rows(unhashed["layers"][name][layer])
            floats = comp["haircuts"][layer]
            for row in ROWS:
                for k in range(3):
                    for lvl in LEVELS:
                        cell = layers[layer][row]["tiers"][k][lvl]
                        want = published[row]["tiers"][k][lvl]
                        if cell.weight != want:
                            raise GenerationError(f"{name} {layer} {row} tier{k} {lvl}: formula gives "
                                                  f"{cell.weight}, published {want}")
                        if row == "OPEN" and layer == "kappa":
                            if floats["OPEN"]["tiers"][k][lvl]["path"] != cell.path:
                                raise GenerationError(f"{name} OPEN tier{k} {lvl}: path differs")
                        checked += 1
                for lvl in LEVELS:
                    cell = layers[layer][row]["hedged"][lvl]
                    want = published[row]["hedged"][lvl]
                    if cell.weight != want:
                        raise GenerationError(f"{name} {layer} {row} hedged {lvl}: formula gives {cell.weight},"
                                              f" published {want}")
                    if not math.isclose(cell.haircut, floats[row]["hedged"][lvl]["haircut"], rel_tol=0,
                                        abs_tol=1e-12):
                        raise GenerationError(f"{name} {layer} {row} hedged {lvl}: float haircut differs")
                    checked += 1
                    if layer == "kappa":
                        # Margin of the short (paper 3.4): Phoenix maintenance 1/(2 lev) + band on WEEKEND + U.
                        lev = leverage[asset["perp"]]
                        margin = 0.5 / lev + (1.0 / lev if row == "WEEKEND" else 0.0) + comp["U"]["kappa"][row][lvl]
                        if not math.isclose(margin, floats[row]["hedged"][lvl]["hedge_margin"], rel_tol=0,
                                            abs_tol=1e-12):
                            raise GenerationError(f"{name} {row} {lvl}: hedge margin formula differs")
                        if math.ceil(margin * BPS) != asset["components_bps"][row]["hedge_margin"][lvl]:
                            raise GenerationError(f"{name} {row} {lvl}: published hedge margin differs")
                        checked += 1
        final = equalise_weekday(layers["kappa"])
        for source, table_json in (("hashed", asset["weight_table"]),
                                   ("unhashed final", unhashed["layers"][name]["final"])):
            published = published_rows(table_json)
            for row in ROWS:
                if published[row]["tiers"] != final[row]["tiers"] or published[row]["hedged"] != final[row]["hedged"]:
                    raise GenerationError(f"{name} {row}: equalised table differs from the {source} table")
                checked += 1
        derived[name] = {"layers": layers, "final": final}
    if checked == 0:
        raise GenerationError("no listed token to check")
    return derived


# --------------------------------------------------------------------------------------------------- sections


def calibration_outputs(params: dict[str, Any], derived: dict[str, Any], m: Macros) -> dict[str, str]:
    hashed = params["hashed"]
    policy = hashed["policy"]
    assets = {a["token"]: a for a in hashed["assets"]}
    listed = [a for a in hashed["assets"] if a["listed"] == "true"]
    unlisted = [a for a in hashed["assets"] if a["listed"] != "true"]

    m["ParamsHash"] = params["hash"]["hex"]
    m["ParamsHashShort"] = params["hash"]["hex"][:8]
    m["ParamsVersion"] = hashed["params_version"]
    m["ParamsFormat"] = tex_escape(hashed["format"])
    m["CalibrationDate"] = hashed["calibration_date"]
    m["LevelInit"] = f"{hashed['levels_bps']['initial'] / 100:g}"
    m["LevelMaint"] = f"{hashed['levels_bps']['maintenance'] / 100:g}"
    m["WholeLevelInit"] = f"{hashed['whole_interval_levels_bps']['initial'] / 100:g}"
    m["WholeLevelMaint"] = f"{hashed['whole_interval_levels_bps']['maintenance'] / 100:g}"
    m["ReactionMinutes"] = hashed["reaction_minutes"]
    m["KappaUInit"] = policy["kappa_unhedged_bps"]["initial"]
    m["KappaUMaint"] = policy["kappa_unhedged_bps"]["maintenance"]
    m["KappaHInit"] = policy["kappa_hedged_bps"]["initial"]
    m["KappaHMaint"] = policy["kappa_hedged_bps"]["maintenance"]
    m["ListingMaxBps"] = policy["listing"]["max_cost_bps"]
    m["ListingSize"] = usd(policy["listing"]["size_usd"])
    m["BonusAddBps"] = policy["liq_bonus"]["add_bps"]
    m["BonusCapBps"] = policy["liq_bonus"]["cap_bps"]
    thresholds = [t / 1e6 for t in hashed["size_thresholds_usd"]]
    m["TierOne"] = usd(thresholds[0])
    m["TierTwo"] = usd(thresholds[1])
    m["NTokensTested"] = len(hashed["assets"])
    m["NTokensListed"] = len(listed)
    m["UnlistedTokens"] = ", ".join(tok(a["token"]) for a in unlisted) or "none"
    window = hashed["data_window"]
    m["GapsFirst"], m["GapsLast"] = window["gaps_first"], window["gaps_last"]
    m["PhoenixFirst"] = window["phoenix_first_utc"][:10]
    m["PhoenixLast"] = window["phoenix_last_utc"][:10]
    m["FiveMinFirst"], m["FiveMinLast"] = window["yahoo_5m_first"], window["yahoo_5m_last"]
    m["NInputFiles"] = len(hashed["inputs"]) if isinstance(hashed["inputs"], (list, dict)) else "?"

    # Which weekday row binds, and the unequalised spread it hides.
    open_binds = [a["token"] for a in listed if set(a["weekday_binding_rows"].values() if isinstance(
        a["weekday_binding_rows"], dict) else a["weekday_binding_rows"]) == {"OPEN"}]
    m["NOpenBindsAll"] = len(open_binds)
    nv = derived["NVDAx"]["layers"]["kappa"]
    m["NvdaOpenInitUneq"] = thousands(nv["OPEN"]["tiers"][0]["initial"].weight)
    m["NvdaExtInitUneq"] = thousands(nv["EXTENDED"]["tiers"][0]["initial"].weight)
    m["NvdaNightInitUneq"] = thousands(nv["NIGHT"]["tiers"][0]["initial"].weight)

    # Hedge margin over an earnings night, initial level.
    for name, macro in (("NVDAx", "NvdaEventMargin"), ("SPCX-BP", "SpcxEventMargin")):
        m[macro] = thousands(assets[name]["components_bps"]["EVENT"]["hedge_margin"]["initial"])
    m["NvdaSigma"] = thousands(assets["NVDAx"]["sigma_daily_bps_e2"] / 100)
    cf = params["unhashed"]["components_float"]["NVDAx"]
    r_ev = cf["R"]["kappa"]["EVENT"]["initial"]
    c_ev = cf["lambda_perp"][policy["exit_after"]["EVENT"]][0] + cf["beta"]
    t_ev = assets["NVDAx"]["liq_bonus_bps"] / BPS
    exact = (1 - r_ev) * (1 - c_ev) / (1 + t_ev)
    additive = 1 - r_ev - c_ev - t_ev
    if exact < additive:
        raise GenerationError("the additive haircut is not conservative on NVDAx EVENT")
    m["NvdaEventR"] = f"{r_ev:.2f}"
    m["NvdaEventCT"] = f"{c_ev + t_ev:.3f}"
    m["CrossTermNvdaEvent"] = pct(exact - additive, 1)

    # Final weights, excerpt and full.
    def weight_rows(names: Iterable[str], tiers: tuple[int, ...]) -> tuple[list[list[str]], list[int]]:
        rows, groups = [], []
        for name in names:
            final = derived[name]["final"]
            groups.append(len(rows))
            for row, label in (("OPEN", "weekday"), ("WEEKEND", "\\textsc{weekend}"), ("EVENT", "\\textsc{event}")):
                cells = [tok(name) if row == "OPEN" else "", label]
                for k in tiers:
                    pair = final[row]["tiers"][k]
                    cells.append(f"{thousands(pair['initial'])} / {thousands(pair['maintenance'])}")
                h = final[row]["hedged"]
                cells.append(f"{thousands(h['initial'])} / {thousands(h['maintenance'])}")
                rows.append(cells)
        return rows, groups

    rows, groups = weight_rows(EXCERPT, (0, 2))
    excerpt = table("llrrr", ["token", "row", "tier 0", "tier 2", "hedged"], rows, groups)
    rows, groups = weight_rows([a["token"] for a in listed], (0, 1, 2))
    full = table("llrrrr", ["token", "row", "tier 0", "tier 1", "tier 2", "hedged"], rows, groups)

    # Decomposition of the initial haircut, tier 0, kappa layer (unequalised), two tokens.
    comp_rows, comp_groups = [], []
    for name in DECOMPOSED:
        asset = assets[name]
        cf = params["unhashed"]["components_float"][name]
        T = asset["liq_bonus_bps"] / BPS
        ku = policy["kappa_unhedged_bps"]["initial"] / BPS
        comp_groups.append(len(comp_rows))
        for row in ROWS:
            cell = derived[name]["layers"]["kappa"][row]["tiers"][0]["initial"]
            R = cf["R"]["kappa"][row]["initial"]
            if cell.path == "token":
                exit_cost = max(T, cf["lambda_token"][0] + TOKEN_PATH_ADD)
                parts = [R, exit_cost, None, None, ku]
                path = "token sale"
            else:
                session = policy["exit_after"].get(row, row)
                parts = [R, cf["lambda_perp"][session][0], cf["beta"], T, ku]
                path = f"perp, {session.lower()}" if row not in WEEKDAY else "perp"
            total = sum(p for p in parts if p is not None)
            if not math.isclose(total, cell.haircut, rel_tol=0, abs_tol=1e-12):
                raise GenerationError(f"{name} {row}: decomposition does not add up")
            comp_rows.append([tok(name) if row == "OPEN" else "", f"\\textsc{{{row.lower()}}}", path]
                             + ["--" if p is None else f"{p * BPS:,.1f}" for p in parts]
                             + [f"{total * BPS:,.1f}", thousands(cell.weight)])
    components = table("lllrrrrrrr", ["token", "row", "exit", "$R$", "$\\lambda$", "$\\beta$", "$T$",
                                       "$\\kappa$", "haircut", "weight"], comp_rows, comp_groups)

    # Listing and liquidation bonus.
    list_rows = []
    for a in hashed["assets"]:
        sale = a.get("token_100k_open_bps")
        bonus = a.get("liq_bonus_bps")
        list_rows.append([tok(a["token"]), tex_escape(a.get("issuer", "--")), tex_escape(a.get("perp", "--")),
                          "--" if sale is None else thousands(sale),
                          "--" if bonus is None else thousands(bonus),
                          "yes" if a["listed"] == "true" else "\\textbf{no}"])
    listing = table("lllrrl", ["token", "issuer", "perp", "\\$100k sale, bps", "$T$, bps", "listed"], list_rows)

    # Monotonicity of the hedge target: hedged minus tier-0 initial weight, worst row.
    mono_rows, n_mono = [], 0
    for a in listed:
        final = derived[a["token"]]["final"]
        gaps = {row: final[row]["hedged"]["initial"] - final[row]["tiers"][0]["initial"] for row in ROWS}
        worst_row = min(gaps, key=lambda r: gaps[r])
        ok = gaps[worst_row] >= HEDGE_COST_BPS
        n_mono += ok
        mono_rows.append([tok(a["token"]), f"\\textsc{{{worst_row.lower()}}}", thousands(gaps[worst_row]),
                          "yes" if ok else "\\textbf{no}"])
    m["HedgeCostBps"] = HEDGE_COST_BPS
    m["NMonotone"] = n_mono
    m["NNotMonotone"] = len(listed) - n_mono
    monotone = table("llrl", ["token", "worst row", "$w_h - w_0$, bps", "exact search"], mono_rows)

    return {"tab_weights_excerpt.tex": excerpt, "tab_weights_full.tex": full, "tab_components.tex": components,
            "tab_listing.tex": listing, "tab_monotone.tex": monotone}


def require_model(condition: bool, claim: str) -> None:
    """Stop when a statement the paper makes in words about the calibration no longer holds on its outputs."""
    if not condition:
        raise GenerationError(f"the paper says {claim!r}, the calibration outputs no longer do")


# Rows whose R the paper reports with its bootstrap interval (the gap rows, initial level).
UNCERTAIN_ROWS = ("WEEKEND", "EVENT")


def model_outputs(params: dict[str, Any], derived: dict[str, Any], m: Macros) -> dict[str, str]:
    """Statements of sections 3 to 5 about the components, their uncertainty and the rally beyond U."""
    hashed, unhashed = params["hashed"], params["unhashed"]
    policy = hashed["policy"]
    assets = {a["token"]: a for a in hashed["assets"]}
    listed = [a for a in hashed["assets"] if a["listed"] == "true"]
    cfs = unhashed["components_float"]
    markets = {r["symbol"]: r for r in read_csv(INPUTS / "perp_markets.csv")}

    # The 50 bps of the OPEN token path is the policy's own figure.
    token_add_bps = round(TOKEN_PATH_ADD * BPS)
    require_model(f"+ {token_add_bps} bps" in policy["open_token_path"], "the token path adds 50 bps")
    m["TokenPathAddBps"] = token_add_bps

    # The standard deviation: a trailing window of N days, the same N for every token that has one.
    windows = {int(found.group(1)) for a in hashed["assets"] if a.get("sigma_rule")
               for found in [re.match(r"own (\d+)-day sd", a["sigma_rule"])] if found}
    if len(windows) != 1:
        raise GenerationError(f"sigma windows differ or are missing: {sorted(windows)}")
    m["SigmaWindowDays"] = windows.pop()

    # Which term dominates (section 5, "How a weight is built"): tier 0, initial level, kappa layer, unequalised.
    def terms(name: str, row: str) -> dict[str, float]:
        cf = cfs[name]
        cell = derived[name]["layers"]["kappa"][row]["tiers"][0]["initial"]
        T = assets[name]["liq_bonus_bps"] / BPS
        ku = policy["kappa_unhedged_bps"]["initial"] / BPS
        R = cf["R"]["kappa"][row]["initial"]
        if cell.path == "token":
            out = {"R": R, "exit": max(T, cf["lambda_token"][0] + TOKEN_PATH_ADD), "kappa": ku}
        else:
            session = policy["exit_after"].get(row, row)
            out = {"R": R, "lambda": cf["lambda_perp"][session][0], "beta": cf["beta"], "T": T, "kappa": ku}
        if not math.isclose(sum(out.values()), cell.haircut, rel_tol=0, abs_tol=1e-12):
            raise GenerationError(f"{name} {row}: the terms do not add up to the haircut")
        return out

    nv = {row: terms("NVDAx", row) for row in ROWS}
    require_model(all(max(t, key=lambda k: t[k]) == "R" for t in nv.values()),
                  "for NVDAx the move R is the largest term on every row")
    m["NvdaWeekendRShare"] = f"{nv['WEEKEND']['R'] / sum(nv['WEEKEND'].values()) * 100:.0f}\\%"
    m["NvdaEventRShare"] = f"{nv['EVENT']['R'] / sum(nv['EVENT'].values()) * 100:.0f}\\%"
    spy = {row: terms("SPYx", row) for row in ROWS}
    require_model(all(spy[row]["kappa"] > spy[row]["R"] for row in WEEKDAY),
                  "for SPYx the policy margin is larger than R on every weekday row")
    spy_share = spy["WEEKEND"]["R"] / sum(spy["WEEKEND"].values())
    require_model(0.4 <= spy_share <= 0.6, "for SPYx R is about half of the weekend haircut")
    m["SpyWeekendRShare"] = f"{spy_share * 100:.0f}\\%"

    # Estimator rules the paper states (section 4): NIGHT never below EXTENDED, initial never below maintenance.
    for a in listed:
        for layer in ("floor", "kappa"):
            R, U = cfs[a["token"]]["R"][layer], cfs[a["token"]]["U"][layer]
            for d in (R, U):
                require_model(all(d["NIGHT"][lvl] >= d["EXTENDED"][lvl] for lvl in LEVELS),
                              "NIGHT is never below EXTENDED")
                require_model(all(d[row]["initial"] >= d[row]["maintenance"] for row in ROWS),
                              "the initial move is never below the maintenance move")

    # Perp exit tiers (section 4): tier 2 is ten times the $100k cost rate. With l1 >= l0 before the fee, the
    # $100k rate is 0.1 l0 + 0.9 l1, so tier 2 is l0 + 9 l1; checked wherever l1 > l0, where no running maximum
    # intervened (where they are equal the raw secant was raised and the $100k rate is not recoverable).
    n_tier = 0
    for a in listed:
        fee = float(markets[a["perp"]]["taker_fee_bps"]) / BPS
        for session, lam in cfs[a["token"]]["lambda_perp"].items():
            l0, l1, l2 = (x - fee for x in lam)
            if l1 > l0 + 1e-12 and l2 < 1 - fee - 1e-12:
                require_model(math.isclose(l2, l0 + 9 * l1, rel_tol=0, abs_tol=1e-9),
                              "the tier-2 perp cost is ten times the $100k cost rate")
                n_tier += 1
    require_model(n_tier > 0, "the tier-2 perp cost is ten times the $100k cost rate")

    # Uncertainty of R (section 5): the bootstrap interval the calibration publishes for the headline tokens.
    boot = unhashed["bootstrap_headline"]
    rows, weekday_rel = [], []
    for name in boot:
        if name not in derived:
            continue
        for row in ROWS:
            for lvl in LEVELS:
                b = boot[name][f"{row}.{lvl}"]
                R = cfs[name]["R"]["kappa"][row][lvl] * BPS
                if abs(b["R_bps"] - R) > 0.051:
                    raise GenerationError(f"{name} {row} {lvl}: bootstrap R {b['R_bps']} is not the component {R}")
                lo, hi = b["sample_R_bps_ci95"]
                if not lo <= b["R_bps"] <= hi:
                    raise GenerationError(f"{name} {row} {lvl}: R outside its own interval")
                if row in WEEKDAY:
                    weekday_rel += [lo / b["R_bps"] - 1, hi / b["R_bps"] - 1]
        for row in UNCERTAIN_ROWS:
            b = boot[name][f"{row}.initial"]
            cell = derived[name]["layers"]["kappa"][row]["tiers"][0]["initial"]
            lo, hi = b["sample_R_bps_ci95"]
            at = [risk_to_weight(max(cell.haircut + (x - b["R_bps"]) / BPS, 0.0)) for x in (hi, lo)]
            own = not b["sample"].startswith(f"gap|{assets[name]['group']}|")
            sample = "own" if own else "group"
            if row == "EVENT" and b["sample"].endswith("closed_long_ex_earn"):
                sample += ", weekend"
            rows.append([tok(name) if row == UNCERTAIN_ROWS[0] else "", f"\\textsc{{{row.lower()}}}",
                         thousands(b["R_bps"], 1), f"[{thousands(lo, 1)}, {thousands(hi, 1)}]",
                         f"{b['method'].replace('gpd', 'GPD')}, {thousands(b['n'])}", sample,
                         thousands(cell.weight), f"{thousands(at[0])} to {thousands(at[1])}"])
            if (name, row) == ("NVDAx", "WEEKEND"):
                m["NvdaWeekendR"] = thousands(b["R_bps"], 1)
                m["NvdaWeekendRLo"], m["NvdaWeekendRHi"] = thousands(lo, 1), thousands(hi, 1)
                m["NvdaWeekendN"] = thousands(b["n"])
                m["NvdaWeekendW"] = thousands(cell.weight)
                m["NvdaWeekendWLo"], m["NvdaWeekendWHi"] = thousands(at[0]), thousands(at[1])
                require_model(b["method"] == "gpd" and own, "NVDAx's weekend R is a GPD fit on its own gaps")
                require_model(1 / b["n"] > 1 - b["level"], "the weekend quantile lies beyond the sample")
    if not rows:
        raise GenerationError("no bootstrap interval for a listed token")
    m["NBootTokens"] = len({r for r in boot if r in derived})
    m["WeekdayIntervalLo"] = f"{min(weekday_rel) * 100:.0f}\\%"
    m["WeekdayIntervalHi"] = f"{max(weekday_rel) * 100:+.0f}\\%"
    uncertainty = table("llrrllrr", ["token", "row", "$R$, bps", "95\\% interval", "estimator, $n$", "sample",
                                      "weight", "weight over the interval"], rows,
                        list(range(0, len(rows), len(UNCERTAIN_ROWS))))

    # A rally beyond U (section 3.4): per dollar of hedged notional the debt is w_h + m; the worst rally leaves
    # the collateral (1 + m - psi)(1 - c - T) with c = beta + lambda_perp of the exit session, so there is no bad
    # debt when 1 - w_h >= psi + (1 + m - psi)(c + T). Checked on every row and level, at the tier-1 exit cost
    # (a position up to the second threshold) and at the tier-2 one.
    def rally_slack(tier: int) -> tuple[list[float], list[float]]:
        slack, psi_max = [], []
        for a in listed:
            cf = cfs[a["token"]]
            T = a["liq_bonus_bps"] / BPS
            final = derived[a["token"]]["final"]
            for row in ROWS:
                c = cf["beta"] + cf["lambda_perp"][policy["exit_after"].get(row, row)][tier]
                for lvl in LEVELS:
                    wh = final[row]["hedged"][lvl] / BPS
                    margin = cf["haircuts"]["kappa"][row]["hedged"][lvl]["hedge_margin"]
                    s = 1 - wh - (1 + margin) * (c + T)
                    slack.append(s)
                    psi_max.append(s / (1 - c - T))
        return slack, psi_max

    slack, psi_max = rally_slack(1)
    require_model(min(slack) >= 0, "a rally beyond U leaves no bad debt at the tier-1 exit cost")
    m["NRallyCells"] = len(slack)
    m["RallySlackMin"] = f"{min(slack) * 100:.2f}"
    m["RallyFeeMax"] = f"{math.floor(min(psi_max) * 1000) / 10:.1f}\\%"
    slack2, _ = rally_slack(2)
    m["RallyFailTierTwo"] = sum(s < 0 for s in slack2)
    require_model(sum(s < 0 for s in slack2) > 0, "at the tier-2 exit cost some cells fail")
    return {"tab_uncertainty.tex": uncertainty}


def data_outputs(m: Macros) -> dict[str, str]:
    universe = read_csv(INPUTS / "universe.csv")
    m["NUnderlyings"] = len(universe)
    z_rows = markdown_table(OUT / "gap_stats.md", "Pooled by group (z units)")
    raw_rows = markdown_table(OUT / "gap_stats.md", "Pooled by group (raw)")
    z = {(r["group"], r["bucket"]): r for r in z_rows}
    raw = {(r["group"], r["bucket"]): r for r in raw_rows}
    buckets = (("overnight_ex_earn", "weekday night"), ("weekend_ex_earn", "weekend"),
               ("holiday_ex_earn", "holiday"), ("earnings", "earnings night"))
    rows = []
    for key, label in buckets:
        zr, rr = z[("single_name", key)], raw[("single_name", key)]
        xi = f"{zr['gpd_xi']} [{zr['gpd_xi_lo']}, {zr['gpd_xi_hi']}]" if zr["gpd_xi"] else "--"
        rows.append([label, thousands(md_number(zr["n"])), zr["q99"], zr["q999"] or "--", zr["es99"], xi,
                     rr["q99"]])
    tails = table("lrrrrrr", ["interval", "$n$", "q99, $z$", "q99.9, $z$", "ES99, $z$", "GPD $\\xi$ [95\\%]",
                              "q99, bps"], rows)
    on_z, we_z = z[("single_name", "overnight_ex_earn")], z[("single_name", "weekend_ex_earn")]
    on_r, we_r = raw[("single_name", "overnight_ex_earn")], raw[("single_name", "weekend_ex_earn")]
    m["NOvernight"] = thousands(md_number(on_z["n"]))
    m["NWeekend"] = thousands(md_number(we_z["n"]))
    m["NEarnings"] = thousands(md_number(z[("single_name", "earnings")]["n"]))
    m["NSingleAll"] = thousands(md_number(z[("single_name", "all")]["n"]))
    m["XiOvernight"], m["XiWeekend"] = on_z["gpd_xi"], we_z["gpd_xi"]
    m["RatioRaw"] = f"{md_number(we_r['q99']) / md_number(on_r['q99']):.2f}"
    m["RatioZ"] = f"{md_number(we_z['q99']) / md_number(on_z['q99']):.2f}"
    m["RatioSqrtTime"] = f"{math.sqrt(WEEKEND_HOURS / OVERNIGHT_HOURS):.2f}"
    m["WeekendHours"], m["OvernightHours"] = f"{WEEKEND_HOURS:g}", f"{OVERNIGHT_HOURS:g}"
    sqrt_ratio = math.sqrt(WEEKEND_HOURS / OVERNIGHT_HOURS)
    raw_ratio = md_number(we_r["q99"]) / md_number(on_r["q99"])
    m["SqrtOverstate"] = f"{(sqrt_ratio / raw_ratio - 1) * 100:.0f}\\%"
    m["QNinetyNineWeekendRaw"] = thousands(-md_number(we_r["q99"]))
    m["QNinetyNineOvernightRaw"] = thousands(-md_number(on_r["q99"]))

    # Perp exit costs at $100k, worst pass, by session.
    costs = read_csv(INPUTS / "exit_costs.csv")
    markets = {r["symbol"]: r for r in read_csv(INPUTS / "perp_markets.csv")}
    cell: dict[tuple[str, str], dict[str, str]] = {}
    for r in costs:
        if r["instrument"] == "perp" and r["size_usd"] == "100000":
            cell[(r["asset"], r["session"])] = r
    rows = []
    night_runs, night_first, impacts = set(), [], {}
    for market in MARKETS_SHOWN_ORDER:
        line = [market, f"{float(markets[market]['max_leverage']):g}\\texttimes"]
        for session in ("OPEN", "EXTENDED", "NIGHT"):
            r = cell.get((market, session))
            line.append("--" if r is None or r["cost_bps"] == "" else f"{float(r['cost_bps']):.1f}")
        night = cell.get((market, "NIGHT"))
        if night is None or night["impact_vs_1k_bps"] == "":
            line.append("--")
        else:
            impacts[market] = float(night["impact_vs_1k_bps"])
            line.append(f"{impacts[market]:.1f}")
            night_runs.add(int(night["n_runs"]))
            night_first.append(night["first_utc"])
        weekend = cell.get((market, "WEEKEND"))
        if weekend is not None and weekend["cost_bps"] != "":
            raise GenerationError(f"{market}: a weekend cost exists; the paper says weekend depth is unmeasured")
        rows.append(line)
    exits = table("lrrrrr", ["perp", "leverage", "\\textsc{open}", "\\textsc{extended}", "\\textsc{night}",
                             "night, \\$1k to \\$100k"], rows)
    m["NPerpMarkets"] = len(markets)
    quoted = [float(cell[(mk, "NIGHT")]["cost_bps"]) for mk in ("NVDA", "SPY", "TSLA")]
    m["NightCostLo"], m["NightCostHi"] = f"{min(quoted):.0f}", f"{max(quoted):.0f}"
    others = sorted(v for k, v in impacts.items() if k != "CRCL")
    m["NightImpactLo"], m["NightImpactHi"] = f"{others[0]:.0f}", f"{others[-1]:.0f}"
    m["NightImpactCrcl"] = f"{impacts['CRCL']:.0f}"
    m["NNightMarkets"] = len(impacts)
    if len(night_runs) != 1:
        raise GenerationError(f"night passes differ across markets: {sorted(night_runs)}")
    m["NightPasses"] = night_runs.pop()
    m["NightFirstUTC"] = min(night_first)[:16].replace("T", " ")
    m["TakerFeeBps"] = f"{float(markets['NVDA']['taker_fee_bps']):g}"
    return {"tab_tails.tex": tails, "tab_exit_perp.tex": exits}


WEEKEND_EVIDENCE = REPO / "evidence" / "weekend-20261205" / "analysis.json"
WEEKEND_MARKET = "TSLA"


def require_evidence(condition: bool, claim: str) -> None:
    """Stop when a statement the paper makes about the weekend evidence no longer holds on its analysis."""
    if not condition:
        raise GenerationError(f"the paper says {claim!r}, the weekend evidence no longer does")


def weekend_outputs(m: Macros, analysis: dict[str, Any] | None = None) -> None:
    """The read-only measurement of the weekend of 5 to 7 Dec 2026 (sections 1, 4 and 7), from its analysis file."""
    a = read_json(WEEKEND_EVIDENCE) if analysis is None else analysis
    passes = a["passes"]
    weekend = [p for p in passes if p["session"] == "WEEKEND"]
    if not weekend:
        raise GenerationError("no weekend pass in the weekend evidence")
    require_evidence(all(mk["internal"] for p in weekend for mk in p["markets"].values()),
            "every weekend pass was priced on Phoenix's internal band")
    tsla = [p["markets"][WEEKEND_MARKET] for p in weekend if WEEKEND_MARKET in p["markets"]]
    radius = {mk["band_bps"] for mk in tsla}
    if len(radius) != 1:
        raise GenerationError(f"{WEEKEND_MARKET} band radius varies: {sorted(radius)}")
    dev = sorted(abs(mk["mark_vs_last_known_index_bps"]) for mk in tsla)
    cost = sorted(mk["sell_100000_cost_bps"] for mk in tsla)

    def median(v: list[float]) -> float:
        k = len(v)
        return v[k // 2] if k % 2 else (v[k // 2 - 1] + v[k // 2]) / 2

    require_evidence(max(dev) < next(iter(radius)), "the mark stayed inside the band")
    markets = sorted({s for p in passes for s in p["markets"]})
    filled = [s for s in markets if all(p["markets"][s][f"{side}_100000_filled"] == 1.0 for p in passes
                                         if s in p["markets"] for side in ("sell", "buy"))]
    m["NWeekendPasses"] = len(weekend)
    m["NMeasurePasses"] = len(passes)
    m["WeekendFirstPassET"] = tex_escape(weekend[0]["et"])
    m["WeekendBandBps"] = next(iter(radius))
    m["WeekendDevMedian"], m["WeekendDevWorst"] = f"{median(dev):.0f}", f"{max(dev):.0f}"
    m["WeekendCostMedian"], m["WeekendCostWorst"] = f"{median(cost):.0f}", f"{max(cost):.0f}"
    m["WeekendFilledMarkets"], m["WeekendMarkets"] = len(filled), len(markets)


def rate(x: float) -> str:
    """A rate in percent with three significant figures (0.453, 0.0398, 1.57); zero is "0"."""
    v = x * 100
    if v == 0:
        return "0"
    digits = max(0, 2 - math.floor(math.log10(abs(v))))
    return f"{v:.{digits}f}"


def signed_rate(x: float) -> str:
    """A difference in percent with a sign: three decimals, or two significant figures below 0.01."""
    v = x * 100
    if v == 0:
        return "0"
    digits = 3 if abs(v) >= 0.01 else 1 - math.floor(math.log10(abs(v)))
    return f"{v:+.{digits}f}"


def require(condition: bool, claim: str) -> None:
    """Stop when a statement the paper makes in words no longer holds on the inputs."""
    if not condition:
        raise GenerationError(f"the paper says {claim!r}, the backtest outputs no longer do")


def rally_threshold(w: float, w_hedged: float) -> float:
    """Hedge ratio H / V above which a rally lowers the restoring excess (paper, section 6).

    Over a move x the excess changes by x (w V - H) + x H (w_hedged - w) = x (w V - H (1 + w - w_hedged)),
    which is negative for x > 0 exactly when H / V > w / (w + 1 - w_hedged).
    """
    if not (0 <= w <= 1 and 0 <= w_hedged <= 1):
        raise GenerationError(f"weights out of range: {w}, {w_hedged}")
    return w / (w + 1 - w_hedged)


# Regimes of the backtest outputs (`risk/out/backtest/`), the name the paper gives them, and the macro key.
# C is `C_prog`, the program's rule of 3 December (no borrowing power from a keeper's hedge).
REGIMES = (
    ("A", "A, flat, matched to C", "A"),
    ("A_asset", "A, flat per asset", "Aasset"),
    ("B", "B, sessions, no hedge", "B"),
    ("C_maint", "C\\textsubscript{spec}, hedge to maintenance", "Cspec"),
    ("C_prog", "\\textbf{C, the rule that ships}", "C"),
    ("C_prog_p0", "C, keeper never misses", "Czero"),
    ("C_prog_relief", "C\\textsubscript{relief}, superseded", "Crelief"),
    ("A_relief", "A\\textsubscript{relief}, flat, matched to C\\textsubscript{relief}", "Arelief"),
    ("C_prog_floor50", "C\\textsubscript{floor}, owner's 50\\% floor", "Cfloor"),
)
REGIME_GROUPS = [3, 6]

# Pairs of section 00.7 of docs/backtest.md, in its order.
PAIRS = (
    ("C_prog|max - A|max", "C $-$ A", "DiffCA"),
    ("C_prog|max - A_asset|max", "C $-$ A per asset", "DiffCAasset"),
    ("C_prog|max - B|max", "C $-$ B", "DiffCB"),
    ("C_prog|max - C_maint|max", "C $-$ C\\textsubscript{spec}", "DiffCCspec"),
    ("C_prog|max - C_prog_relief|max", "C $-$ C\\textsubscript{relief}", "DiffCCrelief"),
    ("C_prog_p0|max - B|max", "C $-$ B, no keeper miss", "DiffCzeroB"),
    ("C_prog_p0|max - C_maint_p0|max", "C $-$ C\\textsubscript{spec}, no keeper miss", "DiffCzeroCspeczero"),
    ("C_prog_p0|max - C_prog_relief_p0|max", "C $-$ C\\textsubscript{relief}, no keeper miss",
     "DiffCzeroCreliefzero"),
    ("C_prog_relief|max - A_relief|max", "C\\textsubscript{relief} $-$ A\\textsubscript{relief}",
     "DiffCreliefArelief"),
    ("C_prog_relief|max - A_table|max", "C\\textsubscript{relief} $-$ A", "DiffCreliefA"),
    ("C_prog_floor50|max - C_prog|max", "C\\textsubscript{floor} $-$ C", "DiffCfloorC"),
    ("B|max - A|max", "B $-$ A", "DiffBA"),
    ("C_maint|max - A|max", "C\\textsubscript{spec} $-$ A", "DiffCspecA"),
)

# Expected verdicts of the pairs the text states in words: True distinguishable, False not.
PAIR_VERDICTS = {
    "C_prog|max - A|max": False,
    "C_prog|max - B|max": True,
    "C_prog|max - C_maint|max": True,
    "C_prog|max - C_prog_relief|max": True,
    "C_prog_relief|max - A_relief|max": True,
    "C_prog_floor50|max - C_prog|max": False,
    "B|max - A|max": False,
}

EPISODE_NAMES = {
    "weekend 2020-03-13 to 16": "weekend of 13--16 Mar 2020",
    "largest earnings down gap: META 2022-10-27": "META earnings, 27 Oct 2022",
    "largest earnings up gap: NVDA 2023-05-25": "NVDA earnings, 25 May 2023",
    "largest single-name weekend/holiday down gap: TSLA 2020-09-08": "TSLA Labor Day, 8 Sep 2020",
    "largest Friday-to-Monday down gap: NVDA 2024-08-05": "NVDA weekend, 5 Aug 2024",
    "NVDA +33% open of 2026-11-23": "NVDA weekend, 23 Nov 2026",
    "synthetic: 1.5 x the name's worst gap, weekend of 2020-03-13 to 16": "synthetic, 1.5\\texttimes{} worst gap",
}
EPISODE_REGIMES = ("A", "B", "C_maint", "C_prog", "C_prog_keeper_missed")
EPISODE_META = "largest earnings down gap: META 2022-10-27"
EPISODE_SYNTHETIC = "synthetic: 1.5 x the name's worst gap, weekend of 2020-03-13 to 16"
# Sensitivity runs whose parameter is written in their label.
FUNDING_PAY, FUNDING_RECV = "funding_pay20_P|max", "funding_recv16_P|max"
POOL_SMALL = "pool_m1.0_c0.9_P|max"


def label_number(label: str, pattern: str) -> str:
    """The number a run's label carries (a funding rate in percent, a multiple), as the label writes it."""
    found = re.fullmatch(pattern, label)
    if found is None:
        raise GenerationError(f"label {label!r} does not match {pattern!r}")
    return found.group(1)


def load_backtest() -> dict[str, Any]:
    """Every backtest output the paper reads, keyed so that a test can alter one and regenerate."""
    return {
        "head": by_key(read_csv(BT / "headline.csv"), "label"),
        "boot": by_key(read_csv(BT / "bootstrap.csv"), "label"),
        "diffs": by_key(read_csv(BT / "bootstrap_differences.csv"), "pair"),
        "keeper": read_csv(BT / "sensitivity_keeper.csv"),
        "kappa": read_csv(BT / "sensitivity_kappa.csv"),
        "other": by_key(read_csv(BT / "sensitivity_other.csv"), "label"),
        "episodes": read_csv(BT / "episodes.csv"),
        "pool": read_csv(BT / "pool.csv"),
        "weekend": read_csv(BT / "weekend_question.csv"),
        "by_asset": read_csv(BT / "by_asset.csv"),
        "capacity": read_csv(BT / "capacity.csv"),
        "nights": read_csv(BT / "intraday_nights.csv"),
        "intraday": read_csv(BT / "intraday_summary.csv"),
        "yearly": read_csv(BT / "yearly.csv"),
        "worst": read_csv(BT / "worst_events.csv"),
        "monthly": read_csv(BT / "capacity_monthly.csv"),
        "flat_grid": read_csv(BT / "flat_grid.csv"),
        "meta": read_json(BT / "inputs.json"),
    }


def class_weights(per_token: dict[str, float], etfs: Iterable[str]) -> tuple[float, float]:
    """(single names, ETFs) of a flat weight given per token; each class must have one value."""
    etf_set = set(etfs)
    singles = {v for k, v in per_token.items() if k not in etf_set}
    funds = {v for k, v in per_token.items() if k in etf_set}
    if len(singles) != 1 or len(funds) != 1:
        raise GenerationError(f"flat weight is not one per class: {per_token}")
    return singles.pop(), funds.pop()


def backtest_outputs(m: Macros, params: dict[str, Any], data: dict[str, Any] | None = None) -> dict[str, str]:
    d = load_backtest() if data is None else data
    head, boot, diffs, other, meta = d["head"], d["boot"], d["diffs"], d["other"], d["meta"]

    cap = meta["capacity"]
    m["OosFirst"], m["OosLast"] = cap["oos_first"], cap["oos_last"]
    m["BurnFirst"], m["BurnLast"] = meta["burn_in"]
    m["FlatSingle"] = pct(math.floor(cap["capacity_single"] * 10_000) / 10_000, 2)
    m["FlatEtf"] = pct(math.floor(cap["capacity_etf"] * 10_000) / 10_000, 2)
    etfs = ("SPYx", "QQQx")
    table_single, table_etf = class_weights(meta["flat_table_class"], etfs)
    relief_single, relief_etf = class_weights(meta["flat_relief_class"], etfs)
    class_single, class_etf = class_weights(meta["flat_class"], etfs)
    require((class_single, class_etf) == (table_single, table_etf), "A is the flat weight matched to the table")
    m["FlatReliefSingle"] = pct(relief_single, 2)
    m["FlatReliefEtf"] = pct(relief_etf, 2)
    m["NSeeds"] = meta["n_seeds"]
    m["Seed"] = meta["seed"]
    m["AccountUsd"] = usd(meta["v0_usd"])
    m["FlatSpreadPoints"] = f"{meta['flat_spread'] * 100:g}"
    m["PMissHeadline"] = f"{meta['p_miss_headline'] * 100:g}\\%"
    m["LoanRate"] = f"{meta['rate'] * 100:g}\\%"
    m["PoolMult"] = f"{meta['pool_mult']:g}"
    m["PoolCeiling"] = f"{meta['pool_ceiling'] * 100:g}\\%"
    m["FloorExperiment"] = f"{meta['carry_floor_experiment'] * 100:g}\\%"
    require(all(v == 0 for v in meta["c_prog_hedge_relief"].values()), "C draws on no hedge relief")
    years = {int(r["years"]) for r in boot.values()}
    if len(years) != 1:
        raise GenerationError(f"bootstrap years differ: {years}")
    m["NYears"] = years.pop()
    tokens = [r["token"] for r in d["capacity"]]
    m["NBookTokens"] = len(tokens)

    # Closes of the single-asset book: every pool of single-asset accounts has the same number of closes.
    closes = {int(r["closes"]) for r in d["pool"] if r["pool"] == "singles"}
    if len(closes) != 1:
        raise GenerationError(f"closes differ across pools: {sorted(closes)}")
    book_closes = closes.pop() * len(tokens)
    m["NBookCloses"] = thousands(book_closes)

    def single_accounts(label: str) -> list[dict[str, str]]:
        rows = [r for r in d["by_asset"] if r["label"] == label and "+" not in r["account"]]
        if sorted(r["account"] for r in rows) != sorted(tokens):
            raise GenerationError(f"{label}: single-asset accounts are not the book's tokens")
        return rows

    def hedged_share(label: str) -> float:
        h = f(head[label], "hedged_closes")
        by = sum(f(r, "hedged_closes") for r in single_accounts(label))
        if h != by:
            raise GenerationError(f"{label}: headline hedged closes {h} are not the single-asset book's {by}")
        return h / book_closes

    rows = []
    for label, name, key in REGIMES:
        h, b = head[f"{label}|max"], boot[f"{label}|max"]
        share = hedged_share(f"{label}|max")
        rows.append([name, thousands(f(h, "bad_debt_events")),
                     f"{rate(f(b, 'bad_debt_per_loan_year'))} [{rate(f(b, 'ci95_lo'))}, {rate(f(b, 'ci95_hi'))}]",
                     pct_plain(f(h, "utilisation")),
                     f"{thousands(f(h, 'liquidations'))} ({thousands(f(h, 'pre_dark_sales'))})",
                     usd(f(h, "seized_usd_per_year")),
                     thousands(f(h, "hedges")),
                     pct_plain(share),
                     pct_plain(f(h, "hedge_cost_per_loan_year"), 2),
                     pct_plain(f(h, "lender_net_return"), 2)])
        m[f"Bad{key}"] = f"{rate(f(b, 'bad_debt_per_loan_year'))}\\%"
        m[f"Bad{key}Lo"] = rate(f(b, "ci95_lo"))
        m[f"Bad{key}Hi"] = rate(f(b, "ci95_hi"))
        m[f"Liq{key}"] = thousands(f(h, "liquidations"))
        m[f"PreDark{key}"] = thousands(f(h, "pre_dark_sales"))
        m[f"Seized{key}"] = usd(f(h, "seized_usd_per_year"))
        m[f"Util{key}"] = pct(f(h, "utilisation"), 1)
        m[f"Events{key}"] = thousands(f(h, "bad_debt_events"))
        m[f"BadUsd{key}"] = usd(f(h, "bad_debt_usd"))
        m[f"Worst{key}"] = usd(f(h, "worst_usd"))
        m[f"HedgeCost{key}"] = pct(f(h, "hedge_cost_per_loan_year"), 2)
        m[f"HedgeCostEx{key}"] = pct(f(h, "hedge_cost_ex_settle_per_loan_year"), 2)
        m[f"LenderNet{key}"] = pct(f(h, "lender_net_return"), 2)
        m[f"HedgedShare{key}"] = pct(share, 1)
        m[f"Hedges{key}"] = thousands(f(h, "hedges"))
        m[f"Shrinks{key}"] = thousands(f(h, "hedge_shrinks"))
        m[f"ShortsLiq{key}"] = thousands(f(h, "shorts_liquidated"))
        m[f"Capped{key}"] = thousands(f(h, "borrows_capped"))
        m[f"MarginPeak{key}"] = pct(f(h, "margin_over_loans_peak"), 1)
        m[f"MarginAvg{key}"] = pct(f(h, "margin_over_loans_avg_time"), 2)
        relief = f(h, "hedge_relief_per_dollar") * 100
        m[f"ReliefPoints{key}"] = "0" if relief == 0 else f"{relief:.1f}"
    for key in ("bad_debt_events", "bad_debt_usd", "liquidations", "utilisation", "seized_usd"):
        if head["A|max"][key] != head["A_table|max"][key]:
            raise GenerationError(f"A and A_table are no longer the same run ({key})")
    # Units (section 6): "days" sums the accounts' days, so a year of it is an account-year, the same for every
    # regime of the headline table; lender net is (interest - bad debt) per dollar-year of all loans.
    days = {f(head[f"{label}|max"], "days") for label, _, _ in REGIMES}
    if len(days) != 1:
        raise GenerationError(f"account-days differ across regimes: {sorted(days)}")
    account_years = days.pop() / 365.25
    for label, _, _ in REGIMES:
        h = head[f"{label}|max"]
        if not math.isclose(f(h, "seized_usd_per_year"), f(h, "seized_usd") / account_years, rel_tol=1e-9):
            raise GenerationError(f"{label}: seized a year is not per account-year")
        if not math.isclose(f(h, "lender_net_return"), (f(h, "interest_usd") - f(h, "bad_debt_usd"))
                            / (f(h, "all_loan_days") / 365), rel_tol=1e-9):
            raise GenerationError(f"{label}: lender net is not (interest - bad debt) per loan-year")
    m["AccountYears"] = f"{account_years:.1f}"

    # Where the dollars fall (section 6.2): eleven year-blocks, concentrated in one or two of them.
    by_year: dict[str, dict[int, dict[str, str]]] = {}
    for r in d["yearly"]:
        by_year.setdefault(r["label"], {})[int(r["year"])] = r

    def year_usd(label: str) -> dict[int, float]:
        return {y: f(r, "bad_debt_usd") for y, r in sorted(by_year[label].items())}

    c_years, a_years = year_usd("C_prog|max"), year_usd("A|max")
    require(str(len(c_years)) == m.items["NYears"], "one bootstrap block per calendar year")
    require(math.isclose(sum(c_years.values()), f(head["C_prog|max"], "bad_debt_usd"), rel_tol=1e-9),
            "the yearly dollars add up to the headline")
    c_top = max(c_years, key=lambda y: c_years[y])
    a_top = sorted(sorted(a_years, key=lambda y: -a_years[y])[:2])
    c_share = c_years[c_top] / sum(c_years.values())
    a_share = sum(a_years[y] for y in a_top) / sum(a_years.values())
    require(c_share > 0.5 and a_share > 0.5, "most of C's dollars fall in one year and most of A's in two")
    m["ConcCYear"], m["ConcCShare"] = c_top, f"{c_share * 100:.0f}\\%"
    m["ConcAYears"], m["ConcAShare"] = f"{a_top[0]} and {a_top[1]}", f"{a_share * 100:.0f}\\%"
    m["NPairs"] = len(PAIRS)

    # C against C_relief (section 6.3): the same dollars in every year but one, where C has one more event.
    cr_years = year_usd("C_prog_relief|max")
    differ = [y for y in c_years if not math.isclose(c_years[y], cr_years.get(y, 0.0), rel_tol=0, abs_tol=0.005)]
    require(len(differ) == 1, "C and C_relief lose the same dollars in every year but one")
    year = differ[0]

    def events(label: str) -> dict[tuple[str, str], float]:
        rows_ = {(r["date"], r["account"]): f(r, "bad_debt_usd") for r in d["worst"] if r["label"] == label}
        if len(rows_) != int(f(head[label], "bad_debt_events")):
            raise GenerationError(f"{label}: worst_events does not list every event")
        return rows_

    only_c = {k: v for k, v in events("C_prog|max").items() if k not in events("C_prog_relief|max")}
    require(len(only_c) == 1, "C has one event C_relief does not")
    (event_date, event_token), event_usd = next(iter(only_c.items()))
    require(event_date.startswith(str(year)) and math.isclose(event_usd, c_years[year] - cr_years.get(year, 0.0),
                                                               rel_tol=0, abs_tol=0.01),
            "the one year that differs is that one event")
    loan_c = sum(f(r, "loan_years") for r in by_year["C_prog|max"].values())
    loan_cr = sum(f(r, "loan_years") for r in by_year["C_prog_relief|max"].values())
    require(loan_c < loan_cr, "C lends less than C_relief")
    m["ReliefEventUsd"] = usd(event_usd)
    months = ("January", "February", "March", "April", "May", "June", "July", "August", "September", "October",
              "November", "December")
    yy, mm, dd = (int(x) for x in event_date.split("-"))
    m["ReliefEventDate"] = f"{dd} {months[mm - 1]} {yy}"
    m["ReliefEventToken"] = tok(event_token)
    m["LoanYearsLessC"] = f"{(1 - loan_c / loan_cr) * 100:.1f}\\%"

    headline = table("lrrrrrrrrr", ["regime", "events", "bad debt, \\% a year [95\\%]", "util., \\%",
                                    "sales (pre-dark)", "seized a year", "hedges", "closes hedged, \\%",
                                    "hedge cost, \\%", "lender net, \\%"], rows, REGIME_GROUPS)

    c, cr = head["C_prog|max"], head["C_prog_relief|max"]
    m["LegsC"] = usd(f(c, "hedge_open_cost") + f(c, "hedge_close_cost"))
    m["MarginInterestC"] = usd(f(c, "margin_interest_usd"))
    m["RatioAC"] = f"{f(boot['A|max'], 'bad_debt_per_loan_year') / f(boot['C_prog|max'], 'bad_debt_per_loan_year'):.0f}"
    # The expectation that failed: the borrowing went, the hedges stayed.
    require(f(c, "hedge_relief_per_dollar") == 0 < f(cr, "hedge_relief_per_dollar"),
            "the rule stops the borrowing against the keeper's hedge")
    require(abs(hedged_share("C_prog|max") - hedged_share("C_prog_relief|max")) < 0.02,
            "the hedges stay on as often")
    require(f(c, "hedge_cost_per_loan_year") >= f(cr, "hedge_cost_per_loan_year"), "the hedge is no cheaper")
    frac = head["C_prog|frac80"]
    require(f(frac, "bad_debt_events") == 0, "a borrower at 80% of the limit has no bad debt")
    m["HedgeCostCfrac"] = pct(f(frac, "hedge_cost_per_loan_year"), 2)
    m["LiqCfrac"] = thousands(f(frac, "liquidations"))
    m["LiqBfrac"] = thousands(f(head["B|frac80"], "liquidations"))
    m["LiqCfracWord"] = {1: "once", 2: "twice"}.get(int(f(frac, "liquidations")),
                                                    f"{thousands(f(frac, 'liquidations'))} times")

    # Weekend and earnings: the static check at the weekday limit, and what the runs carried.
    weekend = [r for r in d["weekend"] if r["kind"] == "weekend/holiday"]
    earnings = [r for r in d["weekend"] if r["kind"] == "earnings"]
    require(len(weekend) + len(earnings) == len(d["weekend"]), "closes are weekend/holiday or earnings")
    n_weekend = sum(int(r["checks"]) for r in weekend)
    n_earn = sum(int(r["checks"]) for r in earnings)
    require(all(f(r, "share_hedged_at_limit") == 0 for r in weekend),
            "the hedge never triggers before an ordinary weekend at the weekday limit")
    require(all(f(r, "share_hedged_at_limit") == 1 for r in earnings),
            "the hedge triggers before every earnings night at the weekday limit")
    m["NWeekendCloses"] = thousands(n_weekend)
    m["NEarningsNights"] = thousands(n_earn)
    m["NFullNotEnough"] = thousands(sum(int(r["full_not_enough"]) for r in earnings))
    headroom = [f(r, "headroom_over_v_median") * 100 for r in weekend]
    cushion = [f(r, "cushion_to_bad_debt_median") * 100 for r in weekend]
    m["HeadroomLo"], m["HeadroomHi"] = f"{min(headroom):.1f}", f"{max(headroom):.1f}"
    m["CushionLo"], m["CushionHi"] = f"{min(cushion):.1f}", f"{max(cushion):.1f}"
    m["GapsBeyondCushion"] = thousands(sum(int(r["gaps_beyond_cushion"]) for r in weekend))
    m["GapsBeyondMaint"] = thousands(sum(int(r["gaps_beyond_next_maint"]) for r in weekend))

    def carried(rows_: list[dict[str, str]], run: str, when: str) -> tuple[int, int]:
        n = sum(int(r[f"{run}_closes"]) for r in rows_)
        k = sum(round(f(r, f"{run}_share_hedged_{when}") * int(r[f"{run}_closes"])) for r in rows_)
        return k, n

    for run, key in (("C_prog", "C"), ("C_prog_relief", "Crelief")):
        k, n = carried(weekend, run, "before")
        m[f"WeekendHedgedBefore{key}"] = thousands(k)
        m[f"WeekendHedgedBeforeShare{key}"] = pct(k / n, 1)
        k, n = carried(weekend, run, "after")
        m[f"WeekendHedgedAfterShare{key}"] = pct(k / n, 1)
        k, n = carried(earnings, run, "before")
        m[f"EarnHedgedBefore{key}"] = thousands(k)
        k, n = carried(earnings, run, "after")
        m[f"EarnHedgedAfterShare{key}"] = pct(k / n, 1)
    earn_frac = [f(r, "C_prog_hedged_frac_before") for r in earnings]
    m["EarnHedgeFracLo"], m["EarnHedgeFracHi"] = pct(min(earn_frac), 1), pct(max(earn_frac), 1)

    weekend_rows = []
    for r in sorted(d["weekend"], key=lambda r: (r["kind"] != "weekend/holiday", r["token"])):
        is_weekend = r["kind"] == "weekend/holiday"
        weekend_rows.append([
            tok(r["token"]), "weekend, holiday" if is_weekend else "earnings", thousands(int(r["checks"])),
            pct_plain(f(r, "share_hedged_at_limit"), 0),
            "--" if is_weekend else pct_plain(f(r, "hedged_frac_mean_when_hedged")),
            f"{f(r, 'headroom_over_v_median') * 100:+.1f}",
            pct_plain(f(r, "C_prog_share_hedged_before"), 0),
            pct_plain(f(r, "C_prog_share_hedged_after"), 0)])
    weekend_tab = table("llrrrrrr", ["token", "interval", "closes", "trigger at the limit, \\%",
                                     "target, \\% of position", "headroom, points", "C hedged before, \\%",
                                     "after, \\%"], weekend_rows, [len(weekend)])

    # The threshold of the rally argument, at the published tier-0 weekday weights of the book's tokens.
    assets = {a["token"]: a for a in params["hashed"]["assets"]}
    thresholds = []
    for name in tokens:
        rows_ = published_rows(assets[name]["weight_table"])
        w = rows_["OPEN"]["tiers"][0]["initial"] / BPS
        wh = rows_["OPEN"]["hedged"]["initial"] / BPS
        thresholds.append(rally_threshold(w, wh))
    m["RallyThresholdLo"], m["RallyThresholdHi"] = pct(min(thresholds), 1), pct(max(thresholds), 1)
    require(min(earn_frac) > max(thresholds), "the hedge before an earnings night sits above the threshold")
    # The two sides of that comparison come from different tables: the threshold from the published table, the
    # hedges from the run, which used each year's out-of-sample table (its weekday weights, monthly means, below).
    oos_w = [f(r, "weekday_t0_init") for r in d["monthly"] if r["token"] in tokens]
    if {r["token"] for r in d["monthly"]} != set(tokens):
        raise GenerationError("the monthly weights are not the book's tokens")
    pub_w = [published_rows(assets[n]["weight_table"])["OPEN"]["tiers"][0]["initial"] / BPS for n in tokens]
    m["OosWeekdayLo"], m["OosWeekdayHi"] = pct(min(oos_w), 1), pct(max(oos_w), 1)
    m["PubWeekdayLo"], m["PubWeekdayHi"] = pct(min(pub_w), 1), pct(max(pub_w), 1)

    relief_rows = [
        ["borrowing relief drawn, points of capacity", f"{f(c, 'hedge_relief_per_dollar') * 100:.1f}",
         f"{f(cr, 'hedge_relief_per_dollar') * 100:.1f}"],
        ["flat weight A matched to it, single names / ETFs", f"{pct_plain(table_single, 2)} / "
         f"{pct_plain(table_etf, 2)}", f"{pct_plain(relief_single, 2)} / {pct_plain(relief_etf, 2)}"],
        ["closes with a short, \\%", pct_plain(hedged_share("C_prog|max")),
         pct_plain(hedged_share("C_prog_relief|max"))],
        ["closes before a weekend or holiday with a short, \\%",
         pct_plain(carried(weekend, "C_prog", "before")[0] / n_weekend),
         pct_plain(carried(weekend, "C_prog_relief", "before")[0] / n_weekend)],
        ["hedges grown (shrunk)", f"{thousands(f(c, 'hedges'))} ({thousands(f(c, 'hedge_shrinks'))})",
         f"{thousands(f(cr, 'hedges'))} ({thousands(f(cr, 'hedge_shrinks'))})"],
        ["hedge cost, \\% of the loan a year (without cohort-end legs)",
         f"{pct_plain(f(c, 'hedge_cost_per_loan_year'), 2)} ({pct_plain(f(c, 'hedge_cost_ex_settle_per_loan_year'), 2)})",
         f"{pct_plain(f(cr, 'hedge_cost_per_loan_year'), 2)} "
         f"({pct_plain(f(cr, 'hedge_cost_ex_settle_per_loan_year'), 2)})"],
        ["shorts liquidated by Phoenix", thousands(f(c, "shorts_liquidated")), thousands(f(cr, "shorts_liquidated"))],
        ["borrows capped by the pool's ceiling", thousands(f(c, "borrows_capped")),
         thousands(f(cr, "borrows_capped"))],
        ["pool margin / loans, peak and mean, \\%",
         f"{pct_plain(f(c, 'margin_over_loans_peak'))}, {pct_plain(f(c, 'margin_over_loans_avg_time'), 2)}",
         f"{pct_plain(f(cr, 'margin_over_loans_peak'))}, {pct_plain(f(cr, 'margin_over_loans_avg_time'), 2)}"],
        ["bad debt, \\% a year", rate(f(boot["C_prog|max"], "bad_debt_per_loan_year")),
         rate(f(boot["C_prog_relief|max"], "bad_debt_per_loan_year"))],
        ["bad-debt events, total", f"{thousands(f(c, 'bad_debt_events'))}, {usd(f(c, 'bad_debt_usd'))}",
         f"{thousands(f(cr, 'bad_debt_events'))}, {usd(f(cr, 'bad_debt_usd'))}"],
        ["liquidations (before a dark period)", f"{thousands(f(c, 'liquidations'))} "
         f"({thousands(f(c, 'pre_dark_sales'))})",
         f"{thousands(f(cr, 'liquidations'))} ({thousands(f(cr, 'pre_dark_sales'))})"],
    ]
    relief_tab = table("lrr", ["max borrower", "C", "C\\textsubscript{relief}"], relief_rows)

    rows = []
    for pair, name, macro in PAIRS:
        dd = diffs[pair]
        dist = dd["distinguishable"].lower()
        if dist not in ("true", "false"):
            raise GenerationError(f"{pair}: distinguishable is {dd['distinguishable']!r}")
        if pair in PAIR_VERDICTS:
            require((dist == "true") == PAIR_VERDICTS[pair],
                    f"{pair} is {'' if PAIR_VERDICTS[pair] else 'not '}distinguishable")
        diff = f(dd, "difference")
        verdict = "no" if dist == "false" else "yes, worse" if diff > 0 else "yes"
        lo, hi = signed_rate(f(dd, "ci95_lo")), signed_rate(f(dd, "ci95_hi"))
        below = math.floor(f(dd, "share_of_resamples_below_zero") * 1000 + 0.5) / 10  # one decimal, half up
        below_text = f"{below:.0f}\\%" if below == round(below) else f"{below:.1f}\\%"
        rows.append([name, signed_rate(diff), f"[{lo}, {hi}]", below_text, verdict])
        m[macro] = f"{signed_rate(diff)}\\%"
        m[f"{macro}Lo"] = lo
        m[f"{macro}Hi"] = hi
        m[f"{macro}Below"] = below_text
    if diffs["C_prog|max - A_table|max"]["difference"] != diffs["C_prog|max - A|max"]["difference"]:
        raise GenerationError("C - A and C - A_table differ: A is no longer the table match")
    differences = table("lrrrl", ["pair", "difference, \\%", "95\\% interval", "resamples $<0$",
                                  "distinguishable"], rows, [5, 8, 11])

    rows = []
    for r in d["keeper"]:
        p = f(r, "p_miss")
        spread = "--" if r["seeds"] == "1" else f"{rate(f(r, 'p05'))} to {rate(f(r, 'p95'))}"
        rows.append([f"{p * 100:g}\\%", r["seeds"], rate(f(r, "bad_debt_per_loan_year_mean")), spread,
                     f"{f(r, 'bad_debt_events_mean'):g}", usd(f(r, "worst_usd_max"))])
        if p == 0.01:
            m["KeeperOneMean"] = f"{rate(f(r, 'bad_debt_per_loan_year_mean'))}\\%"
            m["KeeperOneLo"] = f"{rate(f(r, 'p05'))}\\%"
            m["KeeperOneHi"] = f"{rate(f(r, 'p95'))}\\%"
            m["KeeperOneWorst"] = usd(f(r, "worst_usd_max"))
            headline_c = f(head["C_prog|max"], "bad_debt_per_loan_year")
            m["HeadlineSeedPosition"] = ("above the 95th percentile" if headline_c > f(r, "p95") else
                                         "below the 5th percentile" if headline_c < f(r, "p05") else
                                         "inside the 5th to 95th percentile range")
            require(f(r, "bad_debt_per_loan_year_mean") > f(r, "p95"),
                    "the mean over seeds lies above their 5 to 95 range")
        if p == 1.0:
            never = f(r, "bad_debt_per_loan_year_mean")
            m["KeeperNever"] = f"{rate(never)}\\%"
            m["KeeperNeverEvents"] = f"{f(r, 'bad_debt_events_mean'):g}"
            require(never > f(boot["A|max"], "bad_debt_per_loan_year") and
                    never > f(boot["B|max"], "bad_debt_per_loan_year"),
                    "without its keeper C is worse than A and B")
        if p == 0.05:
            m["KeeperFive"] = f"{rate(f(r, 'bad_debt_per_loan_year_mean'))}\\%"
        if p == 0.25:
            m["KeeperQuarter"] = f"{rate(f(r, 'bad_debt_per_loan_year_mean'))}\\%"
    keeper_tab = table("rrrrrr", ["miss rate", "seeds", "bad debt, \\% a year", "5\\% to 95\\% over seeds",
                                  "events", "worst event"], rows)

    by_mult: dict[float, dict[str, dict[str, str]]] = {}
    for r in d["kappa"]:
        by_mult.setdefault(f(r, "kappa_mult"), {})[r["regime"]] = r
    rows = []
    for mult in sorted(by_mult):
        regs = by_mult[mult]
        rows.append([f"{mult:g}", pct_plain(f(regs["A"], "capacity_single"), 2)]
                    + [rate(f(regs[reg], "bad_debt_per_loan_year")) for reg in ("A", "B", "C_maint", "C_prog")])
    two = by_mult[2.0]
    require(f(two["C_prog"], "bad_debt_per_loan_year") >= f(two["C_maint"], "bad_debt_per_loan_year"),
            "at twice the policy kappa C is not below C_maint")
    m["KappaTwoC"] = f"{rate(f(two['C_prog'], 'bad_debt_per_loan_year'))}\\%"
    m["KappaTwoCspec"] = f"{rate(f(two['C_maint'], 'bad_debt_per_loan_year'))}\\%"
    m["KappaZeroC"] = f"{rate(f(by_mult[0.0]['C_prog'], 'bad_debt_per_loan_year'))}\\%"
    kappa_tab = table("rrrrrr", ["$\\kappa$ multiple", "A's weight, \\%", "A, \\%", "B, \\%",
                                 "C\\textsubscript{spec}, \\%", "C, \\%"], rows)

    # The weight table republished monthly instead of daily (sigma frozen for a month).
    rows = []
    for reg, sens, name, key in (("A", "sigma_monthly_A", "A", "A"), ("B", "sigma_monthly_B", "B", "B"),
                                 ("C_maint", "sigma_monthly_C", "C\\textsubscript{spec}", "Cspec"),
                                 ("C_prog", "sigma_monthly_P", "C", "C")):
        h, s = head[f"{reg}|max"], other[f"{sens}|max"]
        rows.append([name, f"{rate(f(h, 'bad_debt_per_loan_year'))} ({thousands(f(h, 'bad_debt_events'))})",
                     f"{rate(f(s, 'bad_debt_per_loan_year'))} ({thousands(f(s, 'bad_debt_events'))})",
                     usd(f(s, "worst_usd"))])
        m[f"SigmaMonthly{key}"] = f"{rate(f(s, 'bad_debt_per_loan_year'))}\\%"
        m[f"SigmaMonthlyEvents{key}"] = thousands(f(s, "bad_debt_events"))
        m[f"SigmaMonthlyWorst{key}"] = usd(f(s, "worst_usd"))
    require(f(other["sigma_monthly_P|max"], "bad_debt_per_loan_year") > f(head["C_prog|max"], "bad_debt_per_loan_year"),
            "a weight table republished monthly loses more")
    sigma_tab = table("lrrr", ["regime", "daily table, \\% (events)", "monthly table, \\% (events)",
                               "worst event"], rows)

    # The pool: deposits as a multiple of the book's collateral, and the borrowing ceiling.
    pool_rows = by_key([r for r in d["pool"] if r["pool"] == "singles"], "label")
    rows = []
    for mult, ceiling in [(meta["pool_mult"], meta["pool_ceiling"])] + [tuple(g) for g in meta["pool_grid"]]:
        is_head = (mult, ceiling) == (meta["pool_mult"], meta["pool_ceiling"])
        if is_head:
            label = "C_prog|max"
            s = head[label]
        else:
            label = ("pool_unlimited_P|max" if mult is None else f"pool_m{mult:.1f}_c{ceiling:.1f}_P|max")
            s = other[label]
        name = "unlimited" if mult is None else f"{mult:g}"
        rows.append([name + (" (headline)" if is_head else ""), f"{ceiling * 100:g}",
                     f"{rate(f(s, 'bad_debt_per_loan_year'))} ({thousands(f(s, 'bad_debt_events'))})",
                     pct_plain(f(s, "utilisation")), thousands(f(s, "borrows_capped")),
                     f"{thousands(f(s, 'hedges_margin_limited'))} / {thousands(f(s, 'hedges_refused'))}",
                     pct_plain(f(pool_rows[label], "margin_over_trading_peak")) if label in pool_rows else "--",
                     pct_plain(f(s, "hedge_cost_per_loan_year"), 2)])
    for mult, ceiling in meta["pool_grid"]:
        if mult is not None and mult < meta["pool_mult"]:
            s = other[f"pool_m{mult:.1f}_c{ceiling:.1f}_P|max"]
            require(f(s, "bad_debt_per_loan_year") >= f(head["C_prog|max"], "bad_debt_per_loan_year"),
                    "with a smaller pool than the headline assumes C loses more")
    small = other[POOL_SMALL]
    small_mult, small_ceiling = (float(label_number(POOL_SMALL, r"pool_m([\d.]+)_c[\d.]+_P\|max")),
                                 float(label_number(POOL_SMALL, r"pool_m[\d.]+_c([\d.]+)_P\|max")))
    require([small_mult, small_ceiling] in meta["pool_grid"], "the small pool is one of the grid's runs")
    require(small_mult == 1.0, "the small pool is the size of the collateral")
    m["PoolSmallCeiling"] = f"{small_ceiling * 100:g}\\%"
    m["PoolSmallBad"] = f"{rate(f(small, 'bad_debt_per_loan_year'))}\\%"
    m["PoolSmallLimited"] = thousands(f(small, "hedges_margin_limited"))
    m["PoolSmallRefused"] = thousands(f(small, "hedges_refused"))
    require(f(small, "bad_debt_per_loan_year") > f(head["C_prog|max"], "bad_debt_per_loan_year"),
            "a pool the size of the collateral with a 90% ceiling loses more")
    pool_tab = table("lrrrrrrr", ["deposits / collateral", "ceiling, \\%", "bad debt, \\% (events)",
                                  "util., \\%", "borrows capped", "hedges cut / refused", "margin peak, \\%",
                                  "hedge cost, \\%"], rows)

    first = other["liquidator_first_P|max"]
    m["LiqFirstBad"] = f"{rate(f(first, 'bad_debt_per_loan_year'))}\\%"
    m["LiqFirstLiq"] = thousands(f(first, "liquidations"))
    pay, recv = other[FUNDING_PAY], other[FUNDING_RECV]
    m["FundingPayRate"] = label_number(FUNDING_PAY, r"funding_pay(\d+)_P\|max") + "\\%"
    m["FundingRecvRate"] = label_number(FUNDING_RECV, r"funding_recv(\d+)_P\|max") + "\\%"
    m["FundingPayCost"] = pct(f(pay, "hedge_cost_per_loan_year"), 1)
    m["FundingRecvCost"] = pct(f(recv, "hedge_cost_per_loan_year"), 2)
    down = other["keeper_down_bad_weeks_P|max"]
    m["KeeperDownBad"] = f"{rate(f(down, 'bad_debt_per_loan_year'))}\\%"
    m["KeeperDownWorst"] = usd(f(down, "worst_usd"))
    reopen = other["shrink_at_reopenings_P|max"]
    m["ReopenBad"] = f"{rate(f(reopen, 'bad_debt_per_loan_year'))}\\%"
    m["ReopenHedgedShare"] = pct(f(reopen, "hedged_closes") / book_closes, 1)
    m["NBadWeeks"] = len(meta["bad_weeks"])

    nights, summary = d["nights"], d["intraday"]
    m["NIntradayNights"] = thousands(len(nights))
    m["NIntradayMarkets"] = len({r["token"] for r in summary})
    if len(summary) != len({r["token"] for r in summary}):
        raise GenerationError("intraday summary has more than one row per token")
    grid = sorted({float(label_number(r["label"], r"A_w([\d.]+)\|\w+")) for r in d["flat_grid"]})
    m["FlatGridLo"], m["FlatGridHi"] = f"{grid[0] * 100:g}\\%", f"{grid[-1] * 100:g}\\%"
    m["IntradayDailyLosses"] = thousands(sum(f(r, "daily_grid_losses") for r in summary))
    m["IntradayPathLosses"] = thousands(sum(f(r, "path_losses") for r in summary))
    if sum(f(r, "nights") for r in summary) != len(nights):
        raise GenerationError("intraday summary and nights disagree")

    # Episodes: bad debt and collateral kept per regime, summed over the accounts of an episode.
    order: list[str] = []
    agg: dict[tuple[str, str], list[float]] = {}
    for r in d["episodes"]:
        if r["label"] not in EPISODE_REGIMES + ("C_prog_relief",):
            continue  # the counterfactual carry short is discussed in docs/backtest.md, not here
        episode = r["episode"]
        if episode not in EPISODE_NAMES:
            raise GenerationError(f"unknown episode {episode!r}")
        if episode not in order:
            order.append(episode)
        cur = agg.setdefault((episode, r["label"]), [0.0, 0.0, 0.0])
        cur[0] += f(r, "bad_debt_usd")
        cur[1] += f(r, "collateral_after_open_close_usd")
        cur[2] += 1
    for episode in order:
        same = all(math.isclose(a, b, rel_tol=0, abs_tol=1e-6)
                   for a, b in zip(agg[(episode, "C_prog")], agg[(episode, "C_prog_relief")]))
        require(same, f"C and C_relief are identical in every named episode ({episode})")
    rows = []
    for episode in order:
        n = int(agg[(episode, "C_prog")][2])
        line = [EPISODE_NAMES[episode] + (f" ({n} accounts)" if n > 1 else "")]
        for reg in EPISODE_REGIMES:
            bad, kept, _ = agg[(episode, reg)]
            line.append(f"{usd(bad)} / {usd(kept)}")
        rows.append(line)
    episodes_tab = table("lrrrrr", ["episode", "A, flat", "B", "C\\textsubscript{spec}", "C",
                                    "C, keeper missed"], rows)
    gaps = {(r["episode"], r["account"]): f(r, "gap") for r in d["episodes"]}
    m["MetaGap"] = f"{gaps[(EPISODE_META, 'METAx')] * 100:+.1f}\\%"
    m["NvdaGap"] = f"{gaps[('NVDA +33% open of 2026-11-23', 'NVDAx')] * 100:+.0f}\\%"
    m["MetaKeptC"] = usd(agg[(EPISODE_META, "C_prog")][1])
    m["MetaKeptB"] = usd(agg[(EPISODE_META, "B")][1])
    m["MetaBadA"] = usd(agg[(EPISODE_META, "A")][0])
    require(agg[(EPISODE_META, "C_prog")][0] == 0, "on META's earnings night C has no bad debt")
    m["SynthMult"] = label_number(EPISODE_SYNTHETIC, r"synthetic: ([\d.]+) x the name's worst gap, .*")
    m["SynthBadA"] = usd(agg[(EPISODE_SYNTHETIC, "A")][0])
    m["SynthBadB"] = usd(agg[(EPISODE_SYNTHETIC, "B")][0])
    m["SynthBadC"] = usd(agg[(EPISODE_SYNTHETIC, "C_prog")][0])
    require(agg[(EPISODE_SYNTHETIC, "C_prog")][0] > max(agg[(EPISODE_SYNTHETIC, "A")][0],
                                                        agg[(EPISODE_SYNTHETIC, "B")][0]),
            "on the synthetic weekend C loses more than A and B")
    return {"tab_backtest.tex": headline, "tab_differences.tex": differences, "tab_keeper.tex": keeper_tab,
            "tab_kappa.tex": kappa_tab, "tab_episodes.tex": episodes_tab, "tab_relief.tex": relief_tab,
            "tab_weekend.tex": weekend_tab, "tab_sigma.tex": sigma_tab, "tab_pool.tex": pool_tab}


def input_manifest() -> str:
    """SHA-256 of every file this script reads, so the paper states exactly what it was built from."""
    files = sorted([OUT / "risk-params.json", OUT / "gap_stats.md", INPUTS / "universe.csv",
                    INPUTS / "exit_costs.csv", INPUTS / "perp_markets.csv", *sorted(BT.glob("*.csv")),
                    BT / "inputs.json", WEEKEND_EVIDENCE])
    lines = [f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.relative_to(REPO).as_posix()}" for p in files]
    return "\n".join(lines) + "\n"


# --------------------------------------------------------------------------------------------------- main


def generate() -> dict[str, str]:
    params = read_json(OUT / "risk-params.json")
    derived = verify_calibration(params)
    m = Macros()
    files: dict[str, str] = {}
    files.update(calibration_outputs(params, derived, m))
    files.update(model_outputs(params, derived, m))
    files.update(data_outputs(m))
    files.update(backtest_outputs(m, params))
    weekend_outputs(m)
    files["numbers.tex"] = m.render()
    files["inputs.sha256"] = input_manifest()
    return files


def write(files: dict[str, str], target: Path) -> None:
    target.mkdir(parents=True, exist_ok=True)
    for stale in target.iterdir():
        if stale.is_file() and stale.name not in files:
            stale.unlink()
    for name, text in files.items():
        (target / name).write_text(text, encoding="utf-8")


def check(files: dict[str, str], target: Path) -> list[str]:
    problems = []
    present = {p.name for p in target.iterdir() if p.is_file()} if target.exists() else set()
    for name, text in files.items():
        path = target / name
        if not path.exists():
            problems.append(f"missing {name}")
        elif path.read_text(encoding="utf-8") != text:
            problems.append(f"stale {name}")
    problems += [f"extra {name}" for name in sorted(present - set(files))]
    return problems


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--check", action="store_true", help="compare with paper/generated/ instead of writing")
    parser.add_argument("--out", type=Path, default=GENERATED, help="target directory (default paper/generated)")
    args = parser.parse_args(argv)
    try:
        files = generate()
    except GenerationError as error:
        print(f"make_tables: {error}", file=sys.stderr)
        return 2
    if args.check:
        problems = check(files, args.out)
        for p in problems:
            print(f"make_tables --check: {p}", file=sys.stderr)
        if not problems:
            print(f"make_tables --check: {len(files)} files up to date")
        return 1 if problems else 0
    write(files, args.out)
    print(f"make_tables: wrote {len(files)} files to {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
