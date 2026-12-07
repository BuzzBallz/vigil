import { PRE_WINDOW_SECONDS, creditForRows, sessionState } from "@vigil/client";
import type { Asset, Calendar, Session } from "@vigil/client";

import { rowsNow } from "../components/clock/cards.ts";

export interface LimitStep {
  readonly from: number;
  readonly to: number;
  /** Micro-USD that can be borrowed over the step; null where the calendar has no answer. */
  readonly amount: bigint | null;
  /** The session at the start of the step; null where the calendar has no answer. */
  readonly session: Session | null;
}

/** The borrow limit over [from, from + horizon), as steps: a fall applies from the PRE window. */
export function limitSeries(
  calendar: Calendar,
  weights: Asset["weights"],
  value: bigint,
  from: number,
  horizon: number,
): LimitStep[] {
  const end = from + horizon;
  const steps: LimitStep[] = [];
  let ts = from;
  while (ts < end) {
    const state = sessionState(calendar, ts);
    if (state === null) {
      steps.push({ from: ts, to: end, amount: null, session: null });
      break;
    }
    const preStart = state.nextBoundary - PRE_WINDOW_SECONDS;
    const to = Math.min(end, state.pre || preStart <= ts ? state.nextBoundary : preStart);
    const amount = creditForRows(weights, rowsNow(state), value, "initial");
    const last = steps[steps.length - 1];
    if (last?.amount === amount && last.to === ts) {
      steps[steps.length - 1] = { ...last, to };
    } else {
      steps.push({ from: ts, to, amount, session: state.session });
    }
    ts = to;
  }
  return steps;
}
