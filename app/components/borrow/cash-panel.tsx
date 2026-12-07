"use client";

import { parseUsdc } from "@vigil/client";
import { useState } from "react";
import type { ReactNode } from "react";

import { cashInstructions } from "../../lib/borrow-actions.ts";
import type { CashAction } from "../../lib/borrow-actions.ts";
import type { BorrowerState } from "../../lib/chain.ts";
import { sendInstructions, waitForConfirmation } from "../../lib/send.ts";
import { useConnection } from "../wallet.tsx";

const ACTIONS = {
  borrow: "Borrow into the trading account",
  repayWallet: "Repay from the wallet",
  repayTrade: "Repay from the trading account",
  withdraw: "Withdraw from the trading account",
} as const satisfies Record<CashAction, string>;
type Action = CashAction;

export function CashPanel({
  state,
  onSent,
}: {
  readonly state: BorrowerState;
  readonly onSent: () => void;
}): ReactNode {
  const connection = useConnection();
  const [action, setAction] = useState<Action>("borrow");
  const [amount, setAmount] = useState("");
  const [status, setStatus] = useState<string | null>(null);
  const { margin, derived } = state;
  const raw = parseUsdc(amount);
  if (margin === null || !margin.linked || connection === null) {
    return <p className="muted">Open and link your account to borrow.</p>;
  }

  return (
    <>
      <h3>Borrow and repay</h3>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          if (raw === null || raw === 0n) {
            return;
          }
          setStatus("Waiting for the wallet…");
          void cashInstructions(state, action, raw)
            .then((instructions) =>
              sendInstructions(connection.wallet, connection.account, derived.owner, instructions),
            )
            .then(async (signature) => {
              setStatus(`Sent: ${signature}. Waiting for confirmation…`);
              await waitForConfirmation(signature);
              setStatus(`Confirmed: ${signature}`);
              setAmount("");
              onSent();
            })
            .catch((error: unknown) => {
              setStatus(`Failed: ${String(error)}`);
            });
        }}
      >
        <select
          value={action}
          onChange={(event) => {
            setAction(event.target.value as Action);
          }}
        >
          {Object.entries(ACTIONS).map(([key, label]) => (
            <option key={key} value={key}>
              {label}
            </option>
          ))}
        </select>{" "}
        <input
          value={amount}
          inputMode="decimal"
          placeholder="USDC"
          onChange={(event) => {
            setAmount(event.target.value);
          }}
        />{" "}
        <button type="submit" disabled={raw === null || raw === 0n}>
          Send
        </button>
      </form>
      {status !== null && <p className="muted tx-status">{status}</p>}
    </>
  );
}
