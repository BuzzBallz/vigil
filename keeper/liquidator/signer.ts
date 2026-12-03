/**
 * The liquidator's signer, in send mode only. The key file is read once, at startup, and turned
 * into a non-extractable kit signer; neither the path's content nor the key is ever logged or put
 * in an error message.
 */

import { readFile } from "node:fs/promises";

import { createKeyPairSignerFromBytes, signTransaction } from "@solana/kit";
import type { Address, KeyPairSigner, Transaction } from "@solana/kit";

import { KeyFileError } from "./errors.ts";

/** What the run needs from a signer: its address, and a signature on a compiled transaction. */
export interface LiquidatorSigner {
  readonly address: Address;
  sign(transaction: Transaction): Promise<Transaction>;
}

export function fromKeyPairSigner(signer: KeyPairSigner): LiquidatorSigner {
  return {
    address: signer.address,
    sign: (transaction) => signTransaction([signer.keyPair], transaction),
  };
}

/** A Solana CLI key file: a JSON array of 64 bytes (secret key then public key). */
export async function loadKeyFile(path: string, expected: Address): Promise<LiquidatorSigner> {
  let text: string;
  try {
    text = await readFile(path, "utf8");
  } catch (error: unknown) {
    throw new KeyFileError("KEY_FILE_UNREADABLE", "the key file cannot be read", { cause: error });
  }
  let bytes: Uint8Array;
  try {
    const parsed: unknown = JSON.parse(text);
    if (
      !Array.isArray(parsed) ||
      parsed.length !== 64 ||
      !parsed.every((byte) => Number.isInteger(byte) && byte >= 0 && byte <= 255)
    ) {
      throw new KeyFileError("KEY_FILE_INVALID", "the key file is not a JSON array of 64 bytes");
    }
    bytes = Uint8Array.from(parsed as number[]);
  } catch (error: unknown) {
    if (error instanceof KeyFileError) {
      throw error;
    }
    // The parser's message can quote the file: the cause is not kept.
    const kind = error instanceof Error ? error.name : "NonError";
    throw new KeyFileError("KEY_FILE_INVALID", `the key file is not JSON (${kind})`);
  }
  let signer: KeyPairSigner;
  try {
    signer = await createKeyPairSignerFromBytes(bytes);
  } catch (error: unknown) {
    // The cause is not kept: a key library's error context could carry key material.
    const kind = error instanceof Error ? error.name : "NonError";
    throw new KeyFileError(
      "KEY_FILE_INVALID",
      `the key file is not a valid Ed25519 key pair (${kind})`,
    );
  } finally {
    bytes.fill(0);
  }
  if (signer.address !== expected) {
    throw new KeyFileError(
      "KEY_ADDRESS_MISMATCH",
      "the key file's address is not LIQUIDATOR_ADDRESS",
    );
  }
  return fromKeyPairSigner(signer);
}
