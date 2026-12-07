import { generateKeyPairSigner, getAddressEncoder } from "@solana/kit";
import type { Address } from "@solana/kit";
import { decodeMarginAccount, decodePool } from "@vigil/client";
import { describe, expect, it } from "vitest";

import { processAccount } from "../liquidator/account.ts";
import type { AccountOutcome, Context, DecisionSettings } from "../liquidator/account.ts";
import { HEDGE_REBALANCED_DISCRIMINATOR, HEDGE_REBALANCED_LEN } from "../liquidator/events.ts";
import type { LiquidatedEvent } from "../liquidator/events.ts";
import { PROGRAM_CODES, debtOf, valueOfSeized } from "../liquidator/plan.ts";
import type { SimulationOutcome } from "../liquidator/plan.ts";
import { runPass } from "../liquidator/run.ts";
import { fromKeyPairSigner } from "../liquidator/signer.ts";
import {
  MemoryReceipts,
  PROGRAM,
  SPL_TOKEN,
  World,
  TABLE,
  baseSettings,
  contextFor,
  eventLine,
  key,
  okOutcome,
  refusedOutcome,
  seizure,
  stateOf,
  withDebtShares,
} from "./liquidator-world.ts";
import type { Call, WorldOptions } from "./liquidator-world.ts";

const USDC = (whole: number): bigint => BigInt(whole) * 1_000_000n;
const PRICE = 100_000_000n; // $100, micro-USD per share
const MULTIPLIER = 10n ** 12n;
const BONUS_BPS = 150n;
const DECIMALS = 8;

/** The fixture account's debt (pool ledger and debt shares, rounded up). */
function fixtureDebt(world: World): bigint {
  const pool = world.accounts.get(world.poolAddress);
  if (pool === undefined) throw new Error("no pool");
  return debtOf(
    decodeMarginAccount(world.margin()).debtShares,
    decodePool(pool.data).ledger.borrowIndex,
  );
}

function eventFor(
  world: World,
  call: Extract<Call, { kind: "liquidate" }>,
  liquidator: Address,
  cap: bigint,
): LiquidatedEvent {
  const seized = seizure(call.repay, BONUS_BPS, DECIMALS, PRICE, MULTIPLIER);
  const debt = fixtureDebt(world);
  return {
    marginAccount: world.marginAddress,
    liquidator,
    mint: call.mint,
    repay: call.repay,
    received: call.repay,
    cap,
    restoresInitial: false,
    seized,
    positionAfter: 10_000_000_000n - seized,
    priceMaint: PRICE,
    multiplier: MULTIPLIER,
    debtBefore: debt,
    debtAfter: debt - call.repay,
    maintMarginBefore: -1_755_437_500n,
    maintMarginAfter: -1_618_187_500n,
    initialExcessBefore: -2_255_437_500n,
    initialExcessAfter: -2_067_437_500n,
  };
}

const capLine = (cap: bigint): string => `Program log: liquidation cap ${cap.toString()}`;

/** Probes (repay = debt) answered by `probe`; exact repayments accepted with an event; hedges by `hedge`. */
function script(
  world: World,
  liquidator: Address,
  options: {
    readonly probe: (call: Extract<Call, { kind: "liquidate" }>) => SimulationOutcome;
    readonly exact?: (call: Extract<Call, { kind: "liquidate" }>) => SimulationOutcome;
    readonly hedge?: (call: Extract<Call, { kind: "rebalance_hedge" }>) => SimulationOutcome;
    readonly cap?: bigint;
  },
): void {
  const debt = fixtureDebt(world);
  world.respond = (call) => {
    if (call.kind === "rebalance_hedge") {
      return (
        options.hedge ?? ((c) => refusedOutcome(c.index, PROGRAM_CODES.NOTHING_TO_REBALANCE))
      )(call);
    }
    if (call.repay === 2n * debt) {
      return options.probe(call);
    }
    return (
      options.exact ??
      ((c) => okOutcome([eventLine(eventFor(world, c, liquidator, options.cap ?? debt))]))
    )(call);
  };
}

async function decide(world: World, ctx: Context): Promise<AccountOutcome> {
  const state = await stateOf(world, ctx);
  const [raw] = await world.listMarginAccounts();
  if (raw === undefined) throw new Error("no account");
  return processAccount(ctx, state, raw);
}

async function simulationWorld(
  usdcBalance: bigint | null,
  extra: Partial<WorldOptions> = {},
): Promise<{ world: World; liquidator: Address }> {
  const liquidator = key(42);
  const world = await World.create({
    liquidator,
    usdcBalance,
    collateralAccountExists: true,
    ...extra,
  });
  return { world, liquidator };
}

describe("step 1: accounts skipped", () => {
  it("skips an account with no debt", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    world.setMargin(withDebtShares(world.margin(), 0n));
    const decision = await decide(world, contextFor(world, baseSettings(liquidator)));
    expect(decision).toMatchObject({ status: "skipped", reason: "NO_DEBT" });
    expect(world.simulations).toHaveLength(0);
  });

  it("skips an account that is not layout v5", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    const ctx = contextFor(world, baseSettings(liquidator));
    const state = await stateOf(world, ctx);
    const decision = await processAccount(ctx, state, {
      address: key(3),
      data: new Uint8Array(543),
    });
    expect(decision).toMatchObject({ status: "skipped", reason: "UNDECODABLE" });
  });
});

describe("step 2: is the account liquidatable, and for how much", () => {
  it("reads 6115 as healthy and tries nothing else", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    script(world, liquidator, { probe: (c) => refusedOutcome(c.index, 6115) });
    const decision = await decide(world, contextFor(world, baseSettings(liquidator)));
    expect(decision.status).toBe("healthy");
    expect(world.simulations.map((s) => s.call.kind)).toEqual(["liquidate"]);
    // The probe asks for twice the debt (10,255.4375 USDC, rounded up), on a replaced blockhash.
    expect(world.simulations[0]?.call).toMatchObject({ repay: 20_510_875_000n });
    expect(world.simulations[0]?.replaceBlockhash).toBe(true);
  });

  it.each([
    [6112, "OUTSIDE_OPEN"],
    [6113, "PRICE_UNRELIABLE"],
    [6114, "CORPORATE_ACTION"],
  ])("reads %i as a wait (%s), not an error", async (code, reason) => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    script(world, liquidator, { probe: (c) => refusedOutcome(c.index, code) });
    const decision = await decide(world, contextFor(world, baseSettings(liquidator)));
    expect(decision).toMatchObject({ status: "waiting", reason });
  });

  it("reads the cap from the program's log line (6117) and repays exactly the cap", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    const cap = 5_123_456_789n;
    script(world, liquidator, {
      probe: (c) => refusedOutcome(c.index, 6117, [capLine(cap)]),
      cap,
    });
    const decision = await decide(world, contextFor(world, baseSettings(liquidator)));
    expect(decision.status).toBe("would_liquidate");
    expect(decision.plan).toMatchObject({
      cap,
      repay: cap,
      limitedBy: "cap",
    });
    expect(world.simulations.at(-1)?.call).toMatchObject({ kind: "liquidate", repay: cap });
  });

  it("reads an accepted probe as unknown: twice the debt can never be within the cap", async () => {
    const { world, liquidator } = await simulationWorld(USDC(20_000));
    script(world, liquidator, {
      probe: (c) => okOutcome([eventLine(eventFor(world, c, liquidator, c.repay))]),
    });
    const decision = await decide(world, contextFor(world, baseSettings(liquidator)));
    expect(decision).toMatchObject({ status: "unknown", plan: null, failure: null });
    expect(decision.note).toMatch(/accepted twice the debt/);
    expect(world.simulations).toHaveLength(1);
  });

  it("reads a failed USDC transfer as unknown, not as a cap", async () => {
    const { world, liquidator } = await simulationWorld(USDC(3_000));
    script(world, liquidator, {
      probe: (c) => ({
        failure: { instructionIndex: c.index, code: 1, kind: "Custom" },
        logs: [
          `Program ${PROGRAM} invoke [1]`,
          `Program ${SPL_TOKEN} invoke [2]`,
          "Program log: Error: insufficient funds",
          `Program ${SPL_TOKEN} failed: custom program error: 0x1`,
          `Program ${PROGRAM} failed: custom program error: 0x1`,
        ],
        unitsConsumed: 1n,
        accounts: [],
      }),
    });
    const decision = await decide(world, contextFor(world, baseSettings(liquidator)));
    expect(decision).toMatchObject({
      status: "unknown",
      failure: { instructionIndex: 1, code: 1 },
      plan: null,
    });
  });

  it("never reads another failure as healthy: unknown, with the code and the instruction index", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    script(world, liquidator, { probe: (c) => refusedOutcome(c.index, 6004) });
    const decision = await decide(world, contextFor(world, baseSettings(liquidator)));
    expect(decision.status).toBe("unknown");
    expect(decision.failure).toEqual({ instructionIndex: 1, code: 6004, kind: "Custom" });
  });

  it("reads 6117 without its cap line as unknown", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    script(world, liquidator, { probe: (c) => refusedOutcome(c.index, 6117) });
    expect((await decide(world, contextFor(world, baseSettings(liquidator)))).status).toBe(
      "unknown",
    );
  });

  it("reads a failure of the transaction as a whole as unknown", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    script(world, liquidator, {
      probe: () => ({
        failure: { instructionIndex: null, code: null, kind: "AccountNotFound" },
        logs: [],
        unitsConsumed: null,
        accounts: [],
      }),
    });
    const decision = await decide(world, contextFor(world, baseSettings(liquidator)));
    expect(decision).toMatchObject({ status: "unknown", failure: { kind: "AccountNotFound" } });
  });
});

const withTable = (settings: DecisionSettings): DecisionSettings => ({
  ...settings,
  lookupTable: TABLE,
});

describe("step 3: hedge first", () => {
  const capped = (cap: bigint) => (c: Extract<Call, { kind: "liquidate" }>) =>
    refusedOutcome(c.index, 6117, [capLine(cap)]);

  it("simulation mode: reports the hedge and plans on the state before it", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000), { table: true });
    script(world, liquidator, {
      probe: capped(USDC(4_000)),
      hedge: () => okOutcome(),
      cap: USDC(4_000),
    });
    const decision = await decide(world, contextFor(world, withTable(baseSettings(liquidator))));
    expect(decision.status).toBe("would_liquidate");
    expect(decision.hedges).toEqual([expect.objectContaining({ status: "would_be_accepted" })]);
    const hedge = world.simulations.find((s) => s.call.kind === "rebalance_hedge")?.prepared;
    expect(hedge).toMatchObject({ lookupTable: TABLE, sizeWithoutTable: 1_245 });
    expect(hedge?.sizeBytes).toBeLessThanOrEqual(1_232);
    // The liquidation itself fits without the table and does not use it.
    expect(decision.plan).toMatchObject({ lookupTable: null });
    expect(decision.note).toMatch(/two simulations cannot be chained/);
    expect(world.sent).toHaveLength(0);
  });

  it("send mode: sends the hedge, waits, and re-evaluates on the new state", async () => {
    const keyPair = await generateKeyPairSigner();
    const signer = fromKeyPairSigner(keyPair);
    const world = await World.create({
      liquidator: signer.address,
      usdcBalance: USDC(10_000),
      collateralAccountExists: true,
      table: true,
    });
    let hedged = false;
    const debt = fixtureDebt(world);
    world.respond = (call) => {
      if (call.kind === "rebalance_hedge") return okOutcome();
      if (call.repay === 2n * debt)
        return hedged
          ? refusedOutcome(call.index, 6115)
          : refusedOutcome(call.index, 6117, [capLine(USDC(4_000))]);
      throw new Error("no liquidation expected");
    };
    world.onSend = (call) => {
      if (call.kind === "rebalance_hedge") hedged = true;
      return [];
    };
    const receipts = new MemoryReceipts();
    const decision = await decide(
      world,
      contextFor(
        world,
        withTable({ ...baseSettings(signer.address), mode: "send", maxRepay: USDC(5_000) }),
        { signer, receipts },
      ),
    );
    expect(decision.status).toBe("healthy");
    expect(decision.hedges).toEqual([expect.objectContaining({ status: "sent" })]);
    expect(world.sent.map((s) => s.call.kind)).toEqual(["rebalance_hedge"]);
    expect(receipts.written.map((r) => r.kind)).toEqual(["hedge"]);
    // The hedge was re-simulated on a fresh blockhash before signing.
    const rebalances = world.simulations.filter((s) => s.call.kind === "rebalance_hedge");
    expect(rebalances.map((s) => s.replaceBlockhash)).toEqual([true, false]);
    expect(rebalances.map((s) => s.prepared.lookupTable)).toEqual([TABLE, TABLE]);
    expect(receipts.written[0]?.receipt).toMatchObject({
      transaction: { lookupTable: TABLE, sizeWithoutTable: 1_245 },
    });
  });

  it("goes on to liquidate when the hedge has nothing to move (6096)", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000), { table: true });
    script(world, liquidator, { probe: capped(USDC(4_000)), cap: USDC(4_000) });
    const decision = await decide(world, contextFor(world, withTable(baseSettings(liquidator))));
    expect(decision.status).toBe("would_liquidate");
    expect(decision.hedges).toEqual([expect.objectContaining({ status: "nothing_to_move" })]);
  });

  it("without a table a rebalance_hedge does not fit: TOO_LARGE, and the liquidation goes on", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    script(world, liquidator, {
      probe: capped(USDC(4_000)),
      hedge: () => okOutcome(),
      cap: USDC(4_000),
    });
    const decision = await decide(world, contextFor(world, baseSettings(liquidator)));
    expect(decision.status).toBe("would_liquidate");
    expect(decision.hedges).toEqual([
      expect.objectContaining({ status: "refused", kind: "TOO_LARGE" }),
    ]);
    expect(decision.hedges[0]?.detail).toMatch(
      /^rebalance_hedge: 1245 bytes, .*none is configured/,
    );
    expect(world.simulations.some((s) => s.call.kind === "rebalance_hedge")).toBe(false);
  });

  it("tries no hedge when the policy is off", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    script(world, liquidator, {
      probe: capped(USDC(4_000)),
      hedge: () => okOutcome(),
      cap: USDC(4_000),
    });
    const decision = await decide(
      world,
      contextFor(world, { ...baseSettings(liquidator), hedgeFirst: false }),
    );
    expect(decision.hedges).toEqual([]);
    expect(world.simulations.some((s) => s.call.kind === "rebalance_hedge")).toBe(false);
  });
});

describe("step 4: the amount", () => {
  const cap = USDC(5_000);
  const probe = (c: Extract<Call, { kind: "liquidate" }>): SimulationOutcome =>
    refusedOutcome(c.index, 6117, [capLine(cap)]);

  it("is the cap when the balance and the maximum allow it", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    script(world, liquidator, { probe, cap });
    const decision = await decide(
      world,
      contextFor(world, { ...baseSettings(liquidator), maxRepay: USDC(6_000) }),
    );
    expect(decision.plan).toMatchObject({ repay: cap, limitedBy: "cap" });
  });

  it("is the balance when it is below the cap", async () => {
    const { world, liquidator } = await simulationWorld(USDC(1_234));
    script(world, liquidator, { probe, cap });
    expect((await decide(world, contextFor(world, baseSettings(liquidator)))).plan).toMatchObject({
      repay: USDC(1_234),
      limitedBy: "balance",
    });
  });

  it("is the maximum when it is below the cap and the balance", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    script(world, liquidator, { probe, cap });
    const decision = await decide(
      world,
      contextFor(world, { ...baseSettings(liquidator), maxRepay: USDC(25) }),
    );
    expect(decision.plan).toMatchObject({ repay: USDC(25), limitedBy: "max" });
  });

  it("refuses with ZERO_BALANCE when the liquidator holds no USDC, or has no USDC account", async () => {
    for (const balance of [0n, null]) {
      const { world, liquidator } = await simulationWorld(balance);
      script(world, liquidator, { probe, cap });
      const decision = await decide(world, contextFor(world, baseSettings(liquidator)));
      expect(decision).toMatchObject({ status: "refused", reason: "ZERO_BALANCE" });
      expect(world.simulations).toHaveLength(1);
    }
  });

  it("refuses with BELOW_ONE_RAW_UNIT when the exact repayment buys nothing (6000)", async () => {
    const { world, liquidator } = await simulationWorld(1n);
    script(world, liquidator, {
      probe,
      exact: (c) => refusedOutcome(c.index, 6000, [capLine(cap)]),
    });
    const decision = await decide(world, contextFor(world, baseSettings(liquidator)));
    expect(decision).toMatchObject({ status: "refused", reason: "BELOW_ONE_RAW_UNIT" });
  });

  it("refuses with BELOW_ONE_RAW_UNIT when the probe itself answers 6000", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    script(world, liquidator, { probe: (c) => refusedOutcome(c.index, 6000, [capLine(cap)]) });
    expect(await decide(world, contextFor(world, baseSettings(liquidator)))).toMatchObject({
      status: "refused",
      reason: "BELOW_ONE_RAW_UNIT",
    });
  });
});

describe("step 4: the cap margin", () => {
  const cap = USDC(5_000);
  const probe = (c: Extract<Call, { kind: "liquidate" }>): SimulationOutcome =>
    refusedOutcome(c.index, 6117, [capLine(cap)]);
  const margined = (liquidator: Address): DecisionSettings => ({
    ...baseSettings(liquidator),
    capMarginBps: 50n,
  });

  it("repays the cap less 50 bps when the cap binds, and keeps the program's cap in the plan", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    script(world, liquidator, { probe, cap });
    const decision = await decide(world, contextFor(world, margined(liquidator)));
    expect(decision.status).toBe("would_liquidate");
    expect(decision.plan).toMatchObject({
      cap,
      repay: USDC(4_975),
      limitedBy: "cap",
      capMarginBps: 50n,
    });
    // The exact simulation and the profit both use the repayment after the margin.
    expect(world.simulations.at(-1)?.call).toMatchObject({ kind: "liquidate", repay: USDC(4_975) });
    expect(decision.plan?.profit.repay).toBe(USDC(4_975));
    expect(decision.plan?.event.repay).toBe(USDC(4_975));
  });

  it("repays a balance between the cap less its margin and the cap as the margined cap", async () => {
    const { world, liquidator } = await simulationWorld(USDC(4_990));
    script(world, liquidator, { probe, cap });
    const decision = await decide(world, contextFor(world, margined(liquidator)));
    expect(decision.plan).toMatchObject({
      repay: USDC(4_975),
      limitedBy: "cap",
      capMarginBps: 50n,
    });
  });

  it("takes no margin off a balance that binds", async () => {
    const { world, liquidator } = await simulationWorld(USDC(1_234));
    script(world, liquidator, { probe, cap });
    const decision = await decide(world, contextFor(world, margined(liquidator)));
    expect(decision.plan).toMatchObject({
      cap,
      repay: USDC(1_234),
      limitedBy: "balance",
      capMarginBps: 0n,
    });
  });

  it("takes no margin off a maximum that binds", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    script(world, liquidator, { probe, cap });
    const decision = await decide(
      world,
      contextFor(world, { ...margined(liquidator), maxRepay: USDC(25) }),
    );
    expect(decision.plan).toMatchObject({
      cap,
      repay: USDC(25),
      limitedBy: "max",
      capMarginBps: 0n,
    });
  });
});

describe("step 5: the exit position", () => {
  it("takes the position with the largest executable repayment", async () => {
    const second = key(77);
    const { world, liquidator } = await simulationWorld(USDC(10_000), {
      extraPositions: [{ mint: second, amount: 5_000_000_000n }],
    });
    script(world, liquidator, {
      probe: (c) =>
        refusedOutcome(c.index, 6117, [capLine(c.mint === second ? USDC(3_000) : USDC(2_000))]),
    });
    const decision = await decide(world, contextFor(world, baseSettings(liquidator)));
    expect(decision.plan).toMatchObject({ exitSlot: 1, mint: second, repay: USDC(3_000) });
    expect(decision.positions.map((p) => p.verdict.kind)).toEqual(["capped", "capped"]);
  });

  it("takes the first slot on a tie (both limited by the balance)", async () => {
    const second = key(77);
    const { world, liquidator } = await simulationWorld(USDC(1_000), {
      extraPositions: [{ mint: second, amount: 5_000_000_000n }],
    });
    script(world, liquidator, {
      probe: (c) =>
        refusedOutcome(c.index, 6117, [capLine(c.mint === second ? USDC(3_000) : USDC(2_000))]),
    });
    const decision = await decide(world, contextFor(world, baseSettings(liquidator)));
    expect(decision.plan).toMatchObject({ exitSlot: 0, repay: USDC(1_000), limitedBy: "balance" });
  });

  it("a healthy answer on any position makes the account healthy", async () => {
    const second = key(77);
    const { world, liquidator } = await simulationWorld(USDC(1_000), {
      extraPositions: [{ mint: second, amount: 5_000_000_000n }],
    });
    script(world, liquidator, {
      probe: (c) =>
        c.mint === second ? refusedOutcome(c.index, 6115) : refusedOutcome(c.index, 6113),
    });
    expect((await decide(world, contextFor(world, baseSettings(liquidator)))).status).toBe(
      "healthy",
    );
  });
});

describe("steps 6 and 7: the event and the profit", () => {
  const cap = USDC(1_000);
  const probe = (c: Extract<Call, { kind: "liquidate" }>): SimulationOutcome =>
    refusedOutcome(c.index, 6117, [capLine(cap)]);

  it("values the seizure at the event's price and multiplier, net of the sale cost and the fee", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    script(world, liquidator, { probe, cap });
    const decision = await decide(
      world,
      contextFor(world, baseSettings(liquidator), { saleCostBps: 100n }),
    );
    const plan = decision.plan;
    if (plan === null) throw new Error("no plan");
    // 1,000 USDC buys 10.15 TSLAx at $100 (bonus 1.5%): 1,015 USDC of value.
    expect(plan.event.seized).toBe(1_015_000_000n);
    expect(plan.profit.valueOfSeized).toBe(USDC(1_015));
    expect(plan.profit.saleCost).toBe(10_150_000n); // 1% of 1,015, rounded up
    // One signature, no priority fee: 5,000 lamports at 200 USDC per SOL = 1,000 atoms.
    expect(plan.feeLamports).toBe(5_000n);
    expect(plan.profit.networkFee).toBe(1_000n);
    expect(plan.profit.profit).toBe(USDC(1_015) - USDC(1_000) - 10_150_000n - 1_000n);
    expect(plan.collateralAccountCreated).toBe(false);
    expect(plan.rentLockedLamports).toBe(0n);
    expect(plan.event).toMatchObject({ repay: cap, mint: decision.mint });
  });

  it("refuses with UNPROFITABLE below the minimum, and a negative minimum lets a small loss through", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    script(world, liquidator, { probe, cap });
    const refused = await decide(
      world,
      contextFor(
        world,
        { ...baseSettings(liquidator), minProfit: USDC(10) },
        { saleCostBps: 10_000n },
      ),
    );
    expect(refused).toMatchObject({ status: "refused", reason: "UNPROFITABLE" });
    expect(refused.plan?.profit.profit).toBe(-USDC(1_000) - 1_000n);
    const accepted = await decide(
      world,
      contextFor(
        world,
        { ...baseSettings(liquidator), minProfit: -USDC(1_001) },
        { saleCostBps: 10_000n },
      ),
    );
    expect(accepted.status).toBe("would_liquidate");
  });

  it("charges the priority fee and reports the collateral account's rent as locked", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000), {
      collateralAccountExists: false,
    });
    script(world, liquidator, { probe, cap });
    const decision = await decide(
      world,
      contextFor(world, { ...baseSettings(liquidator), microLamportsPerUnit: 10_000n }),
    );
    const plan = decision.plan;
    if (plan === null) throw new Error("no plan");
    // 740,000 units (700k + 40k for the account creation) × 10,000 µlamports = 7,400 lamports.
    expect(plan.computeUnitLimit).toBe(740_000);
    expect(plan.feeLamports).toBe(5_000n + 7_400n);
    expect(plan.collateralAccountCreated).toBe(true);
    expect(plan.rentLockedLamports).toBe(2_074_080n);
    expect(
      world.simulations.every((s) => s.call.kind !== "liquidate" || s.call.createsAccount),
    ).toBe(true);
  });

  it("refuses an event that names another account (EVENT_MISMATCH) and a success without an event (NO_EVENT)", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    script(world, liquidator, { probe, exact: () => okOutcome() });
    expect(await decide(world, contextFor(world, baseSettings(liquidator)))).toMatchObject({
      status: "refused",
      reason: "NO_EVENT",
    });
    script(world, liquidator, {
      probe,
      exact: (c) =>
        okOutcome([eventLine({ ...eventFor(world, c, liquidator, cap), marginAccount: key(5) })]),
    });
    expect(await decide(world, contextFor(world, baseSettings(liquidator)))).toMatchObject({
      status: "refused",
      reason: "EVENT_MISMATCH",
    });
  });

  it("the value matches the seizure formula of the interface", () => {
    const event = {
      seized: 1_015_000_000n,
      multiplier: MULTIPLIER,
      priceMaint: PRICE,
    } as LiquidatedEvent;
    expect(valueOfSeized(event, DECIMALS)).toBe(USDC(1_015));
  });
});

/** A `HedgeRebalanced` log line: the short `before` to `after` lots, `added` atoms lent. */
function hedgeLine(before: bigint, after: bigint, added: bigint): string {
  const bytes = new Uint8Array(HEDGE_REBALANCED_LEN);
  bytes.set(HEDGE_REBALANCED_DISCRIMINATOR, 0);
  bytes.set(getAddressEncoder().encode(PROGRAM), 8);
  const view = new DataView(bytes.buffer);
  view.setBigUint64(104, before, true);
  view.setBigUint64(112, after, true);
  view.setBigUint64(120, after, true);
  view.setBigUint64(104 + 17 * 8, added, true);
  return `Program data: ${Buffer.from(bytes).toString("base64")}`;
}

describe("send mode: the liquidation, its receipt and the trim", () => {
  async function sendWorld(
    trim: "needed" | "nothing" | "grows" | "silent",
    table = true,
  ): Promise<{ decision: AccountOutcome; world: World; receipts: MemoryReceipts }> {
    const signer = fromKeyPairSigner(await generateKeyPairSigner());
    const world = await World.create({
      liquidator: signer.address,
      usdcBalance: USDC(10_000),
      collateralAccountExists: true,
      table,
    });
    const cap = USDC(2_000);
    const debt = fixtureDebt(world);
    let liquidated = false;
    world.respond = (call) => {
      if (call.kind === "rebalance_hedge") {
        if (!liquidated || trim === "nothing") {
          return refusedOutcome(call.index, 6096);
        }
        // A trim shortens the short and lends nothing; on an account still below its initial
        // level the program grows the hedge instead (6 Dec's rehearsal on mainnet's state).
        return trim === "needed"
          ? okOutcome([hedgeLine(10n, 4n, 0n)])
          : trim === "grows"
            ? okOutcome([hedgeLine(0n, 13n, 1_061_519n)])
            : okOutcome();
      }
      if (call.repay === 2n * debt) return refusedOutcome(call.index, 6117, [capLine(cap)]);
      return okOutcome([eventLine(eventFor(world, call, signer.address, cap))]);
    };
    world.onSend = (call) => {
      if (call.kind === "liquidate") {
        liquidated = true;
        return [eventLine(eventFor(world, call, signer.address, cap))];
      }
      return [];
    };
    const receipts = new MemoryReceipts();
    const decision = await decide(
      world,
      contextFor(
        world,
        {
          ...baseSettings(signer.address),
          mode: "send",
          maxRepay: USDC(5_000),
          lookupTable: table ? TABLE : null,
        },
        { signer, receipts },
      ),
    );
    return { decision, world, receipts };
  }

  it("re-simulates on a fresh blockhash, sends, writes the receipt and sends the trim", async () => {
    const { decision, world, receipts } = await sendWorld("needed");
    expect(decision.status).toBe("liquidated");
    expect(world.sent.map((s) => s.call.kind)).toEqual(["liquidate", "rebalance_hedge"]);
    const liquidations = world.simulations.filter((s) => s.call.kind === "liquidate");
    // probe, exact (replaced blockhash), exact again on the fresh blockhash.
    expect(liquidations.map((s) => s.replaceBlockhash)).toEqual([true, true, false]);
    expect(decision.trim).toMatchObject({ status: "sent" });
    expect(receipts.written.map((r) => r.kind)).toEqual(["liquidate", "trim"]);
    // The liquidation fits without the table; the trim needs it.
    expect(liquidations.at(-1)?.prepared.lookupTable).toBeNull();
    const trims = world.simulations.filter((s) => s.call.kind === "rebalance_hedge");
    expect(trims.at(-1)?.prepared).toMatchObject({ lookupTable: TABLE });
    const receipt = receipts.written[0]?.receipt as Record<string, unknown>;
    expect(receipt).toMatchObject({
      schema: "vigil.liquidator-receipt/1",
      kind: "liquidate",
      outcome: "success",
      transaction: { signature: decision.signature, feeLamports: 5_000n },
    });
    expect(receipt["event"]).toMatchObject({ repay: USDC(2_000), seized: 2_030_000_000n });
    expect((receipt["unproven"] as string[]).length).toBeGreaterThan(0);
    expect(
      JSON.stringify(receipt, (_, v: unknown) => (typeof v === "bigint" ? v.toString() : v)),
    ).not.toMatch(/keypair|http/i);
  });

  it("6096 after the liquidation means nothing to trim, not an error", async () => {
    const { decision, world } = await sendWorld("nothing");
    expect(decision.status).toBe("liquidated");
    expect(decision.trim).toMatchObject({ status: "nothing_to_move" });
    expect(world.sent.map((s) => s.call.kind)).toEqual(["liquidate"]);
  });

  it("a rebalance that would grow the hedge after the liquidation is not sent as a trim", async () => {
    const { decision, world, receipts } = await sendWorld("grows");
    expect(decision.status).toBe("liquidated");
    expect(decision.trim).toMatchObject({ status: "refused" });
    expect(decision.trim?.detail).toMatch(
      /grow or top up the hedge \(short 0 -> 13 lots, margin lent 1061519 atoms\)/,
    );
    expect(world.sent.map((s) => s.call.kind)).toEqual(["liquidate"]);
    expect(receipts.written.map((r) => r.kind)).toEqual(["liquidate"]);
  });

  it("an accepted rebalance without its event is not sent as a trim", async () => {
    const { decision, world } = await sendWorld("silent");
    expect(decision.trim).toMatchObject({ status: "refused" });
    expect(decision.trim?.detail).toMatch(/no HedgeRebalanced event/);
    expect(world.sent.map((s) => s.call.kind)).toEqual(["liquidate"]);
  });

  it("without a table the trim is refused TOO_LARGE after a confirmed liquidation", async () => {
    const { decision, world, receipts } = await sendWorld("needed", false);
    expect(decision.status).toBe("liquidated");
    expect(decision.trim).toMatchObject({ status: "refused", kind: "TOO_LARGE" });
    expect(decision.trim?.detail).toMatch(/none is configured/);
    expect(world.sent.map((s) => s.call.kind)).toEqual(["liquidate"]);
    expect(receipts.written.map((r) => r.kind)).toEqual(["liquidate"]);
  });

  it("sends nothing when the fresh simulation no longer agrees", async () => {
    const signer = fromKeyPairSigner(await generateKeyPairSigner());
    const world = await World.create({
      liquidator: signer.address,
      usdcBalance: USDC(10_000),
      collateralAccountExists: true,
    });
    const debt = fixtureDebt(world);
    world.respond = (call) => {
      if (call.kind === "rebalance_hedge") return refusedOutcome(call.index, 6096);
      if (call.repay === 2n * debt) return refusedOutcome(call.index, 6117, [capLine(USDC(2_000))]);
      const fresh = world.simulations.at(-1)?.replaceBlockhash === false;
      return fresh
        ? refusedOutcome(call.index, 6115)
        : okOutcome([eventLine(eventFor(world, call, signer.address, USDC(2_000)))]);
    };
    const decision = await decide(
      world,
      contextFor(
        world,
        { ...baseSettings(signer.address), mode: "send", maxRepay: USDC(5_000) },
        { signer },
      ),
    );
    expect(decision.status).toBe("unknown");
    expect(decision.reason).toBe("STALE_PLAN:SIMULATION_FAILED");
    expect(world.sent).toHaveLength(0);
  });
});

describe("the pass", () => {
  it("one failing account does not stop the pass", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    script(world, liquidator, { probe: (c) => refusedOutcome(c.index, 6115) });
    const margin = world.margin();
    world.listMarginAccounts = () =>
      Promise.resolve([
        { address: key(9), data: margin },
        { address: world.marginAddress, data: margin },
      ]);
    world.failReads = 1;
    const summary = await runPass(contextFor(world, baseSettings(liquidator)));
    expect(summary.accounts).toBe(2);
    expect(summary.byStatus.failed).toBe(1);
    expect(summary.byStatus.healthy).toBe(1);
  });

  it("reports a missing pool without failing", async () => {
    const { world, liquidator } = await simulationWorld(USDC(10_000));
    world.accounts.delete(world.poolAddress);
    const summary = await runPass(contextFor(world, baseSettings(liquidator)));
    expect(summary).toMatchObject({ poolFound: false, accounts: 0 });
  });
});
