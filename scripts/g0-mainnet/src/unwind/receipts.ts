/** Receipts of the unwind and lookup-table commands, written under `docs/receipts/`. */

import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { ReceiptError } from "../errors.ts";
import { receiptsDirectory } from "../receipt.ts";

/**
 * Write `receipt` as `<prefix>-<first 16 characters of signature>.json`;
 * never overwrites an existing file. Returns the path written.
 */
export function writeJsonReceipt(
  prefix:
    "unwind" | "lookup-table" | "lookup-table-deactivate" | "lookup-table-close" | "hedge-cash",
  signature: string,
  receipt: unknown,
  directory: string = receiptsDirectory(),
): string {
  const path = join(directory, `${prefix}-${signature.slice(0, 16)}.json`);
  try {
    mkdirSync(directory, { recursive: true });
    writeFileSync(path, `${JSON.stringify(receipt, null, 2)}\n`, { flag: "wx" });
  } catch (error: unknown) {
    throw new ReceiptError(`cannot write the receipt to ${path}`, { cause: error });
  }
  return path;
}
