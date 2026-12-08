/**
 * The `unwind` command, as a function of its dependencies.
 *
 *   mainnet? -> program deployed? -> pool, margin account, assets, headers
 *   -> view_health (simulated: D, C_init, E, values) -> quote -> route
 *   -> lookup tables -> compose (pure) -> simulate -> compose with the
 *   measured compute -> simulate -> print the plan in plain words
 *   -> only with --send: load the owner's key -> sign -> send -> confirm
 *   -> read back -> receipt under docs/receipts/
 *
 * The program is deployed on mainnet since 4 Dec 2026 (docs/launch-facts.md); the second step stops the
 * command if the program account is absent on the cluster read.
 */

import type { Address, KeyPairSigner } from "@solana/kit";

import { formatSol } from "../bytes.ts";
import { describeError, SimulationError } from "../errors.ts";
import type { Logger } from "../logger.ts";
import { field } from "../output.ts";
import type { Out } from "../output.ts";
import type { Sleep } from "../retry.ts";
import type { SolanaRpc } from "../rpc.ts";
import { assertMainnet } from "../rpc.ts";
import { wireBase64 } from "../transaction.ts";
import { decodeMarginAccount, decodeTokenAccount } from "./accounts.ts";
import type { HealthRecord } from "./accounts.ts";
import {
  assertNotBelowValuation,
  discountToValuationBps,
  explainFailure,
  networkFeeLamports,
} from "./assess.ts";
import {
  assertProgramDeployed,
  lookupPositionOf,
  readLookupTable,
  readUnwindState,
  readVigilLookupTable,
  simulateHealth,
} from "./chain.ts";
import type { ChainWriter, PositionState, UnwindState } from "./chain.ts";
import { composeUnwind } from "./compose.ts";
import type { ComposedUnwind, UnwindCaps, UnwindRequest } from "./compose.ts";
import { LookupTableError, UnwindStateError } from "./errors.ts";
import { MAX_COMPUTE_UNITS } from "./ids.ts";
import type { QuoteClient } from "./quote-client.ts";
import { assertSignerIs, sendAndConfirm, signAsOwner } from "./send.ts";
import type { SentTransaction } from "./send.ts";

export interface UnwindOptions {
  readonly programId: Address;
  readonly usdcMint: Address;
  readonly owner: Address;
  readonly mint: Address;
  /** Raw units, or every unit of the position. */
  readonly amount: bigint | "all";
  readonly slippageBps: number;
  readonly caps: UnwindCaps;
  readonly maxDiscountBps: number;
  readonly maxAccountsHint: number;
  readonly lookupTable: Address;
  readonly computeUnitPriceMicroLamports: bigint;
  readonly send: boolean;
}

export interface UnwindDeps {
  readonly rpc: SolanaRpc;
  readonly writer: ChainWriter;
  readonly quotes: QuoteClient;
  readonly logger: Logger;
  readonly out: Out;
  /** Called only with `--send`, after the last simulation. */
  readonly loadSigner: () => Promise<KeyPairSigner>;
  readonly saveReceipt: (receipt: UnwindReceipt) => string;
  readonly sleep: Sleep;
  readonly now: () => Date;
}

export const UNWIND_RECEIPT_SCHEMA = "vigil.unwind-receipt/1";

/** Public chain data and public quote-service answers only: no key, no path, no RPC URL. */
export interface UnwindReceipt {
  readonly schema: typeof UNWIND_RECEIPT_SCHEMA;
  readonly writtenAt: string;
  readonly cluster: "mainnet-beta";
  readonly programId: string;
  readonly owner: string;
  readonly marginAccount: string;
  readonly mint: string;
  readonly amount: string;
  readonly debtBefore: string;
  readonly guaranteedMinimum: string;
  readonly repayRequested: string;
  readonly fullExit: boolean;
  readonly lookupTables: readonly string[];
  readonly accounts: { readonly locked: number; readonly sizeBytes: number };
  readonly quote: unknown;
  readonly transaction: {
    readonly signature: string;
    readonly slot: number;
    readonly blockTime: number | null;
    readonly confirmationStatus: string;
    readonly feeLamports: string;
    readonly computeUnitsConsumed: number | null;
  };
  readonly simulationBeforeSigning: { readonly unitsConsumed: number | null };
  readonly after: {
    readonly positions: readonly { readonly mint: string; readonly amount: string }[];
    readonly debtShares: string;
    readonly ownerUsdc: string | null;
  };
}

/** Raw units as a decimal string with `decimals` places, without floating point. */
export function formatUnits(raw: bigint, decimals: number): string {
  const negative = raw < 0n;
  const absolute = negative ? -raw : raw;
  const scale = 10n ** BigInt(decimals);
  const whole = (absolute / scale).toString();
  const fraction =
    decimals === 0 ? "" : `.${(absolute % scale).toString().padStart(decimals, "0")}`;
  return `${negative ? "-" : ""}${whole}${fraction}`;
}

const usdc = (atoms: bigint): string => `${formatUnits(atoms, 6)} USDC`;

/** The compute limit for the second pass: measured units plus 25 % and 10,000, capped. */
export function measuredLimit(unitsConsumed: number): number {
  return Math.min(MAX_COMPUTE_UNITS, Math.ceil(unitsConsumed * 1.25) + 10_000);
}

export async function runUnwind(options: UnwindOptions, deps: UnwindDeps): Promise<number> {
  const { rpc, out, logger } = deps;
  await assertMainnet(rpc);
  await assertProgramDeployed(rpc, options.programId);
  const state = await readUnwindState(rpc, options.programId, options.usdcMint, options.owner);
  const position = state.positions.find((p) => p.mint === options.mint);
  if (position === undefined) {
    throw new UnwindStateError(`the margin account holds no ${options.mint}`);
  }
  const amount = options.amount === "all" ? position.amount : options.amount;
  // Vigil's table first: without it nothing can be built, and nothing is asked of the quote service.
  const vigilTable = await readVigilLookupTable(rpc, options.lookupTable, options.owner);
  const ownerAccount = await rpc.getAccount(position.ownerAccount, "confirmed");
  if (ownerAccount.account?.owner !== position.assetView.tokenProgram) {
    throw new UnwindStateError(
      `the owner's token account ${position.ownerAccount} of ${position.mint} does not exist: begin_unwind sends the shares there and the route sells from there; create it (an associated token account) first`,
    );
  }
  const before = decodeTokenAccount(ownerAccount.account.data);
  const { record } = await simulateHealth(rpc, state);
  const healthPosition = record.positions.find((p) => p.mint === position.mint);
  if (healthPosition === undefined) {
    throw new UnwindStateError("view_health does not report the position sold");
  }
  printState(out, state, position, record, amount);

  // The route.
  const quote = await deps.quotes.quote({
    inputMint: position.mint,
    outputMint: options.usdcMint,
    amount,
    slippageBps: options.slippageBps,
    maxAccounts: options.maxAccountsHint,
  });
  const discount = discountToValuationBps(healthPosition, amount, quote.outAmount);
  assertNotBelowValuation(discount, options.maxDiscountBps);
  const swap = await deps.quotes.swapInstructions(quote, options.owner);

  // The lookup tables (Vigil's was read first).
  const lookupTables: Record<Address, readonly Address[]> = {
    [options.lookupTable]: vigilTable.addresses,
  };
  for (const table of swap.lookupTables) {
    const view = await readLookupTable(rpc, table);
    if (view === null) {
      throw new LookupTableError(`the route's lookup table ${table} does not exist`);
    }
    lookupTables[table] = view.addresses;
  }

  const request = (limit: number, lifetime: UnwindRequest["lifetime"]): UnwindRequest => ({
    network: state.network,
    keys: state.keys,
    position: lookupPositionOf(position, "collateral"),
    held: state.positions.map(({ asset, mint, amount: held }) => ({ asset, mint, amount: held })),
    ownerUsdc: state.ownerUsdc,
    amount,
    debt: record.debt,
    quote,
    swap,
    vigilLookupTable: options.lookupTable,
    lookupTables,
    caps: options.caps,
    computeUnitLimit: limit,
    computeUnitPriceMicroLamports: options.computeUnitPriceMicroLamports,
    lifetime,
  });
  const watched = [state.keys.marginAccount, position.ownerAccount, state.ownerUsdc];
  const simulate = async (composed: ComposedUnwind): Promise<number> => {
    const result = await rpc.simulateTransaction(wireBase64(composed.transaction), watched);
    if (result.err !== null) {
      throw new SimulationError(explainFailure(result.err, composed.labels), result.logs);
    }
    const marginAfter = result.accounts[0];
    if (marginAfter == null) {
      throw new SimulationError("the simulation did not return the margin account");
    }
    const after = decodeMarginAccount(marginAfter.data).positions.find(
      (p) => p.mint === position.mint,
    );
    const expected = position.amount - amount;
    if ((after?.amount ?? 0n) !== expected) {
      throw new SimulationError(
        `after the simulated unwind the position holds ${(after?.amount ?? 0n).toString()}, expected ${expected.toString()}`,
      );
    }
    const source = result.accounts[1];
    if (source == null || decodeTokenAccount(source.data).amount !== before.amount) {
      throw new SimulationError(
        "the owner's share account does not end where it started: the route did not sell exactly what begin_unwind released",
      );
    }
    return result.unitsConsumed ?? MAX_COMPUTE_UNITS;
  };
  const first = composeUnwind(
    request(MAX_COMPUTE_UNITS, await rpc.getLatestBlockhash("confirmed")),
  );
  const units = await simulate(first);
  const lifetime = await rpc.getLatestBlockhash("confirmed");
  const composed = composeUnwind(request(measuredLimit(units), lifetime));
  const finalUnits = await simulate(composed);
  logger.info({ units, finalUnits }, "unwind simulated twice, both passed");

  printPlan(out, composed, position, record, quote.hops, discount, options, finalUnits);
  if (record.equity !== 0n || healthPosition.hedgedInit > 0n) {
    printHedgedPlan(out);
  }
  if (!options.send) {
    out("");
    out(
      "DRY RUN: nothing was signed or sent. Add --send --keypair <path> to send it (real funds).",
    );
    return 0;
  }

  const signer = await deps.loadSigner();
  assertSignerIs(signer, options.owner);
  const signed = await signAsOwner(signer, composed.transaction);
  out(field("signed", signed.signature));
  let sent: SentTransaction;
  try {
    sent = await sendAndConfirm(
      { rpc, writer: deps.writer, logger, sleep: deps.sleep, now: deps.now },
      signed,
      lifetime.lastValidBlockHeight,
    );
  } catch (error: unknown) {
    out(field("result", `NOT CONFIRMED: ${describeError(error)}`));
    return 1;
  }
  const readBack = await rpc.getMultipleAccounts(
    [state.keys.marginAccount, state.ownerUsdc],
    "confirmed",
  );
  const margin = readBack.accounts[0];
  if (margin == null) {
    throw new UnwindStateError("the margin account cannot be read back");
  }
  const marginAfter = decodeMarginAccount(margin.data);
  const usdcAfter = readBack.accounts[1];
  const receipt: UnwindReceipt = {
    schema: UNWIND_RECEIPT_SCHEMA,
    writtenAt: deps.now().toISOString(),
    cluster: "mainnet-beta",
    programId: options.programId,
    owner: options.owner,
    marginAccount: state.keys.marginAccount,
    mint: position.mint,
    amount: amount.toString(),
    debtBefore: record.debt.toString(),
    guaranteedMinimum: composed.terms.guaranteedMinimum.toString(),
    repayRequested: composed.terms.repayRequested.toString(),
    fullExit: composed.terms.fullExit,
    lookupTables: composed.metrics.lookupTablesUsed,
    accounts: { locked: composed.metrics.lockedAccounts, sizeBytes: composed.metrics.sizeBytes },
    quote: quote.raw,
    transaction: {
      signature: sent.signature,
      slot: sent.transaction.slot,
      blockTime: sent.transaction.blockTime ?? null,
      confirmationStatus: sent.confirmationStatus,
      feeLamports: sent.transaction.fee.toString(),
      computeUnitsConsumed: sent.transaction.computeUnitsConsumed ?? null,
    },
    simulationBeforeSigning: { unitsConsumed: finalUnits },
    after: {
      positions: marginAfter.positions.map((p) => ({ mint: p.mint, amount: p.amount.toString() })),
      debtShares: marginAfter.debtShares.toString(),
      ownerUsdc: usdcAfter == null ? null : decodeTokenAccount(usdcAfter.data).amount.toString(),
    },
  };
  out(field("confirmed", `${sent.signature} at slot ${sent.transaction.slot}`));
  out(field("fee paid", `${formatSol(sent.transaction.fee)} SOL`));
  out(field("debt shares after", marginAfter.debtShares.toString()));
  try {
    out(field("receipt", deps.saveReceipt(receipt)));
  } catch (error: unknown) {
    out(field("receipt", `NOT WRITTEN: ${describeError(error)}`));
    return 1;
  }
  return 0;
}

function printState(
  out: Out,
  state: UnwindState,
  position: PositionState,
  record: HealthRecord,
  amount: bigint,
): void {
  const decimals = position.assetView.decimals;
  out("Unwind: sell escrowed shares and repay, in one transaction");
  out(field("owner", state.keys.owner));
  out(field("margin account", state.keys.marginAccount));
  out(field("recovery state", state.margin.recovery));
  out(field("debt now (D, rounded up)", usdc(record.debt)));
  out(field("borrowing measure C_init", usdc(record.cInit)));
  out(field("hedge equity E", usdc(record.equity)));
  out(
    field(
      "position",
      `${position.amount.toString()} raw units of ${position.mint} (${formatUnits(position.amount, decimals)} before the mint's UI multiplier)`,
    ),
  );
  out(field("to sell", `${amount.toString()} raw units (${formatUnits(amount, decimals)})`));
}

function printPlan(
  out: Out,
  composed: ComposedUnwind,
  position: PositionState,
  record: HealthRecord,
  hops: readonly { readonly label: string }[],
  discount: bigint,
  options: UnwindOptions,
  units: number,
): void {
  const t = composed.terms;
  const m = composed.metrics;
  const fee = networkFeeLamports(composed.computeUnitLimit, composed.computeUnitPriceMicroLamports);
  out("");
  out("What the transaction does, in order");
  composed.labels.forEach((label, i) => {
    out(`  ${i}. ${label}`);
  });
  out("");
  out("In plain words");
  out(
    field(
      "leaves the escrow",
      `${t.amount.toString()} raw units of ${position.mint}, to the owner's account, then sold by the route (${hops.map((h) => h.label).join(" -> ")})`,
    ),
  );
  out(field("comes back at least", `${usdc(t.guaranteedMinimum)} (or the transaction fails)`));
  out(field("quoted", usdc(t.routeTerms.quotedOutAmount)));
  out(field("repay asks for", `${usdc(t.repayRequested)}; the program caps it at the debt`));
  out(field("repaid at least", usdc(t.repaidAtLeast)));
  out(
    field("debt left at most", `${usdc(t.debtLeftAtMost)} (plus interest accrued until landing)`),
  );
  out(field("stays with the owner", `at least ${usdc(t.ownerKeepsAtLeast)}, in the USDC account`));
  out(
    field(
      "collateral left",
      t.fullExit
        ? "none: a full exit, end_unwind checks a debt of zero"
        : `${(position.amount - t.amount).toString()} raw units of this mint, and the other positions`,
    ),
  );
  out(
    field(
      "price impact (quote)",
      `${t.priceImpactBps.toString()} bps, cap ${options.caps.maxPriceImpactBps} bps`,
    ),
  );
  out(field("slippage", `${t.routeTerms.slippageBps} bps, cap ${options.caps.maxSlippageBps} bps`));
  out(
    field(
      "below Vigil's valuation",
      `${discount.toString()} bps (Phoenix's price, ${usdc(record.positions.find((p) => p.mint === position.mint)?.value ?? 0n)} for the whole position), cap ${options.maxDiscountBps} bps`,
    ),
  );
  out(field("accounts locked", `${m.lockedAccounts} of 64 (${m.roomAccounts} left)`));
  out(field("size", `${m.sizeBytes} of 1,232 bytes (${m.roomBytes} left)`));
  out(field("compute", `${units} units simulated`));
  out(
    field(
      "network fee",
      `${formatSol(fee)} SOL (spent whether it succeeds or fails, once it lands)`,
    ),
  );
  out("");
  out("Worst case if the price moves between the quote and the landing");
  out(
    `  - The swap delivers less than ${usdc(t.guaranteedMinimum)}: the route instruction fails its own minimum (it carries quoted ${usdc(t.routeTerms.quotedOutAmount)} and ${t.routeTerms.slippageBps} bps) [I]. One transaction is all or nothing: begin_unwind's transfer is undone, nothing is sold, nothing repaid. Only the fee is spent.`,
  );
  out(
    "  - The swap passes but health after it is below the initial level: end_unwind fails (6089) and everything is undone the same way. Only the fee is spent.",
  );
  out("  - The blockhash expires before landing: nothing runs, nothing is spent.");
  out(
    "  - The swap delivers more than the minimum: the surplus stays in the owner's USDC account (repay takes only the minimum, capped at the debt).",
  );
}

function printHedgedPlan(out: Out): void {
  out("");
  out(
    "This account has a hedge (E is not zero or the position is hedged). Planned, not built here:",
  );
  out("  1. this transaction: the sale and the repayment (built above);");
  out(
    "  2. a keeper's rebalance_hedge releases the short and returns its margin to the debt (anyone may send it);",
  );
  out(
    "  3. withdraw_from_hedge (the owner): the flat hedge account's cash, debt first, the rest to the owner.",
  );
  out("  Steps 2 and 3 are not sent by this command.");
}
