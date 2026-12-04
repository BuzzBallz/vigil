/**
 * Sell-to-repay (docs/unwind.md): one transaction that releases shares, swaps them on Jupiter,
 * repays from the wallet and checks health at the end. Jupiter's answer is untrusted input. The
 * checks on its data catch mistakes only (the program ignores trailing bytes, so terms read at the
 * end can be forged); what protects the owner is in the transaction itself: after the swap, two
 * transfers of an account to itself fail unless the owner still holds the shares of before and has
 * received the minimum. That minimum is held against the value the chain gives the shares.
 */

import { AccountRole, address, isSignerRole } from "@solana/kit";
import type { Address, Instruction } from "@solana/kit";

import {
  ASSOCIATED_TOKEN_PROGRAM_ID,
  SYSTEM_PROGRAM_ID,
} from "../../../scripts/g0-mainnet/src/constants.ts";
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
/** How far under the chain's own valuation of the shares the guaranteed USDC may be. */
export const MAX_DISCOUNT_BPS = 300n;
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
      accounts.length !== 6 ||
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

/** `value`: micro-USD the chain gives the shares sold. */
export function checkSaleValue(minimum: bigint, value: bigint): void {
  if (value <= 0n || minimum * 10_000n < value * (10_000n - MAX_DISCOUNT_BPS)) {
    refuse("the swap guarantees too little for what the shares are worth");
  }
}

/**
 * The swap and its setup may not even name these: a message has one writable flag per account, so
 * an account the sale's own instructions write is writable inside the swap too.
 */
export function checkSwapAccounts(swap: Swap, forbidden: readonly Address[]): void {
  for (const instruction of [...swap.setup, swap.swap]) {
    if ((instruction.accounts ?? []).some((meta) => forbidden.includes(meta.address))) {
      refuse("the swap names an account of the owner it has no business with");
    }
  }
}

/**
 * `writableTokenAccounts`: of the whole transaction. Only the two accounts of the owner that the
 * sale is about may be among them.
 */
export function checkTokenWrites(
  writableTokenAccounts: readonly { readonly address: Address; readonly owner: Address }[],
  terms: Pick<SwapTerms, "owner" | "source" | "destination">,
): void {
  for (const account of writableTokenAccounts) {
    if (
      account.owner === terms.owner &&
      account.address !== terms.source &&
      account.address !== terms.destination
    ) {
      refuse("the transaction writes another token account of the owner");
    }
  }
}

export interface TokenAccountFloor {
  readonly account: Address;
  readonly mint: Address;
  readonly tokenProgram: Address;
  readonly decimals: number;
  readonly atLeast: bigint;
}

/** `TransferChecked` of an account to itself: moves nothing, fails when it holds less than `atLeast`. */
export function assertBalanceInstruction(floor: TokenAccountFloor, owner: Address): Instruction {
  const data = new Uint8Array(10);
  data[0] = 12;
  new DataView(data.buffer).setBigUint64(1, floor.atLeast, true);
  data[9] = floor.decimals;
  return {
    programAddress: floor.tokenProgram,
    accounts: [
      { address: floor.account, role: AccountRole.WRITABLE },
      { address: floor.mint, role: AccountRole.READONLY },
      { address: floor.account, role: AccountRole.WRITABLE },
      { address: owner, role: AccountRole.READONLY_SIGNER },
    ],
    data,
  };
}

/** What the sale may cost in SOL: the fee, a wallet's priority fee and one token account's rent. */
export const MAX_SALE_LAMPORTS = 10_000_000n;

/** A transfer of the owner's SOL to the owner: moves nothing, fails when it holds less. */
export function assertLamportsInstruction(owner: Address, atLeast: bigint): Instruction {
  const data = new Uint8Array(12);
  const view = new DataView(data.buffer);
  view.setUint32(0, 2, true);
  view.setBigUint64(4, atLeast, true);
  const self = { address: owner, role: AccountRole.WRITABLE_SIGNER } as const;
  return { programAddress: SYSTEM_PROGRAM_ID, accounts: [self, self], data };
}

/**
 * Clears the delegate and the close authority the swap may have set with the owner's signature.
 * Fails if the account changed owner, or if its close authority is now someone else.
 */
export function reclaimInstructions(
  account: Address,
  tokenProgram: Address,
  owner: Address,
): Instruction[] {
  const accounts = [
    { address: account, role: AccountRole.WRITABLE },
    { address: owner, role: AccountRole.READONLY_SIGNER },
  ] as const;
  return [
    // Revoke
    { programAddress: tokenProgram, accounts, data: Uint8Array.of(5) },
    // SetAuthority(CloseAccount, none)
    { programAddress: tokenProgram, accounts, data: Uint8Array.of(6, 3, 0) },
  ];
}

export interface SellToRepay {
  readonly unwind: UnwindAccounts;
  readonly cash: CashAccounts;
  /** Raw collateral units sold. */
  readonly amount: bigint;
  /** The non-empty positions left once `amount` is gone. */
  readonly positionsAfter: ViewCollateralAccounts["positions"];
  /** The owner's shares and USDC, as read before the sale. */
  readonly shares: Omit<TokenAccountFloor, "atLeast"> & { readonly before: bigint };
  readonly usdc: Omit<TokenAccountFloor, "atLeast"> & { readonly before: bigint };
  readonly lamportsBefore: bigint;
}

export function sellToRepayInstructions(
  plan: SellToRepay,
  swap: Swap,
  lists: TraderLists,
): Instruction[] {
  const { owner } = plan.unwind;
  const lamportsFloor = plan.lamportsBefore - MAX_SALE_LAMPORTS;
  return [
    setComputeUnitLimit(UNWIND_UNITS),
    ...swap.setup,
    beginUnwindInstruction(plan.unwind, plan.amount),
    swap.swap,
    ...reclaimInstructions(plan.shares.account, plan.shares.tokenProgram, owner),
    ...reclaimInstructions(plan.usdc.account, plan.usdc.tokenProgram, owner),
    assertBalanceInstruction({ ...plan.shares, atLeast: plan.shares.before }, owner),
    assertBalanceInstruction({ ...plan.usdc, atLeast: plan.usdc.before + swap.minimum }, owner),
    assertLamportsInstruction(owner, lamportsFloor > 0n ? lamportsFloor : 0n),
    // The program caps a repayment at the debt; the rest stays in the wallet.
    repayInstruction(plan.cash, swap.minimum, null),
    endUnwindInstruction(plan.unwind, plan.positionsAfter, lists),
  ];
}
