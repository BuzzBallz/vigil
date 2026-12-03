/**
 * Decoders of the accounts and return data an unwind reads. No I/O.
 *
 * Layouts: `docs/contracts/program-interface.md` ("Collateral side",
 * "Accounts"; `view_health`'s return data) and the address-lookup-table and
 * SPL Token account layouts. Pinned against the fixture's account snapshots
 * and return data by `test/unwind-accounts.test.ts`.
 */

import { getAddressDecoder } from "@solana/kit";
import type { Address, ReadonlyUint8Array } from "@solana/kit";

import { bytesEqual, bytesToHex, hexToBytes } from "../bytes.ts";
import { AccountDecodeError } from "./errors.ts";

type Bytes = Uint8Array | ReadonlyUint8Array;

const addressDecoder = getAddressDecoder();
/** The default (all-zero) pubkey: an empty collateral slot. */
export const EMPTY_PUBKEY = "11111111111111111111111111111111";

/** A sequential little-endian reader that refuses to read past the end. */
class Reader {
  private offset: number;
  private readonly view: DataView;
  private readonly data: Uint8Array;
  private readonly what: string;

  constructor(data: Uint8Array, what: string, start = 0) {
    this.data = data;
    this.what = what;
    this.offset = start;
    this.view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  }

  private take(length: number): number {
    const at = this.offset;
    if (at + length > this.data.length) {
      throw new AccountDecodeError(
        `${this.what}: needs ${at + length} bytes, has ${this.data.length}`,
      );
    }
    this.offset += length;
    return at;
  }

  pubkey(): Address {
    const at = this.take(32);
    return addressDecoder.decode(this.data.subarray(at, at + 32));
  }
  u8(): number {
    return this.view.getUint8(this.take(1));
  }
  bool(): boolean {
    const value = this.u8();
    if (value > 1) {
      throw new AccountDecodeError(`${this.what}: bool byte ${value}`);
    }
    return value === 1;
  }
  u16(): number {
    return this.view.getUint16(this.take(2), true);
  }
  u32(): number {
    return this.view.getUint32(this.take(4), true);
  }
  u64(): bigint {
    return this.view.getBigUint64(this.take(8), true);
  }
  i64(): bigint {
    return this.view.getBigInt64(this.take(8), true);
  }
  u128(): bigint {
    const low = this.u64();
    const high = this.u64();
    return (high << 64n) | low;
  }
  skip(length: number): void {
    this.take(length);
  }
}

function open(data: Bytes, what: string, discriminatorHex: string, length: number): Reader {
  const bytes = Uint8Array.from(data);
  if (bytes.length !== length) {
    throw new AccountDecodeError(`${what}: ${bytes.length} bytes, expected ${length}`);
  }
  const discriminator = hexToBytes(discriminatorHex);
  if (!bytesEqual(bytes.subarray(0, 8), discriminator)) {
    throw new AccountDecodeError(
      `${what}: discriminator ${bytesToHex(bytes.subarray(0, 8))}, expected ${discriminatorHex}`,
    );
  }
  return new Reader(bytes, what, 8);
}

export const POOL_LEN = 472;
export const MARGIN_ACCOUNT_LEN = 543;
export const ASSET_LEN = 534;
const POOL_DISCRIMINATOR = "f19a6d0411b16dbc";
const MARGIN_ACCOUNT_DISCRIMINATOR = "85dcadd5b3d32bee";
const ASSET_DISCRIMINATOR = "eab4f1fc8be0a008";

/** The pool fields an unwind uses: the addresses recorded at `init_pool` and the switches. */
export interface PoolView {
  readonly admin: Address;
  readonly usdcMint: Address;
  readonly phusdMint: Address;
  readonly usdcVault: Address;
  readonly phusdTransit: Address;
  readonly phoenixGlobalVault: Address;
  readonly perpAssetMap: Address;
  readonly withdrawQueue: Address;
  readonly guarded: boolean;
  readonly depositsPaused: boolean;
  readonly borrowingPaused: boolean;
}

export function decodePool(data: Bytes): PoolView {
  const r = open(data, "Pool", POOL_DISCRIMINATOR, POOL_LEN);
  const admin = r.pubkey();
  const usdcMint = r.pubkey();
  const phusdMint = r.pubkey();
  const usdcVault = r.pubkey();
  const phusdTransit = r.pubkey();
  const phoenixGlobalVault = r.pubkey();
  const perpAssetMap = r.pubkey();
  const withdrawQueue = r.pubkey();
  r.skip(8 + 8 + 3); // usdc_funded, usdc_defunded, three bumps
  return {
    admin,
    usdcMint,
    phusdMint,
    usdcVault,
    phusdTransit,
    phoenixGlobalVault,
    perpAssetMap,
    withdrawQueue,
    guarded: r.bool(),
    depositsPaused: r.bool(),
    borrowingPaused: r.bool(),
  };
}

export interface CollateralSlot {
  /** Slot index, 0 to 7. */
  readonly slot: number;
  readonly mint: Address;
  /** Raw token units escrowed. */
  readonly amount: bigint;
}

export const RECOVERY_STATES = ["Active", "Sweeping", "Swept"] as const;
export type RecoveryState = (typeof RECOVERY_STATES)[number];

export interface MarginAccountView {
  readonly pool: Address;
  readonly owner: Address;
  readonly tradePhusd: Address;
  readonly tradeTrader: Address;
  readonly hedgeTrader: Address;
  readonly linked: boolean;
  readonly layoutVersion: number;
  /** The non-empty slots, in slot order. */
  readonly positions: readonly CollateralSlot[];
  readonly debtShares: bigint;
  readonly recovery: RecoveryState;
}

/** Layout version 5 only (543 bytes). */
export function decodeMarginAccount(data: Bytes): MarginAccountView {
  const r = open(data, "MarginAccount", MARGIN_ACCOUNT_DISCRIMINATOR, MARGIN_ACCOUNT_LEN);
  const pool = r.pubkey();
  const owner = r.pubkey();
  const tradePhusd = r.pubkey();
  const tradeTrader = r.pubkey();
  const hedgeTrader = r.pubkey();
  r.skip(16); // usdc_funded, usdc_defunded
  const linked = r.bool();
  r.skip(4); // bumps
  const layoutVersion = r.u8();
  if (layoutVersion !== 5) {
    throw new AccountDecodeError(
      `MarginAccount: layout version ${layoutVersion}, expected 5 (migrate_margin_account first)`,
    );
  }
  const positions: CollateralSlot[] = [];
  for (let slot = 0; slot < 8; slot += 1) {
    const mint = r.pubkey();
    const amount = r.u64();
    if (mint !== EMPTY_PUBKEY) {
      positions.push({ slot, mint, amount });
    }
  }
  const debtShares = r.u128();
  r.skip(16); // hedge_floor_bps
  const recoveryIndex = r.u8();
  const recovery = RECOVERY_STATES[recoveryIndex];
  if (recovery === undefined) {
    throw new AccountDecodeError(`MarginAccount: recovery state ${recoveryIndex}`);
  }
  return {
    pool,
    owner,
    tradePhusd,
    tradeTrader,
    hedgeTrader,
    linked,
    layoutVersion,
    positions,
    debtShares,
    recovery,
  };
}

/** The asset fields an unwind uses: its mint, token program, decimals, perp link and status. */
export interface AssetView {
  readonly pool: Address;
  readonly mint: Address;
  readonly tokenProgram: Address;
  readonly decimals: number;
  readonly perpAssetIndex: number;
  readonly orderbook: Address;
  readonly splineCollection: Address;
  readonly depositsPaused: boolean;
  readonly borrowingFrozen: boolean;
  readonly delisted: boolean;
}

/**
 * Borsh writes `valuation` at its variant's size, so the fields after it are
 * read sequentially (`program-interface.md`, "Accounts").
 */
export function decodeAsset(data: Bytes): AssetView {
  const r = open(data, "Asset", ASSET_DISCRIMINATOR, ASSET_LEN);
  const pool = r.pubkey();
  const mint = r.pubkey();
  const tokenProgram = r.pubkey();
  const decimals = r.u8();
  r.skip(1 + 2); // class, issuer_id
  const variant = r.u8();
  if (variant === 0) {
    r.skip(4);
  } else if (variant === 1) {
    r.skip(4 + 32);
  } else {
    throw new AccountDecodeError(`Asset: valuation variant ${variant}`);
  }
  const perpAssetIndex = r.u32();
  const orderbook = r.pubkey();
  const splineCollection = r.pubkey();
  return {
    pool,
    mint,
    tokenProgram,
    decimals,
    perpAssetIndex,
    orderbook,
    splineCollection,
    depositsPaused: r.bool(),
    borrowingFrozen: r.bool(),
    delisted: r.bool(),
  };
}

/** The base of an SPL Token or Token-2022 account (extensions follow and are not read). */
export interface TokenAccountView {
  readonly mint: Address;
  readonly owner: Address;
  readonly amount: bigint;
}

export function decodeTokenAccount(data: Bytes): TokenAccountView {
  const bytes = Uint8Array.from(data);
  if (bytes.length < 165) {
    throw new AccountDecodeError(`token account: ${bytes.length} bytes, expected at least 165`);
  }
  const r = new Reader(bytes, "token account");
  return { mint: r.pubkey(), owner: r.pubkey(), amount: r.u64() };
}

/** Header of an address lookup table: 56 bytes, then 32 bytes per address. */
export const LOOKUP_TABLE_META_SIZE = 56;
/** `deactivation_slot` of an active table. */
export const LOOKUP_TABLE_ACTIVE = 0xffff_ffff_ffff_ffffn;

export interface LookupTableView {
  readonly deactivationSlot: bigint;
  readonly lastExtendedSlot: bigint;
  /** `null` once frozen. */
  readonly authority: Address | null;
  readonly addresses: readonly Address[];
}

export function decodeLookupTable(data: Bytes): LookupTableView {
  const bytes = Uint8Array.from(data);
  const r = new Reader(bytes, "lookup table");
  const kind = r.u32();
  if (kind !== 1) {
    throw new AccountDecodeError(`lookup table: state tag ${kind}, expected 1 (LookupTable)`);
  }
  const deactivationSlot = r.u64();
  const lastExtendedSlot = r.u64();
  r.skip(1); // last_extended_slot_start_index
  const hasAuthority = r.bool();
  const authorityKey = r.pubkey();
  if ((bytes.length - LOOKUP_TABLE_META_SIZE) % 32 !== 0 || bytes.length < LOOKUP_TABLE_META_SIZE) {
    throw new AccountDecodeError(`lookup table: ${bytes.length} bytes is not 56 + 32·n`);
  }
  const addresses: Address[] = [];
  const body = new Reader(bytes, "lookup table", LOOKUP_TABLE_META_SIZE);
  for (let i = 0; i < (bytes.length - LOOKUP_TABLE_META_SIZE) / 32; i += 1) {
    addresses.push(body.pubkey());
  }
  return {
    deactivationSlot,
    lastExtendedSlot,
    authority: hasAuthority ? authorityKey : null,
    addresses,
  };
}

/** `num_arenas` (u16 at byte 52) of a GTI or ATB header: the arenas registered, header included. */
export function decodeNumArenas(data: Bytes): number {
  const bytes = Uint8Array.from(data);
  if (bytes.length < 54) {
    throw new AccountDecodeError(`trader index header: ${bytes.length} bytes`);
  }
  return new DataView(bytes.buffer, bytes.byteOffset).getUint16(52, true);
}

/** One position of `view_health`'s record (120 bytes at `64 + 120·i`). */
export interface HealthPosition {
  readonly mint: Address;
  readonly amount: bigint;
  readonly multiplier: bigint;
  readonly priceInit: bigint;
  readonly priceMaint: bigint;
  /** Micro-USD at `P_init` and at `P_maint`. */
  readonly valueInit: bigint;
  readonly value: bigint;
  readonly creditInit: bigint;
  readonly creditMaint: bigint;
  readonly hedgedInit: bigint;
  readonly hedgedMaint: bigint;
  readonly flags: number;
}

/** `view_health`'s return data, version 1. */
export interface HealthRecord {
  readonly flags: number;
  readonly session: number;
  readonly status: number;
  readonly now: bigint;
  readonly slot: bigint;
  /** Micro-USD, the borrowing measure. */
  readonly cInit: bigint;
  readonly cMaint: bigint;
  /** Hedge equity, micro-USD, signed. */
  readonly equity: bigint;
  /** Debt, USDC atoms, rounded up. */
  readonly debt: bigint;
  readonly initialExcess: bigint;
  readonly positions: readonly HealthPosition[];
}

export function decodeHealthRecord(data: Bytes): HealthRecord {
  const bytes = Uint8Array.from(data);
  const r = new Reader(bytes, "view_health return data");
  const version = r.u8();
  if (version !== 1) {
    throw new AccountDecodeError(`view_health return data: version ${version}, expected 1`);
  }
  const count = r.u8();
  if (bytes.length !== 64 + 120 * count) {
    throw new AccountDecodeError(
      `view_health return data: ${bytes.length} bytes for ${count} positions`,
    );
  }
  const flags = r.u16();
  const session = r.u8();
  r.skip(2); // next_session, override
  const status = r.u8();
  const now = r.i64();
  const slot = r.u64();
  const cInit = r.u64();
  const cMaint = r.u64();
  const equity = r.i64();
  const debt = r.u64();
  const initialExcess = r.i64();
  const positions: HealthPosition[] = [];
  for (let i = 0; i < count; i += 1) {
    const mint = r.pubkey();
    const amount = r.u64();
    const multiplier = r.u64();
    const priceInit = r.u64();
    const priceMaint = r.u64();
    const valueInit = r.u64();
    const value = r.u64();
    const creditInit = r.u64();
    const creditMaint = r.u64();
    const hedgedInit = r.u64();
    const hedgedMaint = r.u64();
    const positionFlags = r.u16();
    r.skip(6);
    positions.push({
      mint,
      amount,
      multiplier,
      priceInit,
      priceMaint,
      valueInit,
      value,
      creditInit,
      creditMaint,
      hedgedInit,
      hedgedMaint,
      flags: positionFlags,
    });
  }
  return {
    flags,
    session,
    status,
    now,
    slot,
    cInit,
    cMaint,
    equity,
    debt,
    initialExcess,
    positions,
  };
}

/** The SlotHashes sysvar's slots, newest first: a u64 count, then (u64 slot, 32-byte hash). */
export function decodeSlotHashes(data: Bytes): bigint[] {
  const bytes = Uint8Array.from(data);
  const r = new Reader(bytes, "SlotHashes");
  const count = r.u64();
  if (BigInt(bytes.length) < 8n + count * 40n) {
    throw new AccountDecodeError(
      `SlotHashes: ${count.toString()} entries do not fit ${bytes.length} bytes`,
    );
  }
  const slots: bigint[] = [];
  for (let i = 0n; i < count; i += 1n) {
    slots.push(r.u64());
    r.skip(32);
  }
  return slots;
}
