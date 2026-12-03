import { fromNewYork, sessionState, toNewYork } from "@vigil/client";
import type { Calendar, Session } from "@vigil/client";
import type { ReactNode } from "react";

import { formatNewYork } from "../../lib/format.ts";
import { SESSION_COPY } from "./session-copy.ts";

interface Segment {
  /** Null: the calendar does not cover this stretch. */
  readonly session: Session | null;
  readonly from: number;
  readonly to: number;
}

function segmentsOfDay(calendar: Calendar, day: number): Segment[] {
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

const DAY_NAME = new Intl.DateTimeFormat("en-US", {
  timeZone: "UTC",
  weekday: "short",
  day: "numeric",
  month: "short",
});

const SESSIONS: readonly Session[] = ["OPEN", "EXTENDED", "NIGHT", "WEEKEND"];

/** The next seven New York days, one bar per day: when the market is there and when it is not. */
export function WeekStrip({
  calendar,
  now,
}: {
  readonly calendar: Calendar;
  readonly now: number;
}): ReactNode {
  const today = toNewYork(now).day;
  return (
    <figure className="week">
      <ul className="week-legend">
        {SESSIONS.map((session) => (
          <li key={session}>
            <span className="swatch" data-session={session} aria-hidden />
            <strong>{session}</strong> {SESSION_COPY[session].hours}
          </li>
        ))}
      </ul>
      <ol>
        {Array.from({ length: 7 }, (_, offset) => {
          const day = today + offset;
          const segments = segmentsOfDay(calendar, day);
          const start = fromNewYork(day, 0);
          const length = fromNewYork(day + 1, 0) - start;
          const percent = (seconds: number): string => `${String((seconds / length) * 100)}%`;
          const label = DAY_NAME.format(day * 86_400_000);
          return (
            <li key={day}>
              <span className="week-day figures">{label}</span>
              <span
                className="week-track"
                role="img"
                aria-label={`${label}: ${segments
                  .map((s) => `${s.session ?? "not covered"} from ${formatNewYork(s.from)}`)
                  .join(", ")}`}
              >
                {segments.map((segment) => (
                  <span
                    key={segment.from}
                    className="week-segment"
                    data-session={segment.session ?? "NONE"}
                    style={{ width: percent(segment.to - segment.from) }}
                    title={`${segment.session ?? "Not covered"}: ${formatNewYork(segment.from)} to ${formatNewYork(segment.to)}`}
                  >
                    {segment.to - segment.from >= 5 * 3600 && (segment.session ?? "NO DATA")}
                  </span>
                ))}
                {offset === 0 && (
                  <span className="week-now" style={{ left: percent(now - start) }} />
                )}
              </span>
            </li>
          );
        })}
      </ol>
      <figcaption className="muted">
        New York time, midnight to midnight. The marker is now.
      </figcaption>
    </figure>
  );
}
