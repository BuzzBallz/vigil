import Link from "next/link";
import type { ReactNode } from "react";

import type { ClockSource } from "../../lib/clock.ts";

type Ready = Extract<ClockSource, { status: "ok" }>;

/** Where each figure was read. */
export function SourcesList({
  source,
  account,
}: {
  readonly source: Ready;
  readonly account: "none" | "chain" | "demo";
}): ReactNode {
  return (
    <ul>
      <li>
        Calendar:{" "}
        {source.calendarSource === "chain"
          ? "the pool's calendar account."
          : "NYSE trading days, December 2026 to December 2027."}
      </li>
      <li>
        Weights:{" "}
        {source.poolDeployed ? (
          "read on chain, token by token."
        ) : (
          <>
            Vigil&apos;s <a href={"/receipts/risk-calibration"}>risk calibration</a>.
          </>
        )}{" "}
        <Link href="/risk">See every weight</Link>.
      </li>
      <li>
        {account === "chain"
          ? "Amounts: your account, valued by the program. Nothing is sent."
          : account === "demo"
            ? "Amounts: a fictional account, with the real weights of its tokens."
            : "Amounts: simulated from the initial weights, before any debt."}
      </li>
      <li>
        Lower weights apply 15 minutes before a session changes. A hedge can then be placed on
        accounts that would not stay healthy.
      </li>
      {!source.poolDeployed && <li>No pool found on this cluster: no account is live.</li>}
      <li>The countdown follows the trading calendar.</li>
    </ul>
  );
}

/** One click from the figures: where each of them was read. */
export function Sources({
  source,
  account,
}: {
  readonly source: Ready;
  readonly account: "none" | "chain" | "demo";
}): ReactNode {
  return (
    <>
      <button type="button" className="link" popoverTarget="sources">
        Sources
      </button>
      <div id="sources" popover="auto" className="panel">
        <h2>Where these figures come from</h2>
        <SourcesList source={source} account={account} />
        <button type="button" popoverTarget="sources" popoverTargetAction="hide">
          Close
        </button>
      </div>
    </>
  );
}
