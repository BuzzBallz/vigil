import { ROW_NAMES, sessionState } from "@vigil/client";
import type { Calendar, Session } from "@vigil/client";
import type { ReactNode } from "react";

import type { AccountClock } from "../../lib/chain.ts";
import type { ClockAsset } from "../../lib/clock.ts";
import { formatBps, formatNewYork } from "../../lib/format.ts";

interface Boundary {
  readonly at: number;
  readonly from: Session;
  readonly to: Session;
}

/** The session boundaries after `now`, as far as the calendar answers. */
function boundaries(calendar: Calendar, now: number, count: number): Boundary[] {
  const found: Boundary[] = [];
  let ts = now;
  while (found.length < count) {
    const state = sessionState(calendar, ts);
    if (state === null) break;
    found.push({ at: state.nextBoundary, from: state.session, to: state.nextSession });
    ts = state.nextBoundary;
  }
  return found;
}

interface Change {
  readonly token: string;
  readonly from: number;
  readonly to: number;
}

/** Initial and unhedged weight of the first size tier, for the assets whose weight moves. */
function changes(assets: readonly ClockAsset[], boundary: Boundary): Change[] {
  return assets.flatMap(({ token, weights }) => {
    const of = (session: Session): number =>
      weights.rows[ROW_NAMES.indexOf(session)]?.tiers[0]?.initial ?? 0;
    const from = of(boundary.from);
    const to = of(boundary.to);
    return from === to ? [] : [{ token, from, to }];
  });
}

function HedgeNote({
  falls,
  boundary,
  account,
}: {
  readonly falls: boolean;
  readonly boundary: Boundary;
  readonly account: AccountClock | null;
}): ReactNode {
  if (!falls) {
    return <p>Weights rise: a hedge placed for the closure can be reduced or closed.</p>;
  }
  return (
    <>
      <p>
        From <span className="figures">{formatNewYork(boundary.at - 900)}</span> (the PRE window)
        the lower weights already apply. Anyone can then call <code>rebalance_hedge</code>: an
        account that would not stay healthy gets a short on the matching Phoenix perp, placed while
        the perp is still externally priced.
      </p>
      {account !== null && (
        <p className="chip lamp">
          {account[boundary.to].healthy
            ? `Your account stays healthy under ${boundary.to} weights: no hedge needed.`
            : `Your account would not stay healthy under ${boundary.to} weights: it is due a hedge.`}
        </p>
      )}
    </>
  );
}

/** What happens in the next 24 hours, and the next time any weight moves. */
export function Ahead({
  calendar,
  assets,
  now,
  account,
}: {
  readonly calendar: Calendar;
  readonly assets: readonly ClockAsset[];
  readonly now: number;
  readonly account: AccountClock | null;
}): ReactNode {
  const ahead = boundaries(calendar, now, 24);
  const soon = ahead.filter((boundary) => boundary.at <= now + 86_400);
  const move = ahead.find((boundary) => changes(assets, boundary).length > 0);
  const moved = move === undefined ? [] : changes(assets, move);
  return (
    <>
      <h2>What happens next</h2>
      <h3>In the next 24 hours</h3>
      {soon.length === 0 ? (
        <p>No session boundary in the next 24 hours.</p>
      ) : (
        <ol className="timeline">
          {soon.map((boundary) => {
            const count = changes(assets, boundary).length;
            return (
              <li key={boundary.at}>
                <span className="figures">{formatNewYork(boundary.at)}</span>
                <span>
                  {boundary.from} to <strong>{boundary.to}</strong>
                </span>
                <span className="muted">
                  {count === 0
                    ? "no weight changes"
                    : `${String(count)} of ${String(assets.length)} weights change`}
                </span>
              </li>
            );
          })}
        </ol>
      )}
      <h3>Next weight change</h3>
      {move === undefined ? (
        <p>None found within the calendar&apos;s coverage.</p>
      ) : (
        <>
          <p>
            <span className="figures">{formatNewYork(move.at)}</span>, {move.from} to{" "}
            <strong>{move.to}</strong>.
          </p>
          <HedgeNote
            falls={moved.some((change) => change.to < change.from)}
            boundary={move}
            account={account}
          />
          <table>
            <thead>
              <tr>
                <th>Token</th>
                <th>{move.from}</th>
                <th>{move.to}</th>
              </tr>
            </thead>
            <tbody>
              {moved.map((change) => (
                <tr key={change.token}>
                  <td>{change.token}</td>
                  <td className="figures">{formatBps(change.from)}</td>
                  <td className="figures">{formatBps(change.to)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          <p className="muted">
            Initial weight of an unhedged position, first size tier. Earnings and corporate-action
            overlays are not included.
          </p>
        </>
      )}
    </>
  );
}
