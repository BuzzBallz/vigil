import { PRE_WINDOW_SECONDS, sessionState } from "@vigil/client";
import type { Calendar, Session } from "@vigil/client";

export interface NextChange {
  /** The session boundary at which the figure differs. */
  readonly at: number;
  /** When the new figure starts to apply: a fall applies from the PRE window. */
  readonly appliesFrom: number;
  readonly to: Session;
  readonly before: bigint;
  readonly after: bigint;
}

/** The first boundary ahead that changes the figure; quiet boundaries are skipped. */
export function nextChange(
  calendar: Calendar,
  now: number,
  figure: (session: Session) => bigint,
): NextChange | null {
  let ts = now;
  // Two weeks of boundaries: more than any run of closed days.
  for (let step = 0; step < 56; step++) {
    const state = sessionState(calendar, ts);
    if (state === null) return null;
    const before = figure(state.session);
    const after = figure(state.nextSession);
    if (before !== after) {
      const at = state.nextBoundary;
      const appliesFrom = after < before ? at - PRE_WINDOW_SECONDS : at;
      return { at, appliesFrom, to: state.nextSession, before, after };
    }
    ts = state.nextBoundary;
  }
  return null;
}
