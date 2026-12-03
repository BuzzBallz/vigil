import {
  AccountRole,
  address,
  appendTransactionMessageInstructions,
  compileTransaction,
  createTransactionMessage,
  getAddressDecoder,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import type { Address, Instruction } from "@solana/kit";
import { HEADER_ONLY_TRADER_LISTS, decodeMarginAccount, decodePool } from "@vigil/client";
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
import type { LiquidateInputs } from "../liquidator/compose.ts";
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
    const state = await stateOf(world, DESK_KEEPER);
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

describe("transaction limits without a lookup table", () => {
  it("the fixture's liquidate fits; its rebalance_hedge with its budget does not; the two together do not", () => {
    const liquidate = recordedCall("liquidate").instructions;
    const rebalance = recordedCall("rebalance_hedge").instructions;
    const [budgetCall, rebalanceCall] = rebalance;
    const [liquidateCall] = liquidate;
    if (!budgetCall || !rebalanceCall || !liquidateCall) throw new Error("fixture lacks a call");
    const budget = asInstruction(budgetCall);
    const liq = asInstruction(liquidateCall);
    const reb = asInstruction(rebalanceCall);
    expect(compiledSize([budget, liq], DESK_KEEPER)).toEqual({ sizeBytes: 857, accountCount: 22 });
    expect(compiledSize([budget, reb], DESK_KEEPER)).toEqual({
      sizeBytes: 1_245,
      accountCount: 34,
    });
    const both = compiledSize([budget, liq, reb], DESK_KEEPER);
    expect(both.sizeBytes).toBeGreaterThan(MAX_TRANSACTION_BYTES);
    expect(both).toEqual({ sizeBytes: 1_382, accountCount: 37 });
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

  it("refuses with TOO_MANY_ACCOUNTS above the lock limit (checked before the size)", () => {
    const inputs = inputsFor(1, false);
    let caught: unknown = null;
    try {
      prepare(liquidatePlan(inputs), inputs.liquidator, SIMULATION_LIFETIME, {
        maxBytes: 1_232,
        maxAccounts: 21,
      });
    } catch (error: unknown) {
      caught = error;
    }
    expect(caught).toBeInstanceOf(CompositionRefusal);
    expect(caught).toMatchObject({
      refusal: "TOO_MANY_ACCOUNTS",
      accountCount: 22,
      sizeBytes: 857,
    });
    // Positive control: the same transaction at the real limit is accepted.
    expect(
      prepare(liquidatePlan(inputs), inputs.liquidator, SIMULATION_LIFETIME).accountCount,
    ).toBe(22);
  });

  it("refuses a zero repayment before building anything", () => {
    expect(() => liquidatePlan({ ...inputsFor(1, false), repay: 0n })).toThrow(CompositionRefusal);
  });

  it("refuses a rebalance_hedge with one position at the real limit", () => {
    const cash = Object.fromEntries(
      [
        "usdcMint",
        "phusdMint",
        "usdcVault",
        "phusdTransit",
        "tradePhusd",
        "tradeTrader",
        "emberProgram",
        "emberState",
        "emberVault",
        "phoenixProgram",
        "phoenixLogAuthority",
        "phoenixGlobalConfig",
        "phoenixGlobalVault",
        "perpAssetMap",
        "withdrawQueue",
        "tokenProgram",
      ].map((name) => [name, fresh()]),
    ) as unknown as CashPathAccounts;
    const asset = fresh();
    const mint = fresh();
    const plan = rebalancePlan({
      caller: fresh(),
      callerUsdc: fresh(),
      pool: fresh(),
      marginAccount: fresh(),
      asset,
      mint,
      hedgeAuthority: fresh(),
      hedgeTrader: fresh(),
      hedgePhusd: fresh(),
      orderbook: fresh(),
      splineCollection: fresh(),
      cash,
      calendar: fresh(),
      positions: [{ asset, mint }],
      lists: HEADER_ONLY_TRADER_LISTS,
      microLamportsPerUnit: 0n,
    });
    expect(plan.computeUnitLimit).toBe(750_000);
    // Synthetic cash accounts are all distinct (more than mainnet's): the fixture's own call,
    // above, is the exact figure (1,245 bytes).
    expect(() => prepare(plan, fresh(), SIMULATION_LIFETIME)).toThrow(
      /^rebalance_hedge: \d+ bytes, the limit is 1232/,
    );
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
