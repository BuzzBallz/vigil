import { mkdtemp, readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";

import { SOLANA_ERROR__JSON_RPC__INVALID_PARAMS, SolanaError, address } from "@solana/kit";
import type { Pool } from "@vigil/client";
import pino from "pino";
import { describe, expect, it } from "vitest";

import { accrueDue } from "../src/accrue.ts";
import type { Chain } from "../src/chain.ts";
import { readConfig } from "../src/config.ts";
import { describeError } from "../src/errors.ts";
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
    simulateRebalances: () => Promise.resolve([]),
    probeLiquidations: () => Promise.resolve([]),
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

  it("probes liquidations of the pool it found, and survives a failing probe", async () => {
    const seen: string[] = [];
    const chain: Chain = {
      ...chainWith(pool(0n, 0n), []),
      probeLiquidations: (target) => {
        seen.push(target);
        return Promise.reject(new TypeError("rpc down"));
      },
    };
    expect(await tick(chain, log, null, 3_600)).toEqual({
      lastTickS: 10_000,
      lastAccrualSimulatedS: null,
    });
    expect(seen).toEqual([poolAddress]);
  });

  it("keeps the accrual state when the rebalance pass throws", async () => {
    const chain: Chain = {
      ...chainWith(pool(5n, 1_000n), []),
      simulateRebalances: () => Promise.reject(new TypeError("rpc down")),
    };
    expect(await tick(chain, log, null, 3_600)).toEqual({
      lastTickS: 10_000,
      lastAccrualSimulatedS: 10_000,
    });
  });

  it("simulates the hedge rebalances of the pool it found, and only then", async () => {
    const seen: string[] = [];
    const chain: Chain = {
      ...chainWith(pool(0n, 0n), []),
      simulateRebalances: (target) => {
        seen.push(target);
        return Promise.resolve([]);
      },
    };
    await tick(chain, log, null, 3_600);
    await tick({ ...chain, readPool: () => Promise.resolve(null) }, log, null, 3_600);
    expect(seen).toEqual([poolAddress]);
  });
});

describe("describeError", () => {
  it("logs the code of a @solana/kit error and nothing from its context", () => {
    const error = new SolanaError(SOLANA_ERROR__JSON_RPC__INVALID_PARAMS, {
      __serverMessage: "https://rpc.example/?api-key=hidden",
    });
    expect(describeError(error)).toEqual({ name: "SolanaError", code: -32602 });
  });

  it("keeps the name and a code, and never the message", () => {
    const url = "https://rpc.example/v2/PATHKEY123?api-key=QUERYKEY%2B1&BAREKEY";
    const error = Object.assign(new TypeError(`fetch failed for ${url}`), { code: "ECONNRESET" });
    const described = describeError(error);
    expect(described).toEqual({ name: "TypeError", code: "ECONNRESET" });
    expect(JSON.stringify(described)).not.toMatch(/PATHKEY123|QUERYKEY|BAREKEY|rpc\.example/);
    expect(describeError(new Error("x"))).toEqual({ name: "Error" });
    expect(describeError("plain")).toEqual({ name: "NonError" });
  });
});
