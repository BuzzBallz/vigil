/**
 * The `lut` command, as a function of its dependencies: Vigil's lookup table
 * for one owner. Prints the addresses and why each is there, the rent (from
 * the live rate) and the transactions; simulates the first; only with
 * `--send` signs and sends them one after the other, reads the table back and
 * writes a receipt.
 *
 * The program is deployed on mainnet since 4 Dec 2026 (docs/launch-facts.md). The table needs the pool, the
 * margin account and the assets to exist, so the command stops at the deployment check if the program
 * account is absent on the cluster read.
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
import {
  decodeAsset,
  decodeLookupTable,
  decodeSlotHashes,
  LOOKUP_TABLE_ACTIVE,
} from "./accounts.ts";
import { deriveAssetAddress, deriveAssociatedTokenAddress, deriveEscrowAddress } from "./keys.ts";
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
import {
  ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
  MAX_TRANSACTION_BYTES,
  SLOT_HASHES_SYSVAR_ID,
} from "./ids.ts";
import {
  ADDRESSES_PER_EXTEND,
  chunk,
  closeLookupTable,
  createLookupTable,
  deactivateLookupTable,
  deriveLookupTableAddress,
  extendLookupTable,
  lookupTableSize,
  lookupTableStatus,
  missingEntries,
  SLOT_HASHES_MAX_ENTRIES,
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
  /**
   * Listed assets to cover even when the margin account holds none of them
   * (after a full exit `withdraw_from_hedge` still names one asset and its perp
   * link). Default: none.
   */
  readonly alsoMints?: readonly Address[];
}

/** The SlotHashes sysvar: a u64 count, then (slot u64, hash 32 bytes) entries, newest first. */
const SLOT_HASHES = "SysvarS1otHashes111111111111111111111111111" as Address;
const SLOT_HASH_ENTRY_BYTES = 40;
/** How many entries back from the newest finalized one the table's slot is taken. */
const SLOT_HASH_AGE = 64;

/**
 * The `recent_slot` of `CreateLookupTable`. The program refuses a slot that is not in the
 * SlotHashes of the bank that executes it (`InvalidInstructionData`), and a public endpoint
 * spreads calls over nodes that are not at the same slot: with the newest finalized slot, the
 * simulation failed 3 times out of 5 on 2026-12-04. An entry 64 places back in the finalized
 * SlotHashes is a slot that had a block, is known to a node lagging by half a minute, and stays
 * in the history for about three more minutes, far longer than the send takes.
 */
export async function recentSlotForTable(rpc: SolanaRpc, writer: ChainWriter): Promise<bigint> {
  const { account } = await rpc.getAccount(SLOT_HASHES, "finalized");
  const needed = 8 + SLOT_HASH_ENTRY_BYTES * (SLOT_HASH_AGE + 1);
  if (account === null || account.data.length < needed) {
    return writer.getSlot("finalized");
  }
  const view = new DataView(account.data.buffer, account.data.byteOffset, account.data.byteLength);
  return view.getBigUint64(8 + SLOT_HASH_ENTRY_BYTES * SLOT_HASH_AGE, true);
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
  const positions = state.positions.map((p, i) =>
    lookupPositionOf(p, `position ${i} (slot ${p.slot})`),
  );
  for (const mint of options.alsoMints ?? []) {
    if (state.positions.some((p) => p.mint === mint)) {
      continue;
    }
    const asset = await deriveAssetAddress(options.programId, state.keys.pool, mint);
    const account = (await rpc.getAccount(asset, "confirmed")).account;
    if (account?.owner !== options.programId) {
      out(`note: ${mint} is not listed in this pool; the table does not cover it`);
      continue;
    }
    const view = decodeAsset(account.data);
    positions.push({
      label: `listed asset ${mint.slice(0, 6)}`,
      asset,
      mint,
      tokenProgram: view.tokenProgram,
      escrow: await deriveEscrowAddress(options.programId, state.keys.marginAccount, mint),
      ownerAccount: await deriveAssociatedTokenAddress(options.owner, mint, view.tokenProgram),
      orderbook: view.orderbook,
      splineCollection: view.splineCollection,
    });
  }
  const wanted = vigilLookupTableEntries({
    network: state.network,
    keys: state.keys,
    positions,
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
    if (view.deactivationSlot !== LOOKUP_TABLE_ACTIVE) {
      throw new LookupTableError(
        `the table ${options.existing} is deactivated: it cannot be extended (create a new one)`,
      );
    }
    table = options.existing;
    held = view.addresses.length;
    toAdd = missingEntries(wanted, view.addresses);
  } else {
    const recentSlot = await recentSlotForTable(rpc, deps.writer);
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

// ---------------------------------------------------------------------------
// Getting the rent back: deactivate, wait, close.
// ---------------------------------------------------------------------------

export interface LutReleaseOptions {
  readonly owner: Address;
  readonly table: Address;
  readonly action: "deactivate" | "close";
  readonly send: boolean;
}

export const LUT_RELEASE_RECEIPT_SCHEMA = "vigil.lookup-table-release-receipt/1";

export interface LutReleaseReceipt {
  readonly schema: typeof LUT_RELEASE_RECEIPT_SCHEMA;
  readonly writtenAt: string;
  readonly cluster: "mainnet-beta";
  readonly action: "deactivate" | "close";
  readonly owner: string;
  readonly table: string;
  /** Lamports in the table before the transaction: what closing returns to the owner. */
  readonly tableLamportsBefore: string;
  readonly transaction: {
    readonly signature: string;
    readonly slot: number;
    readonly feeLamports: string;
  };
  /** After a deactivation: its slot. After a close: null (the account is gone). */
  readonly deactivationSlotAfter: string | null;
}

/** About 400 ms a slot on mainnet [I]. */
const MS_PER_SLOT = 400;

/**
 * `lut --deactivate` and `lut --close`. Neither needs the Vigil program: the
 * rent of a table comes back even after the program is closed. Refuses
 * unless the table exists, is the owner's, and is in the state the action
 * needs; `--close` reads the SlotHashes sysvar and says how long remains.
 */
export async function runLutRelease(
  options: LutReleaseOptions,
  deps: Omit<LutDeps, "saveReceipt"> & {
    readonly saveReceipt: (receipt: LutReleaseReceipt) => string;
  },
): Promise<number> {
  const { rpc, out, logger } = deps;
  await assertMainnet(rpc);
  const { account } = await rpc.getAccount(options.table, "confirmed");
  if (account === null) {
    throw new LookupTableError(
      `no account at ${options.table}: the table is already closed (its rent came back then) or never existed`,
    );
  }
  if (account.owner !== ADDRESS_LOOKUP_TABLE_PROGRAM_ID) {
    throw new LookupTableError(
      `${options.table} is not an address lookup table (owner ${account.owner})`,
    );
  }
  const view = decodeLookupTable(account.data);
  if (view.authority === null) {
    throw new LookupTableError(
      `the table ${options.table} is frozen: nobody can deactivate or close it, its rent cannot come back`,
    );
  }
  if (view.authority !== options.owner) {
    throw new LookupTableError(
      `the table ${options.table} belongs to ${view.authority}, not to the owner ${options.owner}`,
    );
  }
  let instruction: Instruction;
  if (options.action === "deactivate") {
    if (view.deactivationSlot !== LOOKUP_TABLE_ACTIVE) {
      throw new LookupTableError(
        `the table ${options.table} is already deactivated (slot ${view.deactivationSlot.toString()}): run \`pnpm run lut --close --lut ${options.table}\``,
      );
    }
    instruction = deactivateLookupTable(options.table, options.owner);
  } else {
    const hashes = (await rpc.getAccount(SLOT_HASHES_SYSVAR_ID, "confirmed")).account;
    if (hashes === null) {
      throw new LookupTableError("the SlotHashes sysvar cannot be read");
    }
    const status = lookupTableStatus(view.deactivationSlot, decodeSlotHashes(hashes.data));
    if (status.kind === "active") {
      throw new LookupTableError(
        `the table ${options.table} is still active: deactivate it first with \`pnpm run lut --deactivate --lut ${options.table}\`, then close it ${SLOT_HASHES_MAX_ENTRIES} slots later`,
      );
    }
    if (status.kind === "deactivating") {
      const seconds = Math.ceil((status.remainingSlots * MS_PER_SLOT) / 1000);
      throw new LookupTableError(
        `the table ${options.table} was deactivated at slot ${view.deactivationSlot.toString()} and can be closed in ${status.remainingSlots} slots (about ${seconds} s): run this command again then`,
      );
    }
    instruction = closeLookupTable(options.table, options.owner, options.owner);
  }

  const fee = networkFeeLamports(1, 0n);
  out(
    `${options.action === "deactivate" ? "Deactivate" : "Close"} Vigil's lookup table ${options.table}`,
  );
  out(field("addresses it holds", view.addresses.length.toString()));
  out(field("lamports in the table", `${formatSol(account.lamports)} SOL`));
  out(field("spent for good", `${formatSol(fee)} SOL (the fee)`));
  if (options.action === "deactivate") {
    out(
      field(
        "comes back",
        `nothing yet: after ${SLOT_HASHES_MAX_ENTRIES} slots (about ${Math.ceil((SLOT_HASHES_MAX_ENTRIES * MS_PER_SLOT) / 1000)} s) \`--close\` returns the ${formatSol(account.lamports)} SOL to the owner`,
      ),
    );
    out(field("after this", "the table can no longer be extended, and unwind refuses it"));
  } else {
    out(
      field(
        "comes back",
        `${formatSol(account.lamports)} SOL, all of the table's lamports, to the owner ${options.owner}`,
      ),
    );
    out(
      field(
        "after this",
        "the account is gone; a table can never be re-created at the same address",
      ),
    );
  }
  const lifetime = await rpc.getLatestBlockhash("confirmed");
  const transaction = compileFor(options.owner, lifetime, [instruction]);
  const simulation = await rpc.simulateTransaction(wireBase64(transaction), [options.table]);
  if (simulation.err !== null) {
    throw new SimulationError(
      `${options.action} fails in simulation: ${JSON.stringify(simulation.err)}`,
      simulation.logs,
    );
  }
  out(field("simulation", `passes (${simulation.unitsConsumed ?? "?"} units)`));
  if (!options.send) {
    out("");
    out(
      `DRY RUN: nothing was signed or sent. Add --send --keypair <path> to ${options.action} it (real funds).`,
    );
    return 0;
  }

  const signer = await deps.loadSigner();
  assertSignerIs(signer, options.owner);
  const fresh = await rpc.getLatestBlockhash("confirmed");
  const signed = await signAsOwner(signer, compileFor(options.owner, fresh, [instruction]));
  let result: Awaited<ReturnType<typeof sendAndConfirm>>;
  try {
    result = await sendAndConfirm(
      { rpc, writer: deps.writer, logger, sleep: deps.sleep, now: deps.now },
      signed,
      fresh.lastValidBlockHeight,
    );
  } catch (error: unknown) {
    out(field("result", `NOT CONFIRMED: ${describeError(error)}`));
    return 1;
  }
  const after = (await rpc.getAccount(options.table, "confirmed")).account;
  let deactivationSlotAfter: string | null = null;
  if (options.action === "deactivate") {
    const slot = after === null ? null : decodeLookupTable(after.data).deactivationSlot;
    if (slot === null || slot === LOOKUP_TABLE_ACTIVE) {
      out(field("read back", "the table does not show a deactivation slot"));
      return 1;
    }
    deactivationSlotAfter = slot.toString();
    out(
      field(
        "read back",
        `deactivated at slot ${deactivationSlotAfter}; close it ${SLOT_HASHES_MAX_ENTRIES} slots later`,
      ),
    );
  } else {
    if (after !== null) {
      out(field("read back", "the table account still exists"));
      return 1;
    }
    out(field("read back", "the table account is gone"));
  }
  const receipt: LutReleaseReceipt = {
    schema: LUT_RELEASE_RECEIPT_SCHEMA,
    writtenAt: deps.now().toISOString(),
    cluster: "mainnet-beta",
    action: options.action,
    owner: options.owner,
    table: options.table,
    tableLamportsBefore: account.lamports.toString(),
    transaction: {
      signature: result.signature,
      slot: result.transaction.slot,
      feeLamports: result.transaction.fee.toString(),
    },
    deactivationSlotAfter,
  };
  out(field("confirmed", result.signature));
  try {
    out(field("receipt", deps.saveReceipt(receipt)));
  } catch (error: unknown) {
    out(field("receipt", `NOT WRITTEN: ${describeError(error)}`));
    return 1;
  }
  return 0;
}
