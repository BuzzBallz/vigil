import assert from "node:assert/strict";
import { describe, it } from "node:test";

import type { Address } from "@solana/kit";
import type { HealthView, SessionState } from "@vigil/client";

import type { ClockAsset } from "../lib/clock.ts";
import { applyDemo, startingBook } from "../lib/demo.ts";
import type { DeskAccount } from "../lib/desk.ts";
import {
  accountEquity,
  accountStrip,
  collateralRows,
  demoDesk,
  exposures,
  perpRows,
  totalPnl,
} from "../lib/desk-view.ts";
import type { DeskMarket } from "../lib/leverage.ts";
import type { TraderMargin } from "../lib/phoenix-trader.ts";
import { riskParams } from "../lib/risk-params.ts";
import { toWeights } from "../lib/weights.ts";

const TSLAX = "XsDoVfqeBukxuZHWhdvWHBhgEHjGNst4MLodqsJHzoB" as Address;
const tsla: DeskMarket = {
  symbol: "TSLA",
  markTicks: 41_639n,
  orderbook: "9ZKCwuQDRYkxoMhwk8aiKfYmUYfymdtnYhprf995JmD2" as Address,
  tickSize: 10n,
  baseLotDecimals: 3,
  afterHours: false,
  // TSLA's first tier on mainnet, 6 Dec 2026 (test/leverage.test.ts reads it from the snapshot).
  leverageTiers: [
    { upperBoundLots: 13_602_112n, maxLeverage: 20n },
    { upperBoundLots: 13_602_113n, maxLeverage: 1n },
    { upperBoundLots: 13_602_114n, maxLeverage: 1n },
    { upperBoundLots: 13_602_115n, maxLeverage: 1n },
  ],
};

const view = (change: Partial<HealthView>): HealthView => ({
  flags: 0,
  session: "EXTENDED",
  nextSession: "NIGHT",
  linked: true,
  healthy: true,
  unixTimestamp: 0n,
  slot: 0n,
  creditInit: 0n,
  creditMaint: 0n,
  equity: 0n,
  debt: 0n,
  buyingPower: 0n,
  positions: [],
  ...change,
});

/** The launch's figures of 4 Dec in shape: 0.02619886 TSLAx, 4 USDC borrowed. */
const position = (creditInit: bigint): HealthView["positions"][number] => ({
  mint: TSLAX,
  amountRaw: 2_619_886n,
  value: 10_000_000n,
  creditInit,
  hedged: 5_800_000n,
  flags: 0,
});
const desk = {
  borrower: { collaterals: [{ asset: { mint: TSLAX, decimals: 8 } }] },
  health: {
    now: view({
      creditInit: 6_200_000n,
      creditMaint: 7_000_000n,
      equity: 500_000n,
      debt: 4_000_000n,
      buyingPower: 2_700_000n,
      positions: [position(6_200_000n)],
    }),
    next: view({
      session: "NIGHT",
      creditInit: 5_000_000n,
      creditMaint: 6_000_000n,
      equity: 500_000n,
      debt: 4_000_000n,
      buyingPower: 1_500_000n,
      positions: [position(5_000_000n)],
    }),
  },
} as unknown as DeskAccount;

void describe("the account strip", () => {
  void it("reads the weight, the limit and the health from the program's own views", () => {
    assert.deepEqual(accountStrip(desk), {
      session: "EXTENDED",
      nextSession: "NIGHT",
      collateralValue: 10_000_000n,
      weightNowBps: 6_200,
      weightNextBps: 5_000,
      borrowLimit: 6_700_000n,
      borrowLimitNext: 5_500_000n,
      available: 2_700_000n,
      debt: 4_000_000n,
      healthLevel: 0.4666,
      healthMargin: 3_500_000n,
      healthy: true,
    });
  });

  void it("is nothing without a margin account, and never borrows below zero", () => {
    assert.equal(accountStrip({ ...desk, health: null }), null);
    const under = {
      ...desk,
      health: { now: view({ debt: 9n, buyingPower: -9n, healthy: false }), next: null },
    } as DeskAccount;
    const strip = accountStrip(under);
    assert.equal(strip?.available, 0n);
    assert.equal(strip.healthMargin, -9n);
    assert.equal(strip.healthLevel, 0);
    assert.equal(strip.weightNowBps, null);
    assert.equal(strip.borrowLimitNext, null);
  });

  void it("lists each collateral with its weight now and in the next session", () => {
    assert.deepEqual(collateralRows(desk), [
      {
        mint: TSLAX,
        token: "TSLAx",
        amount: { raw: 2_619_886n, decimals: 8 },
        value: 10_000_000n,
        weightNowBps: 6_200,
        weightNextBps: 5_000,
        credit: 6_200_000n,
        hedged: 5_800_000n,
      },
    ]);
  });
});

void describe("the positions table", () => {
  const hedge = {
    authority: TSLAX,
    cash: 563_782n,
    hot: false,
    positions: [{ assetId: 42, baseLots: -14n, virtualQuoteLots: 5_760_160n }],
  };
  const trade = {
    authority: TSLAX,
    cash: 3_998_838n,
    hot: true,
    positions: [
      { assetId: 42, baseLots: 1n, virtualQuoteLots: -369_890n },
      { assetId: 7, baseLots: 5n, virtualQuoteLots: -100n },
      { assetId: 9, baseLots: 0n, virtualQuoteLots: 0n },
    ],
  };

  void it("puts the trading account first, then the hedge, and skips resting-order markers", () => {
    const rows = perpRows({ trade, hedge, markets: { 42: tsla, 7: null } });
    assert.deepEqual(
      rows.map((row) => [row.key, row.value?.side ?? null, row.value?.pnl ?? null]),
      [
        ["trading-42", "long", 46_500n],
        ["trading-7", null, null],
        ["hedge-42", "short", -69_300n],
      ],
    );
    assert.deepEqual(totalPnl(rows), { pnl: -22_800n, partial: true });
    assert.deepEqual(totalPnl(rows.filter((row) => row.assetId === 42)), {
      pnl: -22_800n,
      partial: false,
    });
  });

  void it("shows nothing for accounts that do not exist", () => {
    assert.deepEqual(perpRows({ trade: null, hedge: null, markets: {} }), []);
  });

  void it("hands leverage the rows of one account that carry a mark", () => {
    const rows = perpRows({ trade, hedge, markets: { 42: tsla, 7: null } });
    assert.deepEqual(exposures(rows, "trading"), [
      { assetId: 42, lots: 1n, perLot: 416_390n, tiers: tsla.leverageTiers },
    ]);
    assert.deepEqual(exposures(rows, "hedge"), [
      { assetId: 42, lots: -14n, perLot: 416_390n, tiers: tsla.leverageTiers },
    ]);
  });

  void it("takes Phoenix's effective collateral as the equity, moved with the PnL since", () => {
    const rows = perpRows({ trade, hedge, markets: { 42: tsla } });
    // Without the margin view: cash plus the PnL at the marks on screen.
    assert.equal(accountEquity(trade.cash, rows, "trading", null), 3_998_838n + 46_500n);
    assert.equal(accountEquity(hedge.cash, rows, "hedge", null), 563_782n - 69_300n);
    const margin: TraderMargin = {
      positionCount: 1,
      liquidatable: false,
      collateral: 3_998_838n,
      effectiveCollateral: 4_040_000n,
      withdrawable: 0n,
      initialMargin: 0n,
      maintenanceMargin: 0n,
      unrealizedPnl: 40_000n,
      unsettledFunding: 0n,
    };
    // Read at the same mark, it is Phoenix's figure; the mark moved by 6,500 micro-USD of PnL since.
    assert.equal(accountEquity(trade.cash, rows, "trading", margin), 4_040_000n + 6_500n);
  });
});

void describe("the demo's desk", () => {
  const aapl = riskParams.hashed.assets.find((asset) => asset.token === "AAPLx");
  assert.ok(aapl?.weight_table);
  const assets: ClockAsset[] = [
    { ...aapl, weights: toWeights(aapl.weight_table), source: "risk-params" },
  ];
  const state: SessionState = {
    session: "OPEN",
    nextSession: "EXTENDED",
    nextBoundary: 0,
    pre: false,
  };

  void it("prices the fictional book with the real weights and the mark it is given", () => {
    const funded = applyDemo(
      startingBook(aapl.mint),
      { kind: "borrowTrade", amount: "500" },
      assets,
      state,
    );
    assert.ok(funded.ok);
    const bought = applyDemo(
      funded.book,
      { kind: "order", market: { index: 42, ...tsla }, side: "buy", size: "1", reduceOnly: false },
      assets,
      state,
    );
    assert.ok(bought.ok);
    const later = demoDesk(bought.book, assets, state, { 42: { ...tsla, markTicks: 42_000n } });
    assert.equal(later.strip.debt, 5_500_000_000n);
    assert.equal(later.strip.collateralValue, 10_000_000_000n);
    assert.equal(later.strip.session, "OPEN");
    assert.equal(later.collateral.length, 1);
    assert.equal(later.collateral[0]?.credit, later.strip.borrowLimit);
    assert.equal(later.collateral[0].amount, null);
    assert.equal(later.perps[0]?.value?.entry, 416_390_000n);
    assert.equal(later.perps[0].value.pnl, 3_610_000n);
    // No mark read: the position is listed, and nothing is made up for its price.
    assert.equal(demoDesk(bought.book, assets, state, {}).perps[0]?.value, null);
  });
});
