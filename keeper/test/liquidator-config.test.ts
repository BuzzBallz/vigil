import { randomBytes } from "node:crypto";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { Writable } from "node:stream";

import { createKeyPairSignerFromPrivateKeyBytes, getAddressEncoder } from "@solana/kit";
import pino from "pino";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { VARIABLES, parseSignedUsdc, readSettings } from "../liquidator/config.ts";
import { ConfigError, KeyFileError, RpcError } from "../liquidator/errors.ts";
import { withRetry } from "../liquidator/retry.ts";
import { loadKeyFile } from "../liquidator/signer.ts";

const ADDRESS = "XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM";
const minimal = {
  LIQUIDATOR_RPC_URL: "https://rpc.example/?api-key=SECRET123",
  LIQUIDATOR_ADDRESS: ADDRESS,
  LIQUIDATOR_SOL_PRICE_USDC: "150.25",
};

function problemsOf(argv: string[], env: NodeJS.ProcessEnv): readonly string[] {
  try {
    readSettings(argv, env);
  } catch (error: unknown) {
    if (error instanceof ConfigError) return error.problems;
    throw error;
  }
  return [];
}

describe("configuration", () => {
  it("lists every missing variable in one error", () => {
    expect(problemsOf([], {})).toEqual([
      "LIQUIDATOR_RPC_URL is not set",
      "LIQUIDATOR_ADDRESS is not set",
      "LIQUIDATOR_SOL_PRICE_USDC is not set",
    ]);
    expect(problemsOf([], { LIQUIDATOR_RPC_URL: "" })).toContain("LIQUIDATOR_RPC_URL is not set");
  });

  it("lists every invalid variable in one error, without echoing a value", () => {
    const problems = problemsOf(["--twice"], {
      LIQUIDATOR_RPC_URL: "SECRET123 not a url",
      LIQUIDATOR_ADDRESS: "not-an-address",
      LIQUIDATOR_SOL_PRICE_USDC: "0",
      LIQUIDATOR_MAX_REPAY_USDC: "-5",
      LIQUIDATOR_MIN_PROFIT_USDC: "1.1234567",
      LIQUIDATOR_SALE_COST_BPS: "10001",
      LIQUIDATOR_CU_PRICE_MICROLAMPORTS: "abc",
      LIQUIDATOR_HEDGE_FIRST: "yes",
      LIQUIDATOR_TICK_MS: "5",
      LIQUIDATOR_LOG_LEVEL: "loud",
      LIQUIDATOR_LOOKUP_TABLE: "not-a-table",
      LIQUIDATOR_CAP_MARGIN_BPS: "1001",
    });
    expect(problems).toHaveLength(13);
    expect(problems[0]).toMatch(/unknown argument "--twice"/);
    for (const name of [
      "LIQUIDATOR_RPC_URL",
      "LIQUIDATOR_ADDRESS",
      "LIQUIDATOR_SOL_PRICE_USDC",
      "LIQUIDATOR_MAX_REPAY_USDC",
      "LIQUIDATOR_MIN_PROFIT_USDC",
      "LIQUIDATOR_SALE_COST_BPS",
      "LIQUIDATOR_CU_PRICE_MICROLAMPORTS",
      "LIQUIDATOR_HEDGE_FIRST",
      "LIQUIDATOR_TICK_MS",
      "LIQUIDATOR_LOG_LEVEL",
      "LIQUIDATOR_LOOKUP_TABLE",
      "LIQUIDATOR_CAP_MARGIN_BPS",
    ]) {
      expect(problems.some((p) => p.startsWith(name))).toBe(true);
    }
    expect(problems.join("\n")).not.toMatch(/SECRET123|not-an-address|not-a-table/);
  });

  it("defaults to simulation, with documented defaults", () => {
    const settings = readSettings([], minimal);
    expect(settings).toMatchObject({
      mode: "simulate",
      once: false,
      keypairPath: null,
      maxRepay: null,
      capMarginBps: 50n,
      minProfit: 0n,
      saleCostBps: 100n,
      solPriceAtoms: 150_250_000n,
      microLamportsPerUnit: 0n,
      hedgeFirst: true,
      lookupTable: null,
      tickMs: 15_000,
      logLevel: "info",
    });
    expect(settings.receiptDir).toMatch(/docs\/receipts\/?$/);
  });

  it("refuses send mode without each of its conditions, and accepts it with all three", () => {
    expect(problemsOf(["--send"], minimal)).toEqual([
      "send mode needs LIQUIDATOR_KEYPAIR_PATH (no key is read without --send)",
      "send mode needs LIQUIDATOR_MAX_REPAY_USDC",
    ]);
    expect(problemsOf(["--send"], { ...minimal, LIQUIDATOR_KEYPAIR_PATH: "/k.json" })).toEqual([
      "send mode needs LIQUIDATOR_MAX_REPAY_USDC",
    ]);
    expect(problemsOf(["--send"], { ...minimal, LIQUIDATOR_MAX_REPAY_USDC: "25" })).toEqual([
      "send mode needs LIQUIDATOR_KEYPAIR_PATH (no key is read without --send)",
    ]);
    const send = readSettings(["--send", "--once"], {
      ...minimal,
      LIQUIDATOR_KEYPAIR_PATH: "/k.json",
      LIQUIDATOR_MAX_REPAY_USDC: "25",
    });
    expect(send).toMatchObject({
      mode: "send",
      once: true,
      keypairPath: "/k.json",
      maxRepay: 25_000_000n,
    });
  });

  it("does not take a key path without --send", () => {
    const settings = readSettings([], { ...minimal, LIQUIDATOR_KEYPAIR_PATH: "/k.json" });
    expect(settings).toMatchObject({ mode: "simulate", keypairPath: null });
  });

  it("takes the lookup table's address when it is set", () => {
    const table = "AddressLookupTab1e1111111111111111111111111";
    expect(readSettings([], { ...minimal, LIQUIDATOR_LOOKUP_TABLE: table }).lookupTable).toBe(
      table,
    );
  });

  it("takes the cap margin from 0 to 1,000 bps, and refuses anything else", () => {
    const margin = (value: string): bigint =>
      readSettings([], { ...minimal, LIQUIDATOR_CAP_MARGIN_BPS: value }).capMarginBps;
    expect(margin("0")).toBe(0n);
    expect(margin("50")).toBe(50n);
    expect(margin("1000")).toBe(1_000n);
    for (const value of ["1001", "-1", "12.5", "abc", "1e2"]) {
      expect(problemsOf([], { ...minimal, LIQUIDATOR_CAP_MARGIN_BPS: value })).toEqual([
        "LIQUIDATOR_CAP_MARGIN_BPS: an integer from 0 to 1000",
      ]);
    }
  });

  it("accepts a negative minimum profit, in atoms", () => {
    expect(readSettings([], { ...minimal, LIQUIDATOR_MIN_PROFIT_USDC: "-0.25" }).minProfit).toBe(
      -250_000n,
    );
    expect(parseSignedUsdc("12")).toBe(12_000_000n);
    expect(parseSignedUsdc("0.000001")).toBe(1n);
    expect(parseSignedUsdc("1e3")).toBeNull();
    expect(parseSignedUsdc("18446744073709.551616")).toBeNull();
  });

  it("reads only LIQUIDATOR_ variables", () => {
    expect(VARIABLES.every((name) => name.startsWith("LIQUIDATOR_"))).toBe(true);
  });
});

describe("the key file (send mode)", () => {
  let dir = "";
  beforeEach(async () => {
    dir = await mkdtemp(path.join(tmpdir(), "liquidator-key-"));
  });
  afterEach(async () => {
    await rm(dir, { recursive: true, force: true });
  });

  /** A throwaway key generated here: 32 random bytes and their public key. */
  async function throwawayKeyFile(): Promise<{ file: string; address: string }> {
    const seed = Uint8Array.from(randomBytes(32));
    const signer = await createKeyPairSignerFromPrivateKeyBytes(seed);
    const bytes = [...seed, ...getAddressEncoder().encode(signer.address)];
    const file = path.join(dir, "throwaway.json");
    await writeFile(file, JSON.stringify(bytes));
    return { file, address: signer.address };
  }

  it("loads a 64-byte key whose address is LIQUIDATOR_ADDRESS", async () => {
    const { file, address } = await throwawayKeyFile();
    const signer = await loadKeyFile(file, address as Parameters<typeof loadKeyFile>[1]);
    expect(signer.address).toBe(address);
  });

  it("refuses another address, a non-JSON file and a wrong length, without quoting the file", async () => {
    const { file } = await throwawayKeyFile();
    await expect(
      loadKeyFile(file, ADDRESS as Parameters<typeof loadKeyFile>[1]),
    ).rejects.toMatchObject({
      code: "KEY_ADDRESS_MISMATCH",
    });
    const text = path.join(dir, "text.json");
    await writeFile(text, "SECRETCONTENT");
    const notJson = await loadKeyFile(text, ADDRESS as Parameters<typeof loadKeyFile>[1]).catch(
      (e: unknown) => e,
    );
    expect(notJson).toBeInstanceOf(KeyFileError);
    expect((notJson as Error).message).not.toMatch(/SECRETCONTENT/);
    expect((notJson as Error).cause).toBeUndefined();
    const short = path.join(dir, "short.json");
    await writeFile(short, JSON.stringify([1, 2, 3]));
    await expect(
      loadKeyFile(short, ADDRESS as Parameters<typeof loadKeyFile>[1]),
    ).rejects.toMatchObject({
      code: "KEY_FILE_INVALID",
    });
    await expect(
      loadKeyFile(path.join(dir, "absent.json"), ADDRESS as Parameters<typeof loadKeyFile>[1]),
    ).rejects.toMatchObject({ code: "KEY_FILE_UNREADABLE" });
  });
});

describe("RPC retry and backoff", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  function capturingLog(): { log: pino.Logger; lines: Record<string, unknown>[] } {
    const lines: Record<string, unknown>[] = [];
    const stream = new Writable({
      write(chunk: Buffer, _encoding, done): void {
        lines.push(JSON.parse(chunk.toString()) as Record<string, unknown>);
        done();
      },
    });
    return { log: pino({ level: "warn" }, stream), lines };
  }

  it("waits 1, 2, 4 and 8 seconds between five attempts, logging each retry at WARN", async () => {
    const { log, lines } = capturingLog();
    let calls = 0;
    const promise = withRetry(
      "getMultipleAccounts",
      () => {
        calls += 1;
        return calls < 5 ? Promise.reject(new Error("503")) : Promise.resolve("ok");
      },
      { log },
    );
    await vi.advanceTimersByTimeAsync(0);
    expect(calls).toBe(1);
    await vi.advanceTimersByTimeAsync(999);
    expect(calls).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(calls).toBe(2);
    await vi.advanceTimersByTimeAsync(2_000);
    expect(calls).toBe(3);
    await vi.advanceTimersByTimeAsync(4_000);
    expect(calls).toBe(4);
    await vi.advanceTimersByTimeAsync(7_999);
    expect(calls).toBe(4);
    await vi.advanceTimersByTimeAsync(1);
    await expect(promise).resolves.toBe("ok");
    expect(calls).toBe(5);
    expect(lines.map((l) => [l["level"], l["attempt"], l["nextAttemptInMs"]])).toEqual([
      [40, 1, 1_000],
      [40, 2, 2_000],
      [40, 3, 4_000],
      [40, 4, 8_000],
    ]);
    // The error is logged by name, never by message.
    expect(JSON.stringify(lines)).not.toMatch(/503/);
  });

  it("fails loudly after the fifth attempt, keeping the last error as the cause", async () => {
    const { log, lines } = capturingLog();
    let calls = 0;
    const last = new Error("boom");
    const promise = withRetry(
      "getProgramAccounts",
      () => {
        calls += 1;
        return Promise.reject(calls === 5 ? last : new Error("earlier"));
      },
      { log },
    );
    const settled = promise.catch((error: unknown) => error);
    await vi.advanceTimersByTimeAsync(15_000);
    const error = await settled;
    expect(calls).toBe(5);
    expect(error).toBeInstanceOf(RpcError);
    expect((error as RpcError).cause).toBe(last);
    expect(lines).toHaveLength(4);
  });

  it("does not retry a call that succeeds", async () => {
    const { log, lines } = capturingLog();
    await expect(withRetry("getSlot", () => Promise.resolve(7), { log })).resolves.toBe(7);
    expect(lines).toHaveLength(0);
  });
});
