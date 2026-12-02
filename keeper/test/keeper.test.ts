import { mkdtemp, readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";

import { address } from "@solana/kit";
import type { Pool } from "@vigil/client";
import pino from "pino";
import { describe, expect, it } from "vitest";

import { accrueDue } from "../src/accrue.ts";
import type { Chain } from "../src/chain.ts";
import { readConfig } from "../src/config.ts";
import { describeError, secretsOf } from "../src/errors.ts";
import { readState, writeState } from "../src/state.ts";
import { tick } from "../src/tick.ts";

const pool = (debtShares: bigint, lastAccrualTs: bigint): Pool =>
  ({ ledger: { totalDebtShares: debtShares, lastAccrualTs } }) as Pool;

describe("accrueDue", () => {
  it("needs outstanding debt", () => {
    expect(accrueDue(pool(0n, 0n), 1_000_000, 3_600)).toBe(false);
  });

  it("is due once the interval passed since the last accrual", () => {
    expect(accrueDue(pool(5n, 1_000n), 4_599, 3_600)).toBe(false);
    expect(accrueDue(pool(5n, 1_000n), 4_600, 3_600)).toBe(true);
  });
});

describe("state", () => {
  it("is absent before the first tick, then round-trips", async () => {
    const file = path.join(await mkdtemp(path.join(tmpdir(), "keeper-")), "state.json");
    expect(await readState(file)).toBeNull();
    await writeState(file, { lastTickS: 10, lastAccrualSimulatedS: null });
    expect(await readState(file)).toEqual({ lastTickS: 10, lastAccrualSimulatedS: null });
    expect(await readFile(file, "utf8")).toBe('{"lastTickS":10,"lastAccrualSimulatedS":null}');
  });
});

describe("config", () => {
  it("requires the RPC and the caller, and rejects a bad interval", () => {
    expect(() => readConfig({})).toThrow(/KEEPER_RPC_URL/);
    expect(() => readConfig({ KEEPER_RPC_URL: "u" })).toThrow(/KEEPER_CALLER/);
    expect(() =>
      readConfig({ KEEPER_RPC_URL: "u", KEEPER_CALLER: "c", KEEPER_TICK_MS: "0" }),
    ).toThrow(/positive integer/);
    expect(readConfig({ KEEPER_RPC_URL: "u", KEEPER_CALLER: "c" }).tickMs).toBe(30_000);
  });
});

describe("tick", () => {
  const log = pino({ level: "silent" });
  const poolAddress = address("BHLVYCjtUQ1JttnLtztv2oX5t9i1HifzfnHSuD5xsxsd");
  const chainWith = (found: Pool | null, simulated: string[]): Chain => ({
    nowS: () => Promise.resolve(10_000),
    readPool: () => Promise.resolve(found === null ? null : { address: poolAddress, pool: found }),
    simulateAccrue: (target) => {
      simulated.push(target);
      return Promise.resolve({ ok: true, unitsConsumed: 5_000n, logTail: [] });
    },
  });

  it("simulates an accrual when one is due and remembers when", async () => {
    const simulated: string[] = [];
    const state = await tick(chainWith(pool(5n, 1_000n), simulated), log, null, 3_600);
    expect(simulated).toEqual([poolAddress]);
    expect(state).toEqual({ lastTickS: 10_000, lastAccrualSimulatedS: 10_000 });
  });

  it("does nothing without a pool, or when no accrual is due", async () => {
    const simulated: string[] = [];
    expect(await tick(chainWith(null, simulated), log, null, 3_600)).toEqual({
      lastTickS: 10_000,
      lastAccrualSimulatedS: null,
    });
    const previous = { lastTickS: 9_000, lastAccrualSimulatedS: 8_000 };
    expect(await tick(chainWith(pool(5n, 9_900n), simulated), log, previous, 3_600)).toEqual({
      lastTickS: 10_000,
      lastAccrualSimulatedS: 8_000,
    });
    expect(simulated).toEqual([]);
  });
});

describe("describeError", () => {
  it("keeps the name and message and masks the RPC URL", () => {
    const url = "https://rpc.example/?api-key=SECRET";
    const error = new TypeError(`fetch failed for ${url}`);
    expect(describeError(error, [url])).toEqual({
      name: "TypeError",
      message: "fetch failed for [redacted]",
    });
    expect(describeError("plain", [url])).toEqual({ name: "NonError", message: "plain" });
  });
});

describe("secretsOf", () => {
  it("masks the normalised URL, the query values, the path keys and the credentials", () => {
    const url = "https://user:pw-secret@rpc.example/v2/PATHKEY123?api-key=QUERYKEY%2B1&x=ab";
    const secrets = secretsOf(url);
    const leaked = [
      "fetch failed: https://rpc.example/v2/PATHKEY123",
      "bad key QUERYKEY+1",
      "auth pw-secret",
      "segment PATHKEY123",
    ];
    for (const text of leaked) {
      const { message } = describeError(new Error(text), secrets);
      expect(message, text).not.toMatch(/PATHKEY123|QUERYKEY|pw-secret/);
    }
    expect(secrets).not.toContain("v2");
    expect(secrets).not.toContain("ab");
  });
});
