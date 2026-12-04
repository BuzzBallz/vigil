/**
 * Sell-to-repay (docs/unwind.md): one transaction that releases shares, swaps them on Jupiter,
 * repays from the wallet and checks health at the end. Jupiter's answer is untrusted input: the
 * route's own data must carry the amount and slippage asked and no fee, its accounts must take the
 * shares from the owner and pay the owner, and the only other instructions allowed create the
 * owner's token accounts.
 */

import { address, isSignerRole } from "@solana/kit";
import type { Address, Instruction } from "@solana/kit";

import { ASSOCIATED_TOKEN_PROGRAM_ID } from "../../../scripts/g0-mainnet/src/constants.ts";
import { ROUTE_PROGRAM_ID } from "../../../scripts/g0-mainnet/src/unwind/ids.ts";
import {
  guaranteedMinimum,
  parseQuote,
  parseSwapInstructions,
  priceImpactBps,
  readRouteTerms,
} from "../../../scripts/g0-mainnet/src/unwind/route.ts";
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

/** The launch's table (docs/receipts/lookup-table-*.json): without a table the transaction is too large. */
export const VIGIL_LOOKUP_TABLE = address("Ai4j6EfF5EDHQmHhtVahBqhwho2Y67NZjDnmZYRBmQrt");
export const MAX_PRICE_IMPACT_BPS = 50n;
const UNWIND_UNITS = 1_400_000;

export class SwapRefused extends Error {
  override readonly name = "SwapRefused";
}

export interface SwapTerms {
  readonly owner: Address;
  /** The owner's token account the shares leave from, and the one the USDC must reach. */
  readonly source: Address;
  readonly destination: Address;
  readonly inputMint: Address;
  readonly outputMint: Address;
  readonly amount: bigint;
  readonly slippageBps: number;
}

export interface Swap {
  readonly setup: readonly Instruction[];
  readonly swap: Instruction;
  readonly lookupTables: readonly Address[];
  /** USDC atoms below which the route instruction fails. */
  readonly minimum: bigint;
}

/** Positions of the accounts that decide where the money goes, in Jupiter's two route layouts. */
const LAYOUTS = {
  route: { authority: 1, source: 2, destination: 3, outputMint: 5, unused: [4, 6] },
  sharedAccountsRoute: { authority: 2, source: 3, destination: 6, outputMint: 8, unused: [9] },
} as const;

function refuse(reason: string): never {
  throw new SwapRefused(reason);
}

function checkSigners(instruction: Instruction, owner: Address): void {
  for (const meta of instruction.accounts ?? []) {
    if (isSignerRole(meta.role) && meta.address !== owner) {
      refuse("the swap asks for another signer than the owner");
    }
  }
}

/** Jupiter's `/quote` and `/swap-instructions` answers, checked against what was asked. */
export function parseSwap(rawQuote: unknown, rawSwap: unknown, terms: SwapTerms): Swap {
  const quote = parseQuote(rawQuote);
  const answer = parseSwapInstructions(rawSwap);
  if (
    quote.inputMint !== terms.inputMint ||
    quote.outputMint !== terms.outputMint ||
    quote.inAmount !== terms.amount ||
    quote.swapMode !== "ExactIn" ||
    quote.slippageBps !== terms.slippageBps ||
    quote.platformFeeBps !== 0
  ) {
    refuse("the quote is not for what was asked");
  }
  if (priceImpactBps(quote.priceImpactPct) > MAX_PRICE_IMPACT_BPS) {
    refuse(`price impact ${quote.priceImpactPct} is too high`);
  }
  if (answer.cleanup !== null || answer.tokenLedger !== null || answer.other.length > 0) {
    refuse("the swap carries instructions sell-to-repay does not allow");
  }
  const route = readRouteTerms(Uint8Array.from(answer.swap.data ?? []));
  if (
    answer.swap.programAddress !== ROUTE_PROGRAM_ID ||
    route?.inAmount !== terms.amount ||
    route.quotedOutAmount !== quote.outAmount ||
    route.slippageBps !== terms.slippageBps ||
    route.platformFeeBps !== 0
  ) {
    refuse("the swap instruction does not carry the quoted terms");
  }
  const layout = LAYOUTS[route.kind];
  const at = (index: number): Address | undefined => answer.swap.accounts?.[index]?.address;
  if (
    at(layout.authority) !== terms.owner ||
    at(layout.source) !== terms.source ||
    at(layout.destination) !== terms.destination ||
    at(layout.outputMint) !== terms.outputMint ||
    // An absent optional account is written as the program itself: no other payee, no fee account.
    layout.unused.some((index) => at(index) !== ROUTE_PROGRAM_ID)
  ) {
    refuse("the swap does not take the owner's shares and pay the owner");
  }
  for (const setup of answer.setup) {
    const accounts = setup.accounts ?? [];
    const mint = accounts[3]?.address;
    if (
      setup.programAddress !== ASSOCIATED_TOKEN_PROGRAM_ID ||
      setup.data?.join() !== "1" ||
      accounts[2]?.address !== terms.owner ||
      (mint !== terms.inputMint && mint !== terms.outputMint)
    ) {
      refuse("a setup instruction is not the creation of the owner's token account");
    }
    checkSigners(setup, terms.owner);
  }
  checkSigners(answer.swap, terms.owner);
  return {
    setup: answer.setup,
    swap: answer.swap,
    lookupTables: answer.lookupTables,
    minimum: guaranteedMinimum(route, quote.otherAmountThreshold),
  };
}

export interface SellToRepay {
  readonly unwind: UnwindAccounts;
  readonly cash: CashAccounts;
  /** Raw collateral units sold. */
  readonly amount: bigint;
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
    // The program caps a repayment at the debt; the rest stays in the wallet.
    repayInstruction(plan.cash, swap.minimum, null),
    endUnwindInstruction(plan.unwind, plan.positionsAfter, lists),
  ];
}
