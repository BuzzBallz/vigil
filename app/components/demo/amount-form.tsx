"use client";

import { useState } from "react";
import type { ReactNode } from "react";

/** One amount, the actions it can feed, and what the last one answered. */
export function AmountForm({
  label,
  actions,
  onAct,
}: {
  readonly label: string;
  readonly actions: readonly { readonly id: string; readonly name: string }[];
  readonly onAct: (
    id: string,
    amount: string,
  ) => { readonly ok: boolean; readonly message: string };
}): ReactNode {
  const [amount, setAmount] = useState("500");
  const [answer, setAnswer] = useState<{ ok: boolean; message: string } | null>(null);
  return (
    <>
      <div className="amount">
        <label>
          <span aria-hidden="true">$</span>
          <input
            aria-label={label}
            value={amount}
            inputMode="decimal"
            onChange={(event) => {
              setAmount(event.target.value);
            }}
          />
        </label>
        {actions.map((action) => (
          <button
            key={action.id}
            type="button"
            onClick={() => {
              setAnswer(onAct(action.id, amount));
            }}
          >
            {action.name}
          </button>
        ))}
      </div>
      <p role="status" className={answer?.ok === false ? "error" : "muted"}>
        {answer?.message}
      </p>
    </>
  );
}
