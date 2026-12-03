import { Writable } from "node:stream";

import { address } from "@solana/kit";
import type { Address } from "@solana/kit";
import { decodeMarginAccount, decodePool } from "@vigil/client";
import pino from "pino";
import { describe, expect, it } from "vitest";

import { processAccount } from "../liquidator/account.ts";
import type { DecisionSettings } from "../liquidator/account.ts";
import {
  ADDRESS_LOOKUP_TABLE_PROGRAM,
  LookupTableDecodeError,
  checkLookupTable,
  decodeLookupTable,
} from "../liquidator/lookup.ts";
import { debtOf } from "../liquidator/plan.ts";
import type { AccountSnapshot } from "../liquidator/plan.ts";
import { lookupTableStatus } from "../liquidator/run.ts";
import {
  CURRENT_SLOT,
  DESK_KEEPER,
  TABLE,
  World,
  baseSettings,
  contextFor,
  fixtureTableAddresses,
  key,
  lookupTableData,
  okOutcome,
  recordedCall,
  refusedOutcome,
  stateOf,
} from "./liquidator-world.ts";

const snapshot = (
  data: Uint8Array,
  owner: Address = ADDRESS_LOOKUP_TABLE_PROGRAM,
): AccountSnapshot => ({
  lamports: 1n,
  owner,
  data,
});

describe("lookup table: decoder", () => {
  it("reads the 56-byte header and the addresses", () => {
    const addresses = [key(1), key(2), key(3)];
    const view = decodeLookupTable(lookupTableData(addresses, { lastExtendedSlot: 77n }));
    expect(view).toEqual({
      deactivationSlot: 0xffff_ffff_ffff_ffffn,
      lastExtendedSlot: 77n,
      lastExtendedStartIndex: 0,
      authority: DESK_KEEPER,
      addresses,
    });
  });

  it("refuses a length that is not 56 + 32 × n, and a state tag other than 1", () => {
    const data = lookupTableData([key(1)]);
    expect(() => decodeLookupTable(data.subarray(0, 87))).toThrow(LookupTableDecodeError);
    const uninitialized = Uint8Array.from(data);
    uninitialized[0] = 0;
    expect(() => decodeLookupTable(uninitialized)).toThrow(/state tag 0/);
  });
});

describe("lookup table: the checks of a pass", () => {
  const addresses = [key(1), key(2)];

  it("accepts an active table extended before the current slot", () => {
    expect(checkLookupTable(TABLE, snapshot(lookupTableData(addresses)), CURRENT_SLOT)).toEqual({
      kind: "ready",
      table: { address: TABLE, addresses },
    });
  });

  it.each([
    ["a missing account", null, /does not exist/],
    [
      "another owner",
      snapshot(lookupTableData(addresses), key(9)),
      /owned by .*, not the lookup table program/,
    ],
    [
      "a deactivated table",
      snapshot(lookupTableData(addresses, { deactivationSlot: 123n })),
      /deactivated at slot 123/,
    ],
    [
      "a table extended in the current slot",
      snapshot(lookupTableData(addresses, { lastExtendedSlot: CURRENT_SLOT })),
      /extended at slot 400000000, the current slot/,
    ],
    ["an empty table", snapshot(lookupTableData([])), /holds no address/],
    ["bytes that are not a table", snapshot(new Uint8Array(57)), /57 bytes/],
  ])("refuses %s", (_, account, reason) => {
    const status = checkLookupTable(TABLE, account, CURRENT_SLOT);
    expect(status.kind).toBe("refused");
    expect(status.kind === "refused" ? status.reason : "").toMatch(reason);
  });

  it("a pass reads the configured table, and logs a refused one at ERROR", async () => {
    const lines: Record<string, unknown>[] = [];
    const log = pino(
      { level: "info" },
      new Writable({
        write(chunk: Buffer, _encoding, done): void {
          lines.push(JSON.parse(chunk.toString()) as Record<string, unknown>);
          done();
        },
      }),
    );
    const world = await World.create({ liquidator: key(42), usdcBalance: 1n, table: true });
    const settings: DecisionSettings = { ...baseSettings(key(42)), lookupTable: TABLE };
    const ready = await lookupTableStatus({ ...contextFor(world, settings), log });
    expect(ready).toMatchObject({ kind: "ready", table: { address: TABLE } });
    world.putTable(fixtureTableAddresses(), { deactivationSlot: 5n });
    const refused = await lookupTableStatus({ ...contextFor(world, settings), log });
    expect(refused).toMatchObject({ kind: "refused", reason: "deactivated at slot 5" });
    expect(lines.at(-1)).toMatchObject({
      level: 50,
      lookupTable: TABLE,
      reason: "deactivated at slot 5",
    });
    // No table configured: nothing is read.
    expect(await lookupTableStatus(contextFor(world, baseSettings(key(42))))).toEqual({
      kind: "none",
    });
  });
});

describe("lookup table: in the decision", () => {
  const capLine = (cap: bigint): string => `Program log: liquidation cap ${cap.toString()}`;

  /** An account with 8 positions: TSLAx and 7 synthetic mints the fixture's table does not hold. */
  async function eightPositions(table: "fixture" | "deactivated" | "none"): Promise<{
    world: World;
    settings: DecisionSettings;
  }> {
    const liquidator = key(42);
    const world = await World.create({
      liquidator,
      usdcBalance: 10_000_000_000n,
      collateralAccountExists: true,
      table: table !== "none",
      extraPositions: [11, 12, 13, 14, 15, 16, 17].map((fill) => ({
        mint: key(fill),
        amount: 1_000_000_000n,
      })),
    });
    if (table === "deactivated") {
      world.putTable(fixtureTableAddresses(), { deactivationSlot: 9n });
    }
    const pool = world.accounts.get(world.poolAddress);
    if (pool === undefined) throw new Error("no pool");
    const debt = debtOf(
      decodeMarginAccount(world.margin()).debtShares,
      decodePool(pool.data).ledger.borrowIndex,
    );
    world.respond = (call) => {
      if (call.kind === "rebalance_hedge") return refusedOutcome(call.index, 6096);
      if (call.repay === 2n * debt)
        return refusedOutcome(call.index, 6117, [capLine(1_000_000_000n)]);
      return okOutcome();
    };
    return {
      world,
      settings: { ...baseSettings(liquidator), lookupTable: table === "none" ? null : TABLE },
    };
  }

  it("an 8-position liquidate is built with the table (the table covers the shared accounts)", async () => {
    const { world, settings } = await eightPositions("fixture");
    const ctx = contextFor(world, settings);
    const [raw] = await world.listMarginAccounts();
    if (raw === undefined) throw new Error("no account");
    await processAccount(ctx, await stateOf(world, ctx), raw);
    const probes = world.simulations.filter((s) => s.call.kind === "liquidate");
    // Eight probes, then the exact simulation on the chosen exit (TSLAx, first slot on a tie).
    expect(probes).toHaveLength(9);
    for (const probe of probes) {
      expect(probe.prepared.lookupTable).toBe(TABLE);
      expect(probe.prepared.sizeBytes).toBeLessThanOrEqual(1_232);
    }
    // TSLAx (its collateral account exists): 1,319 bytes and 36 accounts without the table.
    // The synthetic mints also create the liquidator's account: 1,393 bytes and 38 accounts.
    expect(probes.map((p) => [p.prepared.sizeWithoutTable, p.prepared.accountCount])).toEqual([
      [1_319, 36],
      ...Array.from({ length: 7 }, () => [1_393, 38]),
      [1_319, 36],
    ]);
  });

  it("without a table the same account is refused TOO_LARGE, and the reason says none is configured", async () => {
    const { world, settings } = await eightPositions("none");
    const ctx = contextFor(world, settings);
    const [raw] = await world.listMarginAccounts();
    if (raw === undefined) throw new Error("no account");
    const decision = await processAccount(ctx, await stateOf(world, ctx), raw);
    expect(decision).toMatchObject({ status: "refused", reason: "TOO_LARGE" });
    expect(decision.note).toMatch(/^liquidate: 1319 bytes, .*none is configured/);
    expect(world.simulations).toHaveLength(0);
  });

  it("with a deactivated table the refusal names the table's state", async () => {
    const { world, settings } = await eightPositions("deactivated");
    const ctx = contextFor(world, settings);
    const [raw] = await world.listMarginAccounts();
    if (raw === undefined) throw new Error("no account");
    const decision = await processAccount(ctx, await stateOf(world, ctx), raw);
    expect(decision).toMatchObject({ status: "refused", reason: "TOO_LARGE" });
    expect(decision.note).toMatch(/is not usable: deactivated at slot 9$/);
  });

  it("an account the table does not cover stays TOO_LARGE, with a reason that says so", async () => {
    const { world, settings } = await eightPositions("fixture");
    world.putTable([key(250), key(251)]);
    const ctx = contextFor(world, settings);
    const [raw] = await world.listMarginAccounts();
    if (raw === undefined) throw new Error("no account");
    const decision = await processAccount(ctx, await stateOf(world, ctx), raw);
    expect(decision).toMatchObject({ status: "refused", reason: "TOO_LARGE" });
    expect(decision.note).toMatch(/0 of 36 accounts looked up\): the table does not cover enough/);
  });
});

describe("lookup table: a table built for another owner", () => {
  /** The fixture's table without the accounts of one owner (margin account, escrow, authorities, trader and PhUSD accounts) or of one liquidator. */
  const OWNER_SPECIFIC = new Set([
    "margin_account",
    "escrow",
    "hedge_authority",
    "hedge_trader",
    "health.hedge_trader",
    "hedge_phusd",
    "cash.trade_phusd",
    "cash.trade_trader",
    "liquidator_collateral",
    "liquidator_usdc",
    "caller_usdc",
  ]);

  it("still makes this account's rebalance_hedge fit through the pool-wide and mint-wide accounts", async () => {
    const shared = new Set<Address>();
    for (const step of ["liquidate", "rebalance_hedge"]) {
      for (const instruction of recordedCall(step).instructions) {
        for (const account of instruction.accounts) {
          if (!account.signer && !OWNER_SPECIFIC.has(account.name))
            shared.add(address(account.pubkey));
        }
      }
    }
    const liquidator = key(42);
    const world = await World.create({
      liquidator,
      usdcBalance: 10_000_000_000n,
      collateralAccountExists: true,
      table: true,
    });
    world.putTable([...shared]);
    world.respond = (call) =>
      call.kind === "rebalance_hedge"
        ? okOutcome()
        : refusedOutcome(call.index, 6117, ["Program log: liquidation cap 1000000"]);
    const ctx = contextFor(world, { ...baseSettings(liquidator), lookupTable: TABLE });
    const [raw] = await world.listMarginAccounts();
    if (raw === undefined) throw new Error("no account");
    await processAccount(ctx, await stateOf(world, ctx), raw);
    const hedge = world.simulations.find((s) => s.call.kind === "rebalance_hedge")?.prepared;
    expect(shared.size).toBe(25);
    expect(hedge).toMatchObject({
      lookupTable: TABLE,
      sizeWithoutTable: 1_245,
      lookedUpAccounts: 24,
      accountCount: 34,
    });
    // 24 of 34 accounts looked up: 535 bytes. The 10 left static are the liquidator (signer), the
    // programs it invokes, and the 7 owner- or liquidator-specific accounts this table lacks.
    expect(hedge?.sizeBytes).toBe(535);
  });
});
