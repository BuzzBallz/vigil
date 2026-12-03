import Link from "next/link";
import type { ReactNode } from "react";

import type { ClockSource } from "../../lib/clock.ts";

type Ready = Extract<ClockSource, { status: "ok" }>;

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
        <ul>
          <li>
            Calendar:{" "}
            {source.calendarSource === "chain"
              ? "the pool's calendar account."
              : "tests/fixtures/calendar/nyse-2026-12_2027-12.json in the repository."}
          </li>
          <li>
            Weights:{" "}
            {source.poolDeployed
              ? "the Asset accounts on chain."
              : "risk/out/risk-params.json, method in docs/risk-calibration.md."}{" "}
            <Link href="/risk">Every weight, token by token</Link>.
          </li>
          <li>
            {account === "chain"
              ? "Amounts: view_health simulations of your account. Initial credit plus hedge equity, minus debt."
              : account === "demo"
                ? "Amounts: a fictional account ($10,000 of one token, $8,300 of debt), valued with that token's weights."
                : "Amounts: simulated from the initial weights, before any debt, hedge relief or earnings overlay."}
          </li>
          <li>
            Lower weights apply 15 minutes before a boundary (the PRE window). Anyone can then call
            rebalance_hedge: an account that would not stay healthy gets a short on the matching
            Phoenix perp.
          </li>
          {!source.poolDeployed && (
            <li>
              The program is not deployed on this cluster yet: no account is live, and nothing here
              is a position.
            </li>
          )}
          <li>
            The countdown follows the exit calendar. Phoenix&apos;s own price regime is checked when
            an account is valued, and is not read without one.
          </li>
        </ul>
        <button type="button" popoverTarget="sources" popoverTargetAction="hide">
          Close
        </button>
      </div>
    </>
  );
}
