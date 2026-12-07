import type { CSSProperties, ReactNode } from "react";

import { formatBps } from "../../lib/format.ts";
import type { WeightLine } from "../../lib/weight-rows.ts";

/** Initial counts for borrowing, maintenance for liquidation. Bars show the share counted. */
export function WeightBook({ lines }: { readonly lines: readonly WeightLine[] }): ReactNode {
  return (
    <table className="book">
      <thead>
        <tr>
          <th>Row</th>
          <th>Initial</th>
          <th>Maintenance</th>
        </tr>
      </thead>
      <tbody>
        {lines.map((line) => (
          <tr key={line.row} aria-current={line.inForce ? "true" : undefined}>
            <th scope="row">
              {line.row}
              {line.inForce && <span className="sr-only"> (in force)</span>}
            </th>
            {[line.initial, line.maintenance].map((bps, index) => (
              <td
                key={index}
                className="depth figures"
                style={{ "--w": `${String(bps / 100)}%` } as CSSProperties}
              >
                <span>{formatBps(bps)}</span>
              </td>
            ))}
          </tr>
        ))}
      </tbody>
    </table>
  );
}
