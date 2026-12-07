"use client";

import {
  HEADER_ONLY_TRADER_LISTS,
  PROGRAM_ID,
  borrowInstruction,
  cashAccounts,
  deriveAsset,
  deriveAssociatedTokenAccount,
  deriveCalendar,
  parseUsdc,
  repayInstruction,
  setComputeUnitLimit,
  withdrawFromTradeInstruction,
} from "@vigil/client";
import type { BorrowerState } from "../../lib/chain.ts";
import type { Address, Instruction } from "@solana/kit";
import { useState } from "react";
import type { ReactNode } from "react";

import { sendInstructions, waitForConfirmation } from "../../lib/send.ts";
import { useConnection } from "../wallet.tsx";

const ACTIONS = {
  borrow: "Borrow into the trading account",
  repayWallet: "Repay from the wallet",
  repayTrade: "Repay from the trading account",
  withdraw: "Withdraw from the trading account",
} as const;
type Action = keyof typeof ACTIONS;

/** Compute units: LiteSVM measured 135k for borrow, plus Phoenix's margin view on mainnet. */
const CASH_UNITS = 400_000;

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
  const { margin, pool, derived } = state;
  const raw = parseUsdc(amount);
  if (margin === null || !margin.linked || connection === null) {
    return <p className="muted">Open and link your account to borrow.</p>;
  }

  const build = async (value: bigint): Promise<Instruction> => {
    const positions = await Promise.all(
      margin.positions.map(async (position) => ({
        asset: (await deriveAsset(PROGRAM_ID as Address, derived.pool.address, position.mint))
          .address,
        mint: position.mint,
      })),
    );
    const accounts = cashAccounts({
      owner: derived.owner,
      poolAddress: derived.pool.address,
      pool,
      marginAddress: derived.marginAccount.address,
      margin,
      allowed: state.allowed,
      tradeAuthority: derived.tradeAuthority.address,
      calendar: (await deriveCalendar(PROGRAM_ID as Address, derived.pool.address)).address,
      ownerUsdc: (await deriveAssociatedTokenAccount(derived.owner, pool.usdcMint)).address,
    });
    switch (action) {
      case "borrow":
        return borrowInstruction(accounts, value, positions, HEADER_ONLY_TRADER_LISTS);
      case "withdraw":
        return withdrawFromTradeInstruction(accounts, value, positions, HEADER_ONLY_TRADER_LISTS);
      case "repayWallet":
        return repayInstruction(accounts, value, null);
      case "repayTrade":
        return repayInstruction(accounts, value, HEADER_ONLY_TRADER_LISTS);
    }
  };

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
          void build(raw)
            .then((instruction) =>
              sendInstructions(connection.wallet, connection.account, derived.owner, [
                setComputeUnitLimit(CASH_UNITS),
                instruction,
              ]),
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
