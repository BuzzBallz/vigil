/**
 * The hedge account's cash: is it flat, what does `withdraw_from_hedge`
 * report, and the transaction that sends it. No I/O.
 *
 * Flatness is the program's own rule (`programs/vigil/src/instructions/
 * rebalance_hedge.rs`, `handle_withdraw_from_hedge`): no perp entry in the
 * trader's position map and the HOT capability clear (Phoenix keeps an entry
 * per market with resting orders and sets HOT while an order rests;
 * `crates/phoenix-cpi/src/trader.rs`, `trader_perp_activity`) [R]. The layout
 * below is that file's, pinned there against the Phoenix SDK, and here
 * against the fixture's hedge trader snapshots.
 */

import {
  appendTransactionMessageInstructions,
  blockhash as toBlockhash,
  compileTransaction,
  compressTransactionMessageUsingAddressLookupTables,
  createTransactionMessage,
  isSignerRole,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import type { Address, Instruction, Transaction } from "@solana/kit";
import { getAddressDecoder } from "@solana/kit";

import { base64ToBytes, bytesToHex } from "../bytes.ts";
import { CAPABILITY_HOT, decodeTraderHeader } from "../trader-header.ts";
import { AccountDecodeError, UnwindRefusal } from "./errors.ts";
import { MAX_COMPUTE_UNITS, MAX_LOCKED_ACCOUNTS, MAX_TRANSACTION_BYTES } from "./ids.ts";
import { computeUnitLimit, withdrawFromHedge } from "./instructions.ts";
import type { WithdrawFromHedgeArgs } from "./instructions.ts";
import type { OwnerKeys, UnwindNetwork } from "./keys.ts";
import { measure } from "./compose.ts";
import type { UnwindMetrics } from "./compose.ts";

const POSITION_MAP_OFFSET = 224;
const POSITION_ENTRIES_START = 240;
const POSITION_ENTRY_LEN = 40;
const PERP_ASSET_BOUND = 0xff00_0000;

/** One perp entry of the hedge trader's position map. */
export interface PerpEntry {
  readonly assetId: number;
  /** Negative: short. Zero with an entry: resting orders on that market. */
  readonly baseLots: bigint;
}

export interface HedgeActivity {
  /** Cash collateral, quote lots (PhUSD atoms, converted 1:1 to USDC by Ember). */
  readonly quoteLotCollateral: bigint;
  readonly perpEntries: readonly PerpEntry[];
  /** HOT set: an order rests somewhere. */
  readonly hot: boolean;
  readonly flat: boolean;
}

export function decodeHedgeActivity(data: Uint8Array): HedgeActivity {
  const header = decodeTraderHeader(data);
  if (data.length < POSITION_ENTRIES_START) {
    throw new AccountDecodeError(`trader account: ${data.length} bytes, no position map`);
  }
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  const len = view.getBigUint64(POSITION_MAP_OFFSET, true);
  const capacity = view.getBigUint64(POSITION_MAP_OFFSET + 8, true);
  const end = POSITION_ENTRIES_START + Number(len) * POSITION_ENTRY_LEN;
  if (len > capacity || end > data.length) {
    throw new AccountDecodeError(`trader account: position map of ${len} entries does not fit`);
  }
  const perpEntries: PerpEntry[] = [];
  for (let offset = POSITION_ENTRIES_START; offset < end; offset += POSITION_ENTRY_LEN) {
    // The low 32 bits of the key, as the SDK reads it.
    const assetId = view.getUint32(offset, true);
    if (assetId < PERP_ASSET_BOUND) {
      perpEntries.push({ assetId, baseLots: view.getBigInt64(offset + 8, true) });
    }
  }
  const hot = (header.capabilityFlags & CAPABILITY_HOT) !== 0;
  return {
    quoteLotCollateral: header.quoteLotCollateral,
    perpEntries,
    hot,
    flat: perpEntries.length === 0 && !hot,
  };
}

/** What is still open, in plain words; empty when flat. */
export function openItems(activity: HedgeActivity): string[] {
  const items = activity.perpEntries.map((entry) =>
    entry.baseLots === 0n
      ? `perp asset ${entry.assetId}: no position, but an entry (resting orders on that market)`
      : `perp asset ${entry.assetId}: ${entry.baseLots.toString()} base lots (${entry.baseLots < 0n ? "short" : "long"})`,
  );
  if (activity.hot) {
    items.push("an order rests (the HOT capability is set)");
  }
  return items;
}

/** `HedgeCashWithdrawn`, `sha256("event:HedgeCashWithdrawn")[..8]` (the IDL's). */
export const HEDGE_CASH_WITHDRAWN_DISCRIMINATOR = "16f00336772de6a7";

export interface HedgeCashWithdrawn {
  readonly marginAccount: Address;
  /** USDC that reached the pool's vault from the hedge account. */
  readonly withdrawn: bigint;
  readonly repaid: bigint;
  readonly toOwner: bigint;
  readonly debtAfter: bigint;
}

export function decodeHedgeCashWithdrawn(data: Uint8Array): HedgeCashWithdrawn | null {
  if (
    data.length !== 8 + 32 + 32 ||
    bytesToHex(data.subarray(0, 8)) !== HEDGE_CASH_WITHDRAWN_DISCRIMINATOR
  ) {
    return null;
  }
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  return {
    marginAccount: getAddressDecoder().decode(data.subarray(8, 40)),
    withdrawn: view.getBigUint64(40, true),
    repaid: view.getBigUint64(48, true),
    toOwner: view.getBigUint64(56, true),
    debtAfter: view.getBigUint64(64, true),
  };
}

/**
 * The event from a transaction's logs: the `Program data:` line Anchor writes
 * while `programId` runs at the top level.
 */
export function findHedgeCashWithdrawn(
  logs: readonly string[],
  programId: Address,
  marginAccount: Address,
): HedgeCashWithdrawn | null {
  // The stack of running programs: `Program X invoke [n]` pushes, `success` / `failed` pops.
  const stack: string[] = [];
  for (const line of logs) {
    const invoke = /^Program (\S+) invoke \[\d+\]$/.exec(line);
    if (invoke?.[1] !== undefined) {
      stack.push(invoke[1]);
      continue;
    }
    if (/^Program \S+ (success|failed)/.test(line)) {
      stack.pop();
      continue;
    }
    const data = /^Program data: ([A-Za-z0-9+/=]+)$/.exec(line);
    if (data?.[1] !== undefined && stack.length === 1 && stack[0] === programId) {
      const event = decodeHedgeCashWithdrawn(base64ToBytes(data[1]));
      if (event?.marginAccount === marginAccount) {
        return event;
      }
    }
  }
  return null;
}

export interface HedgeCashRequest {
  readonly network: UnwindNetwork;
  readonly keys: OwnerKeys;
  readonly args: WithdrawFromHedgeArgs;
  /** `null` when the owner's USDC account exists; else the idempotent creation, first. */
  readonly createOwnerUsdc: Instruction | null;
  readonly vigilLookupTable: Address;
  readonly lookupTableAddresses: readonly Address[];
  readonly computeUnitLimit: number;
  readonly lifetime: { readonly blockhash: string; readonly lastValidBlockHeight: bigint };
}

export interface ComposedHedgeCash {
  readonly transaction: Transaction;
  readonly instructions: readonly Instruction[];
  readonly labels: readonly string[];
  readonly metrics: UnwindMetrics;
  readonly computeUnitLimit: number;
}

/** Non-signer accounts of `withdraw_from_hedge` that Vigil's table lacks. */
export function tableGaps(instruction: Instruction, table: readonly Address[]): Address[] {
  const held = new Set(table);
  return [
    ...new Set(
      (instruction.accounts ?? [])
        .filter((meta) => !isSignerRole(meta.role) && !held.has(meta.address))
        .map((meta) => meta.address),
    ),
  ];
}

/** Budget, (the owner's USDC account), `withdraw_from_hedge`; compiled with Vigil's table. */
export function composeHedgeCash(request: HedgeCashRequest): ComposedHedgeCash {
  if (
    !Number.isInteger(request.computeUnitLimit) ||
    request.computeUnitLimit <= 0 ||
    request.computeUnitLimit > MAX_COMPUTE_UNITS
  ) {
    throw new UnwindRefusal("COMPUTE_LIMIT", `compute-unit limit ${request.computeUnitLimit}`);
  }
  const withdraw = withdrawFromHedge(request.network, request.keys, request.args);
  const gaps = tableGaps(withdraw, request.lookupTableAddresses);
  if (gaps.length > 0) {
    throw new UnwindRefusal(
      "LOOKUP_TABLE_INCOMPLETE",
      `Vigil's lookup table lacks ${gaps.join(", ")}: extend it with \`pnpm run lut --lut ${request.vigilLookupTable}\``,
    );
  }
  const labels = [`ComputeBudget SetComputeUnitLimit(${request.computeUnitLimit})`];
  const instructions: Instruction[] = [computeUnitLimit(request.computeUnitLimit)];
  if (request.createOwnerUsdc !== null) {
    labels.push("create the owner's USDC account (idempotent)");
    instructions.push(request.createOwnerUsdc);
  }
  labels.push("vigil withdraw_from_hedge()");
  instructions.push(withdraw);
  const message = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayer(request.keys.owner, m),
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
  const transaction = compileTransaction(
    compressTransactionMessageUsingAddressLookupTables(message, {
      [request.vigilLookupTable]: [...request.lookupTableAddresses],
    }),
  );
  const metrics = measure(transaction);
  if (metrics.lockedAccounts > MAX_LOCKED_ACCOUNTS) {
    throw new UnwindRefusal("TOO_MANY_ACCOUNTS", `${metrics.lockedAccounts} accounts`);
  }
  if (metrics.sizeBytes > MAX_TRANSACTION_BYTES) {
    throw new UnwindRefusal("TOO_LARGE", `${metrics.sizeBytes} bytes`);
  }
  return { transaction, instructions, labels, metrics, computeUnitLimit: request.computeUnitLimit };
}
