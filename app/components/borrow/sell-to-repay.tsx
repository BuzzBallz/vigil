"use client";

import { parseTokenAmount } from "@vigil/client";
import { useState } from "react";
import type { ReactNode } from "react";

import type { BorrowerState, Collateral } from "../../lib/chain.ts";
import { formatUsd } from "../../lib/format.ts";
import { prepareSale } from "../../lib/sell-to-repay.ts";
import { sendInstructions, waitForConfirmation } from "../../lib/send.ts";
import { tokenOf } from "../../lib/tokens.ts";
import { useConnection } from "../wallet.tsx";

export function SellToRepayForm({
  state,
  onSent,
}: {
  readonly state: BorrowerState;
  readonly onSent: () => void;
}): ReactNode {
  const connection = useConnection();
  const [mint, setMint] = useState("");
  const [amount, setAmount] = useState("");
  const [status, setStatus] = useState<string | null>(null);
  // One sale at a time: the balances it must preserve are read when it is prepared.
  const [busy, setBusy] = useState(false);
  const { margin, derived } = state;
  if (margin === null || margin.debtShares === 0n || connection === null) {
    return null;
  }
  const held = state.collaterals.filter((candidate) =>
    margin.positions.some((position) => position.mint === candidate.asset.mint),
  );
  const collateral = held.find((candidate) => candidate.asset.mint === mint);
  const raw = collateral === undefined ? null : parseTokenAmount(amount, collateral.asset.decimals);

  const sell = async (chosen: Collateral, units: bigint): Promise<void> => {
    const sale = await prepareSale(state, chosen, units);
    setStatus(
      `The swap guarantees ${formatUsd(sale.minimum)}; what exceeds the debt stays in your wallet. Waiting for the wallet…`,
    );
    const signature = await sendInstructions(
      connection.wallet,
      connection.account,
      derived.owner,
      sale.instructions,
      sale.lookupTables,
    );
    setStatus(`Sent: ${signature}. Waiting for confirmation…`);
    await waitForConfirmation(signature);
    setStatus(`Confirmed: ${signature}`);
    onSent();
  };

  return (
    <>
      <h3>Sell shares to repay</h3>
      <p className="muted">
        One transaction: release the shares, swap them on Jupiter, repay, check health. If any step
        fails, nothing happens.
      </p>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          if (collateral === undefined || raw === null || raw === 0n) {
            return;
          }
          setBusy(true);
          setStatus("Asking for a quote…");
          void sell(collateral, raw)
            .catch((error: unknown) => {
              setStatus(`Failed: ${String(error)}`);
            })
            .finally(() => {
              setBusy(false);
            });
        }}
      >
        <select
          aria-label="Collateral to sell"
          value={mint}
          onChange={(event) => {
            setMint(event.target.value);
          }}
        >
          <option value="">Choose a token</option>
          {held.map((candidate) => (
            <option key={candidate.asset.mint} value={candidate.asset.mint}>
              {tokenOf(candidate.asset.mint)}
            </option>
          ))}
        </select>{" "}
        <input
          aria-label="Amount to sell"
          value={amount}
          inputMode="decimal"
          placeholder="amount"
          onChange={(event) => {
            setAmount(event.target.value);
          }}
        />{" "}
        <button type="submit" disabled={busy || raw === null || raw === 0n}>
          Sell and repay
        </button>
      </form>
      {status !== null && <p className="muted tx-status">{status}</p>}
    </>
  );
}
