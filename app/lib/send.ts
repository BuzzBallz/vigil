import {
  appendTransactionMessageInstructions,
  compileTransaction,
  createTransactionMessage,
  getBase58Decoder,
  getTransactionEncoder,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import type { Address, Instruction } from "@solana/kit";
import { SolanaSignAndSendTransaction } from "@solana/wallet-standard-features";
import type { SolanaSignAndSendTransactionFeature } from "@solana/wallet-standard-features";
import type { Wallet, WalletAccount } from "@wallet-standard/base";

import { rpc } from "./chain.ts";

/** Has the wallet sign and send one transaction, and returns its signature (base58). */
export async function sendInstructions(
  wallet: Wallet,
  account: WalletAccount,
  feePayer: Address,
  instructions: readonly Instruction[],
): Promise<string> {
  const feature = wallet.features[SolanaSignAndSendTransaction] as
    SolanaSignAndSendTransactionFeature[typeof SolanaSignAndSendTransaction] | undefined;
  if (feature === undefined) {
    throw new Error(`${wallet.name} cannot sign and send transactions`);
  }
  const { value: blockhash } = await rpc().getLatestBlockhash().send();
  const message = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayer(feePayer, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(blockhash, m),
    (m) => appendTransactionMessageInstructions(instructions, m),
  );
  const [output] = await feature.signAndSendTransaction({
    account,
    chain: "solana:mainnet",
    transaction: Uint8Array.from(getTransactionEncoder().encode(compileTransaction(message))),
  });
  if (output === undefined) {
    throw new Error("the wallet returned no signature");
  }
  return getBase58Decoder().decode(output.signature);
}
