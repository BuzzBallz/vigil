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
  const forced = state === null ? [] : rowsNow(state);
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
