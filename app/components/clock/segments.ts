import { fromNewYork, sessionState } from "@vigil/client";
import type { Calendar, Session } from "@vigil/client";

export interface Segment {
  /** Null: the calendar does not cover this stretch. */
  readonly session: Session | null;
  readonly from: number;
  readonly to: number;
}

/** One New York day, midnight to midnight, cut at its session boundaries. */
export function segmentsOfDay(calendar: Calendar, day: number): Segment[] {
  const end = fromNewYork(day + 1, 0);
  const segments: Segment[] = [];
  let from = fromNewYork(day, 0);
  while (from < end) {
    const state = sessionState(calendar, from);
    const to = state === null ? end : Math.min(state.nextBoundary, end);
    segments.push({ session: state?.session ?? null, from, to });
    from = to;
  }
  return segments;
}
