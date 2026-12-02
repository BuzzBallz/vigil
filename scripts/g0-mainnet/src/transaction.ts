/**
 * Assemble the registration transaction and prove, on the very bytes that
 * will be signed, that it is the validated one.
 *
 * `assertCompiledTransactionIsExpected` does not trust the assembly: it
 * decodes the compiled message again and checks every account, every
 * privilege, every instruction and every data byte against the allowlist.
 */

import { createHash } from "node:crypto";

import {
  appendTransactionMessageInstructions,
  blockhash as toBlockhash,
  compileTransaction,
  createTransactionMessage,
  getBase64EncodedWireTransaction,
  getCompiledTransactionMessageDecoder,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import type { Address, Transaction } from "@solana/kit";

import { bytesEqual, bytesToHex } from "./bytes.ts";
import { EXPECTED_SIGNATURE_COUNT, PHOENIX_ONBOARDER } from "./constants.ts";
import { TransactionMismatchError } from "./errors.ts";
import { expectedRegisterInstructions, toKitInstruction } from "./register-instructions.ts";
import type { PlainInstruction, RegistrationParties } from "./register-instructions.ts";

export interface Lifetime {
  readonly blockhash: string;
  readonly lastValidBlockHeight: bigint;
}

export interface AssembledTransaction {
  /** Compiled, unsigned. */
  readonly transaction: Transaction;
  /** Accounts of the message, in message order (the fee payer first). */
  readonly staticAccounts: readonly Address[];
  readonly lifetime: Lifetime;
  /** SHA-256 of the message bytes: identifies exactly what is signed. */
  readonly messageSha256: string;
}

/** A version 0 message with our fee payer, the given blockhash and the two instructions. */
export function assembleRegisterTransaction(
  instructions: readonly PlainInstruction[],
  parties: RegistrationParties,
  lifetime: Lifetime,
): AssembledTransaction {
  const message = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayer(parties.feePayer, m),
    (m) =>
      setTransactionMessageLifetimeUsingBlockhash(
        {
          blockhash: toBlockhash(lifetime.blockhash),
          lastValidBlockHeight: lifetime.lastValidBlockHeight,
        },
        m,
      ),
    (m) => appendTransactionMessageInstructions(instructions.map(toKitInstruction), m),
  );
  const transaction = compileTransaction(message);
  const staticAccounts = assertCompiledTransactionIsExpected(transaction, parties, lifetime);
  return {
    transaction,
    staticAccounts,
    lifetime,
    messageSha256: createHash("sha256")
      .update(Uint8Array.from(transaction.messageBytes))
      .digest("hex"),
  };
}

function sameSet(a: readonly string[], b: readonly string[]): boolean {
  return a.length === b.length && new Set(a).size === a.length && a.every((x) => b.includes(x));
}

/**
 * Decode the compiled message and require it to be exactly the allowlisted
 * transaction for `parties`. Returns the message's account list.
 */
export function assertCompiledTransactionIsExpected(
  transaction: Transaction,
  parties: RegistrationParties,
  lifetime: Lifetime,
): readonly Address[] {
  const expected = expectedRegisterInstructions(parties);
  const mismatch = (what: string): TransactionMismatchError =>
    new TransactionMismatchError(`compiled transaction is not the validated one: ${what}`);

  // Who must sign.
  const signers = Object.keys(transaction.signatures);
  if (
    signers.length !== EXPECTED_SIGNATURE_COUNT ||
    signers[0] !== parties.feePayer ||
    signers[1] !== PHOENIX_ONBOARDER
  ) {
    throw mismatch(
      `required signers are [${signers.join(", ")}], expected [${parties.feePayer}, ${PHOENIX_ONBOARDER}]`,
    );
  }

  const message = getCompiledTransactionMessageDecoder().decode(transaction.messageBytes);
  if (message.version !== 0) {
    throw mismatch(`message version is ${String(message.version)}, expected 0`);
  }
  if ("addressTableLookups" in message && message.addressTableLookups.length > 0) {
    throw mismatch("the message loads accounts from address lookup tables");
  }
  if (message.lifetimeToken !== lifetime.blockhash) {
    throw mismatch(`recent blockhash is ${message.lifetimeToken}, expected ${lifetime.blockhash}`);
  }

  // Privileges, read from the header exactly as a validator reads them.
  const accounts = message.staticAccounts;
  const { numSignerAccounts, numReadonlySignerAccounts, numReadonlyNonSignerAccounts } =
    message.header;
  if (numSignerAccounts !== EXPECTED_SIGNATURE_COUNT || numReadonlySignerAccounts !== 1) {
    throw mismatch(
      `header declares ${numSignerAccounts} signers of which ${numReadonlySignerAccounts} read-only, expected 2 and 1`,
    );
  }
  if (accounts[0] !== parties.feePayer) {
    throw mismatch(`account 0 (fee payer, writable signer) is ${String(accounts[0])}`);
  }
  if (accounts[1] !== PHOENIX_ONBOARDER) {
    throw mismatch(`account 1 (read-only signer) is ${String(accounts[1])}`);
  }
  const firstReadonly = accounts.length - numReadonlyNonSignerAccounts;
  const writableNonSigners = accounts.slice(numSignerAccounts, firstReadonly);
  const readonlyNonSigners = accounts.slice(firstReadonly);
  const expectedKeys = expected.flatMap((instruction) => instruction.keys);
  const expectedWritable = [
    ...new Set(expectedKeys.filter((k) => !k.isSigner && k.isWritable).map((k) => k.pubkey)),
  ];
  const expectedReadonly = [
    ...new Set(expectedKeys.filter((k) => !k.isSigner && !k.isWritable).map((k) => k.pubkey)),
  ];
  if (!sameSet(writableNonSigners, expectedWritable)) {
    throw mismatch(
      `writable accounts are [${writableNonSigners.join(", ")}], expected [${expectedWritable.join(", ")}]`,
    );
  }
  if (!sameSet(readonlyNonSigners, expectedReadonly)) {
    throw mismatch(
      `read-only accounts are [${readonlyNonSigners.join(", ")}], expected [${expectedReadonly.join(", ")}]`,
    );
  }

  // Instructions, account by account and byte by byte.
  if (message.instructions.length !== expected.length) {
    throw mismatch(`${message.instructions.length} instructions, expected ${expected.length}`);
  }
  expected.forEach((want, index) => {
    const got = message.instructions[index];
    if (got === undefined) {
      throw mismatch(`instruction ${index} is missing`);
    }
    if (accounts[got.programAddressIndex] !== want.programId) {
      throw mismatch(`instruction ${index} targets ${String(accounts[got.programAddressIndex])}`);
    }
    const gotAccounts = (got.accountIndices ?? []).map((i) => accounts[i]);
    const wantAccounts = want.keys.map((k) => k.pubkey);
    if (
      gotAccounts.length !== wantAccounts.length ||
      gotAccounts.some((address, i) => address !== wantAccounts[i])
    ) {
      throw mismatch(
        `instruction ${index} (${want.name}) accounts are [${gotAccounts.join(", ")}]`,
      );
    }
    const gotData = Uint8Array.from(got.data ?? []);
    if (!bytesEqual(gotData, want.data)) {
      throw mismatch(`instruction ${index} (${want.name}) data is ${bytesToHex(gotData)}`);
    }
  });

  return accounts;
}

/** Base64 wire form. Missing signatures are encoded as zeros, which is what simulation needs. */
export function wireBase64(transaction: Transaction): string {
  return getBase64EncodedWireTransaction(transaction);
}
