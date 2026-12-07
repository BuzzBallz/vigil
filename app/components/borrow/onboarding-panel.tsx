"use client";

import {
  depositCollateralInstruction,
  linkPhoenixInstruction,
  openMarginAccountInstruction,
  parseTokenAmount,
} from "@vigil/client";
import type { Instruction } from "@solana/kit";
import { useCallback, useState } from "react";
import type { ReactNode } from "react";

import { CashPanel } from "./cash-panel.tsx";
import { SellToRepayForm } from "./sell-to-repay.tsx";
import { TradeTicket } from "./trade-ticket.tsx";
import { fetchBorrower } from "../../lib/chain.ts";
import { formatTokens, shortAddress } from "../../lib/format.ts";
import { sendInstructions, waitForConfirmation } from "../../lib/send.ts";
import { tokenOf } from "../../lib/tokens.ts";
import { useOwnerRead } from "../use-owner-read.ts";
import { useConnection } from "../wallet.tsx";

/** Mints of the listed assets (from the calibration): the deposit menu is the ones on chain. */
export function OnboardingPanel({ mints }: { readonly mints: readonly string[] }): ReactNode {
  const connection = useConnection();
  const [version, setVersion] = useState(0);
  const read = useOwnerRead(useCallback((owner) => fetchBorrower(owner, mints), [mints, version]));
  const [mint, setMint] = useState("");
  const [amount, setAmount] = useState("");
  const [status, setStatus] = useState<string | null>(null);

  if (read.status === "no-wallet") {
    return <p className="muted">Connect a wallet to open your margin account.</p>;
  }
  if (read.status === "loading") {
    return <p className="muted">Reading your account…</p>;
  }
  if (read.status === "error") {
    return <p className="error">{read.message}</p>;
  }
  const state = read.value;
  if (state === null || connection === null) {
    return <p className="muted">No pool yet: nothing to open an account in.</p>;
  }
  const { derived, margin } = state;
  const owner = derived.owner;
  const refresh = (): void => {
    setVersion((current) => current + 1);
  };

  const send = async (instruction: Instruction): Promise<void> => {
    setStatus("Waiting for the wallet…");
    try {
      const signature = await sendInstructions(connection.wallet, connection.account, owner, [
        instruction,
      ]);
      // The figures are read again only once the cluster confirms: read at once, they are the old ones.
      setStatus(`Sent: ${signature}. Waiting for confirmation…`);
      await waitForConfirmation(signature);
      setStatus(`Confirmed: ${signature}`);
      setAmount("");
      setVersion((current) => current + 1);
    } catch (error: unknown) {
      setStatus(`Failed: ${String(error)}`);
    }
  };

  const collateral = state.collaterals.find((candidate) => candidate.asset.mint === mint);
  const raw = collateral === undefined ? null : parseTokenAmount(amount, collateral.asset.decimals);

  return (
    <>
      <ol>
        <li>
          Margin account:{" "}
          {margin === null ? (
            <button
              type="button"
              onClick={() => {
                void send(
                  openMarginAccountInstruction({
                    owner,
                    pool: derived.pool.address,
                    marginAccount: derived.marginAccount.address,
                    tradeAuthority: derived.tradeAuthority.address,
                    hedgeAuthority: derived.hedgeAuthority.address,
                    phusdMint: state.pool.phusdMint,
                    tradePhusd: state.tradePhusd,
                    allowed: state.allowed,
                  }),
                );
              }}
            >
              Open
            </button>
          ) : (
            shortAddress(derived.marginAccount.address)
          )}
        </li>
        <li>
          Phoenix accounts:{" "}
          {state.phoenixReady ? "registered" : "not registered yet. Register them first."}
        </li>
        <li>
          Link to Phoenix:{" "}
          {margin?.linked === true ? (
            "linked"
          ) : (
            <button
              type="button"
              disabled={margin === null || !state.phoenixReady}
              onClick={() => {
                void send(
                  linkPhoenixInstruction({
                    owner,
                    pool: derived.pool.address,
                    marginAccount: derived.marginAccount.address,
                    tradeAuthority: derived.tradeAuthority.address,
                    hedgeAuthority: derived.hedgeAuthority.address,
                    tradeTrader: derived.tradeTrader.address,
                    hedgeTrader: derived.hedgeTrader.address,
                  }),
                );
              }}
            >
              Link
            </button>
          )}
        </li>
      </ol>

      <h3>Deposit collateral</h3>
      {margin === null ? (
        <p className="muted">Open your margin account first.</p>
      ) : (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            if (collateral === undefined || raw === null || raw === 0n) {
              setStatus("Choose a token and an amount above zero.");
              return;
            }
            void send(
              depositCollateralInstruction(
                {
                  owner,
                  pool: derived.pool.address,
                  marginAccount: derived.marginAccount.address,
                  allowed: state.allowed,
                  asset: collateral.assetAddress,
                  mint: collateral.asset.mint,
                  source: collateral.source,
                  escrow: collateral.escrow,
                  tokenProgram: collateral.asset.tokenProgram,
                },
                raw,
              ),
            );
          }}
        >
          <select
            value={mint}
            onChange={(event) => {
              setMint(event.target.value);
            }}
          >
            <option value="">Choose a token</option>
            {state.collaterals.map((candidate) => (
              <option key={candidate.asset.mint} value={candidate.asset.mint}>
                {tokenOf(candidate.asset.mint)} ({candidate.asset.class})
              </option>
            ))}
          </select>{" "}
          <input
            value={amount}
            inputMode="decimal"
            onChange={(event) => {
              setAmount(event.target.value);
            }}
          />{" "}
          <button type="submit">Deposit</button>
          {state.collaterals.length === 0 && (
            <p className="muted">No collateral asset is listed on chain yet.</p>
          )}
        </form>
      )}
      {margin !== null &&
        (margin.positions.length === 0 ? (
          <p className="muted">No collateral deposited. Choose a token above.</p>
        ) : (
          <ul>
            {margin.positions.map((position) => {
              const decimals =
                state.collaterals.find((entry) => entry.asset.mint === position.mint)?.asset
                  .decimals ?? 0;
              return (
                <li key={position.mint}>
                  {tokenOf(position.mint)}: {formatTokens(position.amount, decimals)}
                </li>
              );
            })}
          </ul>
        ))}
      <CashPanel state={state} onSent={refresh} />
      <TradeTicket state={state} onSent={refresh} />
      <SellToRepayForm state={state} onSent={refresh} />
      {status !== null && <p className="muted tx-status">{status}</p>}
    </>
  );
}
