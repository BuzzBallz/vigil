"use client";

import type { Calendar, RowName } from "@vigil/client";
import { useState } from "react";
import type { PointerEvent, ReactNode } from "react";

import { formatNewYork, formatUsd } from "../../lib/format.ts";
import { limitSeries } from "../../lib/limit-series.ts";

const HORIZONS = [1, 3, 7] as const;
const W = 720;
const H = 200;
const BAND = 14;

/** The borrow limit over the coming days: a step line, the sessions below it, now on the left. */
export function LimitChart({
  calendar,
  now,
  amountFor,
}: {
  readonly calendar: Calendar;
  readonly now: number;
  readonly amountFor: (rows: readonly RowName[]) => bigint;
}): ReactNode {
  const [days, setDays] = useState<(typeof HORIZONS)[number]>(7);
  const [cursor, setCursor] = useState<number | null>(null);
  const horizon = days * 86_400;
  const steps = limitSeries(calendar, amountFor, now, horizon);
  const top = Math.max(1, ...steps.map((step) => Number(step.amount ?? 0n)));
  const x = (ts: number): number => ((ts - now) / horizon) * W;
  const y = (amount: bigint): number => (H - BAND - 8) * (1 - Number(amount) / (top * 1.08)) + 4;

  let path = "";
  let pen = false;
  for (const step of steps) {
    if (step.amount === null) {
      pen = false;
      continue;
    }
    const level = y(step.amount).toFixed(1);
    path += `${pen ? "L" : "M"}${x(step.from).toFixed(1)} ${level} L${x(step.to).toFixed(1)} ${level} `;
    pen = true;
  }

  const at = cursor === null ? undefined : steps.find((s) => s.from <= cursor && cursor < s.to);
  const move = (event: PointerEvent<SVGSVGElement>): void => {
    const box = event.currentTarget.getBoundingClientRect();
    setCursor(now + ((event.clientX - box.left) / box.width) * horizon);
  };
  const changes = steps.slice(1).filter((s) => s.amount !== null);

  return (
    <figure className="limit-chart">
      <div className="chart-head">
        <p className="figures" aria-live="off">
          {at === undefined || cursor === null
            ? "Move over the line to read it"
            : `${formatNewYork(cursor)} · ${at.session ?? "not covered"} · ${at.amount === null ? "not available" : formatUsd(at.amount)}`}
        </p>
        <div className="switch" role="group" aria-label="Chart range">
          {HORIZONS.map((value) => (
            <button
              key={value}
              type="button"
              aria-pressed={days === value}
              onClick={() => {
                setDays(value);
              }}
            >
              {value}d
            </button>
          ))}
        </div>
      </div>
      <svg
        viewBox={`0 0 ${String(W)} ${String(H)}`}
        preserveAspectRatio="none"
        role="img"
        aria-label={`Borrow limit over the next ${String(days)} days`}
        onPointerMove={move}
        onPointerLeave={() => {
          setCursor(null);
        }}
      >
        {steps.map((step) => (
          <rect
            key={step.from}
            className="limit-band"
            data-session={step.session ?? "NONE"}
            x={x(step.from)}
            y={H - BAND}
            width={Math.max(0, x(step.to) - x(step.from))}
            height={BAND}
          />
        ))}
        <path className="limit-line" d={path} vectorEffect="non-scaling-stroke" />
        <line
          className="limit-now"
          x1={0}
          x2={0}
          y1={0}
          y2={H - BAND}
          vectorEffect="non-scaling-stroke"
        />
        {cursor !== null && (
          <line
            className="limit-cursor"
            x1={x(cursor)}
            x2={x(cursor)}
            y1={0}
            y2={H}
            vectorEffect="non-scaling-stroke"
          />
        )}
      </svg>
      <figcaption className="sr-only">
        Borrow limit now {steps[0]?.amount == null ? "not available" : formatUsd(steps[0].amount)}.
        {changes.slice(0, 8).map((step) => (
          <span key={step.from}>
            {" "}
            From {formatNewYork(step.from)}: {step.amount === null ? "" : formatUsd(step.amount)}.
          </span>
        ))}
      </figcaption>
      <p className="muted chart-scale figures">
        <span>0</span>
        <span>{formatUsd(BigInt(Math.round(top)))}</span>
      </p>
    </figure>
  );
}
