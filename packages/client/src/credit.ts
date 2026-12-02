/**
 * Credit of a position under the weight table (docs/contracts/program-interface.md, "The exit
 * clock and the credit function"). Hedged notional is 0 in the program's current slice, so the
 * whole value goes through the size brackets.
 */

import type { Address } from "@solana/kit";

import type { Asset, WeightRow } from "./accounts.ts";
import { COLLATERAL_FLAGS } from "./view-collateral.ts";
import type { CollateralView, Session } from "./view-collateral.ts";

/** The order of `Asset.weights.rows`. */
export const ROW_NAMES = ["OPEN", "EXTENDED", "NIGHT", "WEEKEND", "EVENT"] as const;
export type RowName = (typeof ROW_NAMES)[number];
export type CreditLevel = "initial" | "maintenance";
type Weights = Asset["weights"];

const BPS = 10_000n;

/** `floor((w0·s0 + w1·s1 + w2·s2) / 10_000)`: each slice of the value takes its tier's weight. */
export function bracketCredit(
  value: bigint,
  [first, second]: readonly [bigint, bigint],
  tiers: WeightRow["tiers"],
  level: CreditLevel,
): bigint {
  const slice0 = value < first ? value : first;
  const slice1 = value < second ? value - slice0 : second - slice0;
  const slice2 = value - slice0 - slice1;
  const [w0, w1, w2] = tiers.map((tier) => BigInt(tier[level]));
  return ((w0 ?? 0n) * slice0 + (w1 ?? 0n) * slice1 + (w2 ?? 0n) * slice2) / BPS;
}

/** The lowest bracketed credit over a set of rows: the program takes the minimum. */
export function creditForRows(
  weights: Weights,
  rows: readonly RowName[],
  value: bigint,
  level: CreditLevel,
): bigint {
  const credits = rows.map((name) => {
    const row = weights.rows[ROW_NAMES.indexOf(name)];
    if (row === undefined) {
      throw new RangeError(`no ${name} row in the weight table`);
    }
    return bracketCredit(value, weights.sizeThresholdsUsd, row.tiers, level);
  });
  return credits.reduce((lowest, credit) => (credit < lowest ? credit : lowest));
}

export function flagNames(flags: number): string[] {
  return Object.entries(COLLATERAL_FLAGS).flatMap(([name, bit]) => (flags & bit ? [name] : []));
}

export interface BuyingPower {
  /** The program's own total (`credit_init`), under the exit clock in force. Micro-USD. */
  readonly now: bigint;
  /** Under the lower of the EXTENDED and NIGHT rows. */
  readonly tonight: bigint;
  /** Under the WEEKEND row. */
  readonly weekend: bigint;
  readonly sessionNow: Session | null;
  readonly nextSession: Session | null;
  readonly flags: readonly string[];
}

/** `weights` of each position's mint, from its Asset account. */
export function buyingPower(
  view: CollateralView,
  weights: ReadonlyMap<Address, Weights>,
): BuyingPower {
  const over = (rows: readonly RowName[]): bigint =>
    view.positions.reduce((total, position) => {
      const table = weights.get(position.mint);
      if (table === undefined) {
        throw new RangeError(`no weight table for ${position.mint}`);
      }
      return total + creditForRows(table, rows, position.valueInit, "initial");
    }, 0n);
  return {
    now: view.creditInit,
    tonight: over(["EXTENDED", "NIGHT"]),
    weekend: over(["WEEKEND"]),
    sessionNow: view.sessionNow,
    nextSession: view.nextSession,
    flags: flagNames(view.flags),
  };
}
