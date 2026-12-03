/**
 * The quote service over HTTP: `GET /quote`, then `POST /swap-instructions`.
 *
 * What leaves this process: the two mints, the amount, the slippage, the
 * account hint, and (for the instructions) the quote and the owner's public
 * key, which the service needs to name the owner's token accounts. No other
 * address, no key, no RPC URL. Network errors and HTTP 429/5xx are retried
 * with backoff (`retry.ts`); every answer is parsed by `route.ts`.
 */

import type { Address } from "@solana/kit";

import { getJson, postJson } from "../http.ts";
import type { FetchLike } from "../http.ts";
import type { Logger } from "../logger.ts";
import { withRetry } from "../retry.ts";
import type { Sleep } from "../retry.ts";
import { parseQuote, parseSwapInstructions } from "./route.ts";
import type { Quote, SwapInstructions } from "./route.ts";

export interface QuoteRequest {
  readonly inputMint: Address;
  readonly outputMint: Address;
  /** Raw units of the input mint. */
  readonly amount: bigint;
  readonly slippageBps: number;
  /** A hint only: the service may return more (measured on 3 Dec 2026); the composition counts. */
  readonly maxAccounts: number;
}

export interface QuoteClient {
  quote(request: QuoteRequest): Promise<Quote>;
  swapInstructions(quote: Quote, owner: Address): Promise<SwapInstructions>;
}

export interface QuoteClientOptions {
  /** e.g. `https://lite-api.jup.ag/swap/v1`, without a trailing slash. */
  readonly baseUrl: string;
  readonly logger: Logger;
  readonly fetch?: FetchLike;
  readonly sleep?: Sleep;
}

/** The query string of `/quote`: exact in, intermediate tokens restricted, no fee. */
export function quoteQuery(request: QuoteRequest): string {
  const params = new URLSearchParams({
    inputMint: request.inputMint,
    outputMint: request.outputMint,
    amount: request.amount.toString(),
    slippageBps: request.slippageBps.toString(),
    swapMode: "ExactIn",
    restrictIntermediateTokens: "true",
    maxAccounts: request.maxAccounts.toString(),
  });
  return params.toString();
}

/** The body of `/swap-instructions`: no SOL wrapping, no dynamic slippage, no priority fee. */
export function swapInstructionsBody(quote: Quote, owner: Address): Record<string, unknown> {
  return {
    quoteResponse: quote.raw,
    userPublicKey: owner,
    wrapAndUnwrapSol: false,
    dynamicSlippage: false,
    dynamicComputeUnitLimit: false,
  };
}

export function createQuoteClient(options: QuoteClientOptions): QuoteClient {
  const transport = options.fetch === undefined ? {} : { fetch: options.fetch };
  const retry = options.sleep === undefined ? {} : { sleep: options.sleep };
  const base = options.baseUrl.replace(/\/+$/, "");
  return {
    async quote(request) {
      const label = "quote service /quote";
      const raw = await withRetry(
        () => getJson(`${base}/quote?${quoteQuery(request)}`, label, transport),
        { label, logger: options.logger, ...retry },
      );
      return parseQuote(raw);
    },
    async swapInstructions(quote, owner) {
      const label = "quote service /swap-instructions";
      const raw = await withRetry(
        () =>
          postJson(
            `${base}/swap-instructions`,
            swapInstructionsBody(quote, owner),
            label,
            transport,
          ),
        { label, logger: options.logger, ...retry },
      );
      return parseSwapInstructions(raw);
    },
  };
}
