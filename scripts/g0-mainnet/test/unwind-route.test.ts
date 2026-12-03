/**
 * The quote service's answers, parsed from canned responses saved on 3 Dec
 * 2026 (public data, a placeholder wallet), and the quote client over a fake
 * transport. Offline.
 */

import { describe, expect, it } from "vitest";

import { MAINNET_USDC_MINT } from "../src/constants.ts";
import { HttpError } from "../src/errors.ts";
import type { FetchLike } from "../src/http.ts";
import { createSilentLogger } from "../src/logger.ts";
import { QuoteServiceError } from "../src/unwind/errors.ts";
import { DEFAULT_QUOTE_API_BASE_URL, ROUTE_PROGRAM_ID, TSLAX_MINT } from "../src/unwind/ids.ts";
import { createQuoteClient } from "../src/unwind/quote-client.ts";
import {
  guaranteedMinimum,
  parseQuote,
  parseSwapInstructions,
  priceImpactBps,
  readRouteTerms,
} from "../src/unwind/route.ts";
import { clone } from "./helpers.ts";
import { PLACEHOLDER_OWNER, readCanned } from "./unwind-setup.ts";

const quoteRaw = readCanned("quote-tslax-0.06.json");
const swapRaw = readCanned("swap-instructions-tslax-0.06.json");

describe("parsing the canned answers", () => {
  it("reads the 0.06 TSLAx quote", () => {
    const quote = parseQuote(quoteRaw);
    expect(quote).toMatchObject({
      inputMint: TSLAX_MINT,
      outputMint: MAINNET_USDC_MINT,
      inAmount: 6_000_000n,
      outAmount: 25_577_180n,
      otherAmountThreshold: 25_449_295n,
      swapMode: "ExactIn",
      slippageBps: 50,
      platformFeeBps: 0,
    });
    expect(quote.hops.map((hop) => hop.label)).toEqual(["Whirlpool"]);
    expect(quote.raw).toBe(quoteRaw);
  });

  it("reads its swap instructions: one setup, the route, one lookup table, no cleanup", () => {
    const swap = parseSwapInstructions(swapRaw);
    expect(swap.setup).toHaveLength(1);
    expect(swap.swap.programAddress).toBe(ROUTE_PROGRAM_ID);
    expect(swap.swap.accounts).toHaveLength(25);
    expect(
      new Set([...(swap.swap.accounts ?? []).map((m) => m.address), ROUTE_PROGRAM_ID]).size,
    ).toBe(18);
    expect(swap.cleanup).toBeNull();
    expect(swap.other).toEqual([]);
    expect(swap.lookupTables).toEqual(["E28CeoRY3g4RJcHN7LFPMvzCzUSp8Yg6nCFRUJSYkLES"]);
  });

  it("reads what the route instruction enforces from its data", () => {
    const swap = parseSwapInstructions(swapRaw);
    const terms = readRouteTerms(Uint8Array.from(swap.swap.data ?? []));
    expect(terms).toEqual({
      kind: "route",
      inAmount: 6_000_000n,
      quotedOutAmount: 25_577_180n,
      slippageBps: 50,
      platformFeeBps: 0,
    });
    if (terms !== null) {
      expect(guaranteedMinimum(terms, 25_449_295n)).toBe(25_449_294n);
      expect(guaranteedMinimum(terms, 25_000_000n)).toBe(25_000_000n);
    }
  });

  it("refuses to read an instruction it does not know", () => {
    const data = Uint8Array.from(parseSwapInstructions(swapRaw).swap.data ?? []);
    data[0] = 0;
    expect(readRouteTerms(data)).toBeNull();
    expect(readRouteTerms(new Uint8Array(10))).toBeNull();
  });

  it("the larger answers: one hop under maxAccounts=29, four hops without it", () => {
    const bounded = parseSwapInstructions(readCanned("swap-instructions-tslax-2.4-max29.json"));
    const unbounded = parseSwapInstructions(
      readCanned("swap-instructions-tslax-2.4-unbounded.json"),
    );
    expect(parseQuote(readCanned("quote-tslax-2.4-max29.json")).hops).toHaveLength(1);
    expect(parseQuote(readCanned("quote-tslax-2.4-unbounded.json")).hops).toHaveLength(4);
    expect(bounded.swap.accounts).toHaveLength(30);
    expect(unbounded.swap.accounts).toHaveLength(80);
  });

  it("refuses malformed answers with the field named", () => {
    const numberAmount = clone(quoteRaw) as Record<string, unknown>;
    numberAmount["outAmount"] = 25577180;
    expect(() => parseQuote(numberAmount)).toThrow(/outAmount/);
    const badMint = clone(quoteRaw) as Record<string, unknown>;
    badMint["inputMint"] = "not-a-mint";
    expect(() => parseQuote(badMint)).toThrow(QuoteServiceError);
    expect(() =>
      parseQuote({ error: "Could not find any route", errorCode: "COULD_NOT_FIND_ANY_ROUTE" }),
    ).toThrow(/refused/);
    const noSwap = clone(swapRaw) as Record<string, unknown>;
    delete noSwap["swapInstruction"];
    expect(() => parseSwapInstructions(noSwap)).toThrow(/swapInstruction/);
    const badData = clone(swapRaw) as { swapInstruction: { data: string } };
    badData.swapInstruction.data = "%%%";
    expect(() => parseSwapInstructions(badData)).toThrow(/base64/);
    expect(() => parseSwapInstructions("<html>")).toThrow(QuoteServiceError);
  });

  it("reads the price impact as a fraction, rounded up to whole basis points", () => {
    expect(priceImpactBps("0.0004717409116712061930165009")).toBe(5n);
    expect(priceImpactBps("0.001260942385676871853405657")).toBe(13n);
    expect(priceImpactBps("0")).toBe(0n);
    expect(priceImpactBps("0.01")).toBe(100n);
    expect(priceImpactBps("-0.0002")).toBe(-2n);
  });
});

interface Seen {
  readonly url: string;
  readonly method: string;
  readonly body: unknown;
}

function scripted(responses: readonly (() => Response)[]): { fetch: FetchLike; seen: Seen[] } {
  const seen: Seen[] = [];
  let index = 0;
  return {
    seen,
    fetch: (url, init) => {
      seen.push({
        url,
        method: init.method ?? "GET",
        body: typeof init.body === "string" ? (JSON.parse(init.body) as unknown) : undefined,
      });
      const next = responses[Math.min(index, responses.length - 1)];
      index += 1;
      return next === undefined
        ? Promise.reject(new Error("no response"))
        : Promise.resolve(next());
    },
  };
}

describe("the quote client", () => {
  const logger = createSilentLogger();
  const noSleep = (): Promise<void> => Promise.resolve();
  const request = {
    inputMint: TSLAX_MINT,
    outputMint: MAINNET_USDC_MINT,
    amount: 6_000_000n,
    slippageBps: 50,
    maxAccounts: 24,
  };

  it("asks /quote for an exact-in sale and parses the answer", async () => {
    const { fetch, seen } = scripted([() => Response.json(quoteRaw)]);
    const client = createQuoteClient({
      baseUrl: DEFAULT_QUOTE_API_BASE_URL,
      logger,
      fetch,
      sleep: noSleep,
    });
    const quote = await client.quote(request);
    expect(quote.outAmount).toBe(25_577_180n);
    expect(seen).toHaveLength(1);
    const url = new URL(seen[0]?.url ?? "");
    expect(`${url.origin}${url.pathname}`).toBe("https://lite-api.jup.ag/swap/v1/quote");
    expect(Object.fromEntries(url.searchParams)).toEqual({
      inputMint: TSLAX_MINT,
      outputMint: MAINNET_USDC_MINT,
      amount: "6000000",
      slippageBps: "50",
      swapMode: "ExactIn",
      restrictIntermediateTokens: "true",
      maxAccounts: "24",
    });
    expect(seen[0]?.method).toBe("GET");
  });

  it("posts the quote and the owner to /swap-instructions, without SOL wrapping", async () => {
    const { fetch, seen } = scripted([() => Response.json(swapRaw)]);
    const client = createQuoteClient({
      baseUrl: `${DEFAULT_QUOTE_API_BASE_URL}/`,
      logger,
      fetch,
      sleep: noSleep,
    });
    const swap = await client.swapInstructions(parseQuote(quoteRaw), PLACEHOLDER_OWNER);
    expect(swap.lookupTables).toHaveLength(1);
    expect(seen[0]?.url).toBe("https://lite-api.jup.ag/swap/v1/swap-instructions");
    expect(seen[0]?.method).toBe("POST");
    expect(seen[0]?.body).toEqual({
      quoteResponse: quoteRaw,
      userPublicKey: PLACEHOLDER_OWNER,
      wrapAndUnwrapSol: false,
      dynamicSlippage: false,
      dynamicComputeUnitLimit: false,
    });
  });

  it("retries 429 and 5xx, then succeeds", async () => {
    const { fetch, seen } = scripted([
      () => new Response("slow down", { status: 429 }),
      () => new Response("oops", { status: 503 }),
      () => Response.json(quoteRaw),
    ]);
    const client = createQuoteClient({
      baseUrl: DEFAULT_QUOTE_API_BASE_URL,
      logger,
      fetch,
      sleep: noSleep,
    });
    await expect(client.quote(request)).resolves.toMatchObject({ inAmount: 6_000_000n });
    expect(seen).toHaveLength(3);
  });

  it("does not retry a 400, and reports a malformed 200 as a shape error", async () => {
    const bad = scripted([() => new Response('{"error":"bad amount"}', { status: 400 })]);
    const client = createQuoteClient({
      baseUrl: DEFAULT_QUOTE_API_BASE_URL,
      logger,
      fetch: bad.fetch,
      sleep: noSleep,
    });
    await expect(client.quote(request)).rejects.toBeInstanceOf(HttpError);
    expect(bad.seen).toHaveLength(1);
    const malformed = scripted([() => Response.json({ inAmount: "6000000" })]);
    const other = createQuoteClient({
      baseUrl: DEFAULT_QUOTE_API_BASE_URL,
      logger,
      fetch: malformed.fetch,
      sleep: noSleep,
    });
    await expect(other.quote(request)).rejects.toBeInstanceOf(QuoteServiceError);
  });
});
