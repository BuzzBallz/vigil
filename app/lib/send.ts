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
