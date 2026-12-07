"use client";

import { creditForRows } from "@vigil/client";
import type { Asset, Calendar, RowName } from "@vigil/client";
import type { ReactNode } from "react";

import { useNow } from "../use-now.ts";
import { LimitChart } from "../terminal/limit-chart.tsx";

const POSITION = 1_000_000_000n;

/** The borrow limit of a $1,000 position over a week, drawn by the terminal's own chart. */
export function LandingChart({
  calendar,
  weights,
  serverNow,
}: {
  readonly calendar: Calendar;
  readonly weights: Asset["weights"];
  readonly serverNow: number;
}): ReactNode {
  const now = useNow(serverNow);
  return (
    <LimitChart
      calendar={calendar}
      now={now}
      amountFor={(rows: readonly RowName[]) => creditForRows(weights, rows, POSITION, "initial")}
    />
  );
}
