/**
 * One JSON POST, classified: no response at all (`NetworkError`), a response
 * outside 2xx (`HttpError`), a body that is not JSON (`ResponseShapeError`).
 * Retrying is the caller's decision (`retry.ts`).
 */

import { HTTP_USER_AGENT } from "./constants.ts";
import { HttpError, NetworkError, ResponseShapeError } from "./errors.ts";

export type FetchLike = (input: string, init: RequestInit) => Promise<Response>;

export const REQUEST_TIMEOUT_MS = 30_000;
const BODY_SNIPPET_LENGTH = 600;

export interface PostJsonOptions {
  readonly fetch?: FetchLike;
  readonly timeoutMs?: number;
}

/** `Retry-After` as milliseconds: delta-seconds or an HTTP date. */
export function parseRetryAfter(
  header: string | null,
  now: number = Date.now(),
): number | undefined {
  if (header === null || header.trim() === "") {
    return undefined;
  }
  const seconds = Number(header);
  if (Number.isFinite(seconds) && seconds >= 0) {
    return Math.round(seconds * 1000);
  }
  const date = Date.parse(header);
  return Number.isNaN(date) ? undefined : Math.max(0, date - now);
}

/**
 * POST `body` as JSON and return the parsed JSON response.
 *
 * `url` is used for the request only: error messages name `label`, never the
 * URL, because an RPC URL can carry an API key.
 */
export async function postJson(
  url: string,
  body: unknown,
  label: string,
  options: PostJsonOptions = {},
): Promise<unknown> {
  const doFetch: FetchLike = options.fetch ?? ((input, init) => fetch(input, init));
  let response: Response;
  let text: string;
  try {
    response = await doFetch(url, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        accept: "application/json",
        "user-agent": HTTP_USER_AGENT,
      },
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(options.timeoutMs ?? REQUEST_TIMEOUT_MS),
    });
    text = await response.text();
  } catch (error: unknown) {
    throw new NetworkError(`${label}: no response`, { cause: error });
  }
  if (!response.ok) {
    throw new HttpError(`${label}: HTTP ${response.status}`, {
      status: response.status,
      bodySnippet: text.slice(0, BODY_SNIPPET_LENGTH),
      retryAfterMs: parseRetryAfter(response.headers.get("retry-after")),
    });
  }
  try {
    return JSON.parse(text) as unknown;
  } catch (error: unknown) {
    throw new ResponseShapeError(`${label}: the response body is not JSON`, { cause: error });
  }
}
