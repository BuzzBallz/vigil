"use client";

import {
  atomsForRedeem,
  parseUsdc,
  sharesForLend,
  lendInstruction,
  redeemInstruction,
} from "@vigil/client";
import { useCallback, useState } from "react";
import type { ReactNode } from "react";

import { fetchLender } from "../../lib/chain.ts";
import { formatUsd, formatUsdc } from "../../lib/format.ts";
import { sendInstructions, waitForConfirmation } from "../../lib/send.ts";
import { useOwnerRead } from "../use-owner-read.ts";
import { useConnection } from "../wallet.tsx";

export function LendPanel(): ReactNode {
  const connection = useConnection();
  const [version, setVersion] = useState(0);
  const read = useOwnerRead(useCallback((owner) => fetchLender(owner), [version]));
  const [amount, setAmount] = useState("");
  const [shares, setShares] = useState("");
  const [status, setStatus] = useState<string | null>(null);

  if (read.status === "no-wallet") {
    return <p className="muted">Connect a wallet to lend or redeem.</p>;
  }
  if (read.status === "loading") {
    return <p className="muted">Reading your position…</p>;
  }
  if (read.status === "error") {
    return <p className="error">{read.message}</p>;
  }
  const state = read.value;
  if (state === null || connection === null) {
    return <p className="muted">No pool to lend into yet.</p>;
  }
  const { ledger } = state.pool;
  const held = state.position?.shares ?? 0n;

  const send = async (build: () => ReturnType<typeof lendInstruction>): Promise<void> => {
    setStatus("Waiting for the wallet…");
    try {
      const signature = await sendInstructions(
        connection.wallet,
        connection.account,
        state.accounts.lender,
        [build()],
      );
      // The figures are read again only once the cluster confirms: read at once, they are the old ones.
      setStatus(`Sent: ${signature}. Waiting for confirmation…`);
      await waitForConfirmation(signature);
      setStatus(`Confirmed: ${signature}`);
      // A form left filled reads as an order still to send, next to figures that already moved.
      setAmount("");
      setShares("");
      setVersion((current) => current + 1);
    } catch (error: unknown) {
      setStatus(`Failed: ${String(error)}`);
    }
  };

  const atoms = parseUsdc(amount);
  const shareCount = /^\d+$/.test(shares) ? BigInt(shares) : null;

  return (
    <>
      <dl>
        <dt>Your shares</dt>
        <dd>{held.toString()}</dd>
        <dt>Worth now</dt>
        <dd>{formatUsd(atomsForRedeem(ledger, held))}</dd>
      </dl>
      {!state.usdcAccountExists && (
        <p className="error">You have no USDC token account: lend and redeem need one.</p>
      )}
      <form
        onSubmit={(event) => {
          event.preventDefault();
          if (atoms !== null && atoms > 0n) void send(() => lendInstruction(state.accounts, atoms));
        }}
      >
        <label>
          Lend (USDC){" "}
          <input
            value={amount}
            inputMode="decimal"
            onChange={(event) => {
              setAmount(event.target.value);
            }}
          />
        </label>{" "}
        <button type="submit" disabled={atoms === null || atoms === 0n}>
          Lend
        </button>
        {atoms !== null && atoms > 0n && (
          <p className="muted">
            You would receive {sharesForLend(ledger, atoms).toString()} shares.
          </p>
        )}
      </form>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          if (shareCount !== null && shareCount > 0n) {
            void send(() => redeemInstruction(state.accounts, shareCount));
          }
        }}
      >
        <label>
          Redeem (shares){" "}
          <input
            value={shares}
            inputMode="numeric"
            onChange={(event) => {
              setShares(event.target.value);
            }}
          />
        </label>{" "}
        <button
          type="button"
          onClick={() => {
            setShares(held.toString());
          }}
        >
          All
        </button>{" "}
        <button type="submit" disabled={shareCount === null || shareCount === 0n}>
          Redeem
        </button>
        {shareCount !== null && shareCount > 0n && (
          <p className="muted">
            You would receive {formatUsdc(atomsForRedeem(ledger, shareCount))} USDC.
          </p>
        )}
      </form>
      {status !== null && <p className="muted tx-status">{status}</p>}
    </>
  );
}
