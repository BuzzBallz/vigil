import type { ReactNode } from "react";

import type { LaunchFigures } from "../../lib/launch-figures.ts";
import { shortAddress } from "../../lib/format.ts";

/** The pool's live books and the transactions that ran on mainnet, each linked to the explorer. */
export function LaunchPanel({ launch }: { readonly launch: LaunchFigures | null }): ReactNode {
  if (launch === null) {
    return <p className="muted">Not available: the pool could not be read.</p>;
  }
  return (
    <>
      <dl className="rows">
        <dt>USDC lent</dt>
        <dd className="figures">{launch.lent}</dd>
        <dt>USDC borrowed</dt>
        <dd className="figures">{launch.borrowed}</dd>
        {launch.escrowed.map((entry) => (
          <div key={entry.token} className="row">
            <dt>{entry.token} in escrow</dt>
            <dd className="figures">{entry.amount}</dd>
          </div>
        ))}
      </dl>
      <div className="table-wrap">
        <table>
          <thead>
            <tr>
              <th>Step</th>
              <th>Transaction</th>
            </tr>
          </thead>
          <tbody>
            {launch.transactions.map((entry) => (
              <tr key={entry.signature}>
                <th scope="row">{entry.label}</th>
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
