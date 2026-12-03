/**
 * Sign with the owner's key, send, and wait for the chain's answer. Reached
 * only by `--send`; every caller has simulated the same message first.
 */

import { getSignatureFromTransaction, signTransaction } from "@solana/kit";
import type { Address, KeyPairSigner, Transaction } from "@solana/kit";

import { bytesEqual } from "../bytes.ts";
import {
  ConfirmationError,
  describeError,
  KeypairError,
  TransactionMismatchError,
} from "../errors.ts";
import type { Logger } from "../logger.ts";
import type { Sleep } from "../retry.ts";
import type { Commitment, ConfirmedTransaction, SolanaRpc } from "../rpc.ts";
import { wireBase64 } from "../transaction.ts";
import type { ChainWriter } from "./chain.ts";

export const POLL_INTERVAL_MS = 2000;
export const CONFIRMATION_TIMEOUT_MS = 120_000;
const TRANSACTION_FETCH_TIMEOUT_MS = 30_000;

export interface SentTransaction {
  readonly signature: string;
  readonly confirmationStatus: Commitment;
  readonly transaction: ConfirmedTransaction;
}

export interface SendDeps {
  readonly rpc: SolanaRpc;
  readonly writer: ChainWriter;
  readonly logger: Logger;
  readonly sleep: Sleep;
  readonly now: () => Date;
}

/** Throw unless `signer` is the owner's key. */
export function assertSignerIs(signer: KeyPairSigner, owner: Address): void {
  if (signer.address !== owner) {
    throw new KeypairError(
      `the keypair given is the key of ${signer.address}, but the owner of this transaction is ${owner}`,
    );
  }
}

/** Sign as the only signer; refuse if signing changed the message or left a slot empty. */
export async function signAsOwner(
  signer: KeyPairSigner,
  transaction: Transaction,
): Promise<{ wire: string; signature: string }> {
  const signers = Object.keys(transaction.signatures);
  if (signers.length !== 1 || signers[0] !== signer.address) {
    throw new TransactionMismatchError(
      `the transaction needs the signatures of [${signers.join(", ")}]; only ${signer.address} signs here`,
    );
  }
  const signed = await signTransaction([signer.keyPair], transaction);
  if (!bytesEqual(signed.messageBytes, transaction.messageBytes)) {
    throw new TransactionMismatchError("signing changed the message bytes");
  }
  return { wire: wireBase64(signed), signature: getSignatureFromTransaction(signed) };
}

/** Send once, then poll until confirmed, failed or expired; read the confirmed transaction back. */
export async function sendAndConfirm(
  deps: SendDeps,
  signed: { wire: string; signature: string },
  lastValidBlockHeight: bigint,
): Promise<SentTransaction> {
  const { rpc, writer, logger, sleep } = deps;
  try {
    const returned = await writer.sendTransaction(signed.wire);
    if (returned !== signed.signature) {
      logger.error(
        { ours: signed.signature, theirs: returned },
        "the RPC returned another signature",
      );
    }
  } catch (error: unknown) {
    // The node may have forwarded it anyway: the chain decides, by the signature.
    logger.error(
      { reason: describeError(error) },
      "sendTransaction failed; checking the signature",
    );
    if ((await rpc.getSignatureStatus(signed.signature)) === null) {
      throw error;
    }
  }
  const deadline = deps.now().getTime() + CONFIRMATION_TIMEOUT_MS;
  let confirmationStatus: Commitment | undefined;
  for (;;) {
    const status = await rpc.getSignatureStatus(signed.signature);
    if (status !== null) {
      if (status.err !== null) {
        throw new ConfirmationError(
          `the transaction ${signed.signature} failed on chain (only its fee was spent): ${JSON.stringify(status.err)}`,
        );
      }
      if (status.confirmationStatus === "confirmed" || status.confirmationStatus === "finalized") {
        confirmationStatus = status.confirmationStatus;
        break;
      }
    } else if ((await rpc.getBlockHeight("confirmed")) > lastValidBlockHeight) {
      if ((await rpc.getSignatureStatus(signed.signature)) === null) {
        throw new ConfirmationError(
          "the blockhash expired and the transaction never appeared on chain: it was not executed, nothing was spent",
        );
      }
      continue;
    }
    if (deps.now().getTime() > deadline) {
      throw new ConfirmationError(
        `no confirmation after ${CONFIRMATION_TIMEOUT_MS / 1000} s; look up ${signed.signature} before doing anything else`,
      );
    }
    await sleep(POLL_INTERVAL_MS);
  }
  const fetchDeadline = deps.now().getTime() + TRANSACTION_FETCH_TIMEOUT_MS;
  for (;;) {
    const transaction = await rpc.getTransaction(signed.signature, "confirmed");
    if (transaction !== null) {
      if (transaction.err !== null) {
        throw new ConfirmationError(
          `the transaction failed on chain: ${JSON.stringify(transaction.err)}`,
        );
      }
      return { signature: signed.signature, confirmationStatus, transaction };
    }
    if (deps.now().getTime() > fetchDeadline) {
      throw new ConfirmationError(
        `the RPC does not serve the confirmed transaction ${signed.signature} yet; look it up before going on`,
      );
    }
    await sleep(POLL_INTERVAL_MS);
  }
}
