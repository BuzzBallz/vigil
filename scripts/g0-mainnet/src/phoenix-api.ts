/**
 * Phoenix onboarding API: the two endpoints of the no-referral path.
 *
 * - `POST /v1/exchange/build-register-ixs` only builds instructions.
 * - `POST /v1/exchange/send-register-ixs` submits a transaction: Phoenix adds
 *   its onboarder's signature and sends it. Only `register --send` calls it.
 *
 * Every response is parsed with a strict zod schema before anything else
 * looks at it. An unknown field in the build response is a refusal: this
 * tool signs nothing it does not fully recognise.
 */

import { isAddress } from "@solana/kit";
import type { Address } from "@solana/kit";
import { z } from "zod";

import {
  BUILD_REGISTER_PATH,
  MAX_POSITIONS,
  SEND_REGISTER_PATH,
  TRADER_PDA_INDEX,
  TRADER_SUBACCOUNT_INDEX,
} from "./constants.ts";
import { ResponseShapeError } from "./errors.ts";
import { postJson } from "./http.ts";
import type { FetchLike } from "./http.ts";
import type { Logger } from "./logger.ts";
import { withRetry } from "./retry.ts";
import type { Sleep } from "./retry.ts";

const addressSchema = z
  .string()
  .refine((value) => isAddress(value), { error: "not a base58 Solana address" });

const accountMetaSchema = z.strictObject({
  pubkey: addressSchema,
  isSigner: z.boolean(),
  isWritable: z.boolean(),
});

const instructionSchema = z.strictObject({
  programId: addressSchema,
  keys: z.array(accountMetaSchema),
  data: z.array(z.int().min(0).max(255)),
});

export const buildRegisterResponseSchema = z.strictObject({
  instructions: z.array(instructionSchema),
  traderPda: addressSchema,
  traderOnboarder: addressSchema,
  txFeePayer: addressSchema,
  maxPositions: z.int().nonnegative(),
  includeRegisterTrader: z.boolean(),
});

/**
 * The send response is read after the transaction left: it gates nothing, so
 * unknown fields are kept rather than refused.
 */
export const sendRegisterResponseSchema = z.looseObject({
  signature: z.string().min(1),
  traderPda: addressSchema,
  traderOnboarder: addressSchema,
  txFeePayer: addressSchema,
  maxPositions: z.int().nonnegative(),
  includeRegisterTrader: z.boolean(),
});

export type ApiAccountMeta = z.infer<typeof accountMetaSchema>;
export type ApiInstruction = z.infer<typeof instructionSchema>;
export type BuildRegisterResponse = z.infer<typeof buildRegisterResponseSchema>;
export type SendRegisterResponse = z.infer<typeof sendRegisterResponseSchema>;

export interface BuildRegisterRequest {
  readonly traderAuthority: Address;
  readonly txFeePayer: Address;
}

export interface SendRegisterRequest extends BuildRegisterRequest {
  /** Base64 wire transaction, signed by the fee payer. */
  readonly transaction: string;
}

function issuesOf(error: z.ZodError): string {
  return error.issues
    .map(
      (issue) => `${issue.path.length === 0 ? "(root)" : issue.path.join(".")}: ${issue.message}`,
    )
    .join("; ");
}

/** Parse an unknown value as a `build-register-ixs` response. */
export function parseBuildRegisterResponse(value: unknown): BuildRegisterResponse {
  const parsed = buildRegisterResponseSchema.safeParse(value);
  if (!parsed.success) {
    throw new ResponseShapeError(
      `build-register-ixs: unexpected response shape: ${issuesOf(parsed.error)}`,
    );
  }
  return parsed.data;
}

/** Parse an unknown value as a `send-register-ixs` response. */
export function parseSendRegisterResponse(value: unknown): SendRegisterResponse {
  const parsed = sendRegisterResponseSchema.safeParse(value);
  if (!parsed.success) {
    throw new ResponseShapeError(
      `send-register-ixs: unexpected response shape: ${issuesOf(parsed.error)}`,
    );
  }
  return parsed.data;
}

export interface PhoenixApiOptions {
  /** Origin of the API, e.g. `https://perp-api.phoenix.trade`. */
  readonly baseUrl: string;
  readonly logger: Logger;
  readonly fetch?: FetchLike;
  readonly sleep?: Sleep;
}

export interface PhoenixApi {
  buildRegisterIxs(request: BuildRegisterRequest): Promise<BuildRegisterResponse>;
  /**
   * Submit a signed transaction. `alreadyLanded` is called before each retry:
   * the transaction's signature is known before the request, so a request
   * that failed after Phoenix forwarded the transaction is detected on chain
   * instead of being reported as a failure.
   */
  sendRegisterIxs(
    request: SendRegisterRequest,
    alreadyLanded: () => Promise<boolean>,
  ): Promise<SendRegisterResponse | "landed-without-response">;
}

/** Marks "the retry loop stopped because the transaction is on chain". */
const LANDED: unique symbol = Symbol("landed-without-response");

export function createPhoenixApi(options: PhoenixApiOptions): PhoenixApi {
  const { baseUrl, logger } = options;
  const transport = options.fetch === undefined ? {} : { fetch: options.fetch };
  const retry = options.sleep === undefined ? {} : { sleep: options.sleep };

  return {
    async buildRegisterIxs(request): Promise<BuildRegisterResponse> {
      const body = {
        traderAuthority: request.traderAuthority,
        txFeePayer: request.txFeePayer,
        maxPositions: MAX_POSITIONS,
      };
      const raw = await withRetry(
        () => postJson(`${baseUrl}${BUILD_REGISTER_PATH}`, body, "build-register-ixs", transport),
        { label: "build-register-ixs", logger, ...retry },
      );
      return parseBuildRegisterResponse(raw);
    },

    async sendRegisterIxs(
      request,
      alreadyLanded,
    ): Promise<SendRegisterResponse | "landed-without-response"> {
      const body = {
        transaction: request.transaction,
        traderAuthority: request.traderAuthority,
        txFeePayer: request.txFeePayer,
        maxPositions: MAX_POSITIONS,
        traderPdaIndex: TRADER_PDA_INDEX,
        traderSubaccountIndex: TRADER_SUBACCOUNT_INDEX,
      };
      const raw = await withRetry<unknown>(
        () => postJson(`${baseUrl}${SEND_REGISTER_PATH}`, body, "send-register-ixs", transport),
        {
          label: "send-register-ixs",
          logger,
          ...retry,
          beforeRetry: async () =>
            (await alreadyLanded()) ? { settled: true, value: LANDED } : null,
        },
      );
      return raw === LANDED ? "landed-without-response" : parseSendRegisterResponse(raw);
    },
  };
}
