/**
 * Builders of the Vigil instructions an unwind sends, and of the compute
 * budget. No I/O: every address comes in through the arguments
 * (`keys.ts` derives them). Account order, flags and data mirror
 * `tools/vigil-ix` and are pinned byte for byte, account for account, against
 * `docs/contracts/fixtures/litesvm-flow.json` by `test/unwind-builders.test.ts`.
 */

import { AccountRole } from "@solana/kit";
import type { AccountMeta, Address, Instruction } from "@solana/kit";

import { hexToBytes } from "../bytes.ts";
import {
  ASSOCIATED_TOKEN_PROGRAM_ID,
  PHOENIX_GLOBAL_CONFIG,
  PHOENIX_LOG_AUTHORITY,
  PHOENIX_PROGRAM_ID,
  SPL_TOKEN_PROGRAM_ID,
  SYSTEM_PROGRAM_ID,
} from "../constants.ts";
import {
  COMPUTE_BUDGET_PROGRAM_ID,
  DISCRIMINATORS,
  EMBER_PROGRAM_ID,
  EMBER_STATE,
  EMBER_VAULT,
  HAWKEYE_PROGRAM_ID,
  INSTRUCTIONS_SYSVAR_ID,
  REPAY_SOURCE_WALLET,
} from "./ids.ts";
import type { OwnerKeys, UnwindNetwork } from "./keys.ts";

/** One `(asset, mint)` pair of a non-empty collateral position. */
export interface PositionPair {
  readonly asset: Address;
  readonly mint: Address;
}

type Meta = AccountMeta;

const r = (address: Address): Meta => ({ address, role: AccountRole.READONLY });
const w = (address: Address): Meta => ({ address, role: AccountRole.WRITABLE });
const rs = (address: Address): Meta => ({ address, role: AccountRole.READONLY_SIGNER });
const ws = (address: Address): Meta => ({ address, role: AccountRole.WRITABLE_SIGNER });

function u64le(value: bigint): Uint8Array {
  if (value < 0n || value > 0xffff_ffff_ffff_ffffn) {
    throw new RangeError(`not a u64: ${value.toString()}`);
  }
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, value, true);
  return bytes;
}

function concat(...parts: readonly Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let offset = 0;
  for (const part of parts) {
    out.set(part, offset);
    offset += part.length;
  }
  return out;
}

function vigil(network: UnwindNetwork, accounts: readonly Meta[], data: Uint8Array): Instruction {
  return { programAddress: network.programId, accounts, data };
}

/** `SetComputeUnitLimit(units)`: discriminator 2, u32 LE. */
export function computeUnitLimit(units: number): Instruction {
  if (!Number.isInteger(units) || units <= 0 || units > 0xffff_ffff) {
    throw new RangeError(`not a compute-unit limit: ${units}`);
  }
  const data = new Uint8Array(5);
  data[0] = 2;
  new DataView(data.buffer).setUint32(1, units, true);
  return { programAddress: COMPUTE_BUDGET_PROGRAM_ID, accounts: [], data };
}

/** `SetComputeUnitPrice(microLamports)`: discriminator 3, u64 LE. */
export function computeUnitPrice(microLamports: bigint): Instruction {
  return {
    programAddress: COMPUTE_BUDGET_PROGRAM_ID,
    accounts: [],
    data: concat(Uint8Array.of(3), u64le(microLamports)),
  };
}

function pairMetas(pairs: readonly PositionPair[]): Meta[] {
  return pairs.flatMap((pair) => [r(pair.asset), r(pair.mint)]);
}

function listsReadonly(network: UnwindNetwork): Meta[] {
  return [...network.globalTraderIndex, ...network.activeTraderBuffer].map(r);
}

function listsWritable(network: UnwindNetwork): Meta[] {
  return [...network.globalTraderIndex, ...network.activeTraderBuffer].map(w);
}

/** `phoenix.*` then `health.*` of `withdraw_collateral` and `view_health`. */
function phoenixReadAndHealth(network: UnwindNetwork, keys: OwnerKeys): Meta[] {
  return [
    r(network.perpAssetMap),
    r(PHOENIX_GLOBAL_CONFIG),
    r(PHOENIX_PROGRAM_ID),
    r(keys.calendar),
    r(keys.hedgeTrader),
    r(HAWKEYE_PROGRAM_ID),
  ];
}

/** The 16 accounts of the cash path (`cash.*`). */
function cashPath(network: UnwindNetwork, keys: OwnerKeys): Meta[] {
  return [
    r(network.usdcMint),
    w(network.phusdMint),
    w(keys.usdcVault),
    w(keys.phusdTransit),
    w(keys.tradePhusd),
    w(keys.tradeTrader),
    r(EMBER_PROGRAM_ID),
    r(EMBER_STATE),
    w(EMBER_VAULT),
    r(PHOENIX_PROGRAM_ID),
    r(PHOENIX_LOG_AUTHORITY),
    w(PHOENIX_GLOBAL_CONFIG),
    w(network.phusdGlobalVault),
    w(network.perpAssetMap),
    w(network.withdrawQueue),
    r(SPL_TOKEN_PROGRAM_ID),
  ];
}

export interface BeginUnwindArgs {
  /** The collateral sold: its asset PDA, mint, token program and escrow. */
  readonly asset: Address;
  readonly mint: Address;
  readonly tokenProgram: Address;
  readonly escrow: Address;
  /** The owner's token account of `mint`, where the shares go (and where the swap takes them). */
  readonly destination: Address;
  /** Raw units released from the escrow. */
  readonly amount: bigint;
}

/**
 * `begin_unwind(amount)`: `withdraw_collateral`'s 14 accounts, then the
 * instructions sysvar as remaining account 0, read-only.
 */
export function beginUnwind(
  network: UnwindNetwork,
  keys: OwnerKeys,
  args: BeginUnwindArgs,
): Instruction {
  return vigil(
    network,
    [
      rs(keys.owner),
      r(keys.pool),
      w(keys.marginAccount),
      w(args.asset),
      r(args.mint),
      w(args.destination),
      w(args.escrow),
      r(args.tokenProgram),
      ...phoenixReadAndHealth(network, keys),
      r(INSTRUCTIONS_SYSVAR_ID),
    ],
    concat(hexToBytes(DISCRIMINATORS.beginUnwind), u64le(args.amount)),
  );
}

/** `repay(amount, Wallet)` from `ownerUsdc`: the `OwnerCash` list, no remaining account. */
export function repayFromWallet(
  network: UnwindNetwork,
  keys: OwnerKeys,
  ownerUsdc: Address,
  amount: bigint,
): Instruction {
  return vigil(
    network,
    [
      rs(keys.owner),
      w(keys.pool),
      w(keys.marginAccount),
      r(keys.allowed),
      r(keys.tradeAuthority),
      w(ownerUsdc),
      ...cashPath(network, keys),
      r(keys.calendar),
      r(keys.hedgeTrader),
      r(HAWKEYE_PROGRAM_ID),
    ],
    concat(hexToBytes(DISCRIMINATORS.repay), u64le(amount), Uint8Array.of(REPAY_SOURCE_WALLET)),
  );
}

function viewHealthAccounts(
  network: UnwindNetwork,
  keys: OwnerKeys,
  heldAfter: readonly PositionPair[],
): Meta[] {
  return [
    r(keys.pool),
    r(keys.marginAccount),
    ...phoenixReadAndHealth(network, keys),
    ...pairMetas(heldAfter),
    ...listsReadonly(network),
  ];
}

/**
 * `end_unwind()`: `view_health`'s accounts, every one read-only; `heldAfter`
 * are the non-empty positions at that point of the transaction, slot order.
 */
export function endUnwind(
  network: UnwindNetwork,
  keys: OwnerKeys,
  heldAfter: readonly PositionPair[],
): Instruction {
  return vigil(
    network,
    viewHealthAccounts(network, keys, heldAfter),
    hexToBytes(DISCRIMINATORS.endUnwind),
  );
}

/** `view_health(None)`: read-only; put it last, after the compute budget. */
export function viewHealth(
  network: UnwindNetwork,
  keys: OwnerKeys,
  held: readonly PositionPair[],
): Instruction {
  return vigil(
    network,
    viewHealthAccounts(network, keys, held),
    concat(hexToBytes(DISCRIMINATORS.viewHealth), Uint8Array.of(0)),
  );
}

export interface WithdrawFromHedgeArgs {
  /** Any listed asset of the pool and its perp link (constrained, not read). */
  readonly asset: Address;
  readonly mint: Address;
  readonly orderbook: Address;
  readonly splineCollection: Address;
  /** The owner's USDC account: the rest after the debt goes there. */
  readonly ownerUsdc: Address;
}

/**
 * `withdraw_from_hedge()`: `rebalance_hedge`'s 30 accounts with the owner as
 * caller, then the GTI and ATB lists, writable.
 */
export function withdrawFromHedge(
  network: UnwindNetwork,
  keys: OwnerKeys,
  args: WithdrawFromHedgeArgs,
): Instruction {
  return vigil(
    network,
    [
      ws(keys.owner),
      w(keys.pool),
      w(keys.marginAccount),
      r(args.asset),
      r(args.mint),
      r(keys.hedgeAuthority),
      w(keys.hedgeTrader),
      w(keys.hedgePhusd),
      w(args.orderbook),
      w(args.splineCollection),
      w(args.ownerUsdc),
      ...cashPath(network, keys),
      r(keys.calendar),
      r(HAWKEYE_PROGRAM_ID),
      r(SYSTEM_PROGRAM_ID),
      ...listsWritable(network),
    ],
    hexToBytes(DISCRIMINATORS.withdrawFromHedge),
  );
}

/**
 * `CreateIdempotent` of the Associated Token Account program (data `[1]`):
 * creates `owner`'s account of `mint` if missing, `payer` paying the rent.
 */
export function createAssociatedTokenAccountIdempotent(
  payer: Address,
  account: Address,
  owner: Address,
  mint: Address,
  tokenProgram: Address,
): Instruction {
  return {
    programAddress: ASSOCIATED_TOKEN_PROGRAM_ID,
    accounts: [ws(payer), w(account), r(owner), r(mint), r(SYSTEM_PROGRAM_ID), r(tokenProgram)],
    data: Uint8Array.of(1),
  };
}
