/**
 * The address lookup table the liquidator may use (`LIQUIDATOR_LOOKUP_TABLE`). Pure: the decoder
 * and the checks; the account and the slot are read by the caller.
 *
 * Layout of the program `AddressLookupTab1e1111111111111111111111111` (the same one
 * `scripts/g0-mainnet/src/unwind/accounts.ts::decodeLookupTable` reads): a 56-byte header, u32
 * state tag (1 = lookup table), u64 deactivation slot (`u64::MAX` while active), u64 last extended
 * slot, u8 start index of that extension, `Option<Pubkey>` authority (u8 tag then 32 bytes), two
 * bytes of padding; then the addresses, 32 bytes each.
 */

import { address, getAddressDecoder } from "@solana/kit";
import type { Address } from "@solana/kit";

import type { AccountSnapshot } from "./plan.ts";

export const ADDRESS_LOOKUP_TABLE_PROGRAM = address("AddressLookupTab1e1111111111111111111111111");
export const LOOKUP_TABLE_META_SIZE = 56;
export const LOOKUP_TABLE_ACTIVE = 0xffff_ffff_ffff_ffffn;

export interface LookupTableView {
  readonly deactivationSlot: bigint;
  readonly lastExtendedSlot: bigint;
  readonly lastExtendedStartIndex: number;
  readonly authority: Address | null;
  readonly addresses: readonly Address[];
}

export class LookupTableDecodeError extends Error {
  readonly code = "LOOKUP_TABLE_DECODE";
}

const addressDecoder = getAddressDecoder();

export function decodeLookupTable(data: Uint8Array): LookupTableView {
  if (data.length < LOOKUP_TABLE_META_SIZE || (data.length - LOOKUP_TABLE_META_SIZE) % 32 !== 0) {
    throw new LookupTableDecodeError(
      `lookup table: ${String(data.length)} bytes is not 56 + 32 × n`,
    );
  }
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  const tag = view.getUint32(0, true);
  if (tag !== 1) {
    throw new LookupTableDecodeError(`lookup table: state tag ${String(tag)}, expected 1`);
  }
  const authorityTag = data[21];
  if (authorityTag !== 0 && authorityTag !== 1) {
    throw new LookupTableDecodeError(`lookup table: authority tag ${String(authorityTag)}`);
  }
  const addresses: Address[] = [];
  for (let offset = LOOKUP_TABLE_META_SIZE; offset < data.length; offset += 32) {
    addresses.push(addressDecoder.decode(data.subarray(offset, offset + 32)));
  }
  return {
    deactivationSlot: view.getBigUint64(4, true),
    lastExtendedSlot: view.getBigUint64(12, true),
    lastExtendedStartIndex: data[20] ?? 0,
    authority: authorityTag === 1 ? addressDecoder.decode(data.subarray(22, 54)) : null,
    addresses,
  };
}

/** A table the composition may compress with. */
export interface AddressTable {
  readonly address: Address;
  readonly addresses: readonly Address[];
}

/** What the pass knows about the configured table. */
export type TableStatus =
  | { readonly kind: "none" }
  | { readonly kind: "refused"; readonly address: Address; readonly reason: string }
  | { readonly kind: "ready"; readonly table: AddressTable };

export const NO_TABLE: TableStatus = { kind: "none" };

/**
 * Check the configured table as read at `currentSlot`: owned by the lookup table program,
 * decodable, active, and not extended in the current slot (addresses added in the current slot
 * cannot be used yet).
 */
export function checkLookupTable(
  tableAddress: Address,
  account: AccountSnapshot | null,
  currentSlot: bigint,
): TableStatus {
  const refuse = (reason: string): TableStatus => ({
    kind: "refused",
    address: tableAddress,
    reason,
  });
  if (account === null) {
    return refuse("the account does not exist");
  }
  if (account.owner !== ADDRESS_LOOKUP_TABLE_PROGRAM) {
    return refuse(`the account is owned by ${account.owner}, not the lookup table program`);
  }
  let view: LookupTableView;
  try {
    view = decodeLookupTable(account.data);
  } catch (error: unknown) {
    return refuse(error instanceof LookupTableDecodeError ? error.message : "not decodable");
  }
  if (view.deactivationSlot !== LOOKUP_TABLE_ACTIVE) {
    return refuse(`deactivated at slot ${view.deactivationSlot.toString()}`);
  }
  if (view.lastExtendedSlot >= currentSlot) {
    return refuse(
      `extended at slot ${view.lastExtendedSlot.toString()}, the current slot: its new addresses are not usable yet`,
    );
  }
  if (view.addresses.length === 0) {
    return refuse("the table holds no address");
  }
  return { kind: "ready", table: { address: tableAddress, addresses: view.addresses } };
}
