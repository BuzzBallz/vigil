"use client";

import { creditForRows, parseUsdc } from "@vigil/client";
import type { RowName } from "@vigil/client";
import { useState } from "react";
import type { ReactNode } from "react";

import { formatUsdc } from "../../lib/format.ts";
import { toWeights } from "../../lib/weights.ts";
import type { RawWeightTable } from "../../lib/weights.ts";

export interface SimulatedAsset {
  readonly perp: string;
  readonly mint: string;
  readonly table: RawWeightTable;
}

/** The scenarios of the exit clock; the program takes the lowest row of the set. */
const SCENARIOS: readonly { readonly label: string; readonly rows: readonly RowName[] }[] = [
  { label: "Open", rows: ["OPEN"] },
  { label: "Tonight", rows: ["EXTENDED", "NIGHT"] },
  { label: "Weekend", rows: ["WEEKEND"] },
  { label: "Earnings window", rows: ["EVENT"] },
];

/** Prices a hypothetical portfolio under the calibrated weights. Nothing is read or signed. */
export function Simulator({ assets }: { readonly assets: readonly SimulatedAsset[] }): ReactNode {
  const [inputs, setInputs] = useState<Readonly<Record<string, string>>>({});
  const holdings = assets.flatMap((asset) => {
    const value = parseUsdc(inputs[asset.mint] ?? "");
    return value === null || value === 0n ? [] : [{ asset, value }];
  });
  const total = holdings.reduce((sum, holding) => sum + holding.value, 0n);

  return (
    <>
      <table>
        <thead>
          <tr>
            <th>Asset</th>
            <th>Value (USD)</th>
          </tr>
        </thead>
        <tbody>
          {assets.map((asset) => (
            <tr key={asset.mint}>
              <td>{asset.perp}</td>
              <td>
                <input
                  aria-label={`${asset.perp} value in USD`}
                  inputMode="decimal"
                  value={inputs[asset.mint] ?? ""}
                  onChange={(event) => {
                    setInputs({ ...inputs, [asset.mint]: event.target.value });
                  }}
                />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <table>
        <thead>
          <tr>
            <th>Scenario</th>
            <th>Borrowing power (USD)</th>
            <th>Haircut</th>
          </tr>
        </thead>
        <tbody>
          {SCENARIOS.map(({ label, rows }) => {
            const credit = holdings.reduce(
              (sum, { asset, value }) =>
                sum + creditForRows(toWeights(asset.table), rows, value, "initial"),
              0n,
            );
            const haircut = total === 0n ? 0n : ((total - credit) * 10_000n) / total;
            return (
              <tr key={label}>
                <td>{label}</td>
                <td>{formatUsdc(credit)}</td>
                <td>{(Number(haircut) / 100).toFixed(2)}%</td>
              </tr>
            );
          })}
        </tbody>
      </table>
      <p className="muted">
        Initial weights, no hedge relief, values in USD of the token at the current price. A
        simulation, not an offer.
      </p>
    </>
  );
}
