import type { Calendar } from "@vigil/client";
import type { ReactNode } from "react";

import type { ClockAsset } from "../../lib/clock.ts";
import type { DeskListing } from "../../lib/desk.ts";

/** What the server read for the terminal before any wallet connects. */
export interface DeskSource {
  /** Null: the clock could not be read, and no session is assumed. */
  readonly calendar: Calendar | null;
  /** The listed tokens with their weight tables, as the Clock page reads them. */
  readonly assets: readonly ClockAsset[];
  /** Null: the pool or its listed assets could not be read. */
  readonly listing: DeskListing | null;
}

/** The terminal's five panels. Each keeps its place and its size whatever it has to say. */
export function DeskLayout({
  serious,
  banner,
  bar,
  account,
  positions,
  activity,
  ticket,
}: {
  /** The account is under maintenance: nothing on the page moves. */
  readonly serious: boolean;
  /** A line above everything, for what the whole page must say (the demo is fictional). */
  readonly banner?: ReactNode;
  readonly bar: ReactNode;
  readonly account: ReactNode;
  readonly positions: ReactNode;
  readonly activity: ReactNode;
  readonly ticket: ReactNode;
}): ReactNode {
  return (
    <div
      className="play term desk"
      data-serious={serious || undefined}
      data-banner={banner === undefined ? undefined : ""}
    >
      <h1 className="sr-only">Borrow</h1>
      {banner !== undefined && <div className="t-panel desk-banner">{banner}</div>}
      <section className="t-panel t-bar" aria-label="Market">
        {bar}
      </section>
      <section className="t-panel desk-account" aria-label="Account">
        {account}
      </section>
      <section className="t-panel desk-positions" aria-label="Positions">
        {positions}
      </section>
      <section className="t-panel desk-activity" aria-label="Activity">
        {activity}
      </section>
      <section className="t-panel t-ticket desk-ticket" aria-label="Order and cash ticket">
        {ticket}
      </section>
    </div>
  );
}
