/** The transactions of the guarded launch, from `docs/receipts/`, read at request time. */

import { readFile, readdir } from "node:fs/promises";
import path from "node:path";

export interface MainnetTransaction {
  readonly file: string;
  readonly label: string;
  readonly signature: string;
  readonly slot: number;
}

interface ReceiptFile {
  readonly command?: unknown;
  readonly transaction?: {
    readonly signature?: unknown;
    readonly slot?: unknown;
    readonly error?: unknown;
  };
}

/** Null: the file records no confirmed transaction of the program's launch. */
export function mainnetTransaction(name: string, receipt: ReceiptFile): MainnetTransaction | null {
  const { command, transaction } = receipt;
  if (
    typeof command !== "string" ||
    typeof transaction?.signature !== "string" ||
    typeof transaction.slot !== "number" ||
    transaction.error != null
  ) {
    return null;
  }
  return {
    file: `docs/receipts/${name}`,
    label: command.replaceAll("-", " "),
    signature: transaction.signature,
    slot: transaction.slot,
  };
}

export async function readMainnetTransactions(): Promise<MainnetTransaction[]> {
  const folder = path.join(process.cwd(), "..", "docs", "receipts");
  const names = (await readdir(folder)).filter((name) => name.endsWith(".json"));
  const found = await Promise.all(
    names.map(async (name) =>
      mainnetTransaction(
        name,
        JSON.parse(await readFile(path.join(folder, name), "utf8")) as ReceiptFile,
      ),
    ),
  );
  return found.filter((entry) => entry !== null).sort((a, b) => a.slot - b.slot);
}
