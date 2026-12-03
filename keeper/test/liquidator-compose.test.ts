import {
  AccountRole,
  address,
  appendTransactionMessageInstructions,
  compileTransaction,
  compressTransactionMessageUsingAddressLookupTables,
  createTransactionMessage,
  getAddressDecoder,
  isSignerRole,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import type { Address, Instruction } from "@solana/kit";
import {
  EMBER_PROGRAM_ID,
  EMBER_STATE,
  EMBER_VAULT,
  HEADER_ONLY_TRADER_LISTS,
  PHOENIX_GLOBAL_CONFIG,
  PHOENIX_PROGRAM_ID,
  decodeMarginAccount,
  decodePool,
} from "@vigil/client";
import type { CashPathAccounts } from "@vigil/client";
import { describe, expect, it } from "vitest";

import { liquidateInputs, loadAccount } from "../liquidator/account.ts";
import {
  MAX_TRANSACTION_BYTES,
  SIMULATION_LIFETIME,
  createAssociatedTokenAccountIdempotent,
  liquidatePlan,
  measure,
  prepare,
  rebalancePlan,
  setComputeUnitPrice,
} from "../liquidator/compose.ts";
import type { InstructionPlan, LiquidateInputs } from "../liquidator/compose.ts";
import type { TableStatus } from "../liquidator/lookup.ts";
import { CompositionRefusal } from "../liquidator/errors.ts";
import { debtOf } from "../liquidator/plan.ts";
import type { FixtureInstruction } from "./liquidator-world.ts";
import {
  BEFORE_LIQUIDATE,
  DESK_KEEPER,
  TOKEN_2022,
  World,
  baseSettings,
  contextFor,
  recordedCall,
  snapshotAccount,
  stateOf,
} from "./liquidator-world.ts";

const roleOf = (signer: boolean, writable: boolean): AccountRole =>
  signer
    ? writable
      ? AccountRole.WRITABLE_SIGNER
      : AccountRole.READONLY_SIGNER
    : writable
      ? AccountRole.WRITABLE
      : AccountRole.READONLY;

const asInstruction = (recorded: FixtureInstruction): Instruction => ({
  programAddress: address(recorded.program_id),
  accounts: recorded.accounts.map((a) => ({
    address: address(a.pubkey),
    role: roleOf(a.signer, a.writable),
  })),
  data: Uint8Array.from(Buffer.from(recorded.data_hex, "hex")),
});

const compiledSize = (
  instructions: readonly Instruction[],
  feePayer: Address,
): { sizeBytes: number; accountCount: number } =>
  measure(
    compileTransaction(
      pipe(
        createTransactionMessage({ version: 0 }),
        (m) => setTransactionMessageFeePayer(feePayer, m),
        (m) => setTransactionMessageLifetimeUsingBlockhash(SIMULATION_LIFETIME, m),
        (m) => appendTransactionMessageInstructions(instructions, m),
      ),
    ),
  );

describe("the liquidate the bot builds for the fixture's account", () => {
  it("is the recorded call, bytes and account metas, from the snapshot before it", async () => {
    const world = await World.create({
      liquidator: DESK_KEEPER,
      usdcBalance: 10n ** 12n,
      collateralAccountExists: true,
    });
    const ctx = contextFor(world, baseSettings(DESK_KEEPER));
    const state = await stateOf(world, ctx);
    const margin = decodeMarginAccount(world.margin());
    const pool = decodePool(snapshotAccount(BEFORE_LIQUIDATE, "pool").data);
    const view = await loadAccount(ctx, state, world.marginAddress, margin, pool);
    const position = view.positions[0];
    if (position === undefined) throw new Error("no position");
    const inputs = liquidateInputs(ctx, state, view, position, 1_000_000_000n, []);
    if (inputs === null) throw new Error("no inputs");
    const plan = liquidatePlan(inputs);
    const [recorded] = recordedCall("liquidate").instructions;
    if (recorded === undefined) throw new Error("no recorded call");
    const built = plan.instructions[plan.mainIndex];
    expect(plan.mainIndex).toBe(1); // budget, then liquidate (the collateral account exists)
    expect(Buffer.from(built?.data ?? []).toString("hex")).toBe(recorded.data_hex);
    expect(built?.programAddress).toBe(recorded.program_id);
    expect(built?.accounts).toEqual(asInstruction(recorded).accounts);
    expect(plan.computeUnitLimit).toBe(700_000);
  });

  it("probes with the debt the pool books, which is the event's debt_before", () => {
    const margin = decodeMarginAccount(snapshotAccount(BEFORE_LIQUIDATE, "margin_account").data);
    const pool = decodePool(snapshotAccount(BEFORE_LIQUIDATE, "pool").data);
    expect(debtOf(margin.debtShares, pool.ledger.borrowIndex)).toBe(10_255_437_500n);
  });
});

describe("transaction limits, without and with a lookup table", () => {
  it("the fixture's liquidate fits; its rebalance_hedge with its budget does not; the two together do not", () => {
    const liquidate = recordedCall("liquidate").instructions;
    const rebalance = recordedCall("rebalance_hedge").instructions;
    const [budgetCall, rebalanceCall] = rebalance;
    const [liquidateCall] = liquidate;
    if (!budgetCall || !rebalanceCall || !liquidateCall) throw new Error("fixture lacks a call");
    const budget = asInstruction(budgetCall);
    const liq = asInstruction(liquidateCall);
    const reb = asInstruction(rebalanceCall);
    expect(compiledSize([budget, liq], DESK_KEEPER)).toMatchObject({
      sizeBytes: 857,
      accountCount: 22,
    });
    expect(compiledSize([budget, reb], DESK_KEEPER)).toMatchObject({
      sizeBytes: 1_245,
      accountCount: 34,
    });
    const both = compiledSize([budget, liq, reb], DESK_KEEPER);
    expect(both.sizeBytes).toBeGreaterThan(MAX_TRANSACTION_BYTES);
    expect(both).toMatchObject({ sizeBytes: 1_382, accountCount: 37 });
  });

  // Synthetic accounts, every one distinct except the constants and the exit's own pair.
  const decoder = getAddressDecoder();
  let next = 1;
  const fresh = (): Address => {
    const bytes = new Uint8Array(32);
    bytes[0] = next & 0xff;
    bytes[1] = next >> 8;
    bytes[31] = 9;
    next += 1;
    return decoder.decode(bytes);
  };
  const inputsFor = (count: number, create: boolean): LiquidateInputs => {
    const positions = Array.from({ length: count }, () => ({ asset: fresh(), mint: fresh() }));
    const exit = positions[0];
    if (exit === undefined) throw new Error("no position");
    return {
      liquidator: fresh(),
      pool: fresh(),
      usdcMint: fresh(),
      usdcVault: fresh(),
      perpAssetMap: fresh(),
      calendar: fresh(),
      marginAccount: fresh(),
      hedgeTrader: fresh(),
      exit: { asset: exit.asset, mint: exit.mint, tokenProgram: TOKEN_2022, escrow: fresh() },
      liquidatorCollateral: fresh(),
      liquidatorUsdc: fresh(),
      createCollateralAccount: create,
      positions,
      lists: HEADER_ONLY_TRADER_LISTS,
      repay: 1n,
      microLamportsPerUnit: 0n,
      exitInstructions: [],
    };
  };
  const sizeOf = (count: number, create: boolean): number => {
    const inputs = inputsFor(count, create);
    return compiledSize(liquidatePlan(inputs).instructions, inputs.liquidator).sizeBytes;
  };

  const CALLER = fresh();
  const TABLE_ADDRESS = fresh();
  const readyTable = (addresses: readonly Address[]): TableStatus => ({
    kind: "ready",
    table: { address: TABLE_ADDRESS, addresses },
  });
  /** Every non-signer account of the plan: what a table built for this transaction holds. */
  const coverOf = (plan: InstructionPlan): Address[] => [
    ...new Set(
      plan.instructions.flatMap((ix) =>
        (ix.accounts ?? []).filter((meta) => !isSignerRole(meta.role)).map((meta) => meta.address),
      ),
    ),
  ];
  /** The size compressed with such a table, whether or not the plan needs it. */
  const compressedSize = (plan: InstructionPlan, payer: Address): number =>
    measure(
      compileTransaction(
        compressTransactionMessageUsingAddressLookupTables(
          pipe(
            createTransactionMessage({ version: 0 }),
            (m) => setTransactionMessageFeePayer(payer, m),
            (m) => setTransactionMessageLifetimeUsingBlockhash(SIMULATION_LIFETIME, m),
            (m) => appendTransactionMessageInstructions(plan.instructions, m),
          ),
          { [TABLE_ADDRESS]: coverOf(plan) },
        ),
      ),
    ).sizeBytes;
  /** A rebalance_hedge with the real programs and constants, the rest synthetic. */
  const rebalanceFor = (count: number): InstructionPlan => {
    const positions = Array.from({ length: count }, () => ({ asset: fresh(), mint: fresh() }));
    const exit = positions[0];
    if (exit === undefined) throw new Error("no position");
    const cash: CashPathAccounts = {
      usdcMint: fresh(),
      phusdMint: fresh(),
      usdcVault: fresh(),
      phusdTransit: fresh(),
      tradePhusd: fresh(),
      tradeTrader: fresh(),
      emberProgram: EMBER_PROGRAM_ID,
      emberState: EMBER_STATE,
      emberVault: EMBER_VAULT,
      phoenixProgram: PHOENIX_PROGRAM_ID,
      phoenixLogAuthority: address("GdxfTLSsdSY37G6fZoYtdGDSfgFnbT2EmRpuePZxWShS"),
      phoenixGlobalConfig: PHOENIX_GLOBAL_CONFIG,
      phoenixGlobalVault: fresh(),
      perpAssetMap: fresh(),
      withdrawQueue: fresh(),
      tokenProgram: address("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"),
    };
    return rebalancePlan({
      caller: CALLER,
      callerUsdc: fresh(),
      pool: fresh(),
      marginAccount: fresh(),
      asset: exit.asset,
      mint: exit.mint,
      hedgeAuthority: fresh(),
      hedgeTrader: fresh(),
      hedgePhusd: fresh(),
      orderbook: fresh(),
      splineCollection: fresh(),
      cash,
      calendar: fresh(),
      positions,
      lists: HEADER_ONLY_TRADER_LISTS,
      microLamportsPerUnit: 0n,
    });
  };

  it("measures liquidate for 1 to 8 positions: 66 bytes per position, 74 for the account creation", () => {
    const measured = [1, 2, 3, 4, 5, 6, 7, 8].map((n) => [sizeOf(n, false), sizeOf(n, true)]);
    expect(measured).toEqual([
      [857, 931],
      [923, 997],
      [989, 1_063],
      [1_055, 1_129],
      [1_121, 1_195],
      [1_187, 1_261],
      [1_253, 1_327],
      [1_319, 1_393],
    ]);
  });

  it("refuses with TOO_LARGE what does not fit: 6 positions with the account creation, 7 and 8", () => {
    const outcomes = [
      [5, true],
      [6, false],
      [6, true],
      [7, false],
      [8, false],
    ].map(([count, create]) => {
      const inputs = inputsFor(count as number, create as boolean);
      try {
        return prepare(liquidatePlan(inputs), inputs.liquidator, SIMULATION_LIFETIME).sizeBytes;
      } catch (error: unknown) {
        return error instanceof CompositionRefusal ? error.refusal : "other";
      }
    });
    expect(outcomes).toEqual([1_195, 1_187, "TOO_LARGE", "TOO_LARGE", "TOO_LARGE"]);
  });

  it("refuses with TOO_MANY_ACCOUNTS above the lock limit, which a table does not lift", () => {
    // An exit adapter appending an instruction of 30 more accounts to an 8-position liquidate:
    // 68 accounts. The table covers all of them, so the bytes fit; the locks do not.
    const inputs = inputsFor(8, false);
    const extra: Instruction = {
      programAddress: fresh(),
      accounts: Array.from({ length: 30 }, () => ({
        address: fresh(),
        role: AccountRole.READONLY,
      })),
      data: new Uint8Array(),
    };
    const plan = liquidatePlan({ ...inputs, exitInstructions: [extra] });
    let caught: unknown = null;
    try {
      prepare(plan, inputs.liquidator, SIMULATION_LIFETIME, readyTable(coverOf(plan)));
    } catch (error: unknown) {
      caught = error;
    }
    expect(caught).toBeInstanceOf(CompositionRefusal);
    expect(caught).toMatchObject({
      refusal: "TOO_MANY_ACCOUNTS",
      table: "not_covering",
      accountCount: 67,
    });
    expect((caught as Error).message).toMatch(
      /67 accounts, the limit is 64; a lookup table shrinks bytes, not account locks/,
    );
    // Positive control: without the extra instruction the same table makes it fit.
    expect(
      prepare(
        liquidatePlan(inputs),
        inputs.liquidator,
        SIMULATION_LIFETIME,
        readyTable(coverOf(liquidatePlan(inputs))),
      ).accountCount,
    ).toBe(36);
  });

  it("refuses a zero repayment before building anything", () => {
    expect(() => liquidatePlan({ ...inputsFor(1, false), repay: 0n })).toThrow(CompositionRefusal);
  });

  it("builds the fixture-sized rebalance_hedge at 1,245 bytes and refuses it without a table", () => {
    const plan = rebalanceFor(1);
    expect(plan.computeUnitLimit).toBe(750_000);
    let caught: unknown = null;
    try {
      prepare(plan, CALLER, SIMULATION_LIFETIME);
    } catch (error: unknown) {
      caught = error;
    }
    expect(caught).toMatchObject({ refusal: "TOO_LARGE", table: "none", sizeBytes: 1_245 });
    expect((caught as Error).message).toBe(
      "rebalance_hedge: 1245 bytes, the limit is 1232 without a lookup table, and none is configured (LIQUIDATOR_LOOKUP_TABLE)",
    );
  });

  it("names the table's refusal, and a table that does not cover the transaction", () => {
    const plan = rebalanceFor(1);
    expect(() =>
      prepare(plan, CALLER, SIMULATION_LIFETIME, {
        kind: "refused",
        address: TABLE_ADDRESS,
        reason: "deactivated at slot 5",
      }),
    ).toThrow(/is not usable: deactivated at slot 5$/);
    let caught: unknown = null;
    try {
      prepare(plan, CALLER, SIMULATION_LIFETIME, readyTable([fresh(), fresh()]));
    } catch (error: unknown) {
      caught = error;
    }
    expect(caught).toMatchObject({ refusal: "TOO_LARGE", table: "not_covering" });
    expect((caught as Error).message).toMatch(
      /^rebalance_hedge: 1245 bytes, the limit is 1232 with the lookup table .* \(0 of 34 accounts looked up\): the table does not cover enough/,
    );
  });

  it("measures rebalance_hedge and liquidate for 1, 4 and 8 positions, with and without a table", () => {
    const rows = [1, 4, 8].map((count) => {
      const liquidate = liquidatePlan(inputsFor(count, false));
      const created = liquidatePlan(inputsFor(count, true));
      const rebalance = rebalanceFor(count);
      const row = (plan: InstructionPlan, payer: Address): [number, number] => [
        compiledSize(plan.instructions, payer).sizeBytes,
        compressedSize(plan, payer),
      ];
      return {
        count,
        liquidate: row(liquidate, liquidate.instructions[1]?.accounts?.[0]?.address ?? CALLER),
        created: row(created, created.instructions[2]?.accounts?.[0]?.address ?? CALLER),
        rebalance: row(rebalance, CALLER),
      };
    });
    // [without a table, with a table holding every non-signer account]
    expect(rows).toEqual([
      { count: 1, liquidate: [857, 302], created: [931, 345], rebalance: [1_245, 318] },
      { count: 4, liquidate: [1_055, 314], created: [1_129, 357], rebalance: [1_443, 330] },
      { count: 8, liquidate: [1_319, 330], created: [1_393, 373], rebalance: [1_707, 346] },
    ]);
  });

  it("uses the table only when the transaction does not fit without it", () => {
    const small = liquidatePlan(inputsFor(4, true));
    const payer = small.instructions[2]?.accounts?.[0]?.address ?? CALLER;
    const kept = prepare(small, payer, SIMULATION_LIFETIME, readyTable(coverOf(small)));
    expect(kept).toMatchObject({ lookupTable: null, lookedUpAccounts: 0, sizeBytes: 1_129 });
    const large = liquidatePlan(inputsFor(8, false));
    const largePayer = large.instructions[1]?.accounts?.[0]?.address ?? CALLER;
    const compressed = prepare(large, largePayer, SIMULATION_LIFETIME, readyTable(coverOf(large)));
    expect(compressed).toMatchObject({
      lookupTable: TABLE_ADDRESS,
      sizeWithoutTable: 1_319,
      sizeBytes: 330,
      accountCount: 36,
    });
    expect(() => prepare(large, largePayer, SIMULATION_LIFETIME)).toThrow(/none is configured/);
  });
});

describe("instruction builders", () => {
  it("SetComputeUnitPrice is compute budget instruction 3 with a u64", () => {
    expect(Buffer.from(setComputeUnitPrice(10_000n).data ?? []).toString("hex")).toBe(
      "031027000000000000",
    );
  });

  it("puts the price after the limit when asked, and the fee follows", () => {
    const inputs = liquidateInputsFixture();
    const plan = liquidatePlan({ ...inputs, microLamportsPerUnit: 10_000n });
    expect(
      plan.instructions.map((ix) =>
        Buffer.from(ix.data ?? [])
          .toString("hex")
          .slice(0, 2),
      ),
    ).toEqual(["02", "03", "dfb3e27d302e274a".slice(0, 2)]);
    expect(plan.mainIndex).toBe(2);
    const prepared = prepare(plan, inputs.liquidator, SIMULATION_LIFETIME);
    expect(prepared.feeLamports).toBe(5_000n + 7_000n); // 700,000 units × 0.01 lamport
  });

  it("CreateIdempotent names payer, account, owner, mint, system program, token program", () => {
    const ix = createAssociatedTokenAccountIdempotent({
      payer: DESK_KEEPER,
      account: DESK_KEEPER,
      owner: DESK_KEEPER,
      mint: TOKEN_2022,
      tokenProgram: TOKEN_2022,
    });
    expect(ix.programAddress).toBe("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");
    expect(Array.from(ix.data ?? [])).toEqual([1]);
    expect(ix.accounts?.map((a) => a.role)).toEqual([
      AccountRole.WRITABLE_SIGNER,
      AccountRole.WRITABLE,
      AccountRole.READONLY,
      AccountRole.READONLY,
      AccountRole.READONLY,
      AccountRole.READONLY,
    ]);
    expect(ix.accounts?.[4]?.address).toBe("11111111111111111111111111111111");
  });
});

function liquidateInputsFixture(): LiquidateInputs {
  const [recorded] = recordedCall("liquidate").instructions;
  if (recorded === undefined) throw new Error("no call");
  const at = (index: number): Address => address(recorded.accounts[index]?.pubkey ?? "");
  return {
    liquidator: at(0),
    pool: at(1),
    marginAccount: at(2),
    exit: { asset: at(3), mint: at(4), escrow: at(5), tokenProgram: at(6) },
    liquidatorCollateral: at(7),
    liquidatorUsdc: at(8),
    usdcMint: at(9),
    usdcVault: at(10),
    perpAssetMap: at(12),
    calendar: at(15),
    hedgeTrader: at(16),
    createCollateralAccount: false,
    positions: [{ asset: at(3), mint: at(4) }],
    lists: HEADER_ONLY_TRADER_LISTS,
    repay: 1_000_000_000n,
    microLamportsPerUnit: 0n,
    exitInstructions: [],
  };
}
