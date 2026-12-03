/**
 * The liquidator's view of the chain: an interface the decision code is written against (tests
 * inject a fake), and its implementation on `@solana/kit`'s JSON-RPC client.
 *
 * Every read is retried with the backoff of `retry.ts`. `sendTransaction` is sent once (the same
 * signed bytes could be re-sent safely, but the bot polls the signature instead).
 */

import {
  createSolanaRpc,
  getBase64EncodedWireTransaction,
  getSignatureFromTransaction,
} from "@solana/kit";
import type { Address, Base64EncodedWireTransaction, Signature, Transaction } from "@solana/kit";
import { MAINNET_USDC_MINT, decodePool, derivePool } from "@vigil/client";
import type { Pool } from "@vigil/client";
import type { Logger } from "pino";

import { fetchMarginAccountData, programId } from "../src/scan.ts";
import type { Lifetime, Prepared } from "./compose.ts";
import { ConfirmationError, ResponseShapeError } from "./errors.ts";
import type { AccountSnapshot, SimulationFailure, SimulationOutcome } from "./plan.ts";
import { realSleep, withRetry } from "./retry.ts";
import type { Sleep } from "./retry.ts";

export interface RawAccount {
  readonly address: Address;
  readonly data: Uint8Array;
}

export interface LandedTransaction {
  readonly slot: bigint;
  readonly feeLamports: bigint | null;
  readonly unitsConsumed: bigint | null;
  /** null: the transaction succeeded. */
  readonly failure: SimulationFailure | null;
  readonly logs: readonly string[];
}

export interface LiquidatorChain {
  readonly programId: Address;
  genesisHash(): Promise<string>;
  /** null: no pool owned by the program at its address (not deployed, or not initialised). */
  readPool(): Promise<{ readonly address: Address; readonly pool: Pool } | null>;
  /** Every margin account of the program at the current layout's size and discriminator. */
  listMarginAccounts(): Promise<readonly RawAccount[]>;
  /** null for an account that does not exist. */
  readAccounts(addresses: readonly Address[]): Promise<readonly (AccountSnapshot | null)[]>;
  latestLifetime(): Promise<Lifetime>;
  /** The current slot (confirmed), to tell whether the lookup table was extended in it. */
  currentSlot(): Promise<bigint>;
  /** Never signs. `replaceBlockhash`: the RPC substitutes a recent blockhash (no lifetime needed). */
  simulate(
    prepared: Prepared,
    watch: readonly Address[],
    options: { readonly replaceBlockhash: boolean },
  ): Promise<SimulationOutcome>;
  /** Send mode only: a signed transaction, sent once with preflight. */
  send(transaction: Transaction): Promise<Signature>;
  /** Resolves when the signature is confirmed; throws `ConfirmationError` on error or expiry. */
  confirm(signature: Signature, lastValidBlockHeight: bigint): Promise<void>;
  readTransaction(signature: Signature): Promise<LandedTransaction>;
}

/** `TransactionError` (JSON-RPC shape) → where and why. */
export function failureOf(err: unknown): SimulationFailure {
  if (typeof err === "string") {
    return { instructionIndex: null, code: null, kind: err };
  }
  if (typeof err === "object" && err !== null) {
    if ("InstructionError" in err && Array.isArray(err.InstructionError)) {
      const [index, detail] = err.InstructionError as [unknown, unknown];
      const instructionIndex =
        typeof index === "number" || typeof index === "bigint" ? Number(index) : null;
      if (typeof detail === "string") {
        return { instructionIndex, code: null, kind: detail };
      }
      if (typeof detail === "object" && detail !== null && "Custom" in detail) {
        const code = detail.Custom;
        return {
          instructionIndex,
          code: typeof code === "number" || typeof code === "bigint" ? Number(code) : null,
          kind: "Custom",
        };
      }
      const name =
        typeof detail === "object" && detail !== null ? Object.keys(detail)[0] : undefined;
      return { instructionIndex, code: null, kind: name ?? "InstructionError" };
    }
    const name = Object.keys(err)[0];
    return { instructionIndex: null, code: null, kind: name ?? "TransactionError" };
  }
  return { instructionIndex: null, code: null, kind: "TransactionError" };
}

function base64Data(data: unknown): Uint8Array {
  if (Array.isArray(data) && typeof data[0] === "string") {
    return Uint8Array.from(Buffer.from(data[0], "base64"));
  }
  throw new ResponseShapeError("SHAPE", "account data is not base64");
}

const POLL_MS = 1_000;
const MAX_POLLS = 180;

export function connect(
  rpcUrl: string,
  log: Logger,
  options: { readonly sleep?: Sleep } = {},
): LiquidatorChain {
  const rpc = createSolanaRpc(rpcUrl);
  const sleep = options.sleep ?? realSleep;
  const retried = <T>(label: string, call: () => Promise<T>): Promise<T> =>
    withRetry(label, call, { log, sleep });

  return {
    programId,
    genesisHash: () => retried("getGenesisHash", () => rpc.getGenesisHash().send()),
    async readPool() {
      const { address: poolAddress } = await derivePool(programId, MAINNET_USDC_MINT);
      const { value } = await retried("getAccountInfo pool", () =>
        rpc.getAccountInfo(poolAddress, { encoding: "base64", commitment: "confirmed" }).send(),
      );
      if (value?.owner !== programId) {
        return null;
      }
      return { address: poolAddress, pool: decodePool(base64Data(value.data)) };
    },
    async listMarginAccounts() {
      const accounts = await retried("getProgramAccounts margin", () =>
        fetchMarginAccountData(rpc),
      );
      return accounts.map((entry) => ({
        address: entry.pubkey,
        data: Uint8Array.from(entry.data),
      }));
    },
    async readAccounts(addresses) {
      if (addresses.length === 0) {
        return [];
      }
      const { value } = await retried("getMultipleAccounts", () =>
        rpc
          .getMultipleAccounts([...addresses], { encoding: "base64", commitment: "confirmed" })
          .send(),
      );
      return value.map((account) =>
        account === null
          ? null
          : { lamports: account.lamports, owner: account.owner, data: base64Data(account.data) },
      );
    },
    async latestLifetime() {
      const { value } = await retried("getLatestBlockhash", () =>
        rpc.getLatestBlockhash({ commitment: "confirmed" }).send(),
      );
      return { blockhash: value.blockhash, lastValidBlockHeight: value.lastValidBlockHeight };
    },
    currentSlot: () => retried("getSlot", () => rpc.getSlot({ commitment: "confirmed" }).send()),
    async simulate(prepared, watch, { replaceBlockhash }) {
      const wire = getBase64EncodedWireTransaction(prepared.transaction);
      const { value } = await retried(`simulateTransaction ${prepared.label}`, () =>
        rpc
          .simulateTransaction(wire, {
            encoding: "base64",
            sigVerify: false,
            replaceRecentBlockhash: replaceBlockhash,
            commitment: "confirmed",
            accounts: { addresses: [...watch], encoding: "base64" },
          })
          .send(),
      );
      return {
        failure: value.err === null ? null : failureOf(value.err),
        logs: value.logs ?? [],
        unitsConsumed: value.unitsConsumed ?? null,
        // Typed non-null when `accounts` is asked; an RPC that answers null gets an empty list.
        accounts: (Array.isArray(value.accounts as unknown) ? value.accounts : []).map((account) =>
          account === null
            ? null
            : { lamports: account.lamports, owner: account.owner, data: base64Data(account.data) },
        ),
      };
    },
    async send(transaction) {
      const wire: Base64EncodedWireTransaction = getBase64EncodedWireTransaction(transaction);
      const signature = await rpc
        .sendTransaction(wire, {
          encoding: "base64",
          skipPreflight: false,
          preflightCommitment: "confirmed",
        })
        .send();
      if (signature !== getSignatureFromTransaction(transaction)) {
        throw new ResponseShapeError("SHAPE", "sendTransaction returned another signature");
      }
      return signature;
    },
    async confirm(signature, lastValidBlockHeight) {
      for (let poll = 0; poll < MAX_POLLS; poll++) {
        const { value } = await retried("getSignatureStatuses", () =>
          rpc.getSignatureStatuses([signature]).send(),
        );
        const status = value[0] ?? null;
        if (status !== null) {
          if (status.err !== null) {
            throw new ConfirmationError(
              "LANDED_WITH_ERROR",
              `the transaction landed with ${failureOf(status.err).kind}`,
            );
          }
          if (
            status.confirmationStatus === "confirmed" ||
            status.confirmationStatus === "finalized"
          ) {
            return;
          }
        }
        const height = await retried("getBlockHeight", () =>
          rpc.getBlockHeight({ commitment: "confirmed" }).send(),
        );
        if (height > lastValidBlockHeight) {
          throw new ConfirmationError(
            "EXPIRED",
            "the blockhash expired before the transaction was confirmed",
          );
        }
        await sleep(POLL_MS);
      }
      throw new ConfirmationError("NOT_CONFIRMED", "no confirmation after 180 polls");
    },
    async readTransaction(signature) {
      for (let attempt = 0; attempt < 10; attempt++) {
        const found = await retried("getTransaction", () =>
          rpc
            .getTransaction(signature, {
              commitment: "confirmed",
              encoding: "json",
              maxSupportedTransactionVersion: 0,
            })
            .send(),
        );
        if (found !== null) {
          return {
            slot: found.slot,
            feeLamports: found.meta?.fee ?? null,
            unitsConsumed: found.meta?.computeUnitsConsumed ?? null,
            failure: found.meta?.err == null ? null : failureOf(found.meta.err),
            logs: found.meta?.logMessages ?? [],
          };
        }
        await sleep(POLL_MS);
      }
      throw new ConfirmationError("NOT_FOUND", "the confirmed transaction could not be read back");
    },
  };
}
