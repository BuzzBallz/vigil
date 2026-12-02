import { describe, expect, it } from "vitest";

import type { Pool } from "../src/accounts.ts";
import { lendInstruction, redeemInstruction } from "../src/instructions.ts";
import {
  atomsForRedeem,
  borrowRateBps,
  lendHeadroom,
  sharesForLend,
  utilisation,
} from "../src/lending.ts";
import { key } from "./helpers.ts";

const WAD = 10n ** 18n;

/** Launch parameters of `init_pool`: 2% at 0, 12% at the 80% kink, 72% at 100%; cap 200 USDC. */
function pool(ledger: Partial<Pool["ledger"]>): Pool {
  return {
    lending: {
      curve: {
        baseRateBps: 200,
        slopeBelowBps: 1000,
        kinkUtilisationBps: 8000,
        slopeAboveBps: 6000,
      },
      reserveFactorBps: 1000,
      maxTotalLent: 200_000_000n,
      maxTotalDebt: 0n,
      maxDebtPerAccount: 0n,
    },
    ledger: {
      cash: 0n,
      totalShares: 0n,
      totalDebtShares: 0n,
      borrowIndex: WAD,
      reserveScaled: 0n,
      lastAccrualTs: 0n,
      ...ledger,
    },
  } as Pool;
}

describe("shares", () => {
  it("mints 1,000 shares per atom into an empty pool", () => {
    expect(sharesForLend(pool({}).ledger, 100_000_000n)).toBe(100_000_000_000n);
  });

  it("pays back the atoms lent when nothing has accrued", () => {
    const after = pool({ cash: 100_000_000n, totalShares: 100_000_000_000n }).ledger;
    expect(atomsForRedeem(after, 100_000_000_000n)).toBe(100_000_000n);
  });

  it("rounds the payout down and the shares minted down", () => {
    const ledger = pool({ cash: 3n, totalShares: 3_000n }).ledger;
    expect(atomsForRedeem(ledger, 1_999n)).toBe(1n);
    expect(sharesForLend(ledger, 1n)).toBe(1_000n);
  });
});

describe("utilisation and rate", () => {
  it("is 0 for an empty pool and 2% at 0 utilisation", () => {
    expect(utilisation(pool({}).ledger)).toBe(0n);
    expect(borrowRateBps(pool({}))).toBe(200n);
  });

  it("is 12% at the kink (800 borrowed against 200 cash)", () => {
    const kinked = pool({ cash: 200n, totalDebtShares: 800n });
    expect(utilisation(kinked.ledger)).toBe((WAD * 8n) / 10n);
    expect(borrowRateBps(kinked)).toBe(1_200n);
  });

  it("is 72% when everything is borrowed", () => {
    expect(borrowRateBps(pool({ totalDebtShares: 1_000n }))).toBe(7_200n);
  });
});

describe("cap", () => {
  it("leaves the room under max_total_lent", () => {
    expect(lendHeadroom(pool({ cash: 150_000_000n }))).toBe(50_000_000n);
    expect(lendHeadroom(pool({ cash: 300_000_000n }))).toBe(0n);
  });
});

describe("lend and redeem instructions", () => {
  const accounts = {
    lender: key(1),
    pool: key(2),
    lenderPosition: key(3),
    allowed: key(4),
    usdcMint: key(5),
    usdcVault: key(6),
    lenderUsdc: key(7),
  };

  it("encodes the amount as a little-endian u64 after the discriminator", () => {
    const instruction = lendInstruction(accounts, 0x0102n);
    expect(Array.from(instruction.data ?? [])).toEqual([
      0x59, 0x22, 0x4b, 0xa8, 0x7a, 0x2f, 0xb9, 0x2d, 0x02, 0x01, 0, 0, 0, 0, 0, 0,
    ]);
  });

  it("encodes the shares as a u128 and uses the same nine accounts", () => {
    const instruction = redeemInstruction(accounts, 2n ** 70n);
    expect(instruction.data).toHaveLength(8 + 16);
    expect(instruction.data?.[8 + 8]).toBe(64);
    expect(instruction.data?.slice(0, 8)).toEqual(
      Uint8Array.of(0xb8, 0x0c, 0x56, 0x95, 0x46, 0xc4, 0x61, 0xe1),
    );
    expect(instruction.accounts).toHaveLength(9);
    expect(instruction.accounts?.[0]?.address).toBe(accounts.lender);
  });
});
