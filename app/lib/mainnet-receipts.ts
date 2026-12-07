/** The transactions of the guarded launch, from `docs/receipts/`, read at request time. */

import { readFile, readdir } from "node:fs/promises";
import path from "node:path";

export interface MainnetTransaction {
  readonly file: string;
  readonly label: string;
  readonly signature: string;
  readonly slot: number;
}

/** A receipt the operator tool did not write carries no `command`: its schema names the step. */
const STEP_OF_SCHEMA: Readonly<Record<string, string>> = {
  "vigil.deploy-receipt/1": "deploy",
  "vigil.liquidator-receipt/1": "liquidate (bot)",
  "vigil.unwind-receipt/1": "sell to repay",
};

interface ReceiptFile {
  readonly schema?: unknown;
  readonly command?: unknown;
  readonly transaction?: {
    readonly signature?: unknown;
    readonly slot?: unknown;
    readonly error?: unknown;
  };
}

/** The liquidator bot writes the slot as a decimal string, the other tools as a number. */
function slotOf(value: unknown): number | null {
  if (typeof value === "number") return Number.isSafeInteger(value) ? value : null;
  return typeof value === "string" && /^\d{1,15}$/.test(value) ? Number(value) : null;
}

/** Null: the file records no confirmed transaction of the program's launch. */
export function mainnetTransaction(name: string, receipt: ReceiptFile): MainnetTransaction | null {
  const { schema, command, transaction } = receipt;
  const label =
    typeof command === "string"
      ? command.replaceAll("-", " ")
      : typeof schema === "string"
        ? STEP_OF_SCHEMA[schema]
        : undefined;
  const slot = slotOf(transaction?.slot);
  if (
    label === undefined ||
    slot === null ||
    typeof transaction?.signature !== "string" ||
    transaction.error != null
  ) {
    return null;
  }
  return { file: `docs/receipts/${name}`, label, signature: transaction.signature, slot };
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
