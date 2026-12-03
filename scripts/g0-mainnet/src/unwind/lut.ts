/**
 * Vigil's own address lookup table: what it holds and why, and the
 * instructions of the address-lookup-table program that create, extend,
 * deactivate and close it. No I/O.
 *
 * An unwind's Vigil part locks 35 accounts (`docs/unwind.md`, "Account
 * budget"). As static keys they alone take 35 × 32 = 1,120 bytes of the
 * 1,232 a transaction may have, so the swap could never fit beside them. A
 * lookup table replaces each 32-byte key by a one-byte index. It shrinks
 * bytes, not locks: the 64-lock limit is unchanged.
 *
 * Instruction encodings (bincode of the program's `ProgramInstruction`):
 * `CreateLookupTable { recent_slot: u64, bump_seed: u8 }` = tag 0,
 * `FreezeLookupTable` = 1, `ExtendLookupTable { new_addresses: Vec<Pubkey> }` = 2,
 * `DeactivateLookupTable` = 3, `CloseLookupTable` = 4, each tag a u32 LE
 * [I: from the program's published instruction builders; the `lut` command
 * simulates them on mainnet before anything is signed].
 */

import { AccountRole, getAddressEncoder, getProgramDerivedAddress } from "@solana/kit";
import type { Address, Instruction } from "@solana/kit";

import {
  PHOENIX_GLOBAL_CONFIG,
  PHOENIX_LOG_AUTHORITY,
  PHOENIX_PROGRAM_ID,
  SPL_TOKEN_PROGRAM_ID,
  SYSTEM_PROGRAM_ID,
} from "../constants.ts";
import {
  ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
  EMBER_PROGRAM_ID,
  EMBER_STATE,
  EMBER_VAULT,
  HAWKEYE_PROGRAM_ID,
  INSTRUCTIONS_SYSVAR_ID,
} from "./ids.ts";
import type { OwnerKeys, UnwindNetwork } from "./keys.ts";

/** One address of the table and the reason it is there. */
export interface LookupEntry {
  readonly address: Address;
  readonly reason: string;
}

/** One collateral position the table must serve. */
export interface LookupPosition {
  readonly label: string;
  readonly asset: Address;
  readonly mint: Address;
  readonly tokenProgram: Address;
  readonly escrow: Address;
  /** The owner's token account of the mint: `begin_unwind`'s destination, the swap's source. */
  readonly ownerAccount: Address;
  /** The asset's perp link: named by `withdraw_from_hedge`. */
  readonly orderbook: Address;
  readonly splineCollection: Address;
}

export interface LookupTableContentInput {
  readonly network: UnwindNetwork;
  readonly keys: OwnerKeys;
  readonly positions: readonly LookupPosition[];
  /** The owner's USDC account: the swap's output, `repay`'s source. */
  readonly ownerUsdc: Address;
}

/**
 * Every account of `begin_unwind`, `repay(Wallet)`, `end_unwind` and
 * `withdraw_from_hedge` for this owner, except what cannot or need not be
 * looked up: the owner (a signer must be a static key) and the programs the
 * transaction invokes at the top level (Vigil, Compute Budget), which are
 * static keys anyway. Duplicates are dropped; the first reason is kept.
 */
export function vigilLookupTableEntries(input: LookupTableContentInput): LookupEntry[] {
  const { network, keys } = input;
  const entries: LookupEntry[] = [
    { address: keys.pool, reason: "pool: every Vigil instruction of the unwind" },
    { address: keys.marginAccount, reason: "margin account: begin_unwind, repay, end_unwind" },
    {
      address: keys.calendar,
      reason: "calendar: health accounts (begin_unwind, repay, end_unwind)",
    },
    {
      address: keys.hedgeTrader,
      reason: "hedge trader account: health accounts, withdraw_from_hedge",
    },
    { address: keys.allowed, reason: "allowlist entry: repay (OwnerCash list)" },
    { address: keys.tradeAuthority, reason: "trade authority: repay (OwnerCash list)" },
    { address: keys.tradePhusd, reason: "trade authority's PhUSD account: repay's cash path" },
    { address: keys.tradeTrader, reason: "trade trader account: repay's cash path" },
    { address: keys.hedgeAuthority, reason: "hedge authority: withdraw_from_hedge" },
    { address: keys.hedgePhusd, reason: "hedge authority's PhUSD account: withdraw_from_hedge" },
    { address: keys.usdcVault, reason: "pool USDC vault: repay's cash path" },
    { address: keys.phusdTransit, reason: "pool PhUSD transit: repay's cash path" },
    { address: network.usdcMint, reason: "USDC mint: repay's cash path, the swap's output mint" },
    { address: network.phusdMint, reason: "PhUSD mint: repay's cash path" },
    { address: network.phusdGlobalVault, reason: "Phoenix global vault: repay's cash path" },
    { address: network.perpAssetMap, reason: "Phoenix perp asset map: health accounts, cash path" },
    { address: network.withdrawQueue, reason: "Phoenix withdraw queue: repay's cash path" },
    { address: PHOENIX_PROGRAM_ID, reason: "Phoenix program: health accounts, cash path" },
    { address: PHOENIX_LOG_AUTHORITY, reason: "Phoenix log authority: repay's cash path" },
    { address: PHOENIX_GLOBAL_CONFIG, reason: "Phoenix global config: health accounts, cash path" },
    { address: EMBER_PROGRAM_ID, reason: "Ember program: repay's cash path" },
    { address: EMBER_STATE, reason: "Ember state: repay's cash path" },
    { address: EMBER_VAULT, reason: "Ember vault: repay's cash path" },
    { address: HAWKEYE_PROGRAM_ID, reason: "Hawkeye program: health accounts" },
    { address: SPL_TOKEN_PROGRAM_ID, reason: "SPL Token: repay's cash path, USDC transfers" },
    {
      address: INSTRUCTIONS_SYSVAR_ID,
      reason: "instructions sysvar: begin_unwind's remaining account 0",
    },
    { address: SYSTEM_PROGRAM_ID, reason: "System program: withdraw_from_hedge" },
    ...network.globalTraderIndex.map((address, i) => ({
      address,
      reason: `Phoenix global trader index ${i === 0 ? "header" : `arena ${i}`}: end_unwind, withdraw_from_hedge`,
    })),
    ...network.activeTraderBuffer.map((address, i) => ({
      address,
      reason: `Phoenix active trader buffer ${i === 0 ? "header" : `arena ${i}`}: end_unwind, withdraw_from_hedge`,
    })),
    { address: input.ownerUsdc, reason: "owner's USDC account: the swap's output, repay's source" },
  ];
  for (const position of input.positions) {
    entries.push(
      { address: position.asset, reason: `${position.label} asset: begin_unwind, end_unwind pair` },
      {
        address: position.mint,
        reason: `${position.label} mint: begin_unwind, end_unwind pair, the swap's input`,
      },
      { address: position.tokenProgram, reason: `${position.label} token program: begin_unwind` },
      { address: position.escrow, reason: `${position.label} escrow: begin_unwind` },
      {
        address: position.ownerAccount,
        reason: `owner's ${position.label} account: begin_unwind's destination, the swap's source`,
      },
      {
        address: position.orderbook,
        reason: `${position.label} perp orderbook: withdraw_from_hedge`,
      },
      {
        address: position.splineCollection,
        reason: `${position.label} perp spline collection: withdraw_from_hedge`,
      },
    );
  }
  const seen = new Set<Address>();
  return entries.filter((entry) => {
    if (entry.address === keys.owner || seen.has(entry.address)) {
      return false;
    }
    seen.add(entry.address);
    return true;
  });
}

/** Entries of `wanted` that `held` does not contain, in `wanted`'s order. */
export function missingEntries(
  wanted: readonly LookupEntry[],
  held: readonly Address[],
): LookupEntry[] {
  const present = new Set(held);
  return wanted.filter((entry) => !present.has(entry.address));
}

/** Bytes of a table holding `count` addresses (its rent is that of this size). */
export function lookupTableSize(count: number): number {
  return 56 + 32 * count;
}

/** The table's address: PDA `[authority, recent_slot as u64 LE]` under the program. */
export async function deriveLookupTableAddress(
  authority: Address,
  recentSlot: bigint,
): Promise<{ address: Address; bump: number }> {
  const slot = new Uint8Array(8);
  new DataView(slot.buffer).setBigUint64(0, recentSlot, true);
  const [address, bump] = await getProgramDerivedAddress({
    programAddress: ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
    seeds: [Uint8Array.from(getAddressEncoder().encode(authority)), slot],
  });
  return { address, bump };
}

function tag(value: number, extra = 0): { data: Uint8Array; view: DataView } {
  const data = new Uint8Array(4 + extra);
  const view = new DataView(data.buffer);
  view.setUint32(0, value, true);
  return { data, view };
}

/** `CreateLookupTable`: the authority signs (the signed variant), the payer pays the rent. */
export function createLookupTable(
  table: Address,
  bump: number,
  recentSlot: bigint,
  authority: Address,
  payer: Address,
): Instruction {
  const { data, view } = tag(0, 9);
  view.setBigUint64(4, recentSlot, true);
  view.setUint8(12, bump);
  return {
    programAddress: ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
    accounts: [
      { address: table, role: AccountRole.WRITABLE },
      { address: authority, role: AccountRole.READONLY_SIGNER },
      { address: payer, role: AccountRole.WRITABLE_SIGNER },
      { address: SYSTEM_PROGRAM_ID, role: AccountRole.READONLY },
    ],
    data,
  };
}

/** `ExtendLookupTable`: appends `addresses`; the payer funds the larger account's rent. */
export function extendLookupTable(
  table: Address,
  authority: Address,
  payer: Address,
  addresses: readonly Address[],
): Instruction {
  const { data, view } = tag(2, 8 + 32 * addresses.length);
  view.setBigUint64(4, BigInt(addresses.length), true);
  const encoder = getAddressEncoder();
  addresses.forEach((address, i) => {
    data.set(encoder.encode(address), 12 + 32 * i);
  });
  return {
    programAddress: ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
    accounts: [
      { address: table, role: AccountRole.WRITABLE },
      { address: authority, role: AccountRole.READONLY_SIGNER },
      { address: payer, role: AccountRole.WRITABLE_SIGNER },
      { address: SYSTEM_PROGRAM_ID, role: AccountRole.READONLY },
    ],
    data,
  };
}

/** `DeactivateLookupTable`: the first step to getting the rent back. */
export function deactivateLookupTable(table: Address, authority: Address): Instruction {
  return {
    programAddress: ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
    accounts: [
      { address: table, role: AccountRole.WRITABLE },
      { address: authority, role: AccountRole.READONLY_SIGNER },
    ],
    data: tag(3).data,
  };
}

/** `CloseLookupTable`: once deactivated and cooled down, the rent goes to `recipient`. */
export function closeLookupTable(
  table: Address,
  authority: Address,
  recipient: Address,
): Instruction {
  return {
    programAddress: ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
    accounts: [
      { address: table, role: AccountRole.WRITABLE },
      { address: authority, role: AccountRole.READONLY_SIGNER },
      { address: recipient, role: AccountRole.WRITABLE },
    ],
    data: tag(4).data,
  };
}

/**
 * Addresses per `ExtendLookupTable` so that each transaction stays well under
 * 1,232 bytes: 20 × 32 = 640 bytes of addresses (measured by the tests).
 */
export const ADDRESSES_PER_EXTEND = 20;

export function chunk<T>(items: readonly T[], size: number): T[][] {
  const out: T[][] = [];
  for (let i = 0; i < items.length; i += size) {
    out.push(items.slice(i, i + size));
  }
  return out;
}

/**
 * `MAX_ENTRIES` of the SlotHashes sysvar: the cool-down of a deactivated table,
 * in slots.
 */
export const SLOT_HASHES_MAX_ENTRIES = 512;

/** Activation status of a table, as the program computes it before closing. */
export type LookupTableStatus =
  | { readonly kind: "active" }
  | { readonly kind: "deactivating"; readonly remainingSlots: number }
  | { readonly kind: "deactivated" };

/**
 * The program's own rule (`solana-program/address-lookup-table`,
 * `program/src/processor.rs`, `get_lookup_table_status`, read on 3 Dec 2026)
 * [R]: active while `deactivation_slot` is `u64::MAX`; deactivating with
 * `MAX_ENTRIES + 1` slots left in the slot of the deactivation itself, and with
 * `MAX_ENTRIES − position` while the slot is still in the SlotHashes sysvar
 * (newest first); deactivated, hence closable, once it has left it.
 *
 * `slotHashes` are the sysvar's slots, newest first. A deactivation slot newer
 * than the newest entry is the program's "same slot" case.
 */
export function lookupTableStatus(
  deactivationSlot: bigint,
  slotHashes: readonly bigint[],
): LookupTableStatus {
  if (deactivationSlot === 0xffff_ffff_ffff_ffffn) {
    return { kind: "active" };
  }
  const newest = slotHashes[0];
  if (newest === undefined || deactivationSlot > newest) {
    return { kind: "deactivating", remainingSlots: SLOT_HASHES_MAX_ENTRIES + 1 };
  }
  const position = slotHashes.indexOf(deactivationSlot);
  if (position !== -1) {
    return { kind: "deactivating", remainingSlots: SLOT_HASHES_MAX_ENTRIES - position };
  }
  return { kind: "deactivated" };
}
