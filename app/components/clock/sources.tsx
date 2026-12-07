import Link from "next/link";
import type { ReactNode } from "react";

import type { ClockSource } from "../../lib/clock.ts";
import { repoFile } from "../../lib/repo.ts";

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
        {source.calendarSource === "chain" ? (
          "the pool's calendar account."
        ) : (
          <>
            <a href={repoFile("tests/fixtures/calendar/nyse-2026-12_2027-12.json")}>
              NYSE trading days
            </a>
            , December 2026 to December 2027.
          </>
        )}
      </li>
      <li>
        Weights:{" "}
        {source.poolDeployed ? (
          "read on chain, token by token."
        ) : (
          <>
            Vigil&apos;s <a href={repoFile("docs/risk-calibration.md")}>risk calibration</a>.
          </>
        )}{" "}
        <Link href="/risk">See every weight</Link>.
      </li>
      <li>
        {account === "chain"
          ? "Amounts: your account, simulated on chain. Initial credit plus hedge equity, minus debt."
          : account === "demo"
            ? "Amounts: a fictional account, valued with the real weights of its tokens."
            : "Amounts: simulated from the initial weights, before any debt, hedge relief or earnings overlay."}
      </li>
      <li>
        Lower weights apply 15 minutes before a session changes. Anyone can then trigger a hedge: an
        account that would not stay healthy gets a short on the matching Phoenix perp.
      </li>
      {!source.poolDeployed && (
        <li>
          The program is not deployed on this cluster yet: no account is live, and nothing here is a
          position.
        </li>
      )}
      <li>
        The countdown follows the exit calendar. Phoenix&apos;s own price regime is checked when an
        account is valued, and is not read without one.
      </li>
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
