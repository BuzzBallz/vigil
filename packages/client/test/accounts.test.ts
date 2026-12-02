import { describe, expect, it } from "vitest";

import {
  ASSET_LEN,
  LENDER_POSITION_DISCRIMINATOR,
  LENDER_POSITION_LEN,
  MARGIN_ACCOUNT_LEN,
  POOL_LEN,
  decodeAsset,
  decodeLenderPosition,
  decodeMarginAccount,
  decodePool,
} from "../src/accounts.ts";
import { ACCOUNT_DISCRIMINATORS } from "../src/generated.ts";
import { Writer, key } from "./helpers.ts";

describe("Pool", () => {
  const pool = new Writer().raw(ACCOUNT_DISCRIMINATORS.Pool);
  for (let fill = 1; fill <= 8; fill++) {
    pool.pubkey(fill);
  }
  pool.uint(1_000_000, 8).uint(250_000, 8); // usdc_funded, usdc_defunded
  pool.uint(254, 1).uint(253, 1).uint(252, 1); // bumps
  pool.uint(1, 1).uint(0, 1).uint(1, 1); // guarded, deposits_paused, borrowing_paused
  pool.uint(7, 4).pubkey(0xaa); // risk_params_version, risk_params_hash (32 bytes)
  pool.pubkey(9); // pending_admin
  pool.uint(200, 2).uint(300, 2).uint(8000, 2).uint(4000, 2).uint(1000, 2); // curve, reserve factor
  pool.uint(11, 8).uint(12, 8).uint(13, 8); // max_total_lent, max_total_debt, max_debt_per_account
  pool.uint(9000, 2).uint(150, 2); // max_utilisation_bps, sweep_slippage_bps
  pool.uint(500, 8); // cash
  pool
    .uint(2n ** 70n, 16)
    .uint(5, 16)
    .uint(10n ** 18n, 16)
    .uint(6, 16); // shares, debt shares, index, reserve
  pool.int64(-42n); // last_accrual_ts

  it("reads every field at its offset", () => {
    const data = pool.padTo(0);
    expect(data).toHaveLength(POOL_LEN);
    const decoded = decodePool(data);
    expect(decoded.admin).toBe(key(1));
    expect(decoded.withdrawQueue).toBe(key(8));
    expect(decoded.usdcFunded).toBe(1_000_000n);
    expect([decoded.bump, decoded.usdcVaultBump, decoded.phusdTransitBump]).toEqual([
      254, 253, 252,
    ]);
    expect([decoded.guarded, decoded.depositsPaused, decoded.borrowingPaused]).toEqual([
      true,
      false,
      true,
    ]);
    expect(decoded.riskParamsVersion).toBe(7);
    expect(decoded.riskParamsHash).toEqual(new Uint8Array(32).fill(0xaa));
    expect(decoded.pendingAdmin).toBe(key(9));
    expect(decoded.lending.curve.kinkUtilisationBps).toBe(8000);
    expect(decoded.lending.reserveFactorBps).toBe(1000);
    expect(decoded.lending.maxDebtPerAccount).toBe(13n);
    expect([decoded.lending.maxUtilisationBps, decoded.lending.sweepSlippageBps]).toEqual([
      9000, 150,
    ]);
    expect(decoded.ledger).toEqual({
      cash: 500n,
      totalShares: 2n ** 70n,
      totalDebtShares: 5n,
      borrowIndex: 10n ** 18n,
      reserveScaled: 6n,
      lastAccrualTs: -42n,
    });
  });

  it("refuses a wrong size or a wrong discriminator", () => {
    expect(() => decodePool(pool.padTo(0).subarray(0, POOL_LEN - 1))).toThrow(/472/);
    const other = pool.padTo(0).slice();
    other.fill(0, 0, 1);
    expect(() => decodePool(other)).toThrow(/discriminator/);
  });
});

describe("MarginAccount", () => {
  const build = (version: number, recovery = 1): Uint8Array => {
    const w = new Writer().raw(ACCOUNT_DISCRIMINATORS.MarginAccount);
    for (let fill = 1; fill <= 5; fill++) {
      w.pubkey(fill);
    }
    w.uint(100, 8).uint(40, 8).uint(1, 1).uint(255, 1).uint(254, 1).uint(253, 1).uint(252, 1);
    w.uint(version, 1);
    // slot 0 used, slot 1 empty, slot 2 used, the rest empty
    w.pubkey(0x11).uint(777, 8).pubkey(0).uint(0, 8).pubkey(0x22).uint(888, 8);
    const out = new Writer().raw(w.padTo(MARGIN_ACCOUNT_LEN - 33)).uint(2n ** 100n, 16);
    // carry floors per slot: 500 bps on slot 0, 700 on slot 2
    for (const floor of [500, 0, 700, 0, 0, 0, 0, 0]) {
      out.uint(floor, 2);
    }
    return out.uint(recovery, 1).padTo(0);
  };

  it("reads the occupied slots with their floors, the debt and the recovery state", () => {
    const data = build(5);
    expect(data).toHaveLength(MARGIN_ACCOUNT_LEN);
    const decoded = decodeMarginAccount(data);
    expect(decoded.owner).toBe(key(2));
    expect(decoded.hedgeTrader).toBe(key(5));
    expect([decoded.usdcFunded, decoded.usdcDefunded, decoded.linked]).toEqual([100n, 40n, true]);
    expect([decoded.bump, decoded.tradeBump, decoded.hedgeBump, decoded.tradePhusdBump]).toEqual([
      255, 254, 253, 252,
    ]);
    expect(decoded.positions).toEqual([
      { mint: key(0x11), amount: 777n, hedgeFloorBps: 500 },
      { mint: key(0x22), amount: 888n, hedgeFloorBps: 700 },
    ]);
    expect(decoded.debtShares).toBe(2n ** 100n);
    expect(decoded.recovery).toBe("Sweeping");
  });

  it("asks for a migration when the layout is older", () => {
    expect(() => decodeMarginAccount(build(4))).toThrow(/version 4/);
    expect(() => decodeMarginAccount(build(5).subarray(0, 526))).toThrow(/543/);
    expect(() => decodeMarginAccount(build(5, 3))).toThrow(/recovery state 3/);
  });
});

describe("Asset", () => {
  const build = (valuation: number[], rateAccount?: number): Uint8Array => {
    const w = new Writer().raw(ACCOUNT_DISCRIMINATORS.Asset);
    w.pubkey(1).pubkey(2).pubkey(3).uint(8, 1).uint(1, 1).uint(42, 2); // decimals 8, class Etf, issuer 42
    w.raw(valuation);
    if (rateAccount !== undefined) {
      w.pubkey(rateAccount);
    }
    w.uint(5, 4).pubkey(4).pubkey(5); // perp
    w.uint(0, 1).uint(1, 1).uint(0, 1); // status: borrowing frozen
    w.uint(10_000, 8).uint(1_234, 8).uint(3, 4); // cap, escrowed, params_version
    w.uint(1_000, 8).uint(5_000, 8); // size thresholds
    for (let row = 0; row < 5; row++) {
      for (let pair = 0; pair < 4; pair++) {
        w.uint(row * 100 + pair * 10 + 1, 2).uint(row * 100 + pair * 10 + 2, 2);
      }
    }
    for (let i = 0; i < 8; i++) {
      w.int64(BigInt(i * 10 + 1)).int64(BigInt(i * 10 + 2));
    }
    w.uint(2, 1); // two event windows in use
    w.int64(0n).int64(0n).uint(251, 1); // corporate_action, bump
    w.uint(10n ** 12n, 8)
      .int64(99n)
      .uint(10n ** 12n, 8)
      .uint(300, 2)
      .uint(50, 2)
      .uint(2_000, 2);
    return w.padTo(ASSET_LEN);
  };

  it("reads a PhoenixIndex asset, whose valuation is 5 bytes followed by padding", () => {
    const data = build([0, 9, 0, 0, 0]);
    expect(data).toHaveLength(ASSET_LEN);
    const asset = decodeAsset(data);
    expect(asset.class).toBe("Etf");
    expect([asset.decimals, asset.issuerId]).toEqual([8, 42]);
    expect(asset.valuation).toEqual({ kind: "PhoenixIndex", perpAssetIndex: 9 });
    expect(asset.perp).toEqual({ perpAssetIndex: 5, orderbook: key(4), splineCollection: key(5) });
    expect(asset.status).toEqual({ depositsPaused: false, borrowingFrozen: true, delisted: false });
    expect([asset.capRaw, asset.totalEscrowedRaw, asset.paramsVersion]).toEqual([
      10_000n,
      1_234n,
      3,
    ]);
    expect(asset.weights.sizeThresholdsUsd).toEqual([1_000n, 5_000n]);
    expect(asset.weights.rows).toHaveLength(5);
    expect(asset.weights.rows[4]?.tiers[2]).toEqual({ initial: 421, maintenance: 422 });
    expect(asset.weights.rows[4]?.hedged).toEqual({ initial: 431, maintenance: 432 });
    expect(asset.eventWindows).toEqual([
      { start: 1n, end: 2n },
      { start: 11n, end: 12n },
    ]);
    expect(asset.bump).toBe(251);
    expect(asset.lastMultiplier).toBe(10n ** 12n);
    expect(asset.corporateActionUntil).toBe(99n);
    expect([
      asset.deviationLimitBps,
      asset.bandMarginBps,
      asset.corporateActionThresholdBps,
    ]).toEqual([300, 50, 2_000]);
  });

  it("reads a RateTimesIndex asset, whose valuation fills its 37 bytes", () => {
    const asset = decodeAsset(build([1, 9, 0, 0, 0], 7));
    expect(asset.valuation).toEqual({
      kind: "RateTimesIndex",
      perpAssetIndex: 9,
      rateAccount: key(7),
    });
    expect(asset.perp.perpAssetIndex).toBe(5);
    expect(asset.corporateActionThresholdBps).toBe(2_000);
  });

  it("refuses an unknown valuation variant", () => {
    expect(() => decodeAsset(build([2, 9, 0, 0, 0]))).toThrow(/variant 2/);
  });
});

describe("LenderPosition", () => {
  const data = new Writer()
    .raw(LENDER_POSITION_DISCRIMINATOR)
    .pubkey(1)
    .pubkey(2)
    .uint(2n ** 64n + 5n, 16)
    .uint(254, 1)
    .padTo(0);

  it("reads its 89 bytes", () => {
    expect(data).toHaveLength(LENDER_POSITION_LEN);
    expect(decodeLenderPosition(data)).toEqual({
      pool: key(1),
      owner: key(2),
      shares: 2n ** 64n + 5n,
      bump: 254,
    });
  });

  it("refuses another account's discriminator", () => {
    const pool = data.slice();
    pool.set(ACCOUNT_DISCRIMINATORS.Pool);
    expect(() => decodeLenderPosition(pool)).toThrow(/discriminator/);
  });
});
