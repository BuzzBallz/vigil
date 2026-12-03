import { creditForRows } from "@vigil/client";
import type { Asset, RowName, Session, SessionState } from "@vigil/client";

import type { AccountClock } from "../../lib/chain.ts";

export interface Card {
  readonly label: "Now" | "Tonight" | "This weekend";
  /** Micro-USD that can be borrowed; null when there is nothing to compute. */
  readonly amount: bigint | null;
  /** The gauge: 0 empty, 1 the whole of what it is measured against. */
  readonly level: number;
}

const ratio = (part: bigint, whole: bigint): number =>
  whole <= 0n ? 0 : Math.min(1, Math.max(0, Number((part * 10_000n) / whole) / 10_000));

/** The rows in force: both sides of the boundary inside the PRE window. */
export const rowsNow = (state: SessionState): RowName[] =>
  state.pre ? [state.session, state.nextSession] : [state.session];

/** A typed position, unhedged and before any debt. The gauge is the weight. */
export function simulatedCards(
  weights: Asset["weights"],
  value: bigint | null,
  state: SessionState,
  night: Session | null,
): Card[] {
  const card = (label: Card["label"], rows: readonly RowName[] | null): Card => {
    if (rows === null || value === null || value === 0n) return { label, amount: null, level: 0 };
    const amount = creditForRows(weights, rows, value, "initial");
    return { label, amount, level: ratio(amount, value) };
  };
  return [
    card("Now", rowsNow(state)),
    card("Tonight", night === null ? null : ["EXTENDED", night]),
    card("This weekend", ["WEEKEND"]),
  ];
}

/** What can still be borrowed over the coming evening and night. Null: not covered. */
export function tonightPower(account: AccountClock, night: Session | null): bigint | null {
  if (night === null) return null;
  const evening = account.EXTENDED.buyingPower;
  const later = account[night].buyingPower;
  return later < evening ? later : evening;
}

/** A margin account. The gauge is what is left of the initial credit. */
export function accountCards(account: AccountClock, night: Session | null): Card[] {
  const card = (label: Card["label"], amount: bigint | null): Card => ({
    label,
    amount,
    level: amount === null ? 0 : ratio(amount, account.NOW.creditInit + account.NOW.equity),
  });
  return [
    card("Now", account.NOW.buyingPower),
    card("Tonight", tonightPower(account, night)),
    card("This weekend", account.WEEKEND.buyingPower),
  ];
}

/** The life bar: how far the account is from failing maintenance. */
export function health(account: AccountClock): number {
  const { creditMaint, equity, debt } = account.NOW;
  return ratio(creditMaint + equity - debt, creditMaint + equity);
}
