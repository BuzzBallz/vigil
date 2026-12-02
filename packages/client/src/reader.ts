import { getAddressDecoder } from "@solana/kit";
import type { Address, ReadonlyUint8Array } from "@solana/kit";

import { bytesEqual } from "../../../scripts/g0-mainnet/src/bytes.ts";

const addressDecoder = getAddressDecoder();

/** Sequential little-endian reader, in the order Borsh wrote the fields. */
export class Reader {
  readonly #bytes: Uint8Array;
  readonly #view: DataView;
  #offset = 0;

  constructor(bytes: ReadonlyUint8Array) {
    this.#bytes = Uint8Array.from(bytes);
    this.#view = new DataView(this.#bytes.buffer);
  }

  get offset(): number {
    return this.#offset;
  }

  #take(length: number): number {
    const start = this.#offset;
    if (start + length > this.#bytes.length) {
      throw new RangeError(`read of ${String(length)} bytes at ${String(start)} is past the end`);
    }
    this.#offset += length;
    return start;
  }

  u8(): number {
    return this.#view.getUint8(this.#take(1));
  }

  u16(): number {
    return this.#view.getUint16(this.#take(2), true);
  }

  u32(): number {
    return this.#view.getUint32(this.#take(4), true);
  }

  u64(): bigint {
    return this.#view.getBigUint64(this.#take(8), true);
  }

  i64(): bigint {
    return this.#view.getBigInt64(this.#take(8), true);
  }

  u128(): bigint {
    const low = this.#view.getBigUint64(this.#take(16), true);
    return low + (this.#view.getBigUint64(this.#offset - 8, true) << 64n);
  }

  bool(): boolean {
    const value = this.u8();
    if (value > 1) {
      throw new RangeError(`not a bool: ${String(value)}`);
    }
    return value === 1;
  }

  bytes(length: number): Uint8Array {
    const start = this.#take(length);
    return this.#bytes.slice(start, start + length);
  }

  pubkey(): Address {
    return addressDecoder.decode(this.bytes(32));
  }
}

/** Checks the length and the 8-byte discriminator, and returns a reader after the latter. */
export function openAccount(
  data: ReadonlyUint8Array,
  name: string,
  discriminator: Uint8Array,
  length: number,
): Reader {
  if (data.length !== length) {
    throw new RangeError(`${name}: expected ${String(length)} bytes, got ${String(data.length)}`);
  }
  const reader = new Reader(data);
  if (!bytesEqual(reader.bytes(8), discriminator)) {
    throw new RangeError(`${name}: wrong account discriminator`);
  }
  return reader;
}
