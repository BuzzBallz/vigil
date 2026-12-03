import type { Session } from "@vigil/client";
import type { ReactNode } from "react";

import type { AccountClock } from "../../lib/chain.ts";
import { formatNewYork, formatUsd } from "../../lib/format.ts";
import type { NextChange } from "./next-change.ts";
import { SESSION_COPY } from "./session-copy.ts";

/** The one thing ahead that changes the figure, in a sentence. */
export function NextLine({
  change,
  now,
  account,
}: {
  readonly change: NextChange | null;
  readonly now: number;
  readonly account: AccountClock | null;
}): ReactNode {
  if (change === null) {
    return <p className="next">No change to your limit found within the calendar.</p>;
  }
  const falls = change.after < change.before;
  const weights = `${SESSION_COPY[change.to].name.toLowerCase()} weights`;
  const limit = formatUsd(change.after < 0n ? 0n : change.after);
  const due: Session | null = account !== null && !account[change.to].healthy ? change.to : null;
  return (
    <p className="next">
      {change.appliesFrom <= now ? (
        <>
          Already in force ahead of {formatNewYork(change.at)}: {weights} apply, your limit is{" "}
          <strong className="figures">{limit}</strong>.
        </>
      ) : (
        <>
          <span className="figures">{formatNewYork(change.appliesFrom)}</span>: {weights} apply,
          your limit {falls ? "drops" : "rises"} to <strong className="figures">{limit}</strong>.
        </>
      )}
      {due !== null && (
        <strong className="error">
          Your account would not stay covered under {weights}: it is due a hedge.
        </strong>
      )}
    </p>
  );
}
