/** Return data of `view_collateral` (docs/contracts/program-interface.md, "Valuation"). */

import type { Address, ReadonlyUint8Array } from "@solana/kit";

import { Reader } from "./reader.ts";

const HEADER_LEN = 56;
const POSITION_LEN = 104;
const LAYOUT_VERSION = 1;
const NO_SESSION = 255;
const SESSIONS = ["OPEN", "EXTENDED", "NIGHT", "WEEKEND"] as const;
export type Session = (typeof SESSIONS)[number];

/** Bits of the `u16` flags of a position and of the header. */
export const COLLATERAL_FLAGS = {
  STALE: 1 << 0,
  DEVIATION: 1 << 1,
  TWO_CLOCK_DISAGREEMENT: 1 << 2,
  BAND_SATURATED: 1 << 3,
  EVENT_ACTIVE: 1 << 4,
  CORPORATE_ACTION: 1 << 5,
  INTERNAL_REGIME: 1 << 6,
  REOPEN: 1 << 7,
  CLOCK_UNAVAILABLE: 1 << 8,
  PRE: 1 << 9,
  ASSET_FROZEN: 1 << 10,
  POOL_PAUSED: 1 << 11,
  BORROWING_FROZEN: 1 << 15,
} as const;

export interface CollateralView {
  readonly flags: number;
  /** null: the calendar does not cover the Clock's instant. */
  readonly sessionNow: Session | null;
  readonly nextSession: Session | null;
  readonly unixTimestamp: bigint;
  readonly slot: bigint;
  /** Totals, micro-USD. */
  readonly value: bigint;
  readonly valueInit: bigint;
  readonly creditInit: bigint;
  readonly creditMaint: bigint;
  readonly positions: readonly {
    readonly mint: Address;
    readonly amountRaw: bigint;
    /** floor(multiplier × 10^12) */
    readonly multiplier: bigint;
    /** Micro-USD per share. */
    readonly priceInit: bigint;
    readonly priceMaint: bigint;
    /** Micro-USD. */
    readonly valueInit: bigint;
    readonly value: bigint;
    readonly creditInit: bigint;
    readonly creditMaint: bigint;
    readonly flags: number;
  }[];
}

function session(code: number): Session | null {
  if (code === NO_SESSION) {
    return null;
  }
  const name = SESSIONS[code];
  if (name === undefined) {
    throw new RangeError(`view_collateral: unknown session code ${String(code)}`);
  }
  return name;
}

export function decodeViewCollateral(data: ReadonlyUint8Array): CollateralView {
  const r = new Reader(data);
  if (data.length < HEADER_LEN) {
    throw new RangeError(
      `view_collateral: ${String(data.length)} bytes, header is ${String(HEADER_LEN)}`,
    );
  }
  const version = r.u8();
  if (version !== LAYOUT_VERSION) {
    throw new RangeError(`view_collateral: layout version ${String(version)}, expected 1`);
  }
  const count = r.u8();
  if (data.length !== HEADER_LEN + POSITION_LEN * count) {
    throw new RangeError(
      `view_collateral: ${String(data.length)} bytes for ${String(count)} positions`,
    );
  }
  const flags = r.u16();
  const sessionNow = session(r.u8());
  const nextSession = session(r.u8());
  r.bytes(2);
  const head = { flags, sessionNow, nextSession, unixTimestamp: r.i64(), slot: r.u64() };
  const totals = { value: r.u64(), valueInit: r.u64(), creditInit: r.u64(), creditMaint: r.u64() };
  const positions = Array.from({ length: count }, () => {
    const position = {
      mint: r.pubkey(),
      amountRaw: r.u64(),
      multiplier: r.u64(),
      priceInit: r.u64(),
      priceMaint: r.u64(),
      valueInit: r.u64(),
      value: r.u64(),
      creditInit: r.u64(),
      creditMaint: r.u64(),
      flags: r.u16(),
    };
    r.bytes(6);
    return position;
  });
  return { ...head, ...totals, positions };
}
