import {
  appendTransactionMessageInstructions,
  compileTransaction,
  compressTransactionMessageUsingAddressLookupTables,
  fetchAddressesForLookupTables,
  getBase64EncodedWireTransaction,
  createTransactionMessage,
  getBase58Decoder,
  getTransactionEncoder,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
  signature as toSignature,
} from "@solana/kit";
import type { Address, Instruction, Transaction } from "@solana/kit";
import { SolanaSignAndSendTransaction } from "@solana/wallet-standard-features";
import type { SolanaSignAndSendTransactionFeature } from "@solana/wallet-standard-features";
import type { Wallet, WalletAccount } from "@wallet-standard/base";

import { describeTransactionError } from "./activity.ts";
import { rpc } from "./chain.ts";

/** The unsigned v0 transaction, its accounts looked up in `lookupTables`. */
export async function buildTransaction(
  feePayer: Address,
  instructions: readonly Instruction[],
  lookupTables: readonly Address[] = [],
): Promise<Transaction> {
  const [{ value: blockhash }, tables] = await Promise.all([
    rpc().getLatestBlockhash().send(),
    fetchAddressesForLookupTables([...lookupTables], rpc()),
  ]);
  const message = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayer(feePayer, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(blockhash, m),
    (m) => appendTransactionMessageInstructions(instructions, m),
    (m) => compressTransactionMessageUsingAddressLookupTables(m, tables),
  );
  return compileTransaction(message);
}

/** Throws with the program's last log lines when the cluster would refuse the transaction. */
export async function checkTransaction(transaction: Transaction): Promise<void> {
  const { value } = await rpc()
    .simulateTransaction(getBase64EncodedWireTransaction(transaction), {
      encoding: "base64",
      sigVerify: false,
      replaceRecentBlockhash: true,
    })
    .send();
  if (value.err !== null) {
    throw new Error(`The simulation refused it: ${(value.logs ?? []).slice(-4).join(" | ")}`);
  }
}

/** Sent by this page and not yet seen landing, with the time each was sent. */
const inFlight = new Map<string, number>();
/** Well past a blockhash's life: a transaction not seen by then cannot land any more. */
const EXPIRY_MS = 180_000;

export function isPending(
  status: { readonly err: unknown; readonly confirmationStatus: string | null } | null,
  ageMs: number,
): boolean {
  if (status === null) {
    return ageMs < EXPIRY_MS;
  }
  return status.err === null && status.confirmationStatus === "processed";
}

/** Throws while a transaction of this page may still move the owner's balances. */
export async function assertNothingPending(): Promise<void> {
  const sent = [...inFlight];
  if (sent.length === 0) {
    return;
  }
  const { value } = await rpc()
    .getSignatureStatuses(sent.map(([signature]) => toSignature(signature)))
    .send();
  for (const [index, [signature, sentAt]] of sent.entries()) {
    if (!isPending(value[index] ?? null, Date.now() - sentAt)) {
      inFlight.delete(signature);
    }
  }
  if (inFlight.size > 0) {
    throw new Error("a transaction sent from this page is still pending, try again once it lands");
  }
}

/** Simulates, then has the wallet sign and send one transaction; returns its signature (base58). */
export async function sendInstructions(
  wallet: Wallet,
  account: WalletAccount,
  feePayer: Address,
  instructions: readonly Instruction[],
  lookupTables: readonly Address[] = [],
): Promise<string> {
  const feature = wallet.features[SolanaSignAndSendTransaction] as
    SolanaSignAndSendTransactionFeature[typeof SolanaSignAndSendTransaction] | undefined;
  if (feature === undefined) {
    throw new Error(`${wallet.name} cannot sign and send transactions`);
  }
  const transaction = await buildTransaction(feePayer, instructions, lookupTables);
  await checkTransaction(transaction);
  const [output] = await feature.signAndSendTransaction({
    account,
    chain: "solana:mainnet",
    transaction: Uint8Array.from(getTransactionEncoder().encode(transaction)),
  });
  if (output === undefined) {
    throw new Error("the wallet returned no signature");
  }
  const signature = getBase58Decoder().decode(output.signature);
  inFlight.set(signature, Date.now());
  return signature;
}

/** Throws when the transaction failed, or was not confirmed within a minute. */
export async function waitForConfirmation(signature: string): Promise<void> {
  for (let attempt = 0; attempt < 30; attempt++) {
    const { value } = await rpc()
      .getSignatureStatuses([toSignature(signature)])
      .send();
    const status = value[0];
    if (status?.err != null) {
      throw new Error(`The transaction failed on chain: ${describeTransactionError(status.err)}`);
    }
    if (status?.confirmationStatus === "confirmed" || status?.confirmationStatus === "finalized") {
      return;
    }
    await new Promise((resolve) => setTimeout(resolve, 2_000));
  }
  throw new Error(`Not confirmed after a minute, check before retrying: ${signature}`);
}
