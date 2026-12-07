import { ROW_NAMES, bracketCredit } from "@vigil/client";
import type { Asset, RowName, SessionState } from "@vigil/client";

import { rowsNow } from "../components/clock/cards.ts";

export interface WeightLine {
  readonly row: RowName;
  /** Basis points of the typed value that count towards the borrow limit. */
  readonly initial: number;
  /** Basis points that count before the account is liquidated. */
  readonly maintenance: number;
  readonly inForce: boolean;
}

/** One line per row, at the size bracket the typed value falls in (the first when no value). */
export function weightLines(
  weights: Asset["weights"],
  value: bigint | null,
  state: SessionState | null,
): WeightLine[] {
  const forced: readonly RowName[] = state === null ? [] : rowsNow(state);
  return ROW_NAMES.map((row, index) => {
    const tiers = weights.rows[index]?.tiers;
    if (tiers === undefined) throw new RangeError(`no ${row} row in the weight table`);
    const bps = (level: "initial" | "maintenance"): number =>
      value === null || value <= 0n
        ? tiers[0][level]
        : Number((bracketCredit(value, weights.sizeThresholdsUsd, tiers, level) * 10_000n) / value);
    return {
      row,
      initial: bps("initial"),
      maintenance: bps("maintenance"),
      inForce: forced.includes(row),
    };
  });
}

/** The lowest weight over a set of rows, as the program takes it; null when a row is unknown. */
export function lowestWeight(
  lines: readonly WeightLine[],
  rows: readonly RowName[],
  level: "initial" | "maintenance",
): number | null {
  const found = rows.map((row) => lines.find((line) => line.row === row)?.[level]);
  return found.some((bps) => bps === undefined) ? null : Math.min(...(found as number[]));
}
