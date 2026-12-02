/**
 * Retry with exponential backoff, for network errors and HTTP 429/5xx only.
 *
 * Attempt 1 is immediate; the waits before attempts 2 to 5 are 1 s, 2 s, 4 s
 * and 8 s. After the fifth failure the last error is thrown. Every retry is
 * logged with its reason.
 */

import { describeError, HttpError, NetworkError } from "./errors.ts";
import type { Logger } from "./logger.ts";

export const RETRY_DELAYS_MS: readonly number[] = [1000, 2000, 4000, 8000];
export const MAX_ATTEMPTS = RETRY_DELAYS_MS.length + 1;
/** A server-sent `Retry-After` is honoured up to this bound, never beyond. */
export const MAX_RETRY_AFTER_MS = 30_000;

export type Sleep = (milliseconds: number) => Promise<void>;

export const realSleep: Sleep = (milliseconds) =>
  new Promise((resolve) => {
    setTimeout(resolve, milliseconds);
  });

/** Network failures, HTTP 429 and HTTP 5xx. Nothing else is retried. */
export function isRetryable(error: unknown): boolean {
  if (error instanceof NetworkError) {
    return true;
  }
  if (error instanceof HttpError) {
    return error.status === 429 || error.status >= 500;
  }
  return false;
}

export interface RetryOptions<T> {
  /** What is being attempted, for the log line. */
  readonly label: string;
  readonly logger: Logger;
  readonly sleep?: Sleep;
  /**
   * Called before each retry. Returning a value stops the retries and makes
   * `withRetry` resolve with it: used when a failed request may nevertheless
   * have had its effect.
   */
  readonly beforeRetry?: () => Promise<{ readonly settled: true; readonly value: T } | null>;
}

export async function withRetry<T>(
  operation: () => Promise<T>,
  options: RetryOptions<T>,
): Promise<T> {
  const sleep = options.sleep ?? realSleep;
  for (let attempt = 1; ; attempt += 1) {
    try {
      return await operation();
    } catch (error: unknown) {
      const delay = RETRY_DELAYS_MS[attempt - 1];
      if (!isRetryable(error) || delay === undefined) {
        if (isRetryable(error)) {
          options.logger.error(
            { label: options.label, attempts: attempt, reason: describeError(error) },
            "giving up after the last retry",
          );
        }
        throw error;
      }
      const retryAfter =
        error instanceof HttpError && error.retryAfterMs !== undefined
          ? Math.min(error.retryAfterMs, MAX_RETRY_AFTER_MS)
          : 0;
      const waitMs = Math.max(delay, retryAfter);
      options.logger.warn(
        {
          label: options.label,
          attempt,
          maxAttempts: MAX_ATTEMPTS,
          waitMs,
          reason: describeError(error),
        },
        "request failed, retrying after backoff",
      );
      await sleep(waitMs);
      if (options.beforeRetry !== undefined) {
        const settled = await options.beforeRetry();
        if (settled !== null) {
          return settled.value;
        }
      }
    }
  }
}
