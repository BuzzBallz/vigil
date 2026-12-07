import type { PerpMarket, SessionState } from "@vigil/client";
import { microUsdPerShare } from "@vigil/client";
import type { ReactNode } from "react";

import {
  formatBps,
  formatCountdown,
  formatNewYork,
  formatTimeOfDay,
  formatUsd,
} from "../../lib/format.ts";
import { Roll } from "../clock/roll.tsx";
import { SESSION_COPY } from "../clock/session-copy.ts";

export interface BarMarket {
  readonly index: number;
  readonly token: string;
  /** Undefined: not read yet. Null: the slot is not a live perp. */
  readonly market: PerpMarket | null | undefined;
  /** The token's weight for a small position, in basis points: now and in the next session. */
  readonly weightNowBps: number | null;
  readonly weightNextBps: number | null;
}

export interface BarRead {
  /** Milliseconds of the last read of the marks and positions on screen. Null: nothing read yet. */
  readonly at: number | null;
  /** A read is on its way: the dot beats, the figures stay. */
  readonly refreshing: boolean;
  /** The reader asked for it, or a step was just confirmed: the stamp says so. */
  readonly updating: boolean;
  /** The last read failed: the figures are the ones of `at`. */
  readonly error: string | null;
  readonly onRefresh: () => void;
}

/** The market in play, the session, and when the figures on screen were read. */
export function DeskBar({
  markets,
  selected,
  onSelect,
  state,
  silent,
  now,
  read,
}: {
  readonly markets: readonly BarMarket[];
  readonly selected: number | null;
  readonly onSelect: (index: number) => void;
  /** Null: the calendar does not cover this instant, or was not read. */
  readonly state: SessionState | null;
  /** What to say when `state` is null. */
  readonly silent: string;
  readonly now: number;
  readonly read: BarRead;
}): ReactNode {
  const market = markets.find((candidate) => candidate.index === selected);
  const mark = market?.market;
  const weight = market === undefined ? null : market.weightNowBps;
  return (
    <div className="market-bar desk-bar">
      {markets.length > 0 && (
        <label className="market-select">
          <span className="sr-only">Market</span>
          <select
            value={selected ?? ""}
            onChange={(event) => {
              onSelect(Number(event.target.value));
            }}
          >
            {markets.map((candidate) => (
              <option key={candidate.index} value={candidate.index}>
                {candidate.market?.symbol ?? candidate.token.replace(/x$/, "")}-PERP
              </option>
            ))}
          </select>
        </label>
      )}
      {market !== undefined && (
        <p className="market-item">
          <span className="muted">Phoenix mark</span>{" "}
          {mark === undefined ? (
            <span className="skeleton" style={{ width: "5.5ch" }} />
          ) : mark === null ? (
            <strong>not read</strong>
          ) : (
            <strong className="figures">
              <Roll text={formatUsd(microUsdPerShare(mark, mark.markTicks))} />
            </strong>
          )}
        </p>
      )}
      {state === null ? (
        <p className="chip">{silent}</p>
      ) : (
        <>
          <p className="chip lamp">
            {state.session}
            {state.pre && ` · PRE ${state.nextSession}`}
          </p>
          <p className="market-item">
            <span className="muted">{SESSION_COPY[state.nextSession].name} in</span>{" "}
            <strong className="figures">
              <Roll text={formatCountdown(state.nextBoundary - now)} />
            </strong>
          </p>
          <p className="market-item desk-wide">
            <span className="muted">Boundary</span>{" "}
            <strong className="figures">{formatNewYork(state.nextBoundary)}</strong>
          </p>
          {market !== undefined && weight !== null && (
            <p className="market-item">
              <span className="muted">
                <span className="desk-asis">{market.token}</span> weight,{" "}
                {market.weightNextBps === weight
                  ? `now and in ${SESSION_COPY[state.nextSession].name.toLowerCase()}`
                  : `now to ${SESSION_COPY[state.nextSession].name.toLowerCase()}`}
              </span>{" "}
              <strong className="figures">
                {formatBps(weight)}
                {market.weightNextBps !== null &&
                  market.weightNextBps !== weight &&
                  ` → ${formatBps(market.weightNextBps)}`}
              </strong>
            </p>
          )}
        </>
      )}
      <div
        className="desk-read"
        data-state={read.error !== null ? "stale" : read.refreshing ? "busy" : "idle"}
      >
        <span className="desk-pulse" aria-hidden="true" />
        <p className="market-item" role="status">
          <span className="muted">
            {read.error !== null
              ? "Chain not read since"
              : read.updating
                ? "Reading again, marks of"
                : "Marks and positions read"}
          </span>{" "}
          <strong className="figures">
            {read.at === null ? "not yet" : formatTimeOfDay(read.at)}
          </strong>
        </p>
        <button
          type="button"
          className="desk-refresh"
          onClick={read.onRefresh}
          title={read.error ?? "Read the chain again"}
        >
          Refresh
        </button>
      </div>
    </div>
  );
}
