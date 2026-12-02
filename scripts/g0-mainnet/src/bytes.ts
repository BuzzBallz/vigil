/** Small byte helpers shared by the validator, the decoder and the tests. */

import type { ReadonlyUint8Array } from "@solana/kit";

type Bytes = Uint8Array | ReadonlyUint8Array;

export function hexToBytes(hex: string): Uint8Array {
  if (hex.length % 2 !== 0 || !/^[0-9a-fA-F]*$/.test(hex)) {
    throw new RangeError(`not a hex string: ${hex}`);
  }
  return Uint8Array.from(Buffer.from(hex, "hex"));
}

export function bytesToHex(bytes: Bytes): string {
  return Buffer.from(Uint8Array.from(bytes)).toString("hex");
}

export function base64ToBytes(base64: string): Uint8Array {
  return Uint8Array.from(Buffer.from(base64, "base64"));
}

export function bytesToBase64(bytes: Bytes): string {
  return Buffer.from(Uint8Array.from(bytes)).toString("base64");
}

export function bytesEqual(a: Bytes, b: Bytes): boolean {
  return a.length === b.length && a.every((byte, index) => byte === b[index]);
}

/** Lamports as a decimal SOL string with nine decimals, without floating point. */
export function formatSol(lamports: bigint): string {
  const negative = lamports < 0n;
  const absolute = negative ? -lamports : lamports;
  const whole = absolute / 1_000_000_000n;
  const fraction = (absolute % 1_000_000_000n).toString().padStart(9, "0");
  return `${negative ? "-" : ""}${whole.toString()}.${fraction}`;
}
