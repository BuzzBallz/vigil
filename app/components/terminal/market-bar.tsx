import type { RowName, Session, SessionState } from "@vigil/client";
import type { ReactNode } from "react";

import type { ClockAsset } from "../../lib/clock.ts";
import { formatBps, formatCountdown, formatNewYork } from "../../lib/format.ts";
import { lowestWeight } from "../../lib/weight-rows.ts";
import type { WeightLine } from "../../lib/weight-rows.ts";
import { rowsNow } from "../clock/cards.ts";
import { Roll } from "../clock/roll.tsx";
import { SESSION_COPY } from "../clock/session-copy.ts";

/** The token, the session and what the weights are now, tonight and over the weekend. */
export function MarketBar({
  assets,
  asset,
  onMint,
  state,
  now,
  night,
  lines,
  sourceLabel,
}: {
  readonly assets: readonly ClockAsset[];
  readonly asset: ClockAsset;
  readonly onMint: (mint: string) => void;
  readonly state: SessionState;
  readonly now: number;
  readonly night: Session | null;
  readonly lines: readonly WeightLine[];
  readonly sourceLabel: string;
}): ReactNode {
  const pair = (rows: readonly RowName[] | null): ReactNode => {
    const initial = rows === null ? null : lowestWeight(lines, rows, "initial");
    const maintenance = rows === null ? null : lowestWeight(lines, rows, "maintenance");
    return initial === null || maintenance === null
      ? "not available"
      : `${formatBps(initial)} / ${formatBps(maintenance)}`;
  };
  const items: readonly (readonly [string, ReactNode])[] = [
    ["Initial / maintenance now", pair(rowsNow(state))],
    ["Tonight", pair(night === null ? null : ["EXTENDED", night])],
    ["Weekend", pair(["WEEKEND"])],
    ["Source", sourceLabel],
  ];
  return (
    <div className="market-bar">
      <label className="market-select">
        <span className="sr-only">Token</span>
        <select
          value={asset.mint}
          onChange={(event) => {
            onMint(event.target.value);
          }}
        >
          {assets.map((candidate) => (
            <option key={candidate.mint} value={candidate.mint}>
              {candidate.token}
            </option>
          ))}
        </select>
      </label>
      <p className="chip lamp">
        {state.session}
        {state.pre && ` · PRE ${state.nextSession}`}
      </p>
      <p className="market-item">
        <span className="muted">{SESSION_COPY[state.nextSession].name} in</span>{" "}
        <strong className="figures">
          <Roll text={formatCountdown(state.nextBoundary - now)} />
        </strong>{" "}
        <span className="muted figures">{formatNewYork(state.nextBoundary)}</span>
      </p>
      {items.map(([label, value]) => (
        <p key={label} className="market-item">
          <span className="muted">{label}</span> <strong className="figures">{value}</strong>
        </p>
      ))}
    </div>
  );
}
