/**
 * The unwind's Vigil instructions, rebuilt from derived addresses and pinned
 * byte for byte and account for account to the fixture transactions that
 * succeeded on LiteSVM (`docs/contracts/fixtures/litesvm-flow.json`, flows
 * `unwind`, `hedge_cash` and `borrower_and_weekend_hedge`).
 */

import { address } from "@solana/kit";
import { describe, expect, it } from "vitest";

import { SPL_TOKEN_2022_PROGRAM_ID, SPL_TOKEN_PROGRAM_ID } from "../src/constants.ts";
import {
  beginUnwind,
  computeUnitLimit,
  endUnwind,
  repayFromWallet,
  viewHealth,
  withdrawFromHedge,
} from "../src/unwind/instructions.ts";
import {
  deriveAssetAddress,
  deriveAssociatedTokenAddress,
  deriveEscrowAddress,
  deriveOwnerKeys,
} from "../src/unwind/keys.ts";
import {
  asFixture,
  call,
  fixtureNetwork,
  fixtureOwner,
  fixtureShape,
  instructionOf,
  named,
} from "./unwind-fixture.ts";

const unwind = call("unwind", "unwind:");
const hedgeCash = call("hedge_cash", "withdraw_from_hedge");
const healthCall = call("borrower_and_weekend_hedge", "view_health");
const keys = await deriveOwnerKeys(fixtureNetwork, fixtureOwner);
const begin = instructionOf(unwind, "begin_unwind");
const mint = named(begin, "mint");
const asset = await deriveAssetAddress(fixtureNetwork.programId, keys.pool, mint);
const escrow = await deriveEscrowAddress(fixtureNetwork.programId, keys.marginAccount, mint);
const destination = named(begin, "destination");
const ownerUsdc = named(instructionOf(unwind, "repay"), "owner_usdc");

describe("derived addresses equal the fixture's", () => {
  it("derives the pool, the owner's PDAs, the asset and the escrow", () => {
    expect(keys.pool).toBe(named(begin, "pool"));
    expect(keys.marginAccount).toBe(named(begin, "margin_account"));
    expect(keys.calendar).toBe(named(begin, "health.calendar"));
    expect(keys.hedgeTrader).toBe(named(begin, "health.hedge_trader"));
    expect(asset).toBe(named(begin, "asset"));
    expect(escrow).toBe(named(begin, "escrow"));
    const repay = instructionOf(unwind, "repay");
    expect(keys.allowed).toBe(named(repay, "allowed"));
    expect(keys.tradeAuthority).toBe(named(repay, "trade_authority"));
    expect(keys.usdcVault).toBe(named(repay, "cash.usdc_vault"));
    expect(keys.phusdTransit).toBe(named(repay, "cash.phusd_transit"));
    expect(keys.tradePhusd).toBe(named(repay, "cash.trade_phusd"));
    expect(keys.tradeTrader).toBe(named(repay, "cash.trade_trader"));
    const hedge = instructionOf(hedgeCash, "withdraw_from_hedge");
    expect(keys.hedgeAuthority).toBe(named(hedge, "hedge_authority"));
    expect(keys.hedgePhusd).toBe(named(hedge, "hedge_phusd"));
  });

  it("finds the owner's two token accounts are their associated token accounts", async () => {
    expect(await deriveAssociatedTokenAddress(fixtureOwner, mint, SPL_TOKEN_2022_PROGRAM_ID)).toBe(
      destination,
    );
    expect(
      await deriveAssociatedTokenAddress(
        fixtureOwner,
        fixtureNetwork.usdcMint,
        SPL_TOKEN_PROGRAM_ID,
      ),
    ).toBe(ownerUsdc);
  });

  it("control: another owner derives other addresses", async () => {
    const other = await deriveOwnerKeys(fixtureNetwork, address(named(begin, "pool")));
    expect(other.pool).toBe(keys.pool);
    expect(other.marginAccount).not.toBe(keys.marginAccount);
  });
});

describe("the unwind transaction's instructions are the fixture's, byte for byte", () => {
  it("has the fixture's six instructions in this order", () => {
    expect(unwind.instructions.map((i) => i.instruction || i.program_id)).toEqual([
      "ComputeBudget111111111111111111111111111111",
      "begin_unwind",
      "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb",
      "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA",
      "repay",
      "end_unwind",
    ]);
  });

  it("SetComputeUnitLimit(1,400,000)", () => {
    const fixture = unwind.instructions[0];
    expect(fixture).toBeDefined();
    if (fixture !== undefined) {
      expect(asFixture(computeUnitLimit(1_400_000))).toEqual(fixtureShape(fixture));
    }
  });

  it("begin_unwind(2,000,000,000)", () => {
    const built = beginUnwind(fixtureNetwork, keys, {
      asset,
      mint,
      tokenProgram: SPL_TOKEN_2022_PROGRAM_ID,
      escrow,
      destination,
      amount: 2_000_000_000n,
    });
    expect(asFixture(built)).toEqual(fixtureShape(begin));
    expect(unwind.args["begin_unwind.amount"]).toBe(2_000_000_000);
  });

  it("repay(2,871,000,000, Wallet)", () => {
    const built = repayFromWallet(fixtureNetwork, keys, ownerUsdc, 2_871_000_000n);
    expect(asFixture(built)).toEqual(fixtureShape(instructionOf(unwind, "repay")));
  });

  it("end_unwind() with the position still held", () => {
    const built = endUnwind(fixtureNetwork, keys, [{ asset, mint }]);
    expect(asFixture(built)).toEqual(fixtureShape(instructionOf(unwind, "end_unwind")));
  });

  it("control: end_unwind after a full exit takes no pair, so it differs from the fixture's", () => {
    const built = asFixture(endUnwind(fixtureNetwork, keys, []));
    expect(built.accounts).toHaveLength(10);
    expect(built).not.toEqual(fixtureShape(instructionOf(unwind, "end_unwind")));
  });

  it("control: one unit more in begin_unwind changes the data", () => {
    const built = beginUnwind(fixtureNetwork, keys, {
      asset,
      mint,
      tokenProgram: SPL_TOKEN_2022_PROGRAM_ID,
      escrow,
      destination,
      amount: 2_000_000_001n,
    });
    expect(asFixture(built).data_hex).not.toBe(begin.data_hex);
  });
});

describe("the other instructions the unwind uses", () => {
  it("view_health(None), budget first and view last", () => {
    const fixture = instructionOf(healthCall, "view_health");
    const built = viewHealth(fixtureNetwork, keys, [{ asset, mint }]);
    expect(asFixture(built)).toEqual(fixtureShape(fixture));
  });

  it("withdraw_from_hedge(), the owner as caller", () => {
    const fixture = instructionOf(hedgeCash, "withdraw_from_hedge");
    const built = withdrawFromHedge(fixtureNetwork, keys, {
      asset,
      mint,
      orderbook: named(fixture, "orderbook"),
      splineCollection: named(fixture, "spline_collection"),
      ownerUsdc,
    });
    expect(asFixture(built)).toEqual(fixtureShape(fixture));
  });
});
