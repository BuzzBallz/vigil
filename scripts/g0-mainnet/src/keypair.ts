/**
 * The fee payer's key. Loaded only by `register --send`, at the last moment.
 *
 * The file is a `solana-keygen` keypair: a JSON array of 64 bytes. Its
 * content is never logged, never printed and never placed in an error: the
 * errors below name the problem, not the bytes. Once imported, the private
 * key is a non-extractable WebCrypto key and the byte array is zeroed.
 */

import { readFileSync, statSync } from "node:fs";

import {
  createKeyPairSignerFromBytes,
  getSignatureFromTransaction,
  partiallySignTransaction,
} from "@solana/kit";
import type { Address, KeyPairSigner, Transaction } from "@solana/kit";
import { z } from "zod";

import { bytesEqual } from "./bytes.ts";
import { PHOENIX_ONBOARDER } from "./constants.ts";
import { KeypairError, TransactionMismatchError } from "./errors.ts";
import type { Logger } from "./logger.ts";
import { wireBase64 } from "./transaction.ts";

const keypairFileSchema = z.array(z.int().min(0).max(255)).length(64);

export interface SignedRegistration {
  /** Base64 wire transaction carrying the fee payer's signature only. */
  readonly wireBase64: string;
  /** The transaction's signature (the fee payer's), known before anything is sent. */
  readonly signature: string;
}

/** Signs the registration transaction as fee payer. */
export interface FeePayerSigner {
  readonly address: Address;
  sign(transaction: Transaction): Promise<SignedRegistration>;
}

/**
 * Read a `solana-keygen` keypair file and import it as a non-extractable
 * signer. `label` names the file's origin in errors (an environment variable
 * or a command-line option); nothing read from the file ever reaches an error,
 * a log line or the output. The byte arrays are zeroed once imported.
 */
export async function readKeyPairSigner(
  path: string,
  label: string,
  logger: Logger,
): Promise<KeyPairSigner> {
  let text: string;
  try {
    const stats = statSync(path);
    if (!stats.isFile()) {
      throw new KeypairError(`${label} is not a regular file`);
    }
    if ((stats.mode & 0o077) !== 0) {
      logger.warn(
        { mode: (stats.mode & 0o777).toString(8) },
        "the keypair file is readable by other users of this machine; chmod 600 it",
      );
    }
    text = readFileSync(path, "utf8");
  } catch (error: unknown) {
    if (error instanceof KeypairError) {
      throw error;
    }
    const code =
      error instanceof Error && "code" in error && typeof error.code === "string"
        ? error.code
        : "unknown error";
    // The cause is not attached: nothing read from or about the file content may leak.
    throw new KeypairError(`cannot read the keypair file at ${label} (${code})`);
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(text) as unknown;
  } catch {
    // JSON.parse quotes part of its input in its message, so the error is deliberately dropped.
    throw new KeypairError("the keypair file is not JSON (expected an array of 64 bytes)");
  }
  const bytes = keypairFileSchema.safeParse(parsed);
  if (!bytes.success) {
    throw new KeypairError("the keypair file is not a JSON array of 64 byte values");
  }

  const secret = Uint8Array.from(bytes.data);
  try {
    return await createKeyPairSignerFromBytes(secret);
  } catch {
    throw new KeypairError(
      "the keypair file does not hold a valid ed25519 keypair (public and private halves disagree)",
    );
  } finally {
    secret.fill(0);
    bytes.data.fill(0);
  }
}

/**
 * Read the keypair file and return a signer for it.
 *
 * Throws `KeypairError` unless the file holds exactly the key of
 * `expectedFeePayer`: a transaction validated and simulated for one fee payer
 * is never signed by another key.
 */
export async function loadFeePayerSigner(
  path: string,
  expectedFeePayer: Address,
  logger: Logger,
): Promise<FeePayerSigner> {
  const signer = await readKeyPairSigner(path, "WALLET_KEYPAIR_PATH", logger);

  if (signer.address !== expectedFeePayer) {
    throw new KeypairError(
      `the keypair at WALLET_KEYPAIR_PATH is the key of ${signer.address}, but the fee payer of this run is ${expectedFeePayer}`,
    );
  }
  logger.info({ feePayer: signer.address }, "fee payer keypair loaded");

  return {
    address: signer.address,
    async sign(transaction): Promise<SignedRegistration> {
      const signed = await partiallySignTransaction([signer.keyPair], transaction);
      if (!bytesEqual(signed.messageBytes, transaction.messageBytes)) {
        throw new TransactionMismatchError("signing changed the message bytes");
      }
      const signers = Object.keys(signed.signatures);
      if (
        signers.length !== 2 ||
        signers[0] !== signer.address ||
        signers[1] !== PHOENIX_ONBOARDER
      ) {
        throw new TransactionMismatchError("signing changed the list of required signers");
      }
      if (signed.signatures[signer.address] == null) {
        throw new TransactionMismatchError("the fee payer's signature is missing after signing");
      }
      if (signed.signatures[PHOENIX_ONBOARDER] != null) {
        throw new TransactionMismatchError("the onboarder's signature slot is not empty");
      }
      return {
        wireBase64: wireBase64(signed),
        signature: getSignatureFromTransaction(signed),
      };
    },
  };
}
