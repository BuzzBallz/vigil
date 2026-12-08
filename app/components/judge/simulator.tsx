"use client";

import { creditForRows, parseUsdc } from "@vigil/client";
import type { RowName, Session } from "@vigil/client";
import { useState } from "react";
import type { ReactNode } from "react";

import type { ClockAsset } from "../../lib/clock.ts";
import { formatBps, formatUsd } from "../../lib/format.ts";
import { Figures } from "../clock/figures.tsx";
import type { Figure } from "../clock/figures.tsx";

const EXAMPLE: Readonly<Record<string, string>> = { AAPLx: "5000", SPYx: "3000", TSLAx: "2000" };

/** The example's dollars by mint, for the tokens of it that are listed. */
const exampleInputs = (assets: readonly ClockAsset[]): Readonly<Record<string, string>> =>
  Object.fromEntries(
    assets.flatMap((asset) => {
      const value = EXAMPLE[asset.token];
      return value === undefined ? [] : [[asset.mint, value]];
    }),
  );

/** Prices a typed portfolio under the weight tables. Nothing is read or signed. */
export function Simulator({
  assets,
  night,
}: {
  readonly assets: readonly ClockAsset[];
  /** The session of the coming night; null when the calendar does not cover it. */
  readonly night: Session | null;
}): ReactNode {
  // The page opens on the example, so the four figures say something before anything is typed.
  const [inputs, setInputs] = useState<Readonly<Record<string, string>>>(() =>
    exampleInputs(assets),
  );
  const holdings = assets.flatMap((asset) => {
    const value = parseUsdc(inputs[asset.mint] ?? "");
    return value === null || value === 0n ? [] : [{ asset, value }];
  });
  const total = holdings.reduce((sum, holding) => sum + holding.value, 0n);

  // The program takes the lowest weight of the rows in force.
  const scenario = (label: string, rows: readonly RowName[]): Figure => {
    const credit = holdings.reduce(
      (sum, { asset, value }) => sum + creditForRows(asset.weights, rows, value, "initial"),
      0n,
    );
    return {
      label,
      value: formatUsd(credit),
      note:
        total === 0n
          ? rows.join(" and ")
          : `${rows.join(" and ")}, haircut ${formatBps(Number(((total - credit) * 10_000n) / total))}`,
    };
  };

  return (
    <>
      <p className="chip">Simulation, not an account</p>
      <p>
        Type what you hold, in dollars; an example portfolio is loaded to start. The four figures
        are what you could borrow against it, unhedged and before any debt.
      </p>
      <p className="row">
        <button
          type="button"
          onClick={() => {
            setInputs(exampleInputs(assets));
          }}
        >
          Load the example portfolio
        </button>
        <button
          type="button"
          onClick={() => {
            setInputs({});
          }}
        >
          Clear
        </button>
      </p>
      <p className="muted">
        Portfolio typed: <span className="figures">{formatUsd(total)}</span>
      </p>
      <Figures
        figures={[
          scenario("Market open", ["OPEN"]),
          night === null
            ? { label: "Tonight", value: "not available", note: "not covered by the calendar" }
            : scenario("Tonight", ["EXTENDED", night]),
          scenario("This weekend", ["WEEKEND"]),
          scenario("Earnings window", ["EVENT"]),
        ]}
      />
      <div className="holdings">
        {assets.map((asset) => {
          const text = inputs[asset.mint] ?? "";
          const invalid = text !== "" && parseUsdc(text) === null;
          return (
            <label key={asset.mint}>
              <span>
                <strong>{asset.token}</strong> <span className="muted">{asset.issuer}</span>
              </span>
              <input
                value={text}
                inputMode="decimal"
                placeholder="USD"
                aria-invalid={invalid}
                onChange={(event) => {
                  setInputs({ ...inputs, [asset.mint]: event.target.value });
                }}
              />
              {invalid && <span>Not an amount: left out.</span>}
            </label>
          );
        })}
      </div>
    </>
  );
}
