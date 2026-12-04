/**
 * Sell-to-repay (docs/unwind.md): one transaction that releases shares, swaps them on Jupiter,
 * repays from the wallet and checks health at the end. Jupiter's answer is untrusted input: only
 * its swap program and idempotent token-account creations are let into the transaction, and the
 * owner is the only signer.
 */

import { AccountRole, address, getBase64Encoder } from "@solana/kit";
import type { AccountMeta, Address, Instruction } from "@solana/kit";

import { ASSOCIATED_TOKEN_PROGRAM_ID } from "../../../scripts/g0-mainnet/src/constants.ts";
import {
  beginUnwindInstruction,
  endUnwindInstruction,
  repayInstruction,
  setComputeUnitLimit,
} from "./instructions.ts";
import type {
  CashAccounts,
  TraderLists,
  UnwindAccounts,
  ViewCollateralAccounts,
} from "./instructions.ts";

export const JUPITER_PROGRAM_ID = address("JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4");
/** The launch's table (docs/receipts/lookup-table-*.json): without a table the transaction is too large. */
export const VIGIL_LOOKUP_TABLE = address("Ai4j6EfF5EDHQmHhtVahBqhwho2Y67NZjDnmZYRBmQrt");
export const MAX_PRICE_IMPACT = 0.005;
const UNWIND_UNITS = 1_400_000;

export class SwapRefused extends Error {
  override readonly name = "SwapRefused";
}

type Json = Readonly<Record<string, unknown>>;

function object(value: unknown, what: string): Json {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new SwapRefused(`${what} is missing from the swap service's answer`);
  }
  return value as Json;
}

function text(value: unknown, what: string): string {
  if (typeof value !== "string") {
    throw new SwapRefused(`${what} is missing from the swap service's answer`);
  }
  return value;
}

function list(value: unknown, what: string): readonly unknown[] {
  if (!Array.isArray(value)) {
    throw new SwapRefused(`${what} is missing from the swap service's answer`);
  }
  return value;
}

export interface SwapTerms {
  readonly inputMint: Address;
  readonly outputMint: Address;
  readonly amount: bigint;
  readonly slippageBps: number;
}

/** The minimum the swap program enforces, once the quote matches what was asked. */
export function checkQuote(quote: unknown, terms: SwapTerms): bigint {
  const answer = object(quote, "the quote");
  if (
    answer["inputMint"] !== terms.inputMint ||
    answer["outputMint"] !== terms.outputMint ||
    answer["inAmount"] !== terms.amount.toString() ||
    answer["swapMode"] !== "ExactIn" ||
    answer["slippageBps"] !== terms.slippageBps
  ) {
    throw new SwapRefused("the quote is not for what was asked");
  }
  const impact = Number(answer["priceImpactPct"]);
  if (!(impact >= 0 && impact <= MAX_PRICE_IMPACT)) {
    throw new SwapRefused(`price impact ${String(answer["priceImpactPct"])} is too high`);
  }
  const minimum = BigInt(text(answer["otherAmountThreshold"], "the minimum"));
  if (minimum <= 0n) {
    throw new SwapRefused("the quote guarantees nothing");
  }
  return minimum;
}

function instruction(value: unknown, owner: Address): Instruction & { data: Uint8Array } {
  const raw = object(value, "an instruction");
  const accounts = list(raw["accounts"], "the accounts").map((entry): AccountMeta => {
    const account = object(entry, "an account");
    const key = address(text(account["pubkey"], "a public key"));
    const signer = account["isSigner"] === true;
    const writable = account["isWritable"] === true;
    if (signer && key !== owner) {
      throw new SwapRefused("the swap asks for another signer than the owner");
    }
    const role = signer
      ? writable
        ? AccountRole.WRITABLE_SIGNER
        : AccountRole.READONLY_SIGNER
      : writable
        ? AccountRole.WRITABLE
        : AccountRole.READONLY;
    return { address: key, role };
  });
  return {
    programAddress: address(text(raw["programId"], "a program id")),
    accounts,
    data: Uint8Array.from(getBase64Encoder().encode(text(raw["data"], "the data"))),
  };
}

export interface Swap {
  readonly setup: readonly Instruction[];
  readonly swap: Instruction;
  readonly lookupTables: readonly Address[];
}

/** Jupiter's `/swap-instructions` answer, reduced to what sell-to-repay may carry. */
export function parseSwap(answer: unknown, owner: Address): Swap {
  const body = object(answer, "the swap");
  if (body["cleanupInstruction"] != null || list(body["otherInstructions"] ?? [], "other").length) {
    throw new SwapRefused("the swap carries instructions sell-to-repay does not allow");
  }
  const setup = list(body["setupInstructions"], "the setup").map((entry) => {
    const parsed = instruction(entry, owner);
    const createIdempotent = parsed.data.length === 1 && parsed.data[0] === 1;
    if (
      parsed.programAddress !== ASSOCIATED_TOKEN_PROGRAM_ID ||
      !createIdempotent ||
      parsed.accounts?.[2]?.address !== owner
    ) {
      throw new SwapRefused("a setup instruction is not the creation of the owner's token account");
    }
    return parsed;
  });
  const swap = instruction(body["swapInstruction"], owner);
  if (swap.programAddress !== JUPITER_PROGRAM_ID) {
    throw new SwapRefused("the swap instruction is not Jupiter's");
  }
  return {
    setup,
    swap,
    lookupTables: list(body["addressLookupTableAddresses"], "the lookup tables").map((key) =>
      address(text(key, "a lookup table")),
    ),
  };
}

export interface SellToRepay {
  readonly unwind: UnwindAccounts;
  readonly cash: CashAccounts;
  /** Raw collateral units sold. */
  readonly amount: bigint;
  /** USDC atoms offered to `repay`: the swap's guaranteed minimum. The program caps it at the debt. */
  readonly repayAmount: bigint;
  /** The non-empty positions left once `amount` is gone. */
  readonly positionsAfter: ViewCollateralAccounts["positions"];
}

export function sellToRepayInstructions(
  plan: SellToRepay,
  swap: Swap,
  lists: TraderLists,
): Instruction[] {
  return [
    setComputeUnitLimit(UNWIND_UNITS),
    ...swap.setup,
    beginUnwindInstruction(plan.unwind, plan.amount),
    swap.swap,
    repayInstruction(plan.cash, plan.repayAmount, null),
    endUnwindInstruction(plan.unwind, plan.positionsAfter, lists),
  ];
}
