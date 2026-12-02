import { describe, expect, it } from "vitest";

import { HTTP_USER_AGENT } from "../src/constants.ts";
import { HttpError, NetworkError, ResponseShapeError, RpcError } from "../src/errors.ts";
import { parseRetryAfter, postJson } from "../src/http.ts";
import type { FetchLike } from "../src/http.ts";
import { createSilentLogger } from "../src/logger.ts";
import { isRetryable, MAX_ATTEMPTS, RETRY_DELAYS_MS, withRetry } from "../src/retry.ts";

const logger = createSilentLogger();

function recordingSleep(): { waits: number[]; sleep: (ms: number) => Promise<void> } {
  const waits: number[] = [];
  return {
    waits,
    sleep: (ms) => {
      waits.push(ms);
      return Promise.resolve();
    },
  };
}

const http = (status: number, retryAfterMs?: number): HttpError =>
  new HttpError(`HTTP ${status}`, { status, bodySnippet: "", retryAfterMs });

describe("withRetry", () => {
  it("has the schedule 1 s, 2 s, 4 s, 8 s and five attempts", () => {
    expect(RETRY_DELAYS_MS).toEqual([1000, 2000, 4000, 8000]);
    expect(MAX_ATTEMPTS).toBe(5);
  });

  it("returns at once when the first attempt succeeds", async () => {
    const { waits, sleep } = recordingSleep();
    let calls = 0;
    const result = await withRetry(
      () => {
        calls += 1;
        return Promise.resolve("ok");
      },
      { label: "t", logger, sleep },
    );
    expect(result).toBe("ok");
    expect(calls).toBe(1);
    expect(waits).toEqual([]);
  });

  it.each([
    ["a network error", (): Error => new NetworkError("down")],
    ["HTTP 429", (): Error => http(429)],
    ["HTTP 500", (): Error => http(500)],
    ["HTTP 503", (): Error => http(503)],
  ])("retries %s five times in all, then throws it", async (_name, make) => {
    const { waits, sleep } = recordingSleep();
    let calls = 0;
    const error = make();
    await expect(
      withRetry(
        () => {
          calls += 1;
          return Promise.reject(error);
        },
        { label: "t", logger, sleep },
      ),
    ).rejects.toBe(error);
    expect(calls).toBe(5);
    expect(waits).toEqual([1000, 2000, 4000, 8000]);
  });

  it.each([
    ["HTTP 400", (): Error => http(400)],
    ["HTTP 403", (): Error => http(403)],
    ["HTTP 404", (): Error => http(404)],
    ["a JSON-RPC error", (): Error => new RpcError("bad", { code: -32602, data: null })],
    ["a response of the wrong shape", (): Error => new ResponseShapeError("shape")],
    ["a plain Error", (): Error => new Error("bug")],
  ])("does not retry %s", async (_name, make) => {
    const { waits, sleep } = recordingSleep();
    let calls = 0;
    const error = make();
    await expect(
      withRetry(
        () => {
          calls += 1;
          return Promise.reject(error);
        },
        { label: "t", logger, sleep },
      ),
    ).rejects.toBe(error);
    expect(calls).toBe(1);
    expect(waits).toEqual([]);
    expect(isRetryable(error)).toBe(false);
  });

  it("succeeds on the third attempt after two retryable failures", async () => {
    const { waits, sleep } = recordingSleep();
    let calls = 0;
    const result = await withRetry(
      () => {
        calls += 1;
        return calls < 3 ? Promise.reject(http(429)) : Promise.resolve(calls);
      },
      { label: "t", logger, sleep },
    );
    expect(result).toBe(3);
    expect(waits).toEqual([1000, 2000]);
  });

  it("waits for Retry-After when it is longer than the backoff, capped at 30 s", async () => {
    const { waits, sleep } = recordingSleep();
    const errors = [http(429, 3000), http(429, 500), http(429, 120_000)];
    let calls = 0;
    await withRetry(
      () => {
        const error = errors[calls];
        calls += 1;
        return error === undefined ? Promise.resolve("ok") : Promise.reject(error);
      },
      { label: "t", logger, sleep },
    );
    expect(waits).toEqual([3000, 2000, 30_000]);
  });

  it("stops retrying when beforeRetry reports the effect already happened", async () => {
    const { waits, sleep } = recordingSleep();
    let calls = 0;
    const result = await withRetry<string>(
      () => {
        calls += 1;
        return Promise.reject(new NetworkError("reset"));
      },
      {
        label: "t",
        logger,
        sleep,
        beforeRetry: () =>
          Promise.resolve(calls >= 2 ? { settled: true as const, value: "landed" } : null),
      },
    );
    expect(result).toBe("landed");
    expect(calls).toBe(2);
    expect(waits).toEqual([1000, 2000]);
  });
});

describe("postJson", () => {
  const respond =
    (response: Response): FetchLike =>
    () =>
      Promise.resolve(response);

  it("posts JSON with a generic user agent and returns the parsed body", async () => {
    let seen: { url: string; init: RequestInit } | undefined;
    const result = await postJson("https://api.invalid/x", { a: 1 }, "label", {
      fetch: (url, init) => {
        seen = { url, init };
        return Promise.resolve(Response.json({ ok: true }));
      },
    });
    expect(result).toEqual({ ok: true });
    expect(seen?.url).toBe("https://api.invalid/x");
    expect(seen?.init.method).toBe("POST");
    expect(seen?.init.body).toBe('{"a":1}');
    const headers = new Headers(seen?.init.headers);
    expect(headers.get("content-type")).toBe("application/json");
    expect(headers.get("user-agent")).toBe(HTTP_USER_AGENT);
    expect(HTTP_USER_AGENT).not.toMatch(/vigil/i);
  });

  it("turns a thrown fetch into NetworkError without the URL in the message", async () => {
    const secretUrl = "https://rpc.invalid/?api-key=SECRET";
    let thrown: unknown;
    try {
      await postJson(secretUrl, {}, "rpc getBalance", {
        fetch: () => Promise.reject(new TypeError("fetch failed")),
      });
    } catch (error: unknown) {
      thrown = error;
    }
    expect(thrown).toBeInstanceOf(NetworkError);
    expect((thrown as Error).message).toBe("rpc getBalance: no response");
    expect((thrown as Error).message).not.toContain("SECRET");
  });

  it("turns a non-2xx status into HttpError with status, body and Retry-After", async () => {
    let thrown: unknown;
    try {
      await postJson("https://api.invalid", {}, "send-register-ixs", {
        fetch: respond(
          new Response('{"error":"rate limited"}', {
            status: 429,
            headers: { "retry-after": "7" },
          }),
        ),
      });
    } catch (error: unknown) {
      thrown = error;
    }
    expect(thrown).toBeInstanceOf(HttpError);
    const error = thrown as HttpError;
    expect(error.status).toBe(429);
    expect(error.bodySnippet).toBe('{"error":"rate limited"}');
    expect(error.retryAfterMs).toBe(7000);
    expect(isRetryable(error)).toBe(true);
  });

  it("refuses a 2xx body that is not JSON", async () => {
    await expect(
      postJson("https://api.invalid", {}, "label", { fetch: respond(new Response("<html>")) }),
    ).rejects.toBeInstanceOf(ResponseShapeError);
  });
});

describe("parseRetryAfter", () => {
  it.each([
    [null, undefined],
    ["", undefined],
    ["nonsense", undefined],
    ["0", 0],
    ["12", 12_000],
    ["1.5", 1500],
  ])("%j -> %j", (header, expected) => {
    expect(parseRetryAfter(header)).toBe(expected);
  });

  it("reads an HTTP date relative to now", () => {
    const now = Date.parse("2026-12-02T00:00:00Z");
    expect(parseRetryAfter("Wed, 02 Dec 2026 00:00:10 GMT", now)).toBe(10_000);
    expect(parseRetryAfter("Wed, 02 Dec 2026 00:00:00 GMT", now + 5000)).toBe(0);
  });
});
