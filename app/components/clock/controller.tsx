import type { ReactNode } from "react";

const QUICK = [100, 1_000, 10_000] as const;
const SLIDER_MAX = 10_000;

/** The simulation's knob: how much of the selected token. */
export function Controller({
  amount,
  onAmount,
}: {
  readonly amount: string;
  readonly onAmount: (amount: string) => void;
}): ReactNode {
  return (
    <section className="controller" aria-label="Simulation">
      <p className="chip">Simulation, not your account</p>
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
