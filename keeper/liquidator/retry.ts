/**
 * Backoff for RPC calls: attempt 1 at once, then after 1 s, 2 s, 4 s and 8 s; at most 5 attempts.
 * Every retry is logged at WARN with the error's name and code (never its message); after the last
 * attempt the call fails with an `RpcError` that keeps the last error as its cause.
 */

import type { Logger } from "pino";

import { describeError } from "../src/errors.ts";
import { RpcError } from "./errors.ts";

export const RETRY_DELAYS_MS: readonly number[] = [1_000, 2_000, 4_000, 8_000];
export const MAX_ATTEMPTS = RETRY_DELAYS_MS.length + 1;

export type Sleep = (ms: number) => Promise<void>;

export const realSleep: Sleep = (ms) =>
  new Promise((resolve) => {
    setTimeout(resolve, ms);
  });

export async function withRetry<T>(
  label: string,
  call: () => Promise<T>,
  options: { readonly log: Logger; readonly sleep?: Sleep },
): Promise<T> {
  const sleep = options.sleep ?? realSleep;
  let lastError: unknown = null;
  for (let attempt = 1; attempt <= MAX_ATTEMPTS; attempt++) {
    try {
      return await call();
    } catch (error: unknown) {
      lastError = error;
      const delay = RETRY_DELAYS_MS[attempt - 1];
      if (delay === undefined) {
        break;
      }
      options.log.warn(
        { call: label, attempt, nextAttemptInMs: delay, error: describeError(error) },
        "rpc call failed, retrying",
      );
      await sleep(delay);
    }
  }
  throw new RpcError("RPC", `${label}: failed after ${String(MAX_ATTEMPTS)} attempts`, {
    cause: lastError,
  });
}
