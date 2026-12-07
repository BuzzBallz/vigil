import type { ReactNode } from "react";

import { ACTIVITY_LABEL } from "../../lib/activity.ts";
import type { ActivityEntry } from "../../lib/activity.ts";
import { formatTimeOfDay, shortSignature } from "../../lib/format.ts";

/** The steps of this browser session, newest first. Nothing is kept across a reload. */
export function ActivityList({
  entries,
  empty,
}: {
  readonly entries: readonly ActivityEntry[];
  readonly empty: string;
}): ReactNode {
  return (
    <>
      <div className="desk-head">
        <h2 className="t-title">Activity, this session</h2>
      </div>
      <div className="table-wrap desk-table desk-activity-table">
        <table>
          <thead>
            <tr>
              <th scope="col">Time</th>
              <th scope="col">Step</th>
              <th scope="col">Amount</th>
              <th scope="col">State</th>
              <th scope="col">Transaction</th>
            </tr>
          </thead>
          <tbody aria-live="polite">
            {entries.length === 0 ? (
              <tr>
                <td colSpan={5} className="desk-empty">
                  {empty}
                </td>
              </tr>
            ) : (
              entries.map((entry) => (
                <tr key={entry.id} data-state={entry.state}>
                  <td className="figures">{formatTimeOfDay(entry.at)}</td>
                  <th scope="row">{entry.step}</th>
                  <td className="figures">{entry.detail}</td>
                  <td>
                    <span className="desk-state" data-state={entry.state}>
                      {ACTIVITY_LABEL[entry.state]}
                    </span>
                    {entry.note !== null && <span className="desk-why"> {entry.note}</span>}
                  </td>
                  <td className="figures desk-tx">
                    {entry.signature === null ? (
                      entry.state === "demo" ? (
                        "none: demo"
                      ) : (
                        "—"
                      )
                    ) : (
                      <a
                        href={`https://solscan.io/tx/${entry.signature}`}
                        target="_blank"
                        rel="noreferrer"
                        title={entry.signature}
                      >
                        {shortSignature(entry.signature)}
                      </a>
                    )}
                  </td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>
    </>
  );
}
