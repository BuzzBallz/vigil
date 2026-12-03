import type { ReactNode } from "react";

import type { ClockAsset } from "../../lib/clock.ts";

const QUICK = [100, 1_000, 10_000] as const;
const SLIDER_MAX = 10_000;

/** The simulation's two knobs: which token, how much of it. */
export function Controller({
  assets,
  mint,
  amount,
  onMint,
  onAmount,
}: {
  readonly assets: readonly ClockAsset[];
  readonly mint: string;
  readonly amount: string;
  readonly onMint: (mint: string) => void;
  readonly onAmount: (amount: string) => void;
}): ReactNode {
  return (
    <section className="controller" aria-label="Simulation">
      <p className="chip">Simulation, not your account</p>
      <fieldset className="pills">
        <legend className="sr-only">Token</legend>
        {assets.map((asset) => (
          <label key={asset.mint} className="pill">
            <input
              type="radio"
              name="token"
              checked={asset.mint === mint}
              onChange={() => {
                onMint(asset.mint);
              }}
            />
            <span>{asset.token}</span>
          </label>
        ))}
      </fieldset>
      <div className="amount">
        <label>
          <span aria-hidden="true">$</span>
          <input
            aria-label="Position value in USD"
            value={amount}
            inputMode="decimal"
            onChange={(event) => {
              onAmount(event.target.value);
            }}
          />
        </label>
        <input
          type="range"
          aria-label="Position value slider"
          min={0}
          max={SLIDER_MAX}
          step={100}
          value={Math.min(SLIDER_MAX, Number(amount) || 0)}
          onChange={(event) => {
            onAmount(event.target.value);
          }}
        />
        {QUICK.map((value) => (
          <button
            key={value}
            type="button"
            aria-pressed={amount === String(value)}
            onClick={() => {
              onAmount(String(value));
            }}
          >
            ${value.toLocaleString("en-US")}
          </button>
        ))}
      </div>
    </section>
  );
}
