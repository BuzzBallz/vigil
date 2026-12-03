/**
 * The unwind transaction, composed from facts. No network, no clock, no key:
 * every on-chain fact, the route and the lookup tables come in as arguments,
 * so the web app can reuse this module as it is.
 *
 * ```text
 * SetComputeUnitLimit (and SetComputeUnitPrice when asked)   first
 * begin_unwind(amount)                                        shares: escrow -> owner's account
 * the route's setup (create the owner's USDC account, idempotent)
 * the route's swap                                            shares -> USDC, exact in
 * repay(guaranteed minimum, Wallet)                           capped at the debt by the program
 * end_unwind()                                                C_init + E >= D, or nothing happened
 * ```
 *
 * The repayment asks for the route's guaranteed minimum. `repay` caps it at
 * the debt (rounded up) before anything moves and leaves the excess in the
 * wallet (`programs/vigil/src/instructions/borrowing.rs`, `handle_repay`:
 * `capped = min(owed, amount)`; it transfers `capped`, never `amount`) [R].
 * Asking for the minimum is therefore always covered by what the swap has
 * just delivered, and repays the whole debt whenever the minimum reaches it.
 *
 * Every refusal is an `UnwindRefusal` with a code; nothing is built around a
 * check that fails.
 */

import {
  appendTransactionMessageInstructions,
  blockhash as toBlockhash,
  compileTransaction,
  compressTransactionMessageUsingAddressLookupTables,
  createTransactionMessage,
  getCompiledTransactionMessageDecoder,
  getTransactionEncoder,
  isSignerRole,
  isWritableRole,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import type { AccountMeta, Address, Instruction, Transaction } from "@solana/kit";

import { ASSOCIATED_TOKEN_PROGRAM_ID } from "../constants.ts";
import { UnwindRefusal } from "./errors.ts";
import {
  COMPUTE_BUDGET_PROGRAM_ID,
  MAX_COMPUTE_UNITS,
  MAX_LOCKED_ACCOUNTS,
  MAX_TRANSACTION_BYTES,
  ROUTE_PROGRAM_ID,
} from "./ids.ts";
import {
  beginUnwind,
  computeUnitLimit,
  computeUnitPrice,
  endUnwind,
  repayFromWallet,
} from "./instructions.ts";
import type { PositionPair } from "./instructions.ts";
import type { OwnerKeys, UnwindNetwork } from "./keys.ts";
import { missingEntries, vigilLookupTableEntries } from "./lut.ts";
import type { LookupPosition } from "./lut.ts";
import { guaranteedMinimum, priceImpactBps, readRouteTerms } from "./route.ts";
import type { Quote, RouteTerms, SwapInstructions } from "./route.ts";

/** A non-empty collateral position, as the margin account holds it, in slot order. */
export interface HeldPosition extends PositionPair {
  readonly amount: bigint;
}

export interface UnwindCaps {
  /** The route's slippage may not exceed this. */
  readonly maxSlippageBps: number;
  /** The quote's price impact may not exceed this. */
  readonly maxPriceImpactBps: number;
}

export interface UnwindRequest {
  readonly network: UnwindNetwork;
  readonly keys: OwnerKeys;
  /** The position sold, with everything the table and the instructions name. */
  readonly position: LookupPosition;
  /** Every non-empty position before the transaction, slot order (the sold one included). */
  readonly held: readonly HeldPosition[];
  readonly ownerUsdc: Address;
  /** Raw units released by `begin_unwind` and sold by the route. */
  readonly amount: bigint;
  /** The debt now, USDC atoms rounded up (`view_health`'s `D`). */
  readonly debt: bigint;
  readonly quote: Quote;
  readonly swap: SwapInstructions;
  /** Vigil's table (the `lut` command's) and every table the route names, with their addresses. */
  readonly vigilLookupTable: Address;
  readonly lookupTables: Readonly<Record<Address, readonly Address[]>>;
  readonly caps: UnwindCaps;
  readonly computeUnitLimit: number;
  /** 0: no `SetComputeUnitPrice`, only the base fee. */
  readonly computeUnitPriceMicroLamports: bigint;
  readonly lifetime: { readonly blockhash: string; readonly lastValidBlockHeight: bigint };
}

export interface UnwindTerms {
  readonly amount: bigint;
  readonly routeTerms: RouteTerms;
  /** The least USDC the swap delivers, or the transaction fails. */
  readonly guaranteedMinimum: bigint;
  /** What `repay` is asked for (the guaranteed minimum). */
  readonly repayRequested: bigint;
  /** What `repay` takes at least: min(debt, guaranteed minimum). */
  readonly repaidAtLeast: bigint;
  /** The debt left at most, before accrual: debt − repaidAtLeast. */
  readonly debtLeftAtMost: bigint;
  /** USDC that stays in the owner's wallet at least: guaranteed minimum − what is repaid. */
  readonly ownerKeepsAtLeast: bigint;
  readonly priceImpactBps: bigint;
  /** Every position sold and the debt repaid: `end_unwind` takes no pair. */
  readonly fullExit: boolean;
  readonly heldAfter: readonly PositionPair[];
}

export interface UnwindMetrics {
  /** Distinct accounts of the transaction: what the runtime locks. */
  readonly lockedAccounts: number;
  readonly staticAccounts: number;
  readonly lookedUpAccounts: number;
  readonly sizeBytes: number;
  readonly roomAccounts: number;
  readonly roomBytes: number;
  readonly lookupTablesUsed: readonly Address[];
}

export interface ComposedUnwind {
  readonly transaction: Transaction;
  readonly instructions: readonly Instruction[];
  /** One label per instruction, in order. */
  readonly labels: readonly string[];
  readonly terms: UnwindTerms;
  readonly metrics: UnwindMetrics;
  readonly computeUnitLimit: number;
  readonly computeUnitPriceMicroLamports: bigint;
}

/** The accrual margin of a full exit's coverage check: 1 bp of the debt, at least 1 atom, plus 1. */
export function accrualBuffer(debt: bigint): bigint {
  return (debt + 9_999n) / 10_000n + 1n;
}

function refuse(code: ConstructorParameters<typeof UnwindRefusal>[0], message: string): never {
  throw new UnwindRefusal(code, message);
}

function accountsOf(instruction: Instruction): readonly AccountMeta[] {
  return instruction.accounts ?? [];
}

/** Setup instructions the route may carry: create the owner's account of one of the two mints. */
function checkSetup(instruction: Instruction, request: UnwindRequest): void {
  const data = Uint8Array.from(instruction.data ?? []);
  const accounts = accountsOf(instruction);
  const mint = accounts[3]?.address;
  const allowed =
    instruction.programAddress === ASSOCIATED_TOKEN_PROGRAM_ID &&
    data.length === 1 &&
    data[0] === 1 &&
    accounts.length === 6 &&
    accounts[0]?.address === request.keys.owner &&
    accounts[2]?.address === request.keys.owner &&
    (mint === request.network.usdcMint || mint === request.position.mint);
  if (!allowed) {
    refuse(
      "FOREIGN_INSTRUCTION",
      `the route's setup instruction to ${instruction.programAddress} is not the owner's idempotent account creation for USDC or the collateral mint`,
    );
  }
}

function checkSigners(instructions: readonly Instruction[], owner: Address): void {
  for (const instruction of instructions) {
    for (const meta of accountsOf(instruction)) {
      if (isSignerRole(meta.role) && meta.address !== owner) {
        refuse(
          "ROUTE_SIGNER",
          `the route needs a signature from ${meta.address}; only the owner signs this transaction`,
        );
      }
    }
  }
}

function writes(instruction: Instruction, address: Address): boolean {
  return accountsOf(instruction).some(
    (meta) => meta.address === address && isWritableRole(meta.role),
  );
}

/** Check everything about the route, and return what it guarantees. */
function checkRoute(request: UnwindRequest): {
  terms: RouteTerms;
  minimum: bigint;
  impact: bigint;
} {
  const { quote, swap, position, amount, caps, network } = request;
  if (quote.inputMint !== position.mint) {
    refuse("INPUT_MINT", `the route sells ${quote.inputMint}, not ${position.mint}`);
  }
  if (quote.outputMint !== network.usdcMint) {
    refuse(
      "OUTPUT_MINT",
      `the route buys ${quote.outputMint}, not the pool's USDC ${network.usdcMint}`,
    );
  }
  if (quote.swapMode !== "ExactIn") {
    refuse(
      "SWAP_MODE",
      `the route is ${quote.swapMode}; only ExactIn sells exactly what is released`,
    );
  }
  if (quote.inAmount !== amount) {
    refuse(
      "AMOUNT_MISMATCH",
      `the quote sells ${quote.inAmount.toString()} raw units, begin_unwind releases ${amount.toString()}`,
    );
  }
  if (quote.slippageBps > caps.maxSlippageBps) {
    refuse(
      "SLIPPAGE_ABOVE_CAP",
      `slippage ${quote.slippageBps} bps is above the cap of ${caps.maxSlippageBps} bps`,
    );
  }
  const impact = priceImpactBps(quote.priceImpactPct);
  if (impact > BigInt(caps.maxPriceImpactBps)) {
    refuse(
      "PRICE_IMPACT_ABOVE_CAP",
      `price impact ${impact.toString()} bps (quote: ${quote.priceImpactPct}) is above the cap of ${caps.maxPriceImpactBps} bps`,
    );
  }
  if (swap.swap.programAddress !== ROUTE_PROGRAM_ID) {
    refuse(
      "ROUTE_PROGRAM",
      `the swap instruction targets ${swap.swap.programAddress}, not ${ROUTE_PROGRAM_ID}`,
    );
  }
  const terms = readRouteTerms(Uint8Array.from(swap.swap.data ?? []));
  if (terms === null) {
    refuse(
      "ROUTE_INSTRUCTION",
      "the swap instruction is not `route` or `shared_accounts_route`: its minimum cannot be read",
    );
  }
  if (terms.inAmount !== amount) {
    refuse(
      "AMOUNT_MISMATCH",
      `the swap instruction sells ${terms.inAmount.toString()} raw units, begin_unwind releases ${amount.toString()}`,
    );
  }
  if (
    terms.quotedOutAmount !== quote.outAmount ||
    terms.slippageBps !== quote.slippageBps ||
    terms.platformFeeBps !== 0 ||
    quote.platformFeeBps !== 0
  ) {
    refuse(
      "ROUTE_TERMS",
      `the swap instruction carries out ${terms.quotedOutAmount.toString()}, slippage ${terms.slippageBps} bps, fee ${terms.platformFeeBps} bps; the quote says ${quote.outAmount.toString()}, ${quote.slippageBps} bps, fee ${quote.platformFeeBps} bps`,
    );
  }
  if (!writes(swap.swap, position.ownerAccount)) {
    refuse(
      "ROUTE_ACCOUNTS",
      `the swap does not take the shares from ${position.ownerAccount}, the account begin_unwind fills`,
    );
  }
  if (!writes(swap.swap, request.ownerUsdc)) {
    refuse(
      "ROUTE_ACCOUNTS",
      `the swap does not pay into ${request.ownerUsdc}, the account repay takes the USDC from`,
    );
  }
  if (swap.tokenLedger !== null) {
    refuse("FOREIGN_INSTRUCTION", "the route carries a token-ledger instruction");
  }
  if (swap.other.length > 0) {
    refuse("FOREIGN_INSTRUCTION", `the route carries ${swap.other.length} other instruction(s)`);
  }
  if (swap.cleanup !== null) {
    refuse(
      "FOREIGN_INSTRUCTION",
      "the route carries a cleanup instruction (none is expected without SOL)",
    );
  }
  for (const budget of swap.computeBudget) {
    if (budget.programAddress !== COMPUTE_BUDGET_PROGRAM_ID) {
      refuse(
        "FOREIGN_INSTRUCTION",
        `a compute-budget instruction targets ${budget.programAddress}`,
      );
    }
  }
  for (const setup of swap.setup) {
    checkSetup(setup, request);
  }
  for (const instruction of [...swap.setup, swap.swap]) {
    if (instruction.programAddress === network.programId) {
      refuse("FOREIGN_INSTRUCTION", "the route calls the Vigil program");
    }
  }
  checkSigners([...swap.setup, swap.swap], request.keys.owner);
  const minimum = guaranteedMinimum(terms, quote.otherAmountThreshold);
  return { terms, minimum, impact };
}

/** Compose, check and compile the unwind transaction. Throws `UnwindRefusal`. */
export function composeUnwind(request: UnwindRequest): ComposedUnwind {
  const { network, keys, position, amount, debt } = request;
  if (debt <= 0n) {
    refuse(
      "NO_DEBT",
      "the margin account owes nothing: use withdraw_collateral, no sale is needed",
    );
  }
  if (amount <= 0n) {
    refuse("AMOUNT_ZERO", "the amount to sell must be above zero");
  }
  const sold = request.held.find((held) => held.mint === position.mint);
  if (sold === undefined) {
    refuse("POSITION_NOT_HELD", `the margin account holds no ${position.mint}`);
  }
  if (amount > sold.amount) {
    refuse(
      "AMOUNT_ABOVE_POSITION",
      `the position holds ${sold.amount.toString()} raw units, ${amount.toString()} asked`,
    );
  }
  if (
    !Number.isInteger(request.computeUnitLimit) ||
    request.computeUnitLimit <= 0 ||
    request.computeUnitLimit > MAX_COMPUTE_UNITS
  ) {
    refuse(
      "COMPUTE_LIMIT",
      `compute-unit limit ${request.computeUnitLimit} is outside 1..${MAX_COMPUTE_UNITS}`,
    );
  }

  const { terms: routeTerms, minimum, impact } = checkRoute(request);
  if (minimum <= 0n) {
    refuse("REPAY_NOT_COVERED", "the route guarantees no USDC: nothing could be repaid");
  }
  const heldAfter: PositionPair[] = request.held
    .filter((held) => !(held.mint === position.mint && held.amount === amount))
    .map(({ asset, mint }) => ({ asset, mint }));
  const fullExit = heldAfter.length === 0;
  if (fullExit && minimum < debt + accrualBuffer(debt)) {
    refuse(
      "FULL_EXIT_NOT_COVERED",
      `selling everything guarantees ${minimum.toString()} USDC atoms, the debt is ${debt.toString()} (plus ${accrualBuffer(debt).toString()} of accrual margin): end_unwind would fail with nothing left to back the rest`,
    );
  }
  const repaidAtLeast = minimum < debt ? minimum : debt;

  // Instructions, in the order the program requires.
  const labels: string[] = [];
  const instructions: Instruction[] = [];
  const push = (label: string, instruction: Instruction): void => {
    labels.push(label);
    instructions.push(instruction);
  };
  push(
    `ComputeBudget SetComputeUnitLimit(${request.computeUnitLimit})`,
    computeUnitLimit(request.computeUnitLimit),
  );
  if (request.computeUnitPriceMicroLamports > 0n) {
    push(
      `ComputeBudget SetComputeUnitPrice(${request.computeUnitPriceMicroLamports.toString()})`,
      computeUnitPrice(request.computeUnitPriceMicroLamports),
    );
  }
  push(
    `vigil begin_unwind(${amount.toString()})`,
    beginUnwind(network, keys, {
      asset: position.asset,
      mint: position.mint,
      tokenProgram: position.tokenProgram,
      escrow: position.escrow,
      destination: position.ownerAccount,
      amount,
    }),
  );
  request.swap.setup.forEach((setup) => {
    push("route setup: create the owner's token account (idempotent)", setup);
  });
  push(
    `route ${routeTerms.kind} (${request.quote.hops.map((hop) => hop.label).join(" -> ")})`,
    request.swap.swap,
  );
  push(
    `vigil repay(${minimum.toString()}, Wallet)`,
    repayFromWallet(network, keys, request.ownerUsdc, minimum),
  );
  push("vigil end_unwind()", endUnwind(network, keys, heldAfter));

  // Lookup tables: Vigil's must hold every Vigil account; the route's must all be known.
  const vigilTable = request.lookupTables[request.vigilLookupTable];
  const wanted = vigilLookupTableEntries({
    network,
    keys,
    positions: [position],
    ownerUsdc: request.ownerUsdc,
  });
  if (vigilTable === undefined) {
    refuse(
      "LOOKUP_TABLE_UNKNOWN",
      `Vigil's lookup table ${request.vigilLookupTable} was not supplied`,
    );
  }
  const missing = missingEntries(wanted, vigilTable);
  if (missing.length > 0) {
    refuse(
      "LOOKUP_TABLE_INCOMPLETE",
      `Vigil's lookup table lacks ${missing.length} address(es): ${missing.map((m) => `${m.address} (${m.reason})`).join("; ")}`,
    );
  }
  for (const table of request.swap.lookupTables) {
    if (request.lookupTables[table] === undefined) {
      refuse("LOOKUP_TABLE_UNKNOWN", `the route's lookup table ${table} was not supplied`);
    }
  }

  // Counted before compiling: the compiler itself refuses more than 64 distinct accounts.
  const distinct = new Set<Address>([keys.owner]);
  for (const instruction of instructions) {
    distinct.add(instruction.programAddress);
    for (const meta of accountsOf(instruction)) {
      distinct.add(meta.address);
    }
  }
  if (distinct.size > MAX_LOCKED_ACCOUNTS) {
    refuse(
      "TOO_MANY_ACCOUNTS",
      `the transaction would lock ${distinct.size} accounts, the limit is ${MAX_LOCKED_ACCOUNTS}`,
    );
  }

  const message = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayer(keys.owner, m),
    (m) =>
      setTransactionMessageLifetimeUsingBlockhash(
        {
          blockhash: toBlockhash(request.lifetime.blockhash),
          lastValidBlockHeight: request.lifetime.lastValidBlockHeight,
        },
        m,
      ),
    (m) => appendTransactionMessageInstructions(instructions, m),
  );
  const tables: Record<Address, Address[]> = {};
  for (const table of [request.vigilLookupTable, ...request.swap.lookupTables]) {
    tables[table] = [...(request.lookupTables[table] ?? [])];
  }
  const compressed = compressTransactionMessageUsingAddressLookupTables(message, tables);
  const transaction = compileTransaction(compressed);
  const metrics = measure(transaction);
  if (metrics.lockedAccounts > MAX_LOCKED_ACCOUNTS) {
    refuse(
      "TOO_MANY_ACCOUNTS",
      `the transaction locks ${metrics.lockedAccounts} accounts, the limit is ${MAX_LOCKED_ACCOUNTS}`,
    );
  }
  if (metrics.sizeBytes > MAX_TRANSACTION_BYTES) {
    refuse(
      "TOO_LARGE",
      `the transaction is ${metrics.sizeBytes} bytes, the limit is ${MAX_TRANSACTION_BYTES}`,
    );
  }
  return {
    transaction,
    instructions,
    labels,
    terms: {
      amount,
      routeTerms,
      guaranteedMinimum: minimum,
      repayRequested: minimum,
      repaidAtLeast,
      debtLeftAtMost: debt - repaidAtLeast,
      ownerKeepsAtLeast: minimum - repaidAtLeast,
      priceImpactBps: impact,
      fullExit,
      heldAfter,
    },
    metrics,
    computeUnitLimit: request.computeUnitLimit,
    computeUnitPriceMicroLamports: request.computeUnitPriceMicroLamports,
  };
}

/** Account count and wire size, read back from the compiled bytes. */
export function measure(transaction: Transaction): UnwindMetrics {
  const message = getCompiledTransactionMessageDecoder().decode(transaction.messageBytes);
  const lookups = "addressTableLookups" in message ? (message.addressTableLookups ?? []) : [];
  const lookedUpAccounts = lookups.reduce(
    (sum, lookup) => sum + lookup.writableIndexes.length + lookup.readonlyIndexes.length,
    0,
  );
  const staticAccounts = message.staticAccounts.length;
  const lockedAccounts = staticAccounts + lookedUpAccounts;
  const sizeBytes = getTransactionEncoder().encode(transaction).length;
  return {
    lockedAccounts,
    staticAccounts,
    lookedUpAccounts,
    sizeBytes,
    roomAccounts: MAX_LOCKED_ACCOUNTS - lockedAccounts,
    roomBytes: MAX_TRANSACTION_BYTES - sizeBytes,
    lookupTablesUsed: lookups.map((lookup) => lookup.lookupTableAddress),
  };
}
