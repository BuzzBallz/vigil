/**
 * Fictional data for the online demo, since no pool is deployed. Off unless the deployment sets
 * NEXT_PUBLIC_DEMO_DATA=1, and whatever uses it says on screen that it is fictional.
 */

import { creditForRows } from "@vigil/client";
import type { Asset, RowName, Session, SessionState } from "@vigil/client";

import type { Figure } from "../components/clock/figures.tsx";
import type { AccountClock } from "./chain.ts";
import { formatBps, formatUsd } from "./format.ts";

export const DEMO = process.env["NEXT_PUBLIC_DEMO_DATA"] === "1";

const POSITION = 10_000_000_000n;
const DEBT = 8_300_000_000n;

/** $10,000 of one token against $8,300 of debt, valued with that token's real weights. */
export function demoAccount(weights: Asset["weights"], state: SessionState): AccountClock {
  const view = (session: Session, rows: readonly RowName[]): AccountClock["NOW"] => {
    const creditInit = creditForRows(weights, rows, POSITION, "initial");
    const creditMaint = creditForRows(weights, rows, POSITION, "maintenance");
    return {
      flags: 0,
      session,
      nextSession: state.nextSession,
      linked: false,
      healthy: creditMaint >= DEBT,
      unixTimestamp: 0n,
      slot: 0n,
      creditInit,
      creditMaint,
      equity: 0n,
      debt: DEBT,
      buyingPower: creditInit - DEBT,
      positions: [],
    };
  };
  return {
    NOW: view(state.session, state.pre ? [state.session, state.nextSession] : [state.session]),
    OPEN: view("OPEN", ["OPEN"]),
    EXTENDED: view("EXTENDED", ["EXTENDED"]),
    NIGHT: view("NIGHT", ["NIGHT"]),
    WEEKEND: view("WEEKEND", ["WEEKEND"]),
  };
}

export const demoPoolFigures: readonly Figure[] = [
  { label: "Utilisation", value: formatBps(4000), note: "debt over cash plus debt" },
  { label: "Borrow rate", value: formatBps(720), note: "per year, paid by borrowers" },
  {
    label: "Room under the cap",
    value: formatUsd(150_000_000_000n),
    note: "can still be deposited",
  },
  { label: "USDC in the pool", value: formatUsd(60_000_000_000n), note: "to redeem or borrow" },
];
