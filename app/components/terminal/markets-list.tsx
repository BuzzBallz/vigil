import type { RowName, SessionState } from "@vigil/client";
import type { ReactNode } from "react";

import type { ClockAsset } from "../../lib/clock.ts";
import { formatBps } from "../../lib/format.ts";
import { lowestWeight, weightLines } from "../../lib/weight-rows.ts";
import { rowsNow } from "../clock/cards.ts";

/** Every listed token: the weight now and over the weekend, and the next change. Click selects. */
export function MarketsList({
  assets,
  mint,
  onMint,
  state,
}: {
  readonly assets: readonly ClockAsset[];
  readonly mint: string;
  readonly onMint: (mint: string) => void;
  readonly state: SessionState;
}): ReactNode {
  return (
    <table className="markets">
      <thead>
        <tr>
          <th>Token</th>
          <th>Now</th>
          <th>Weekend</th>
        </tr>
      </thead>
      <tbody>
        {assets.map((asset) => {
          const lines = weightLines(asset.weights, null, state);
          const weight = (rows: readonly RowName[]): number | null =>
            lowestWeight(lines, rows, "initial");
          const current = lowestWeight(lines, rowsNow(state), "initial");
          const weekend = weight(["WEEKEND"]);
          return (
            <tr key={asset.mint} aria-current={asset.mint === mint ? "true" : undefined}>
              <th scope="row">
                <button
                  type="button"
                  aria-pressed={asset.mint === mint}
                  onClick={() => {
                    onMint(asset.mint);
                  }}
                >
                  {asset.token}
                </button>
              </th>
              <td className="figures">{current === null ? "n/a" : formatBps(current)}</td>
              <td className="figures">{weekend === null ? "n/a" : formatBps(weekend)}</td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}
