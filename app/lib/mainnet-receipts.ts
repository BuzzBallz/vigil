/** The transactions of the guarded launch, from `docs/receipts/`, read at request time. */

import { readFile, readdir } from "node:fs/promises";
import path from "node:path";

import { riskParams } from "./risk-params.ts";

export interface MainnetTransaction {
  readonly file: string;
  readonly label: string;
  readonly signature: string;
  readonly slot: number;
  /** What the step moved, as the receipt's arguments give it: "12 USDC". Null: the receipt names no amount. */
  readonly amount: string | null;
}

const USDC_DECIMALS = 6;
const TOKEN_DECIMALS: Readonly<Record<string, number>> = Object.fromEntries(
  riskParams.hashed.assets.map((asset) => [asset.token, asset.decimals]),
);

/** Every digit the receipt holds, without trailing zeros: 2619886 at 8 decimals is "0.02619886". */
export function exactAmount(raw: bigint, decimals: number): string {
  const unit = 10n ** BigInt(decimals);
  const fraction = (raw % unit).toString().padStart(decimals, "0").replace(/0+$/, "");
  const whole = (raw / unit).toLocaleString("en-US");
  return fraction === "" ? whole : `${whole}.${fraction}`;
}

const atoms = (value: unknown): bigint | null =>
  typeof value === "string" && /^\d{1,30}$/.test(value) ? BigInt(value) : null;

/** USDC from `amountAtoms`, a listed token from `amountRaw` and `token`; anything else has no amount here. */
export function amountOf(args: unknown): string | null {
  if (typeof args !== "object" || args === null) return null;
  const { amountAtoms, amountRaw, token } = args as Readonly<Record<string, unknown>>;
  const usdc = atoms(amountAtoms);
  if (usdc !== null) return `${exactAmount(usdc, USDC_DECIMALS)} USDC`;
  const raw = atoms(amountRaw);
  const decimals = typeof token === "string" ? TOKEN_DECIMALS[token] : undefined;
  return raw === null || typeof token !== "string" || decimals === undefined
    ? null
    : `${exactAmount(raw, decimals)} ${token}`;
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
  readonly arguments?: unknown;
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
  return {
    file: `docs/receipts/${name}`,
    label,
    signature: transaction.signature,
    slot,
    amount: amountOf(receipt.arguments),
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
