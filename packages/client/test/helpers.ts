import { getAddressDecoder } from "@solana/kit";
import type { Address } from "@solana/kit";

const addressDecoder = getAddressDecoder();

/** A synthetic address: 32 identical bytes. */
export const key = (fill: number): Address => addressDecoder.decode(new Uint8Array(32).fill(fill));

/** Builds account bytes field by field, little-endian, with explicit sizes. */
export class Writer {
  readonly #parts: number[] = [];

  raw(bytes: ArrayLike<number>): this {
    this.#parts.push(...Array.from(bytes));
    return this;
  }

  uint(value: bigint | number, size: number): this {
    let rest = BigInt(value);
    for (let i = 0; i < size; i++) {
      this.#parts.push(Number(rest & 0xffn));
      rest >>= 8n;
    }
    return this;
  }

  int64(value: bigint): this {
    return this.uint(BigInt.asUintN(64, value), 8);
  }

  pubkey(fill: number): this {
    return this.raw(new Uint8Array(32).fill(fill));
  }

  /** Zero padding up to a total length. */
  padTo(length: number): Uint8Array {
    while (this.#parts.length < length) {
      this.#parts.push(0);
    }
    return Uint8Array.from(this.#parts);
  }

  get length(): number {
    return this.#parts.length;
  }
}
