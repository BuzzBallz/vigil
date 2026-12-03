/**
 * A thin Solana JSON-RPC client: read-only calls and `simulateTransaction`.
 *
 * It never sends a transaction: `sendTransaction` is not implemented here,
 * and the only way a transaction leaves this tool is Phoenix's
 * `send-register-ixs` endpoint. Every response is validated with zod, and
 * network errors and HTTP 429/5xx are retried with backoff.
 */

import { isAddress } from "@solana/kit";
import type { Address } from "@solana/kit";
import { z } from "zod";

import { base64ToBytes } from "./bytes.ts";
import { MAINNET_GENESIS_HASH } from "./constants.ts";
import { ResponseShapeError, RpcError, WrongClusterError } from "./errors.ts";
import { postJson } from "./http.ts";
import type { FetchLike } from "./http.ts";
import type { Logger } from "./logger.ts";
import { withRetry } from "./retry.ts";
import type { Sleep } from "./retry.ts";

export type Commitment = "processed" | "confirmed" | "finalized";

const addressSchema = z
  .string()
  .refine((value) => isAddress(value), { error: "not a base58 Solana address" });

const lamportsSchema = z
  .int()
  .nonnegative()
  .transform((value) => BigInt(value));

const contextSchema = z.looseObject({ slot: z.int().nonnegative() });

const accountSchema = z
  .looseObject({
    lamports: lamportsSchema,
    owner: addressSchema,
    data: z.tuple([z.string(), z.literal("base64")]),
    executable: z.boolean(),
  })
  .transform((account) => ({
    lamports: account.lamports,
    owner: account.owner,
    data: base64ToBytes(account.data[0]),
    executable: account.executable,
  }));

export type AccountInfo = z.infer<typeof accountSchema>;

const accountResultSchema = z.looseObject({
  context: contextSchema,
  value: accountSchema.nullable(),
});

const multipleAccountsResultSchema = z.looseObject({
  context: contextSchema,
  value: z.array(accountSchema.nullable()),
});

const latestBlockhashResultSchema = z.looseObject({
  context: contextSchema,
  value: z.looseObject({
    blockhash: z.string().min(32),
    lastValidBlockHeight: z.int().nonnegative(),
  }),
});

/**
 * One inner instruction. Depending on the node it carries either the program
 * address (`programId`) or its index in the transaction's account list.
 */
const innerInstructionSchema = z.looseObject({
  programId: z.string().optional(),
  programIdIndex: z.int().nonnegative().optional(),
});

const simulationResultSchema = z.looseObject({
  context: contextSchema,
  value: z.looseObject({
    err: z.unknown(),
    logs: z.array(z.string()).nullable(),
    accounts: z.array(accountSchema.nullable()).nullish(),
    unitsConsumed: z.int().nonnegative().nullish(),
    fee: lamportsSchema.nullish(),
    preBalances: z.array(lamportsSchema).nullish(),
    postBalances: z.array(lamportsSchema).nullish(),
    preTokenBalances: z.array(z.unknown()).nullish(),
    postTokenBalances: z.array(z.unknown()).nullish(),
    innerInstructions: z
      .array(
        z.looseObject({
          index: z.int().nonnegative(),
          instructions: z.array(innerInstructionSchema),
        }),
      )
      .nullish(),
    loadedAddresses: z
      .looseObject({ writable: z.array(z.string()), readonly: z.array(z.string()) })
      .nullish(),
    returnData: z
      .looseObject({ programId: addressSchema, data: z.tuple([z.string(), z.literal("base64")]) })
      .nullish(),
  }),
});

export interface SimulationResult {
  readonly slot: number;
  /** `null` when the simulated transaction succeeded. */
  readonly err: unknown;
  readonly logs: readonly string[];
  /** Post-simulation state of the requested accounts, in request order. */
  readonly accounts: readonly (AccountInfo | null)[];
  readonly unitsConsumed: number | undefined;
  /** The four fields below are returned by recent nodes only. */
  readonly fee: bigint | undefined;
  readonly preBalances: readonly bigint[] | undefined;
  readonly postBalances: readonly bigint[] | undefined;
  readonly tokenBalanceEntries: number | undefined;
  /** Programs invoked by CPI, as addresses or as indexes into the account list. */
  readonly innerPrograms: readonly (string | number)[] | undefined;
  readonly loadedAddressCount: number | undefined;
  /** The return data of the last instruction that set it, when there is some. */
  readonly returnData?: { readonly programId: Address; readonly data: Uint8Array } | undefined;
}

const signatureStatusesResultSchema = z.looseObject({
  context: contextSchema,
  value: z.array(
    z
      .looseObject({
        slot: z.int().nonnegative(),
        err: z.unknown(),
        confirmationStatus: z.enum(["processed", "confirmed", "finalized"]).nullish(),
      })
      .nullable(),
  ),
});

export interface SignatureStatus {
  readonly slot: number;
  readonly err: unknown;
  readonly confirmationStatus: Commitment | undefined;
}

const transactionResultSchema = z
  .looseObject({
    slot: z.int().nonnegative(),
    blockTime: z.int().nullish(),
    meta: z.looseObject({
      err: z.unknown(),
      fee: lamportsSchema,
      preBalances: z.array(lamportsSchema),
      postBalances: z.array(lamportsSchema),
      computeUnitsConsumed: z.int().nonnegative().nullish(),
    }),
    transaction: z.looseObject({
      signatures: z.array(z.string()),
      message: z.looseObject({ accountKeys: z.array(addressSchema) }),
    }),
  })
  .nullable();

export interface ConfirmedTransaction {
  readonly slot: number;
  readonly blockTime: number | undefined;
  readonly err: unknown;
  readonly fee: bigint;
  readonly accountKeys: readonly Address[];
  readonly preBalances: readonly bigint[];
  readonly postBalances: readonly bigint[];
  readonly computeUnitsConsumed: number | undefined;
}

const tokenAccountsResultSchema = z.looseObject({
  context: contextSchema,
  value: z.array(z.looseObject({ pubkey: addressSchema })),
});

const rpcEnvelopeSchema = z.looseObject({
  result: z.unknown().optional(),
  error: z
    .looseObject({ code: z.int(), message: z.string(), data: z.unknown().optional() })
    .optional(),
});

export interface SolanaRpc {
  getGenesisHash(): Promise<string>;
  getAccount(
    address: Address,
    commitment: Commitment,
  ): Promise<{ slot: number; account: AccountInfo | null }>;
  getMultipleAccounts(
    addresses: readonly Address[],
    commitment: Commitment,
  ): Promise<{ slot: number; accounts: readonly (AccountInfo | null)[] }>;
  getMinimumBalanceForRentExemption(space: number): Promise<bigint>;
  getLatestBlockhash(
    commitment: Commitment,
  ): Promise<{ blockhash: string; lastValidBlockHeight: bigint }>;
  getBlockHeight(commitment: Commitment): Promise<bigint>;
  /** Simulate without signature verification; `addresses` are returned post-simulation. */
  simulateTransaction(
    wireTransactionBase64: string,
    addresses: readonly Address[],
  ): Promise<SimulationResult>;
  getSignatureStatus(signature: string): Promise<SignatureStatus | null>;
  getTransaction(signature: string, commitment: Commitment): Promise<ConfirmedTransaction | null>;
  /** Addresses of the token accounts `owner` holds under one token program. */
  getTokenAccountsByOwner(owner: Address, tokenProgram: Address): Promise<readonly Address[]>;
}

export interface SolanaRpcOptions {
  readonly url: string;
  readonly logger: Logger;
  readonly fetch?: FetchLike;
  readonly sleep?: Sleep;
}

export function createSolanaRpc(options: SolanaRpcOptions): SolanaRpc {
  const { url, logger } = options;
  const transport = options.fetch === undefined ? {} : { fetch: options.fetch };
  const retry = options.sleep === undefined ? {} : { sleep: options.sleep };
  let nextId = 1;

  async function call<Schema extends z.ZodType>(
    method: string,
    params: readonly unknown[],
    schema: Schema,
  ): Promise<z.infer<Schema>> {
    const label = `rpc ${method}`;
    const id = nextId;
    nextId += 1;
    const raw = await withRetry(
      () => postJson(url, { jsonrpc: "2.0", id, method, params }, label, transport),
      { label, logger, ...retry },
    );
    const envelope = rpcEnvelopeSchema.safeParse(raw);
    if (!envelope.success) {
      throw new ResponseShapeError(`${label}: not a JSON-RPC response`);
    }
    if (envelope.data.error !== undefined) {
      throw new RpcError(`${label}: ${envelope.data.error.message}`, {
        code: envelope.data.error.code,
        data: envelope.data.error.data,
      });
    }
    const parsed = schema.safeParse(envelope.data.result);
    if (!parsed.success) {
      const issues = parsed.error.issues
        .map((issue) => `${issue.path.join(".")}: ${issue.message}`)
        .join("; ");
      throw new ResponseShapeError(`${label}: unexpected result shape: ${issues}`);
    }
    return parsed.data;
  }

  return {
    getGenesisHash: () => call("getGenesisHash", [], z.string().min(32)),

    async getAccount(address, commitment) {
      const result = await call(
        "getAccountInfo",
        [address, { encoding: "base64", commitment }],
        accountResultSchema,
      );
      return { slot: result.context.slot, account: result.value };
    },

    async getMultipleAccounts(addresses, commitment) {
      const result = await call(
        "getMultipleAccounts",
        [addresses, { encoding: "base64", commitment }],
        multipleAccountsResultSchema,
      );
      if (result.value.length !== addresses.length) {
        throw new ResponseShapeError(
          `rpc getMultipleAccounts: ${result.value.length} accounts returned for ${addresses.length} addresses`,
        );
      }
      return { slot: result.context.slot, accounts: result.value };
    },

    getMinimumBalanceForRentExemption: (space) =>
      call("getMinimumBalanceForRentExemption", [space], lamportsSchema),

    async getLatestBlockhash(commitment) {
      const result = await call(
        "getLatestBlockhash",
        [{ commitment }],
        latestBlockhashResultSchema,
      );
      return {
        blockhash: result.value.blockhash,
        lastValidBlockHeight: BigInt(result.value.lastValidBlockHeight),
      };
    },

    getBlockHeight: (commitment) => call("getBlockHeight", [{ commitment }], lamportsSchema),

    async simulateTransaction(wireTransactionBase64, addresses) {
      const result = await call(
        "simulateTransaction",
        [
          wireTransactionBase64,
          {
            // The onboarder's signature is added by Phoenix, so none can be verified here.
            sigVerify: false,
            replaceRecentBlockhash: true,
            commitment: "confirmed",
            encoding: "base64",
            innerInstructions: true,
            accounts: { encoding: "base64", addresses },
          },
        ],
        simulationResultSchema,
      );
      const value = result.value;
      const accounts = value.accounts ?? [];
      if (accounts.length !== addresses.length) {
        throw new ResponseShapeError(
          `rpc simulateTransaction: ${accounts.length} accounts returned for ${addresses.length} addresses`,
        );
      }
      const tokenBalanceEntries =
        value.preTokenBalances == null || value.postTokenBalances == null
          ? undefined
          : value.preTokenBalances.length + value.postTokenBalances.length;
      const innerPrograms = value.innerInstructions?.flatMap((group) =>
        group.instructions.map((instruction) => {
          const program = instruction.programId ?? instruction.programIdIndex;
          if (program === undefined) {
            throw new ResponseShapeError(
              "rpc simulateTransaction: an inner instruction names no program",
            );
          }
          return program;
        }),
      );
      return {
        slot: result.context.slot,
        err: value.err ?? null,
        logs: value.logs ?? [],
        accounts,
        unitsConsumed: value.unitsConsumed ?? undefined,
        fee: value.fee ?? undefined,
        preBalances: value.preBalances ?? undefined,
        postBalances: value.postBalances ?? undefined,
        tokenBalanceEntries,
        innerPrograms,
        loadedAddressCount:
          value.loadedAddresses == null
            ? undefined
            : value.loadedAddresses.writable.length + value.loadedAddresses.readonly.length,
        returnData:
          value.returnData == null
            ? undefined
            : {
                programId: value.returnData.programId,
                data: base64ToBytes(value.returnData.data[0]),
              },
      };
    },

    async getSignatureStatus(signature) {
      const result = await call(
        "getSignatureStatuses",
        [[signature], { searchTransactionHistory: true }],
        signatureStatusesResultSchema,
      );
      const status = result.value[0];
      if (status === undefined || status === null) {
        return null;
      }
      return {
        slot: status.slot,
        err: status.err ?? null,
        confirmationStatus: status.confirmationStatus ?? undefined,
      };
    },

    async getTransaction(signature, commitment) {
      const result = await call(
        "getTransaction",
        [signature, { encoding: "json", commitment, maxSupportedTransactionVersion: 0 }],
        transactionResultSchema,
      );
      if (result === null) {
        return null;
      }
      return {
        slot: result.slot,
        blockTime: result.blockTime ?? undefined,
        err: result.meta.err ?? null,
        fee: result.meta.fee,
        accountKeys: result.transaction.message.accountKeys,
        preBalances: result.meta.preBalances,
        postBalances: result.meta.postBalances,
        computeUnitsConsumed: result.meta.computeUnitsConsumed ?? undefined,
      };
    },

    async getTokenAccountsByOwner(owner, tokenProgram) {
      const result = await call(
        "getTokenAccountsByOwner",
        [
          owner,
          { programId: tokenProgram },
          { encoding: "base64", dataSlice: { offset: 0, length: 0 }, commitment: "confirmed" },
        ],
        tokenAccountsResultSchema,
      );
      return result.value.map((entry) => entry.pubkey);
    },
  };
}

/** Throw unless the endpoint serves Solana mainnet-beta. */
export async function assertMainnet(rpc: SolanaRpc): Promise<void> {
  const genesis = await rpc.getGenesisHash();
  if (genesis !== MAINNET_GENESIS_HASH) {
    throw new WrongClusterError(
      `SOLANA_RPC_URL is not mainnet-beta: genesis hash ${genesis}, expected ${MAINNET_GENESIS_HASH}`,
    );
  }
}
