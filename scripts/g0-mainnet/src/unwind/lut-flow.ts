/**
 * The `lut` command, as a function of its dependencies: Vigil's lookup table
 * for one owner. Prints the addresses and why each is there, the rent (from
 * the live rate) and the transactions; simulates the first; only with
 * `--send` signs and sends them one after the other, reads the table back and
 * writes a receipt.
 *
 * THE PROGRAM IS NOT DEPLOYED (3 Dec 2026): the table needs the pool, the
 * margin account and the assets to exist, so today the command stops at the
 * deployment check.
 */

import {
  appendTransactionMessageInstructions,
  blockhash as toBlockhash,
  compileTransaction,
  createTransactionMessage,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import type { Address, Instruction, KeyPairSigner, Transaction } from "@solana/kit";

import { formatSol } from "../bytes.ts";
import { describeError, SimulationError } from "../errors.ts";
import type { Logger } from "../logger.ts";
import { field } from "../output.ts";
import type { Out } from "../output.ts";
import type { Sleep } from "../retry.ts";
import type { Lifetime } from "../transaction.ts";
import type { SolanaRpc } from "../rpc.ts";
import { assertMainnet } from "../rpc.ts";
import { wireBase64 } from "../transaction.ts";
import { networkFeeLamports } from "./assess.ts";
import {
  assertProgramDeployed,
  lookupPositionOf,
  readLookupTable,
  readUnwindState,
} from "./chain.ts";
import type { ChainWriter } from "./chain.ts";
import { measure } from "./compose.ts";
import { LookupTableError } from "./errors.ts";
import { MAX_TRANSACTION_BYTES } from "./ids.ts";
import {
  ADDRESSES_PER_EXTEND,
  chunk,
  createLookupTable,
  deriveLookupTableAddress,
  extendLookupTable,
  lookupTableSize,
  missingEntries,
  vigilLookupTableEntries,
} from "./lut.ts";
import type { LookupEntry } from "./lut.ts";
import { assertSignerIs, sendAndConfirm, signAsOwner } from "./send.ts";

export interface LutOptions {
  readonly programId: Address;
  readonly usdcMint: Address;
  readonly owner: Address;
  /** Extend this existing table instead of creating one. */
  readonly existing: Address | null;
  readonly send: boolean;
}

export interface LutDeps {
  readonly rpc: SolanaRpc;
  readonly writer: ChainWriter;
  readonly logger: Logger;
  readonly out: Out;
  readonly loadSigner: () => Promise<KeyPairSigner>;
  readonly saveReceipt: (receipt: LutReceipt) => string;
  readonly sleep: Sleep;
  readonly now: () => Date;
}

export const LUT_RECEIPT_SCHEMA = "vigil.lookup-table-receipt/1";

export interface LutReceipt {
  readonly schema: typeof LUT_RECEIPT_SCHEMA;
  readonly writtenAt: string;
  readonly cluster: "mainnet-beta";
  readonly owner: string;
  readonly table: string;
  readonly addresses: readonly { readonly address: string; readonly reason: string }[];
  readonly lamportsInTable: string;
  readonly transactions: readonly {
    readonly signature: string;
    readonly slot: number;
    readonly feeLamports: string;
  }[];
}

/** The instructions of each transaction: create with the first chunk, then the other chunks. */
export function lutTransactions(
  table: Address,
  create: Instruction | null,
  owner: Address,
  addresses: readonly Address[],
): Instruction[][] {
  const chunks = chunk(addresses, ADDRESSES_PER_EXTEND);
  const transactions = chunks.map((part) => [extendLookupTable(table, owner, owner, part)]);
  if (create !== null) {
    if (transactions.length === 0) {
      transactions.push([]);
    }
    transactions[0]?.unshift(create);
  }
  return transactions;
}

export function compileFor(
  owner: Address,
  lifetime: Lifetime,
  instructions: Instruction[],
): Transaction {
  return compileTransaction(
    pipe(
      createTransactionMessage({ version: 0 }),
      (m) => setTransactionMessageFeePayer(owner, m),
      (m) =>
        setTransactionMessageLifetimeUsingBlockhash(
          {
            blockhash: toBlockhash(lifetime.blockhash),
            lastValidBlockHeight: lifetime.lastValidBlockHeight,
          },
          m,
        ),
      (m) => appendTransactionMessageInstructions(instructions, m),
    ),
  );
}

export async function runLut(options: LutOptions, deps: LutDeps): Promise<number> {
  const { rpc, out, logger } = deps;
  await assertMainnet(rpc);
  await assertProgramDeployed(rpc, options.programId);
  const state = await readUnwindState(rpc, options.programId, options.usdcMint, options.owner);
  const wanted = vigilLookupTableEntries({
    network: state.network,
    keys: state.keys,
    positions: state.positions.map((p, i) => lookupPositionOf(p, `position ${i} (slot ${p.slot})`)),
    ownerUsdc: state.ownerUsdc,
  });

  let table: Address;
  let toAdd: LookupEntry[];
  let create: Instruction | null = null;
  let held = 0;
  if (options.existing !== null) {
    const view = await readLookupTable(rpc, options.existing);
    if (view === null) {
      throw new LookupTableError(`no lookup table at ${options.existing}`);
    }
    if (view.authority !== options.owner) {
      throw new LookupTableError(`the table ${options.existing} is not the owner's to extend`);
    }
    table = options.existing;
    held = view.addresses.length;
    toAdd = missingEntries(wanted, view.addresses);
  } else {
    const recentSlot = await deps.writer.getSlot("finalized");
    const derived = await deriveLookupTableAddress(options.owner, recentSlot);
    table = derived.address;
    toAdd = wanted;
    create = createLookupTable(table, derived.bump, recentSlot, options.owner, options.owner);
  }

  out(`Vigil's lookup table for ${options.owner}`);
  out(field("table", `${table}${create === null ? " (exists)" : " (to create)"}`));
  out("");
  out(`Addresses it must hold (${wanted.length}), and why`);
  wanted.forEach((entry, i) => {
    const mark = toAdd.includes(entry) ? "+" : "=";
    out(`  ${mark} ${String(i).padStart(2)} ${entry.address}  ${entry.reason}`);
  });
  if (toAdd.length === 0) {
    out("");
    out("The table already holds every address: nothing to do.");
    return 0;
  }
  const finalCount = held + toAdd.length;
  const rent = await rpc.getMinimumBalanceForRentExemption(lookupTableSize(finalCount));
  const lifetime = await rpc.getLatestBlockhash("confirmed");
  const plan = lutTransactions(
    table,
    create,
    options.owner,
    toAdd.map((e) => e.address),
  );
  const fee = networkFeeLamports(1, 0n);
  out("");
  out("Cost");
  out(
    field(
      "rent locked in the table",
      `${formatSol(rent)} SOL for ${lookupTableSize(finalCount)} bytes (${finalCount} addresses), at the live rate`,
    ),
  );
  out(
    field(
      "recoverable",
      "yes: DeactivateLookupTable, wait until the deactivation slot leaves the slot-hash history (about 513 slots, some 3.5 minutes) [I], then CloseLookupTable returns the rent to the owner; two more transactions",
    ),
  );
  out(
    field(
      "spent for good",
      `${formatSol(fee * BigInt(plan.length))} SOL of fees (${plan.length} transaction(s)), and two more fees to close it later`,
    ),
  );
  out(
    field(
      "at risk",
      "nothing else: the table holds addresses, no funds; only the owner can extend, deactivate or close it",
    ),
  );
  out("");
  out("Transactions");
  const compiled = plan.map((instructions) => compileFor(options.owner, lifetime, instructions));
  compiled.forEach((transaction, i) => {
    const size = measure(transaction).sizeBytes;
    if (size > MAX_TRANSACTION_BYTES) {
      throw new LookupTableError(`transaction ${i} would be ${size} bytes`);
    }
    const what = plan[i]
      ?.map((ix) => (ix === create ? "CreateLookupTable" : "ExtendLookupTable"))
      .join(" + ");
    out(`  ${i}. ${what ?? ""} (${size} bytes)`);
  });

  const firstTransaction = compiled[0];
  if (firstTransaction === undefined) {
    return 0;
  }
  const simulation = await rpc.simulateTransaction(wireBase64(firstTransaction), [table]);
  if (simulation.err !== null) {
    throw new SimulationError(
      `transaction 0 fails in simulation: ${JSON.stringify(simulation.err)}`,
      simulation.logs,
    );
  }
  out(field("simulation of transaction 0", `passes (${simulation.unitsConsumed ?? "?"} units)`));
  if (compiled.length > 1) {
    out(
      "  The later transactions extend a table that exists only once transaction 0 lands: --send simulates each one just before signing it.",
    );
  }
  if (!options.send) {
    out("");
    out(
      "DRY RUN: nothing was signed or sent. Add --send --keypair <path> to create it (real funds).",
    );
    return 0;
  }

  const signer = await deps.loadSigner();
  assertSignerIs(signer, options.owner);
  const sent: { signature: string; slot: number; feeLamports: string }[] = [];
  for (const [i, instructions] of plan.entries()) {
    const fresh = await rpc.getLatestBlockhash("confirmed");
    const transaction = compileFor(options.owner, fresh, instructions);
    const check = await rpc.simulateTransaction(wireBase64(transaction), [table]);
    if (check.err !== null) {
      out(field(`transaction ${i}`, `NOT SENT: fails in simulation: ${JSON.stringify(check.err)}`));
      return 1;
    }
    const signed = await signAsOwner(signer, transaction);
    try {
      const result = await sendAndConfirm(
        { rpc, writer: deps.writer, logger, sleep: deps.sleep, now: deps.now },
        signed,
        fresh.lastValidBlockHeight,
      );
      sent.push({
        signature: result.signature,
        slot: result.transaction.slot,
        feeLamports: result.transaction.fee.toString(),
      });
      out(field(`transaction ${i}`, `confirmed ${result.signature}`));
    } catch (error: unknown) {
      out(field(`transaction ${i}`, `NOT CONFIRMED: ${describeError(error)}`));
      return 1;
    }
  }
  const after = await readLookupTable(rpc, table);
  const stillMissing = after === null ? wanted : missingEntries(wanted, after.addresses);
  if (stillMissing.length > 0) {
    out(field("read back", `${stillMissing.length} address(es) still missing`));
    return 1;
  }
  const account = await rpc.getAccount(table, "confirmed");
  const receipt: LutReceipt = {
    schema: LUT_RECEIPT_SCHEMA,
    writtenAt: deps.now().toISOString(),
    cluster: "mainnet-beta",
    owner: options.owner,
    table,
    addresses: wanted.map((entry) => ({ address: entry.address, reason: entry.reason })),
    lamportsInTable: (account.account?.lamports ?? 0n).toString(),
    transactions: sent,
  };
  out(field("read back", `the table holds all ${wanted.length} addresses`));
  out(field("use it", `pnpm run unwind --lut ${table} ...`));
  try {
    out(field("receipt", deps.saveReceipt(receipt)));
  } catch (error: unknown) {
    out(field("receipt", `NOT WRITTEN: ${describeError(error)}`));
    return 1;
  }
  return 0;
}
