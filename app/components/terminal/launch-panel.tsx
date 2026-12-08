import type { ReactNode } from "react";

import type { LaunchFigures } from "../../lib/launch-figures.ts";
import { shortAddress } from "../../lib/format.ts";

import { ProgramLine } from "./program-line.tsx";

/**
 * What the launch moved, from its receipts, beside the pool's live books, and the transactions that ran
 * on mainnet, each linked to the explorer.
 */
export function LaunchPanel({ launch }: { readonly launch: LaunchFigures | null }): ReactNode {
  if (launch === null) {
    return <p className="muted">Not available: the pool could not be read.</p>;
  }
  const { recorded } = launch;
  const escrowedNow =
    launch.escrowed.map((entry) => `${entry.amount} ${entry.token}`).join(", ") || "none";
  return (
    <>
      <ProgramLine />
      <div className="table-wrap">
        <table>
          <thead>
            <tr>
              <th></th>
              <th>At the launch, from its receipts</th>
              <th>In the pool now</th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <th scope="row">Lent</th>
              <td className="figures">{recorded.lent ?? "no receipt"}</td>
              <td className="figures">{launch.lent}</td>
            </tr>
            <tr>
              <th scope="row">Collateral in escrow</th>
              <td className="figures">{recorded.posted ?? "no receipt"}</td>
              <td className="figures">{escrowedNow}</td>
            </tr>
            <tr>
              <th scope="row">Borrowed</th>
              <td className="figures">{recorded.borrowed ?? "no receipt"}</td>
              <td className="figures">{launch.borrowed}</td>
            </tr>
          </tbody>
        </table>
      </div>
      <p className="muted">
        The launch was exited on 7 December 2026: everything was repaid and withdrawn, so the pool
        is empty.
      </p>
      <div className="table-wrap">
        <table>
          <thead>
            <tr>
              <th>Step</th>
              <th>Amount</th>
              <th>Transaction</th>
            </tr>
          </thead>
          <tbody>
            {launch.transactions.map((entry) => (
              <tr key={entry.signature}>
                <th scope="row">{entry.label}</th>
                <td className="figures">{entry.amount ?? ""}</td>
                <td className="figures">
                  <a href={`https://solscan.io/tx/${entry.signature}`}>
                    {shortAddress(entry.signature)}
                  </a>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </>
  );
}
