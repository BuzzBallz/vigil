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
  return getBase58Decoder().decode(output.signature);
}

/** Throws when the transaction failed, or was not confirmed within a minute. */
export async function waitForConfirmation(signature: string): Promise<void> {
  for (let attempt = 0; attempt < 30; attempt++) {
    const { value } = await rpc()
      .getSignatureStatuses([toSignature(signature)])
      .send();
    const status = value[0];
    if (status?.err != null) {
      throw new Error(`The transaction failed: ${signature}`);
    }
    if (status?.confirmationStatus === "confirmed" || status?.confirmationStatus === "finalized") {
      return;
    }
    await new Promise((resolve) => setTimeout(resolve, 2_000));
  }
  throw new Error(`Not confirmed after a minute, check before retrying: ${signature}`);
}
