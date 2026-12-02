/**
 * The signing path, executed for real with a throwaway key.
 *
 * The key is generated in memory by this test, written to a temporary file in
 * the `solana-keygen` format, loaded through the production loader and used to
 * sign the allowlisted registration transaction. It never holds funds and its
 * file is deleted when the tests end.
 *
 * The signature is then checked with WebCrypto on the raw wire bytes,
 * independently of `@solana/kit`: this is what Phoenix's endpoint receives.
 */

import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { getAddressDecoder, getBase58Decoder } from "@solana/kit";
import type { Address } from "@solana/kit";
import { afterAll, describe, expect, it } from "vitest";

import { base64ToBytes, bytesEqual } from "../src/bytes.ts";
import { PHOENIX_ONBOARDER } from "../src/constants.ts";
import { KeypairError } from "../src/errors.ts";
import { loadFeePayerSigner } from "../src/keypair.ts";
import { createSilentLogger } from "../src/logger.ts";
import { deriveTraderAccount } from "../src/pda.ts";
import { expectedRegisterInstructions } from "../src/register-instructions.ts";
import type { RegistrationParties } from "../src/register-instructions.ts";
import { assembleRegisterTransaction } from "../src/transaction.ts";
import { decodeWire, syntheticAddress } from "./helpers.ts";

const SIGNATURE_BYTES = 64;

const logger = createSilentLogger();
const directory = mkdtempSync(join(tmpdir(), "g0-keypair-signing-test-"));
afterAll(() => {
  rmSync(directory, { recursive: true, force: true });
});

interface ThrowawayKey {
  readonly address: Address;
  readonly publicKey: CryptoKey;
  /** Path of a `solana-keygen` style file: a JSON array of seed then public key. */
  readonly path: string;
}

async function throwawayKey(name: string): Promise<ThrowawayKey> {
  const generated = await crypto.subtle.generateKey("Ed25519", true, ["sign", "verify"]);
  if (!("publicKey" in generated)) {
    throw new Error("test setup: expected an ed25519 key pair");
  }
  const pair = generated;
  const publicRaw = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
  // A PKCS#8 ed25519 private key ends with its 32-byte seed.
  const pkcs8 = new Uint8Array(await crypto.subtle.exportKey("pkcs8", pair.privateKey));
  const seed = pkcs8.slice(-32);
  const path = join(directory, name);
  writeFileSync(path, JSON.stringify([...seed, ...publicRaw]), { mode: 0o600 });
  return { address: getAddressDecoder().decode(publicRaw), publicKey: pair.publicKey, path };
}

const key = await throwawayKey("fee-payer.json");
const authority = syntheticAddress(0x21);
const parties: RegistrationParties = {
  feePayer: key.address,
  authority,
  traderAccount: (await deriveTraderAccount(authority)).address,
};
const lifetime = {
  blockhash: "4uhcVJyU9pJkvQyS88uRDiswHXSCkY3zQawwpjk2NsNY",
  lastValidBlockHeight: 454_380_555n,
};
const assembled = assembleRegisterTransaction(
  expectedRegisterInstructions(parties),
  parties,
  lifetime,
);

describe("loadFeePayerSigner with a real key", () => {
  it("loads the key of the expected fee payer", async () => {
    const signer = await loadFeePayerSigner(key.path, key.address, logger);
    expect(signer.address).toBe(key.address);
  });

  it("signs the registration as fee payer and leaves the onboarder's slot empty", async () => {
    const signer = await loadFeePayerSigner(key.path, key.address, logger);
    const signed = await signer.sign(assembled.transaction);

    // Wire layout: signature count, then one 64-byte slot per required signer, then the message.
    const wire = base64ToBytes(signed.wireBase64);
    expect(wire[0]).toBe(2);
    const feePayerSignature = wire.slice(1, 1 + SIGNATURE_BYTES);
    const onboarderSlot = wire.slice(1 + SIGNATURE_BYTES, 1 + 2 * SIGNATURE_BYTES);
    const message = wire.slice(1 + 2 * SIGNATURE_BYTES);

    expect(bytesEqual(message, Uint8Array.from(assembled.transaction.messageBytes))).toBe(true);
    expect(onboarderSlot.every((byte) => byte === 0)).toBe(true);
    expect(feePayerSignature.some((byte) => byte !== 0)).toBe(true);

    // The signature is valid for the message, checked without @solana/kit.
    expect(await crypto.subtle.verify("Ed25519", key.publicKey, feePayerSignature, message)).toBe(
      true,
    );
    // The signature reported to the caller is the one on the wire.
    expect(signed.signature).toBe(getBase58Decoder().decode(feePayerSignature));

    // The first two accounts of the message are the two signers, fee payer first.
    const decoded = decodeWire(signed.wireBase64);
    expect(decoded.signatureCount).toBe(2);
    expect(decoded.accounts.slice(0, 2)).toEqual([key.address, PHOENIX_ONBOARDER]);
    expect(decoded.instructions).toHaveLength(2);
  });

  it("produces a signature that does not verify for another message", async () => {
    const signer = await loadFeePayerSigner(key.path, key.address, logger);
    const signed = await signer.sign(assembled.transaction);
    const wire = base64ToBytes(signed.wireBase64);
    const feePayerSignature = wire.slice(1, 1 + SIGNATURE_BYTES);
    const otherMessage = wire.slice(1 + 2 * SIGNATURE_BYTES);
    const last = otherMessage.length - 1;
    otherMessage[last] = (otherMessage[last] ?? 0) ^ 0x01;
    expect(
      await crypto.subtle.verify("Ed25519", key.publicKey, feePayerSignature, otherMessage),
    ).toBe(false);
  });

  it("refuses a valid key that is not the fee payer's, naming addresses and no bytes", async () => {
    const other = await throwawayKey("someone-else.json");
    let caught: unknown;
    try {
      await loadFeePayerSigner(other.path, key.address, logger);
    } catch (error: unknown) {
      caught = error;
    }
    expect(caught).toBeInstanceOf(KeypairError);
    const message = (caught as KeypairError).message;
    expect(message).toContain(other.address);
    expect(message).toContain(key.address);
    expect(message).not.toContain(directory);
  });

  it("refuses a file whose public half does not match its seed", async () => {
    const other = await throwawayKey("mismatch-source.json");
    const mismatched = join(directory, "mismatched.json");
    // Seed of one throwaway key, public half of another.
    const seedOfKey = JSON.parse(readFileSync(key.path, "utf8")) as number[];
    const publicOfOther = JSON.parse(readFileSync(other.path, "utf8")) as number[];
    writeFileSync(
      mismatched,
      JSON.stringify([...seedOfKey.slice(0, 32), ...publicOfOther.slice(32)]),
      { mode: 0o600 },
    );
    await expect(loadFeePayerSigner(mismatched, key.address, logger)).rejects.toBeInstanceOf(
      KeypairError,
    );
  });
});
