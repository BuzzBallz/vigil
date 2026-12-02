"use client";

import type { ReactNode } from "react";

import { fetchBuyingPower } from "../../lib/chain.ts";
import { formatUsdc } from "../../lib/format.ts";
import { useOwnerRead } from "../use-owner-read.ts";

/** Flags that change what can be borrowed, in the words of the interface. */
const WATCHED = ["PRE", "EVENT_ACTIVE", "CORPORATE_ACTION"] as const;

export function ClockPanel(): ReactNode {
  const read = useOwnerRead(fetchBuyingPower);
  if (read.status === "no-wallet") {
    return <p className="muted">Connect a wallet to see your buying power.</p>;
  }
  if (read.status === "loading") {
    return <p className="muted">Valuing your collateral…</p>;
  }
  if (read.status === "error") {
    return <p className="error">{read.message}</p>;
  }
  const power = read.value;
  if (power === null) {
    return <p className="muted">No margin account or pool to value yet.</p>;
  }
  return (
    <>
      <table>
        <thead>
          <tr>
            <th>When</th>
            <th>Buying power (USD)</th>
          </tr>
        </thead>
        <tbody>
          <tr>
            <td>Now ({power.sessionNow ?? "calendar does not cover now"})</td>
            <td>{formatUsdc(power.now)}</td>
          </tr>
          <tr>
            <td>Tonight (lower of EXTENDED and NIGHT)</td>
            <td>{formatUsdc(power.tonight)}</td>
          </tr>
          <tr>
            <td>This weekend (WEEKEND)</td>
            <td>{formatUsdc(power.weekend)}</td>
          </tr>
        </tbody>
      </table>
      <p className="muted">Next session: {power.nextSession ?? "unknown"}</p>
      <ul className="row">
        {WATCHED.map((name) => (
          <li key={name} className={power.flags.includes(name) ? "chip" : "muted"}>
            {name}: {power.flags.includes(name) ? "active" : "clear"}
          </li>
        ))}
      </ul>
      {power.flags.includes("BORROWING_FROZEN") && (
        <p className="error">Borrowing is frozen: {power.flags.join(", ")}</p>
      )}
    </>
  );
}
