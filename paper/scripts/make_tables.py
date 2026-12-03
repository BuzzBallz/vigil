"""Generate every number and table of the working paper from the risk package's committed outputs.

Reads only files under `risk/` (the calibration's `risk-params.json`, the backtest's CSV files, the gap statistics
and the exit-cost inputs) and writes LaTeX into `paper/generated/`. Nothing in the paper's text is typed by hand
when it can come from here.

Before writing anything it re-derives the published weight table from the published components with the formulas
the paper states (section "Model"), cell by cell and layer by layer, and stops on the first difference. So a
formula in the paper that drifts from the calibration code fails this script, not a reader.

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


def one_value(values: dict[str, float], tokens: Iterable[str], what: str) -> float:
    """The single value `values` gives every token of `tokens`; raises if they differ."""
    seen = {values[t] for t in tokens}
    if len(seen) != 1:
        raise GenerationError(f"{what} differs across {sorted(tokens)}: {sorted(seen)}")
    return seen.pop()


SINGLE_NAMES = ("AAPLx", "GOOGLx", "METAx", "MU-BP", "NVDAx", "TSLAx")
ETFS = ("QQQx", "SPYx")


def backtest_outputs(m: Macros) -> dict[str, str]:
    head = by_key(read_csv(BT / "headline.csv"), "label")
    boot = by_key(read_csv(BT / "bootstrap.csv"), "label")
    diffs = by_key(read_csv(BT / "bootstrap_differences.csv"), "pair")
    keeper = read_csv(BT / "sensitivity_keeper.csv")
    kappa = read_csv(BT / "sensitivity_kappa.csv")
    other = by_key(read_csv(BT / "sensitivity_other.csv"), "label")
    episodes = read_csv(BT / "episodes.csv")
    weekend = read_csv(BT / "weekend_question.csv")
    pool = read_csv(BT / "pool.csv")
    meta = read_json(BT / "inputs.json")

    cap = meta["capacity"]
    m["OosFirst"], m["OosLast"] = cap["oos_first"], cap["oos_last"]
    m["BurnFirst"], m["BurnLast"] = meta["burn_in"]
    # A's flat weights: matched to C_prog's capacity (hedge relief included), and to the table's alone.
    m["FlatSingle"] = pct(one_value(meta["flat_class"], SINGLE_NAMES, "flat weight"), 2)
    m["FlatEtf"] = pct(one_value(meta["flat_class"], ETFS, "flat weight"), 2)
    m["FlatTableSingle"] = pct(one_value(meta["flat_table_class"], SINGLE_NAMES, "table-matched flat weight"), 2)
    m["FlatTableEtf"] = pct(one_value(meta["flat_table_class"], ETFS, "table-matched flat weight"), 2)
    relief = meta["c_prog_hedge_relief"].values()
    m["ReliefLo"], m["ReliefHi"] = pct(min(relief), 1), pct(max(relief), 1)
    m["PoolMult"] = f"{meta['pool_mult']:g}"
    m["PoolCeiling"] = pct(meta["pool_ceiling"], 0)
    m["NSeeds"] = meta["n_seeds"]
    m["Seed"] = meta["seed"]

    labels = (("A", "A, flat, matched to C$_{\\text{prog}}$", "A"),
              ("A_table", "A, flat, matched to the table", "Atable"),
              ("A_asset", "A, flat by asset", "Aasset"),
              ("B", "B, sessions, no hedge", "B"),
              ("C_maint", "C$_{\\text{maint}}$, hedge to maintenance", "Cmaint"),
              ("C_prog", "C$_{\\text{prog}}$, the program's rules", "Cprog"),
              ("C_prog_p0", "C$_{\\text{prog}}$, keeper never misses", "Cprogzero"))
    rows = []
    for label, name, key in labels:
        h, b = head[f"{label}|max"], boot[f"{label}|max"]
        rows.append([name, thousands(f(h, "bad_debt_events")),
                     f"{pct_plain(f(b, 'bad_debt_per_loan_year'), 3)} [{pct_plain(f(b, 'ci95_lo'), 3)}, "
                     f"{pct_plain(f(b, 'ci95_hi'), 3)}]",
                     pct_plain(f(h, "utilisation")),
                     f"{thousands(f(h, 'liquidations'))} ({thousands(f(h, 'pre_dark_sales'))})",
                     usd(f(h, "seized_usd_per_year")),
                     thousands(f(h, "hedges")),
                     pct_plain(f(h, "hedge_cost_per_loan_year"), 2),
                     pct_plain(f(h, "margin_over_loans_peak"), 1),
                     pct_plain(f(h, "lender_net_return"), 2)])
        m[f"Bad{key}"] = pct(f(b, "bad_debt_per_loan_year"))
        m[f"Bad{key}Lo"] = pct(f(b, "ci95_lo"))
        m[f"Bad{key}Hi"] = pct(f(b, "ci95_hi"))
        m[f"Liq{key}"] = thousands(f(h, "liquidations"))
        m[f"PreDark{key}"] = thousands(f(h, "pre_dark_sales"))
        m[f"Seized{key}"] = usd(f(h, "seized_usd_per_year"))
        m[f"Util{key}"] = pct(f(h, "utilisation"), 1)
        m[f"Events{key}"] = thousands(f(h, "bad_debt_events"))
        m[f"HedgeCost{key}"] = pct(f(h, "hedge_cost_per_loan_year"), 2)
        m[f"LenderNet{key}"] = pct(f(h, "lender_net_return"), 2)
    m["AccountUsd"] = usd(meta["v0_usd"])
    m["FlatSpreadPoints"] = f"{meta['flat_spread'] * 100:g}"
    m["PMissHeadline"] = f"{meta['p_miss_headline'] * 100:g}\\%"
    m["LoanRate"] = f"{meta['rate'] * 100:g}\\%"
    years = {int(r["years"]) for r in boot.values()}
    if len(years) != 1:
        raise GenerationError(f"bootstrap years differ: {years}")
    m["NYears"] = years.pop()
    c_max = head["C_prog|max"]
    m["LegsCprog"] = usd(f(c_max, "hedge_open_cost") + f(c_max, "hedge_close_cost"))
    m["MarginInterestCprog"] = usd(f(c_max, "margin_interest_usd"))
    m["MarginPeakCprog"] = pct(f(c_max, "margin_over_loans_peak"), 1)
    m["MarginPeakDateCprog"] = c_max["peak_date"]
    m["MarginAvgCprog"] = pct(f(c_max, "margin_over_loans_avg_time"), 1)
    m["HedgesCprog"] = thousands(f(c_max, "hedges"))
    m["HedgedClosesCprog"] = thousands(f(c_max, "hedged_closes"))
    m["FullNotEnoughCprog"] = thousands(f(c_max, "hedges_full_not_enough"))
    m["MarginLimitedCprog"] = thousands(f(c_max, "hedges_margin_limited"))
    m["MarginPeakCmaint"] = pct(f(head["C_maint|max"], "margin_over_loans_peak"), 1)
    m["MarginPeakCprogEighty"] = pct(f(head["C_prog|frac80"], "margin_over_loans_peak"), 1)
    m["HedgeCostExSettleCprog"] = pct(f(c_max, "hedge_cost_ex_settle_per_loan_year"), 2)
    m["SettleCostCprog"] = usd(f(c_max, "hedge_close_cost_settle"))
    m["WorstCprog"] = usd(f(c_max, "worst_usd"))
    m["WorstB"] = usd(f(head["B|max"], "worst_usd"))
    if f(c_max, "worst_usd") <= f(head["B|max"], "worst_usd"):
        raise GenerationError("the text says C_prog's worst single loss is larger than B's")
    m["RatioACprog"] = f"{f(boot['A|max'], 'bad_debt_per_loan_year') / f(boot['C_prog|max'], 'bad_debt_per_loan_year'):.0f}"
    m["RatioBCprog"] = f"{f(boot['B|max'], 'bad_debt_per_loan_year') / f(boot['C_prog|max'], 'bad_debt_per_loan_year'):.1f}"
    m["HedgeCostCprogfrac"] = pct(f(head["C_prog|frac80"], "hedge_cost_per_loan_year"), 2)
    m["LiqCprogfrac"] = thousands(f(head["C_prog|frac80"], "liquidations"))
    m["LiqBfrac"] = thousands(f(head["B|frac80"], "liquidations"))
    m["LiqAfrac"] = thousands(f(head["A|frac80"], "liquidations"))
    for behaviour, word in (("frac80", "Eighty"), ("frac50", "Fifty")):
        events = sum(f(head[f"{lab}|{behaviour}"], "bad_debt_events") for lab, _, _ in labels)
        m[f"Events{word}All"] = thousands(events)
    headline = table("lrrrrrrrrr", ["regime", "events", "bad debt, \\% a year [95\\%]", "util., \\%",
                                    "sales (pre-dark)", "seized a year", "hedges", "hedge cost, \\%",
                                    "margin peak, \\%", "lender net, \\%"], rows)

    pairs = (("C_prog|max - A|max", "C$_{\\text{prog}}$ $-$ A (matched to C$_{\\text{prog}}$)", "DiffCprogA"),
             ("C_prog|max - A_table|max", "C$_{\\text{prog}}$ $-$ A (matched to the table)", "DiffCprogAtable"),
             ("C_prog|max - A_asset|max", "C$_{\\text{prog}}$ $-$ A (flat by asset)", "DiffCprogAasset"),
             ("C_prog|max - B|max", "C$_{\\text{prog}}$ $-$ B", "DiffCprogB"),
             ("C_prog|max - C_maint|max", "C$_{\\text{prog}}$ $-$ C$_{\\text{maint}}$", "DiffCprogCmaint"),
             ("B|max - A|max", "B $-$ A", "DiffBA"),
             ("C_maint|max - A|max", "C$_{\\text{maint}}$ $-$ A", "DiffCmaintA"))
    rows = []
    for pair, name, macro in pairs:
        d = diffs[pair]
        dist = d["distinguishable"].lower()
        if dist not in ("true", "false"):
            raise GenerationError(f"{pair}: distinguishable is {d['distinguishable']!r}")
        rows.append([name, f"{f(d, 'difference') * 100:+.3f}", f"[{f(d, 'ci95_lo') * 100:+.3f}, "
                     f"{f(d, 'ci95_hi') * 100:+.3f}]", f"{f(d, 'share_of_resamples_below_zero') * 100:.0f}\\%",
                     "yes" if dist == "true" else "no"])
        m[macro] = f"{f(d, 'difference') * 100:+.3f}\\%"
        m[f"{macro}Lo"] = f"{f(d, 'ci95_lo') * 100:+.3f}"
        m[f"{macro}Hi"] = f"{f(d, 'ci95_hi') * 100:+.3f}"
        m[f"{macro}Below"] = f"{f(d, 'share_of_resamples_below_zero') * 100:.0f}\\%"
        m[f"{macro}Dist"] = "distinguishable" if dist == "true" else "not distinguishable"
    n_dist = sum(diffs[p]["distinguishable"].lower() == "true" for p, _, _ in pairs)
    words = ("None", "One", "Two", "Three", "Four", "Five", "Six", "Seven")
    m["NDistinguishable"] = n_dist
    m["NDistinguishableWord"] = words[n_dist]
    m["NPairsWord"] = words[len(pairs)].lower()
    differences = table("lrrrl", ["pair", "difference, \\% a year", "95\\% interval", "resamples $<0$",
                                  "distinguishable"], rows)

    rows = []
    for r in keeper:
        p = f(r, "p_miss")
        rows.append([f"{p * 100:g}\\%", r["seeds"], pct_plain(f(r, "bad_debt_per_loan_year_mean"), 3),
                     f"{pct_plain(f(r, 'p05'), 3)} to {pct_plain(f(r, 'p95'), 3)}", usd(f(r, "worst_usd_max"))])
        if p == 0.01:
            m["KeeperOneMean"] = pct(f(r, "bad_debt_per_loan_year_mean"))
            m["KeeperOneLo"] = pct(f(r, "p05"))
            m["KeeperOneHi"] = pct(f(r, "p95"))
            headline_c = f(c_max, "bad_debt_per_loan_year")
            m["HeadlineSeedPosition"] = ("above the 95th percentile" if headline_c > f(r, "p95") else
                                         "below the 5th percentile" if headline_c < f(r, "p05") else
                                         "inside the 5th to 95th percentile range")
        if p == 1.0:
            m["KeeperNever"] = pct(f(r, "bad_debt_per_loan_year_mean"), 2)
        if p == 0.05:
            m["KeeperFive"] = pct(f(r, "bad_debt_per_loan_year_mean"))
        if p == 0.25:
            m["KeeperQuarter"] = pct(f(r, "bad_debt_per_loan_year_mean"))
    keeper_tab = table("rrrrr", ["miss rate", "seeds", "bad debt, \\% a year", "5\\% to 95\\% over seeds",
                                 "worst event"], rows)

    by_mult: dict[float, dict[str, dict[str, str]]] = {}
    for r in kappa:
        by_mult.setdefault(f(r, "kappa_mult"), {})[r["regime"]] = r
    # At the policy values the A row of this sensitivity is matched to C_prog's capacity; at every other multiple
    # to the table's. Put the policy row on the table's basis too: it is A_table of the headline.
    flat_table_single = one_value(meta["flat_table_class"], SINGLE_NAMES, "table-matched flat weight")
    a_table = {"capacity_single": by_mult[1.0]["A"]["capacity_single"],
               "flat_weight_single": str(flat_table_single),
               "bad_debt_per_loan_year": boot["A_table|max"]["bad_debt_per_loan_year"]}
    if not 0 <= f(a_table, "capacity_single") - flat_table_single < 1e-4:  # the flat weight is floored to 4 digits
        raise GenerationError("kappa = 1: the table's capacity is not A_table's flat weight")
    by_mult[1.0]["A"] = a_table
    for mult, regs in by_mult.items():
        bad = {k: f(v, "bad_debt_per_loan_year") for k, v in regs.items()}
        if max(bad, key=bad.get) != "A":
            raise GenerationError(f"kappa {mult}: the text says A has the most bad debt at every multiple")
        if mult <= 1.5 and min(bad, key=bad.get) != "C_prog":
            raise GenerationError(f"kappa {mult}: the text says C_prog has the least up to 1.5 times")
    rows = []
    for mult in sorted(by_mult):
        regs = by_mult[mult]
        rows.append([f"{mult:g}", pct_plain(f(regs["A"], "capacity_single")),
                     pct_plain(f(regs["A"], "bad_debt_per_loan_year"), 3),
                     pct_plain(f(regs["B"], "bad_debt_per_loan_year"), 3),
                     pct_plain(f(regs["C_maint"], "bad_debt_per_loan_year"), 3),
                     pct_plain(f(regs["C_prog"], "bad_debt_per_loan_year"), 3)])
        if mult == 2.0:
            m["KappaTwoA"] = pct(f(regs["A"], "bad_debt_per_loan_year"))
            m["KappaTwoB"] = pct(f(regs["B"], "bad_debt_per_loan_year"))
            m["KappaTwoCprog"] = pct(f(regs["C_prog"], "bad_debt_per_loan_year"))
            m["KappaTwoCmaint"] = pct(f(regs["C_maint"], "bad_debt_per_loan_year"))
        if mult == 0.0:
            m["KappaZeroA"] = pct(f(regs["A"], "bad_debt_per_loan_year"), 2)
            m["KappaZeroCprog"] = pct(f(regs["C_prog"], "bad_debt_per_loan_year"), 2)
    kappa_tab = table("rrrrrr", ["$\\kappa$ multiple", "table capacity, \\%", "A, \\%",
                                  "B, \\%", "C$_{\\text{maint}}$, \\%", "C$_{\\text{prog}}$, \\%"], rows)

    nights = read_csv(BT / "intraday_nights.csv")
    summary = read_csv(BT / "intraday_summary.csv")
    m["NIntradayNights"] = thousands(len(nights))
    m["IntradayDailyLosses"] = thousands(sum(f(r, "daily_grid_losses") for r in summary))
    m["IntradayPathLosses"] = thousands(sum(f(r, "path_losses") for r in summary))
    if sum(f(r, "nights") for r in summary) != len(nights):
        raise GenerationError("intraday summary and nights disagree")
    m["NBadWeeks"] = len(meta["bad_weeks"])

    # Sensitivities of the program's regime (rows ending in _P).
    pay, recv = other["funding_pay20_P|max"], other["funding_recv16_P|max"]
    m["FundingPayCost"] = pct(f(pay, "hedge_cost_per_loan_year"), 1)
    m["FundingRecvCost"] = pct(f(recv, "hedge_cost_per_loan_year"), 2)
    down = other["keeper_down_bad_weeks_P|max"]
    m["KeeperDownBad"] = pct(f(down, "bad_debt_per_loan_year"), 2)
    m["KeeperDownWorst"] = usd(f(down, "worst_usd"))
    first = other["liquidator_first_P|max"]
    m["LiquidatorFirstBad"] = pct(f(first, "bad_debt_per_loan_year"))
    m["LiquidatorFirstLiq"] = thousands(f(first, "liquidations"))
    gain_b = f(boot["B|max"], "bad_debt_per_loan_year") - f(boot["C_prog|max"], "bad_debt_per_loan_year")
    from_order = f(first, "bad_debt_per_loan_year") - f(boot["C_prog|max"], "bad_debt_per_loan_year")
    liq_drop = f(head["A|max"], "liquidations") - f(c_max, "liquidations")
    liq_from_order = f(first, "liquidations") - f(c_max, "liquidations")
    if not (from_order > gain_b / 2 and liq_from_order > liq_drop / 2):
        raise GenerationError("the text says most of C_prog's gain comes from hedging before liquidating")
    m["OrderShareOfGainB"] = f"{from_order / gain_b * 100:.0f}\\%"
    m["OrderShareOfLiqDrop"] = f"{liq_from_order / liq_drop * 100:.0f}\\%"
    pool_even = other["pool_m1.0_c0.5_P|max"]
    m["PoolEvenUtil"] = pct(f(pool_even, "utilisation"), 0)
    m["PoolEvenCapped"] = thousands(f(pool_even, "borrows_capped"))
    m["ShrinkEveryBad"] = pct(f(other["shrink_every_check_P|max"], "bad_debt_per_loan_year"))
    m["SigmaMonthlyCprog"] = pct(f(other["sigma_monthly_P|max"], "bad_debt_per_loan_year"))
    m["SigmaMonthlyA"] = pct(f(other["sigma_monthly_A|max"], "bad_debt_per_loan_year"))
    for label, macro in (("pool_m1.0_c0.5_P|max", "PoolEven"), ("pool_m1.0_c0.9_P|max", "PoolNinety"),
                         ("pool_unlimited_P|max", "PoolUnlimited")):
        m[f"{macro}Bad"] = pct(f(other[label], "bad_debt_per_loan_year"))

    # The weekend question: a borrower at the weekday limit before each dark interval.
    def kind_rows(kind: str) -> list[dict[str, str]]:
        out = [r for r in weekend if r["kind"] == kind]
        if not out:
            raise GenerationError(f"weekend question: no {kind!r} rows")
        return out

    earnings, weekends = kind_rows("earnings"), kind_rows("weekend/holiday")
    for rows_, word in ((earnings, "Earnings"), (weekends, "Weekend")):
        shares = {f(r, "share_hedged_at_limit") for r in rows_}
        if len(shares) != 1:
            raise GenerationError(f"weekend question: {word} share hedged at the limit differs: {shares}")
        m[f"AtLimitHedged{word}"] = f"{shares.pop() * 100:.0f}\\%"
        run = [f(r, "run_share_hedged") * 100 for r in rows_]
        m[f"RunHedged{word}Lo"], m[f"RunHedged{word}Hi"] = f"{min(run):.0f}\\%", f"{max(run):.0f}\\%"
        m[f"Checks{word}"] = thousands(sum(f(r, "checks") for r in rows_))
    m["WeekendHeadroomLo"] = f"{min(f(r, 'headroom_over_v_median') for r in weekends) * 100:.1f}"
    m["WeekendHeadroomHi"] = f"{max(f(r, 'headroom_over_v_median') for r in weekends) * 100:.1f}"
    m["EarningsHeadroomLo"] = f"{-max(f(r, 'headroom_over_v_median') for r in earnings) * 100:.1f}"
    m["EarningsHeadroomHi"] = f"{-min(f(r, 'headroom_over_v_median') for r in earnings) * 100:.1f}"
    wk_closes = sum(f(r, "run_closes") for r in weekends)
    m["WeekendCloses"] = thousands(wk_closes)
    m["WeekendHedgesGrown"] = thousands(sum(f(r, "run_hedges_grown_at_that_close") for r in weekends))
    m["WeekendClosesHedged"] = f"{sum(f(r, 'run_closes') * f(r, 'run_share_hedged') for r in weekends) / wk_closes * 100:.0f}\\%"
    all_closes = sum(f(r, "run_closes") for r in weekend)
    hedged = sum(f(r, "run_closes") * f(r, "run_share_hedged") for r in weekend)
    m["RunHedgedAll"] = f"{hedged / all_closes * 100:.0f}\\%"

    # The pool funding C_prog's hedge margin, single-asset book.
    p = by_key([r for r in pool if r["pool"] == "singles"], "label")["C_prog|max"]
    m["PoolUtilPeak"] = pct(f(p, "utilisation_peak"), 0)
    m["PoolUtilMean"] = pct(f(p, "utilisation_mean"), 0)
    m["PoolClosesAbove"] = thousands(f(p, "closes_above_ceiling"))
    m["PoolCloses"] = thousands(f(p, "closes"))
    m["PoolMarginPeak"] = usd(f(p, "margin_peak_usd"))
    p80 = by_key([r for r in pool if r["pool"] == "singles"], "label")["C_prog|frac80"]
    m["PoolMarginPeakEighty"] = usd(f(p80, "margin_peak_usd"))
    n_accounts = len(meta["flat_class"])
    m["HedgedClosesShareCprog"] = f"{f(c_max, 'hedged_closes') / (n_accounts * f(p, 'closes')) * 100:.0f}\\%"
    m["PoolMarginPeakDate"] = p["margin_peak_date"]

    # Episodes: bad debt and collateral kept per regime, summed over the accounts of an episode.
    short_names = {
        "weekend 2020-03-13 to 16": "weekend of 13--16 Mar 2020",
        "largest earnings down gap: META 2022-10-27": "META earnings, 27 Oct 2022",
        "largest earnings up gap: NVDA 2023-05-25": "NVDA earnings, 25 May 2023",
        "largest single-name weekend/holiday down gap: TSLA 2020-09-08": "TSLA Labor Day, 8 Sep 2020",
        "largest Friday-to-Monday down gap: NVDA 2024-08-05": "NVDA weekend, 5 Aug 2024",
        "NVDA +33% open of 2026-11-23": "NVDA weekend, 23 Nov 2026",
        "synthetic: 1.5 x the name's worst gap, weekend of 2020-03-13 to 16": "synthetic, 1.5\\texttimes{} worst gap",
    }
    regimes = ("A", "B", "C_maint", "C_prog", "C_prog_keeper_missed")
    order: list[str] = []
    agg: dict[tuple[str, str], list[float]] = {}
    for r in episodes:
        if r["label"] not in regimes:
            continue  # the counterfactual carry short is discussed in the text, not tabulated
        episode = r["episode"]
        if episode not in short_names:
            raise GenerationError(f"unknown episode {episode!r}")
        if episode not in order:
            order.append(episode)
        cur = agg.setdefault((episode, r["label"]), [0.0, 0.0, 0.0])
        cur[0] += f(r, "bad_debt_usd")
        cur[1] += f(r, "collateral_after_open_close_usd")
        cur[2] += 1
    rows = []
    for episode in order:
        n = int(agg[(episode, "C_prog")][2])
        line = [short_names[episode] + (f" ({n} accounts)" if n > 1 else "")]
        for reg in regimes:
            bad, kept, _ = agg[(episode, reg)]
            line.append(f"{usd(bad)} / {usd(kept)}")
        rows.append(line)
    episodes_tab = table("lrrrrr", ["episode", "A, flat", "B", "C$_{\\text{maint}}$", "C$_{\\text{prog}}$",
                                    "C$_{\\text{prog}}$, keeper missed"], rows)
    gaps = {(r["episode"], r["account"]): f(r, "gap") for r in episodes}
    m["MetaGap"] = f"{gaps[('largest earnings down gap: META 2022-10-27', 'METAx')] * 100:+.1f}\\%"
    m["NvdaGap"] = f"{gaps[('NVDA +33% open of 2026-11-23', 'NVDAx')] * 100:+.0f}\\%"
    meta_ep = "largest earnings down gap: META 2022-10-27"
    m["MetaKeptCprog"] = usd(agg[(meta_ep, "C_prog")][1])
    m["MetaKeptB"] = usd(agg[(meta_ep, "B")][1])
    m["MetaBadA"] = usd(agg[(meta_ep, "A")][0])
    m["MetaBadCprogMissed"] = usd(agg[(meta_ep, "C_prog_keeper_missed")][0])
    covid = "weekend 2020-03-13 to 16"
    m["CovidKeptCprog"] = usd(agg[(covid, "C_prog")][1])
    m["CovidKeptB"] = usd(agg[(covid, "B")][1])
    m["CovidKeptA"] = usd(agg[(covid, "A")][1])
    covid_prog = [r for r in episodes if r["episode"] == covid and r["label"] == "C_prog"]
    m["CovidAccounts"] = len(covid_prog)
    m["CovidUnhedgedBefore"] = sum(r["prev_close_action"] == "none" for r in covid_prog)
    if not all(r["open_outcome"].startswith("hedge") for r in covid_prog):
        raise GenerationError("the text says every March 2020 account under C_prog was hedged at the open")
    synthetic = "synthetic: 1.5 x the name's worst gap, weekend of 2020-03-13 to 16"
    m["SynthBadA"] = usd(agg[(synthetic, "A")][0])
    m["SynthBadB"] = usd(agg[(synthetic, "B")][0])
    m["SynthBadCprog"] = usd(agg[(synthetic, "C_prog")][0])
    nvda_up = "NVDA +33% open of 2026-11-23"
    m["NvdaUpBadA"] = usd(agg[(nvda_up, "A")][0])
    m["NvdaUpBadCprog"] = usd(agg[(nvda_up, "C_prog")][0])
    m["NvdaUpBadB"] = usd(agg[(nvda_up, "B")][0])
    nvda_rows = [r for r in episodes if r["episode"] == nvda_up and r["label"] in ("A", "B", "C_prog")]
    if not all("liquidation" in r["prev_close_action"] for r in nvda_rows):
        raise GenerationError("the text says the NVDA 2026 losses come from a liquidation at the previous close")
    return {"tab_backtest.tex": headline, "tab_differences.tex": differences, "tab_keeper.tex": keeper_tab,
            "tab_kappa.tex": kappa_tab, "tab_episodes.tex": episodes_tab}


def input_manifest() -> str:
    """SHA-256 of every file this script reads, so the paper states exactly what it was built from."""
    files = sorted([OUT / "risk-params.json", OUT / "gap_stats.md", INPUTS / "universe.csv",
                    INPUTS / "exit_costs.csv", INPUTS / "perp_markets.csv", *sorted(BT.glob("*.csv")),
                    BT / "inputs.json"])
    lines = [f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.relative_to(REPO).as_posix()}" for p in files]
    return "\n".join(lines) + "\n"


# --------------------------------------------------------------------------------------------------- main


def generate() -> dict[str, str]:
    params = read_json(OUT / "risk-params.json")
    derived = verify_calibration(params)
    m = Macros()
    files: dict[str, str] = {}
    files.update(calibration_outputs(params, derived, m))
    files.update(data_outputs(m))
    files.update(backtest_outputs(m))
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
