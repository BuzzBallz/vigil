/**
 * What a simulation's or a transaction's logs say, attributed to the program that wrote each line.
 * Pure: no network, no clock.
 *
 * The runtime writes `Program <id> invoke [<depth>]` when a program starts, `Program <id> success`
 * or `Program <id> failed: <reason>` when it ends, and the program's own lines in between:
 * `Program log: <text>` (`msg!`) and `Program data: <base64 chunks>` (`sol_log_data`, which
 * Anchor's `emit!` uses: the event's 8-byte discriminator, then its Borsh fields).
 */

import { getAddressDecoder } from "@solana/kit";
import type { Address } from "@solana/kit";

/** `Liquidated`'s Anchor discriminator, `sha256("event:Liquidated")[..8]`. */
export const LIQUIDATED_DISCRIMINATOR = Uint8Array.of(
  0xe7,
  0x39,
  0x37,
  0x4b,
  0x00,
  0xaa,
  0xf6,
  0x44,
);
/** 8 + 3 × 32 + 3 × 8 + 1 + 6 × 8 + 4 × 8. */
export const LIQUIDATED_LEN = 209;

/** Field order of `programs/vigil/src/events.rs::Liquidated`. */
export interface LiquidatedEvent {
  readonly marginAccount: Address;
  readonly liquidator: Address;
  readonly mint: Address;
  /** USDC atoms asked, and what reached the pool (the debt fell by it). */
  readonly repay: bigint;
  readonly received: bigint;
  /** The cap at the time, and whether it restores the initial condition. */
  readonly cap: bigint;
  readonly restoresInitial: boolean;
  /** Raw collateral transferred to the liquidator, and the position left. */
  readonly seized: bigint;
  readonly positionAfter: bigint;
  /** Maintenance valuation price (micro-USD per share) and multiplier (× 10^12) the seizure used. */
  readonly priceMaint: bigint;
  readonly multiplier: bigint;
  readonly debtBefore: bigint;
  readonly debtAfter: bigint;
  /** `C_maint + E − D`, micro-USD, before and after. */
  readonly maintMarginBefore: bigint;
  readonly maintMarginAfter: bigint;
  /** `C_init + E − D` (frozen counted), before and after (the last after the trim). */
  readonly initialExcessBefore: bigint;
  readonly initialExcessAfter: bigint;
}

export class EventDecodeError extends Error {
  readonly code = "EVENT_DECODE";
}

const addressDecoder = getAddressDecoder();

/** Decode one `Liquidated` payload (discriminator included). */
export function decodeLiquidated(bytes: Uint8Array): LiquidatedEvent {
  if (bytes.length !== LIQUIDATED_LEN) {
    throw new EventDecodeError(`Liquidated: ${String(bytes.length)} bytes, expected 209`);
  }
  if (!LIQUIDATED_DISCRIMINATOR.every((byte, index) => bytes[index] === byte)) {
    throw new EventDecodeError("Liquidated: wrong discriminator");
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let offset = 8;
  const pubkey = (): Address => {
    const value = addressDecoder.decode(bytes.subarray(offset, offset + 32));
    offset += 32;
    return value;
  };
  const u64 = (): bigint => {
    const value = view.getBigUint64(offset, true);
    offset += 8;
    return value;
  };
  const i64 = (): bigint => {
    const value = view.getBigInt64(offset, true);
    offset += 8;
    return value;
  };
  const bool = (): boolean => {
    const value = bytes[offset];
    offset += 1;
    if (value !== 0 && value !== 1) {
      throw new EventDecodeError(`Liquidated: boolean byte ${String(value)}`);
    }
    return value === 1;
  };
  return {
    marginAccount: pubkey(),
    liquidator: pubkey(),
    mint: pubkey(),
    repay: u64(),
    received: u64(),
    cap: u64(),
    restoresInitial: bool(),
    seized: u64(),
    positionAfter: u64(),
    priceMaint: u64(),
    multiplier: u64(),
    debtBefore: u64(),
    debtAfter: u64(),
    maintMarginBefore: i64(),
    maintMarginAfter: i64(),
    initialExcessBefore: i64(),
    initialExcessAfter: i64(),
  };
}

/** One program line, attributed to the program running when it was written. */
export interface AttributedLine {
  readonly program: string | null;
  readonly kind: "log" | "data";
  /** `log`: the text after `Program log: `; `data`: the base64 chunks, concatenated decoded. */
  readonly text: string;
  readonly bytes: Uint8Array | null;
}

/** A program that ended with `failed`, and the program that invoked it (null at the top level). */
export interface FailedInvocation {
  readonly program: string;
  readonly parent: string | null;
}

export interface ParsedLogs {
  readonly lines: readonly AttributedLine[];
  readonly failed: readonly FailedInvocation[];
  /** The runtime cut the logs (`Log truncated`): a missing line proves nothing. */
  readonly truncated: boolean;
}

const INVOKE = /^Program (\S+) invoke \[\d+\]$/;
const SUCCESS = /^Program (\S+) success$/;
const FAILED = /^Program (\S+) failed: /;

function decodeDataChunks(rest: string): Uint8Array | null {
  const parts = rest.trim().split(/\s+/);
  const chunks: Buffer[] = [];
  for (const part of parts) {
    if (!/^[A-Za-z0-9+/]*={0,2}$/.test(part)) {
      return null;
    }
    chunks.push(Buffer.from(part, "base64"));
  }
  return Uint8Array.from(Buffer.concat(chunks));
}

export function parseLogs(logs: readonly string[]): ParsedLogs {
  const stack: string[] = [];
  const lines: AttributedLine[] = [];
  const failed: FailedInvocation[] = [];
  let truncated = false;
  for (const line of logs) {
    const invoke = INVOKE.exec(line);
    if (invoke?.[1] !== undefined) {
      stack.push(invoke[1]);
      continue;
    }
    const success = SUCCESS.exec(line);
    if (success?.[1] !== undefined) {
      stack.pop();
      continue;
    }
    const failure = FAILED.exec(line);
    if (failure?.[1] !== undefined) {
      failed.push({ program: failure[1], parent: stack.at(-2) ?? null });
      stack.pop();
      continue;
    }
    if (line === "Log truncated") {
      truncated = true;
      continue;
    }
    const program = stack.at(-1) ?? null;
    if (line.startsWith("Program log: ")) {
      lines.push({ program, kind: "log", text: line.slice("Program log: ".length), bytes: null });
    } else if (line.startsWith("Program data: ")) {
      const rest = line.slice("Program data: ".length);
      lines.push({ program, kind: "data", text: rest, bytes: decodeDataChunks(rest) });
    }
  }
  return { lines, failed, truncated };
}

/** Every `Liquidated` event the program emitted, in order. */
export function liquidatedEvents(parsed: ParsedLogs, programId: Address): LiquidatedEvent[] {
  return parsed.lines.flatMap((line) =>
    line.program === programId &&
    line.kind === "data" &&
    line.bytes !== null &&
    line.bytes.length >= 8 &&
    LIQUIDATED_DISCRIMINATOR.every((byte, index) => line.bytes?.[index] === byte)
      ? [decodeLiquidated(line.bytes)]
      : [],
  );
}

/** `HedgeRebalanced`'s Anchor discriminator, `sha256("event:HedgeRebalanced")[..8]`. */
export const HEDGE_REBALANCED_DISCRIMINATOR = Uint8Array.of(
  0xa8,
  0x45,
  0x1f,
  0xf6,
  0x6b,
  0xe1,
  0x21,
  0xee,
);
/** 8 + 3 × 32 + 20 × 8 + 2 + 1. */
export const HEDGE_REBALANCED_LEN = 267;

/** The fields of `programs/vigil/src/events.rs::HedgeRebalanced` a trim is judged on. */
export interface HedgeRebalancedEvent {
  readonly marginAccount: Address;
  /** The short in base lots before, the program's target, and after. */
  readonly lotsBefore: bigint;
  readonly lotsTarget: bigint;
  readonly lotsAfter: bigint;
  /** USDC atoms the pool lent into the hedge account, and what came back to it. */
  readonly marginAdded: bigint;
  readonly marginReturned: bigint;
}

/** Decode one `HedgeRebalanced` payload (discriminator included). */
export function decodeHedgeRebalanced(bytes: Uint8Array): HedgeRebalancedEvent {
  if (bytes.length !== HEDGE_REBALANCED_LEN) {
    throw new EventDecodeError(
      `HedgeRebalanced: ${String(bytes.length)} bytes, expected ${String(HEDGE_REBALANCED_LEN)}`,
    );
  }
  if (!HEDGE_REBALANCED_DISCRIMINATOR.every((byte, index) => bytes[index] === byte)) {
    throw new EventDecodeError("HedgeRebalanced: wrong discriminator");
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  // 8 discriminator, 3 pubkeys, then the u64 and i64 fields in order (17 before margin_added).
  const u64 = (index: number): bigint => view.getBigUint64(104 + 8 * index, true);
  return {
    marginAccount: addressDecoder.decode(bytes.subarray(8, 40)),
    lotsBefore: u64(0),
    lotsTarget: u64(1),
    lotsAfter: u64(2),
    marginAdded: u64(17),
    marginReturned: u64(18),
  };
}

/** Every `HedgeRebalanced` event the program emitted, in order. */
export function hedgeRebalancedEvents(
  parsed: ParsedLogs,
  programId: Address,
): HedgeRebalancedEvent[] {
  return parsed.lines.flatMap((line) =>
    line.program === programId &&
    line.kind === "data" &&
    line.bytes !== null &&
    line.bytes.length >= 8 &&
    HEDGE_REBALANCED_DISCRIMINATOR.every((byte, index) => line.bytes?.[index] === byte)
      ? [decodeHedgeRebalanced(line.bytes)]
      : [],
  );
}

const CAP_LINE = /^liquidation cap (\d+)$/;
const U64_MAX = 2n ** 64n - 1n;

/** The cap the program logged when it refused a repayment (`msg!("liquidation cap {}")`); null when absent. */
export function liquidationCap(parsed: ParsedLogs, programId: Address): bigint | null {
  for (const line of parsed.lines) {
    if (line.program !== programId || line.kind !== "log") {
      continue;
    }
    const match = CAP_LINE.exec(line.text);
    if (match?.[1] !== undefined) {
      const cap = BigInt(match[1]);
      return cap <= U64_MAX ? cap : null;
    }
  }
  return null;
}
