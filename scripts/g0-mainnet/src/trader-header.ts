/**
 * Phoenix trader account: the fixed 224-byte header.
 *
 * Offsets are those of `crates/phoenix-cpi/src/trader.rs`, which a host test
 * pins against the Phoenix SDK's `#[repr(C)] TraderHeader`:
 *
 * ```text
 *   0..8    discriminant            sha256("account:trader")[..8]
 *  24..56   key                     the account's own address
 *  56..88   authority
 *  88..96   quote_lot_collateral    i64
 *  96..100  capability flags        u32
 * 112..116  max_positions           u32
 * 116..120  trader_preference_bits  u32
 * 120..152  position_authority
 * 154       trader_pda_index        u8
 * 155       trader_subaccount_index u8
 * 192..200  last_deposit_slot       u64
 * ```
 *
 * `test/trader-header.test.ts` decodes three accounts read from mainnet and
 * compares the result with what Phoenix's own API reports for them.
 */

import { getAddressDecoder } from "@solana/kit";
import type { Address } from "@solana/kit";

import { bytesEqual, hexToBytes } from "./bytes.ts";
import { AccountStateError } from "./errors.ts";

export const TRADER_HEADER_LENGTH = 224;
/** `sha256("account:trader")[..8]`. */
export const TRADER_ACCOUNT_DISCRIMINANT = hexToBytes("296149696ed67009");

export const CAPABILITY_HOT = 1 << 0;
export const CAPABILITY_CAN_PLACE_LIMIT = 1 << 1;
export const CAPABILITY_CAN_PLACE_MARKET = 1 << 2;
export const CAPABILITY_CAN_RISK_INCREASE = 1 << 3;
export const CAPABILITY_CAN_DEPOSIT = 1 << 4;
export const CAPABILITY_CAN_WITHDRAW = 1 << 5;

/** What `link_phoenix` requires (`REQUIRED_TRADER_CAPABILITIES` in the program). */
export const REQUIRED_CAPABILITIES =
  CAPABILITY_CAN_PLACE_MARKET |
  CAPABILITY_CAN_RISK_INCREASE |
  CAPABILITY_CAN_DEPOSIT |
  CAPABILITY_CAN_WITHDRAW;

export const PREFERENCE_DISABLE_COLLATERAL_SWEEP = 1 << 0;
export const PREFERENCE_DISABLE_POSITION_AUTHORITY_SWAP = 1 << 1;

const CAPABILITY_NAMES: readonly (readonly [number, string])[] = [
  [CAPABILITY_HOT, "hot"],
  [CAPABILITY_CAN_PLACE_LIMIT, "place-limit"],
  [CAPABILITY_CAN_PLACE_MARKET, "place-market"],
  [CAPABILITY_CAN_RISK_INCREASE, "risk-increase"],
  [CAPABILITY_CAN_DEPOSIT, "deposit"],
  [CAPABILITY_CAN_WITHDRAW, "withdraw"],
];

const PREFERENCE_NAMES: readonly (readonly [number, string])[] = [
  [PREFERENCE_DISABLE_COLLATERAL_SWEEP, "disable-collateral-sweep"],
  [PREFERENCE_DISABLE_POSITION_AUTHORITY_SWAP, "disable-position-authority-swap"],
];

const OFFSET_KEY = 24;
const OFFSET_AUTHORITY = 56;
const OFFSET_COLLATERAL = 88;
const OFFSET_FLAGS = 96;
const OFFSET_MAX_POSITIONS = 112;
const OFFSET_PREFERENCE_BITS = 116;
const OFFSET_POSITION_AUTHORITY = 120;
const OFFSET_PDA_INDEX = 154;
const OFFSET_SUBACCOUNT_INDEX = 155;
const OFFSET_LAST_DEPOSIT_SLOT = 192;

export interface TraderHeader {
  /** The `key` field: the trader account's own address. */
  readonly key: Address;
  /** The wallet or PDA that owns the account. */
  readonly authority: Address;
  /** Cash collateral in quote lots (PhUSD atoms, 6 decimals). */
  readonly quoteLotCollateral: bigint;
  readonly capabilityFlags: number;
  readonly maxPositions: number;
  readonly preferenceBits: number;
  /** The delegate allowed to trade; equal to `authority` when none is set. */
  readonly positionAuthority: Address;
  readonly pdaIndex: number;
  readonly subaccountIndex: number;
  readonly lastDepositSlot: bigint;
}

const addressDecoder = getAddressDecoder();

/**
 * Decode the header from raw account data.
 *
 * The caller checks separately that the account is owned by Phoenix: the
 * discriminant alone says nothing about who wrote the bytes.
 */
export function decodeTraderHeader(data: Uint8Array): TraderHeader {
  if (data.length < TRADER_HEADER_LENGTH) {
    throw new AccountStateError(
      `trader account data is ${data.length} bytes, shorter than the ${TRADER_HEADER_LENGTH}-byte header`,
    );
  }
  if (!bytesEqual(data.subarray(0, 8), TRADER_ACCOUNT_DISCRIMINANT)) {
    throw new AccountStateError("account data does not start with the trader discriminant");
  }
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  const readAddress = (offset: number): Address =>
    addressDecoder.decode(data.subarray(offset, offset + 32));
  return {
    key: readAddress(OFFSET_KEY),
    authority: readAddress(OFFSET_AUTHORITY),
    quoteLotCollateral: view.getBigInt64(OFFSET_COLLATERAL, true),
    capabilityFlags: view.getUint32(OFFSET_FLAGS, true),
    maxPositions: view.getUint32(OFFSET_MAX_POSITIONS, true),
    preferenceBits: view.getUint32(OFFSET_PREFERENCE_BITS, true),
    positionAuthority: readAddress(OFFSET_POSITION_AUTHORITY),
    pdaIndex: view.getUint8(OFFSET_PDA_INDEX),
    subaccountIndex: view.getUint8(OFFSET_SUBACCOUNT_INDEX),
    lastDepositSlot: view.getBigUint64(OFFSET_LAST_DEPOSIT_SLOT, true),
  };
}

function namesOf(bits: number, table: readonly (readonly [number, string])[]): string[] {
  const names = table.filter(([mask]) => (bits & mask) !== 0).map(([, name]) => name);
  const known = table.reduce((all, [mask]) => all | mask, 0);
  const unknown = bits & ~known;
  if (unknown !== 0) {
    names.push(`unknown-bits-0x${(unknown >>> 0).toString(16)}`);
  }
  return names;
}

export function capabilityNames(flags: number): string[] {
  return namesOf(flags, CAPABILITY_NAMES);
}

export function preferenceNames(bits: number): string[] {
  return namesOf(bits, PREFERENCE_NAMES);
}

export function hasCapabilities(header: TraderHeader, mask: number): boolean {
  return (header.capabilityFlags & mask) === mask;
}

/** True when Phoenix refuses swaps signed by the position authority (error 4097). */
export function positionAuthoritySwapDisabled(header: TraderHeader): boolean {
  return (header.preferenceBits & PREFERENCE_DISABLE_POSITION_AUTHORITY_SWAP) !== 0;
}

export function isDelegated(header: TraderHeader): boolean {
  return header.positionAuthority !== header.authority;
}

/** The header as plain JSON values, for stdout and for receipts. */
export interface TraderHeaderJson {
  readonly key: string;
  readonly authority: string;
  readonly positionAuthority: string;
  readonly delegated: boolean;
  readonly capabilityFlags: number;
  readonly capabilityFlagsHex: string;
  readonly capabilities: readonly string[];
  readonly preferenceBits: number;
  readonly preferences: readonly string[];
  readonly maxPositions: number;
  readonly pdaIndex: number;
  readonly subaccountIndex: number;
  readonly quoteLotCollateral: string;
  readonly lastDepositSlot: string;
}

export function traderHeaderToJson(header: TraderHeader): TraderHeaderJson {
  return {
    key: header.key,
    authority: header.authority,
    positionAuthority: header.positionAuthority,
    delegated: isDelegated(header),
    capabilityFlags: header.capabilityFlags,
    capabilityFlagsHex: `0x${header.capabilityFlags.toString(16)}`,
    capabilities: capabilityNames(header.capabilityFlags),
    preferenceBits: header.preferenceBits,
    preferences: preferenceNames(header.preferenceBits),
    maxPositions: header.maxPositions,
    pdaIndex: header.pdaIndex,
    subaccountIndex: header.subaccountIndex,
    quoteLotCollateral: header.quoteLotCollateral.toString(),
    lastDepositSlot: header.lastDepositSlot.toString(),
  };
}
