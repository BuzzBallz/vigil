"use client";

import {
  HEADER_ONLY_TRADER_LISTS,
  limitTicks,
  microUsdPerShare,
  parseTokenAmount,
  placeMarketOrderInstruction,
  setComputeUnitLimit,
} from "@vigil/client";
import { useState } from "react";
import type { ReactNode } from "react";

import type { BorrowerState, Collateral } from "../../lib/chain.ts";
import { formatUsd } from "../../lib/format.ts";
import { sendInstructions, waitForConfirmation } from "../../lib/send.ts";
import { tokenOf } from "../../lib/tokens.ts";
import { fetchPerpMarket } from "../../lib/trade.ts";
import { useConnection } from "../wallet.tsx";

const TOLERANCE_BPS = 100;
const ORDER_UNITS = 400_000;

export function TradeTicket({
  state,
  onSent,
}: {
  readonly state: BorrowerState;
  readonly onSent: () => void;
}): ReactNode {
  const connection = useConnection();
  const [mint, setMint] = useState("");
  const [side, setSide] = useState<"buy" | "sell">("buy");
  const [size, setSize] = useState("");
  const [reduceOnly, setReduceOnly] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const { margin, pool, derived } = state;
  if (margin === null || !margin.linked || connection === null) {
    return null;
  }

  const place = async (collateral: Collateral): Promise<void> => {
    const market = await fetchPerpMarket(pool.perpAssetMap, collateral.asset.perp.perpAssetIndex);
    const lots = parseTokenAmount(size, market.baseLotDecimals);
    if (lots === null || lots === 0n) {
      throw new Error(`the size has at most ${String(market.baseLotDecimals)} decimals`);
    }
    const limit = limitTicks(market.markTicks, side, TOLERANCE_BPS);
    const price = formatUsd(microUsdPerShare(market, limit));
    setStatus(`${side} ${size} ${market.symbol}, limit ${price}. Waiting for the wallet…`);
    const signature = await sendInstructions(connection.wallet, connection.account, derived.owner, [
      setComputeUnitLimit(ORDER_UNITS),
      placeMarketOrderInstruction(
        {
          signer: derived.owner,
          traderAccount: margin.tradeTrader,
          perpAssetMap: pool.perpAssetMap,
          orderbook: collateral.asset.perp.orderbook,
          splineCollection: collateral.asset.perp.splineCollection,
        },
        { side, lots, limitTicks: limit, reduceOnly },
        HEADER_ONLY_TRADER_LISTS,
      ),
    ]);
    setStatus(`Sent: ${signature}. Waiting for confirmation…`);
    await waitForConfirmation(signature);
    setStatus(`Confirmed: ${signature}`);
    setSize("");
    onSent();
  };

  const collateral = state.collaterals.find((candidate) => candidate.asset.mint === mint);
  return (
    <>
      <h3>Trade on Phoenix</h3>
      <p className="muted">
        Immediate or cancel, at most {TOLERANCE_BPS / 100}% from the mark. Your wallet trades the
        account directly; Vigil does not sit in the path.
      </p>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          if (collateral === undefined) {
            return;
          }
          setStatus("Reading the market…");
          void place(collateral).catch((error: unknown) => {
            setStatus(`Failed: ${String(error)}`);
          });
        }}
      >
        <select
          aria-label="Market"
          value={mint}
          onChange={(event) => {
            setMint(event.target.value);
          }}
        >
          <option value="">Choose a market</option>
          {state.collaterals.map((candidate) => (
            <option key={candidate.asset.mint} value={candidate.asset.mint}>
              {tokenOf(candidate.asset.mint)} perp
            </option>
          ))}
        </select>{" "}
        <select
          aria-label="Side"
          value={side}
          onChange={(event) => {
            setSide(event.target.value as "buy" | "sell");
          }}
        >
          <option value="buy">Buy</option>
          <option value="sell">Sell</option>
        </select>{" "}
        <input
          aria-label="Size in shares"
          value={size}
          inputMode="decimal"
          placeholder="shares"
          onChange={(event) => {
            setSize(event.target.value);
          }}
        />{" "}
        <label>
          <input
            type="checkbox"
            checked={reduceOnly}
            onChange={(event) => {
              setReduceOnly(event.target.checked);
            }}
          />{" "}
          reduce only
        </label>{" "}
        <button type="submit" disabled={collateral === undefined || size === ""}>
          Place order
        </button>
      </form>
      {status !== null && <p className="muted tx-status">{status}</p>}
    </>
  );
}
