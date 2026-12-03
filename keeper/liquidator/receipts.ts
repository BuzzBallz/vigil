/**
 * Receipts of the transactions the liquidator sends, one JSON file each, written after the
 * transaction is confirmed and never over an existing file (`docs/receipts/README.md`). They hold
 * public chain data only: no key, no key path, no RPC URL.
 *
 * Names: `liquidate-bot-<first 16 characters of the signature>.json` for a liquidation,
 * `liquidator-hedge-<...>.json` and `liquidator-trim-<...>.json` for the `rebalance_hedge`
 * transactions the bot sends around it (those names do not match `*liquidate*`).
 */

import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";

import { ReceiptError } from "./errors.ts";

export const RECEIPT_SCHEMA = "vigil.liquidator-receipt/1";

export type ReceiptKind = "liquidate" | "hedge" | "trim";

export function receiptFileName(kind: ReceiptKind, signature: string): string {
  const prefix = kind === "liquidate" ? "liquidate-bot" : `liquidator-${kind}`;
  return `${prefix}-${signature.slice(0, 16)}.json`;
}

/** A value as JSON-safe data: bigints as decimal strings, byte arrays as hex. */
export function jsonSafe(value: unknown): unknown {
  if (typeof value === "bigint") {
    return value.toString();
  }
  if (value instanceof Uint8Array) {
    return Buffer.from(value).toString("hex");
  }
  if (Array.isArray(value)) {
    return value.map(jsonSafe);
  }
  if (typeof value === "object" && value !== null) {
    return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, jsonSafe(entry)]));
  }
  return value;
}

export interface ReceiptWriter {
  /** Writes the receipt; returns the path written. */
  write(kind: ReceiptKind, signature: string, receipt: unknown): Promise<string>;
}

export function fileReceiptWriter(directory: string): ReceiptWriter {
  return {
    async write(kind, signature, receipt) {
      const path = join(directory, receiptFileName(kind, signature));
      try {
        await mkdir(directory, { recursive: true });
        await writeFile(path, `${JSON.stringify(jsonSafe(receipt), null, 2)}\n`, { flag: "wx" });
      } catch (error: unknown) {
        throw new ReceiptError("RECEIPT", `cannot write the receipt ${path}`, { cause: error });
      }
      return path;
    },
  };
}

/** What the receipt of a liquidation does not prove, whatever the run. */
export const LIQUIDATION_UNPROVEN: readonly string[] = [
  "The seized tokens are valued at the program's maintenance price (price_maint and multiplier of the event), not at a realised sale: the hold exit sold nothing, and the sale cost is the configured LIQUIDATOR_SALE_COST_BPS, not a measured one.",
  "The network fee in USDC uses LIQUIDATOR_SOL_PRICE_USDC, a price the operator set, not an oracle.",
  "The balances after were read after confirmation, at a later slot than the transaction: another transaction may have moved them in between.",
  "The trim (rebalance_hedge) is a separate transaction: until it lands the account carries a hedge larger than its collateral. Its own receipt, when one was sent, is liquidator-trim-<signature>.json.",
];

export const REBALANCE_UNPROVEN: readonly string[] = [
  "The keeper fee the program paid to the liquidator's USDC account is read from the balances before and after, at slots that may differ from the transaction's.",
];
