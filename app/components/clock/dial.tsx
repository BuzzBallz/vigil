import { fromNewYork, toNewYork } from "@vigil/client";
import type { Calendar } from "@vigil/client";
import type { ReactNode } from "react";

import { formatNewYork } from "../../lib/format.ts";
import { segmentsOfDay } from "./segments.ts";
import type { Segment } from "./segments.ts";
import { SESSION_COPY } from "./session-copy.ts";

const CENTRE = 200;
const RADIUS = 176;

/** A point of the dial: midnight at the top, one turn per day. */
function point(turn: number, radius: number): string {
  const angle = turn * 2 * Math.PI;
  const x = CENTRE + radius * Math.sin(angle);
  const y = CENTRE - radius * Math.cos(angle);
  return `${x.toFixed(2)} ${y.toFixed(2)}`;
}

function arc(from: number, to: number): string {
  const large = to - from > 0.5 ? 1 : 0;
  return `M${point(from, RADIUS)}A${String(RADIUS)} ${String(RADIUS)} 0 ${String(large)} 1 ${point(to, RADIUS)}`;
}

const nameOf = (segment: Segment): string =>
  segment.session === null ? "Not covered" : SESSION_COPY[segment.session].name;

/** Today in New York as a 24-hour ring around the character, with a marker at now. */
export function Dial({
  calendar,
  now,
  onPreview,
  children,
}: {
  readonly calendar: Calendar;
  readonly now: number;
  readonly onPreview: (segment: Segment | null) => void;
  readonly children: ReactNode;
}): ReactNode {
  const { day } = toNewYork(now);
  const start = fromNewYork(day, 0);
  const length = fromNewYork(day + 1, 0) - start;
  const turn = (ts: number): number => (ts - start) / length;
  const segments = segmentsOfDay(calendar, day);
  const leave = (): void => {
    onPreview(null);
  };
  return (
    <div className="dial">
      <div className="dial-face">
        <svg viewBox="0 0 400 400" aria-hidden="true">
          <circle className="dial-rim" cx={CENTRE} cy={CENTRE} r={RADIUS} />
          {segments.map((segment, index) => {
            // A hair of rim between two segments; a whole-day segment stops short of closing.
            const from = turn(segment.from) + 0.004;
            const to = Math.max(from, turn(segment.to) - 0.004);
            return (
              <path
                key={segment.from}
                className="dial-segment"
                data-session={segment.session ?? "NONE"}
                d={arc(from, to)}
                style={{ animationDelay: `${String(index * 70)}ms` }}
                onPointerEnter={() => {
                  onPreview(segment);
                }}
                onPointerLeave={leave}
              />
            );
          })}
          {[0, 6, 12, 18].map((hour) => {
            const [x, y] = point(hour / 24, 142).split(" ");
            return (
              <text key={hour} className="dial-hour" x={x} y={y}>
                {String(hour).padStart(2, "0")}
              </text>
            );
          })}
          <g className="dial-hand" style={{ transform: `rotate(${String(turn(now) * 360)}deg)` }}>
            <path className="dial-marker" d="M188 2h24l-12 40z" />
          </g>
        </svg>
        <div className="dial-centre">{children}</div>
      </div>
      <ul className="dial-keys" aria-label="Today in New York">
        {segments.map((segment) => (
          <li key={segment.from}>
            <button
              type="button"
              aria-current={segment.from <= now && now < segment.to ? "time" : undefined}
              onPointerEnter={() => {
                onPreview(segment);
              }}
              onPointerLeave={leave}
              onFocus={() => {
                onPreview(segment);
              }}
              onBlur={leave}
            >
              <span className="swatch" data-session={segment.session ?? "NONE"} aria-hidden />
              <span className="figures">{formatNewYork(segment.from).slice(4, 9)}</span>{" "}
              {nameOf(segment)}
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}
