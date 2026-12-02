"""Markdown tables for the generated reports (risk/out/*.md). Values in bps unless a column says z."""
from __future__ import annotations

import polars as pl


def md_table(df: pl.DataFrame) -> str:
    cols = df.columns
    lines = ["| " + " | ".join(cols) + " |", "|" + "---|" * len(cols)]
    for r in df.iter_rows():
        cells = []
        for v in r:
            if v is None:
                cells.append("")
            elif isinstance(v, float):
                cells.append(f"{v:,.0f}" if abs(v) >= 100 else f"{v:.2f}")
            else:
                cells.append(str(v))
        lines.append("| " + " | ".join(cells) + " |")
    return "\n".join(lines)


def to_bps(df: pl.DataFrame, cols: list[str]) -> pl.DataFrame:
    return df.with_columns([(pl.col(c) * 1e4).round(0) for c in cols if c in df.columns])


def raw_cols(df: pl.DataFrame) -> list[str]:
    return [c for c in df.columns if c.startswith("raw_") and c not in ("raw_n",) and "gpd_xi" not in c]
