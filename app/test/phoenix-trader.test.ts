import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import { gunzipSync } from "node:zlib";

import {
  PERP_MAP_ENTRY_LEN,
  PERP_MAP_HEADER_LEN,
  decodePerpMarket,
  perpEntryOffset,
} from "@vigil/client";

import {
  decodeTrader,
  decodeViewMargin,
  formatLots,
  perpEntryAssetId,
  valuePosition,
} from "../lib/phoenix-trader.ts";
import type { Mark } from "../lib/phoenix-trader.ts";

/** Mainnet at slot 478,313,293 (6 Dec 2026), the hedge open: `tests/fixtures/mainnet-state`. */
const snapshot = (address: string): Uint8Array =>
  Uint8Array.from(
    gunzipSync(
      readFileSync(
        new URL(
          `../../tests/fixtures/mainnet-state/20261206T201655Z/accounts/${address}.bin.gz`,
          import.meta.url,
        ),
      ),
    ),
  );

const HEDGE_TRADER = "8jyybo8g6tpW7d7KYwGCyxWFHuSsPc9rsfjGd3R3kr2f";
const TRADE_TRADER = "DFN4Cyo25is9bhnZLtpMmqksUgVzexsab3hdemd4KwjH";
const PERP_ASSET_MAP = "2nHGAaEw3D5dd4hVueaUNoygkQFmoeKqRQWnSPqSMFUC";
const TSLA = 42;

const tsla: Mark = { markTicks: 41_639n, tickSize: 10n, baseLotDecimals: 3 };

void describe("a Phoenix trader account", () => {
  void it("reads the launch's hedge: short 0.014 TSLA, and its cash", () => {
    const hedge = decodeTrader(snapshot(HEDGE_TRADER));
    assert.equal(hedge.cash, 563_782n);
    assert.deepEqual(hedge.positions, [
      { assetId: TSLA, baseLots: -14n, virtualQuoteLots: 5_760_160n },
    ]);
  });

  void it("reads the trading account of the same day: cash and no position", () => {
    const trade = decodeTrader(snapshot(TRADE_TRADER));
    assert.equal(trade.cash, 3_998_838n);
    assert.deepEqual(trade.positions, []);
    assert.equal(trade.hot, false);
  });

  void it("refuses bytes that are not a trader account", () => {
    assert.throws(() => decodeTrader(new Uint8Array(400)), /not a Phoenix trader account/);
    assert.throws(() => decodeTrader(snapshot(HEDGE_TRADER).slice(0, 100)), /not a Phoenix/);
  });

  void it("finds the position's market at the index its asset id names", () => {
    const map = snapshot(PERP_ASSET_MAP);
    const entry = map.slice(perpEntryOffset(TSLA), perpEntryOffset(TSLA) + PERP_MAP_ENTRY_LEN);
    assert.equal(perpEntryAssetId(entry), TSLA);
    const market = decodePerpMarket(map.slice(0, PERP_MAP_HEADER_LEN), entry);
    assert.equal(market.symbol, "TSLA");
    assert.deepEqual(
      [market.markTicks, market.tickSize, market.baseLotDecimals],
      [tsla.markTicks, tsla.tickSize, tsla.baseLotDecimals],
    );
  });
});

void describe("what a perp position is worth at the mark", () => {
  void it("values the hedge of 6 Dec to the atom", () => {
    const [position] = decodeTrader(snapshot(HEDGE_TRADER)).positions;
    assert.ok(position);
    assert.deepEqual(valuePosition(position, tsla), {
      side: "short",
      lots: 14n,
      entry: 411_440_000n,
      mark: 416_390_000n,
      notional: 5_829_460n,
      pnl: -69_300n,
      pnlBps: -120.3,
    });
  });

  void it("gains on a long when the mark is above the entry, and loses below", () => {
    // 0.001 TSLA bought at 36,989 ticks: 369,890 micro-USD paid.
    const long = { assetId: TSLA, baseLots: 1n, virtualQuoteLots: -369_890n };
    const up = valuePosition(long, { ...tsla, markTicks: 37_500n });
    assert.equal(up?.side, "long");
    assert.equal(up.entry, 369_890_000n);
    assert.equal(up.pnl, 5_110n);
    assert.equal(up.pnlBps, 138.14);
    const down = valuePosition(long, { ...tsla, markTicks: 36_000n });
    assert.equal(down?.pnl, -9_890n);
    assert.equal(down.pnlBps, -267.37);
  });

  void it("gains on a short when the mark is below the entry, and loses above", () => {
    const short = { assetId: TSLA, baseLots: -25n, virtualQuoteLots: 9_250_000n };
    const down = valuePosition(short, { ...tsla, markTicks: 36_000n });
    assert.equal(down?.side, "short");
    assert.equal(down.entry, 370_000_000n);
    assert.equal(down.notional, 9_000_000n);
    assert.equal(down.pnl, 250_000n);
    const up = valuePosition(short, { ...tsla, markTicks: 38_000n });
    assert.equal(up?.pnl, -250_000n);
    assert.equal(up.pnlBps, -270.27);
  });

  void it("keeps the profit exact in atoms and rounds only the entry price", () => {
    // 3 lots for 1,000,000 micro-USD: the entry is 333,333,333.33 a share, the profit is not rounded.
    const odd = { assetId: TSLA, baseLots: 3n, virtualQuoteLots: -1_000_000n };
    const value = valuePosition(odd, { markTicks: 33_333n, tickSize: 10n, baseLotDecimals: 3 });
    assert.equal(value?.entry, 333_333_333n);
    assert.equal(value.pnl, -10n);
    const half = { assetId: TSLA, baseLots: 2n, virtualQuoteLots: -1_000_001n };
    assert.equal(valuePosition(half, tsla)?.entry, 500_000_500n);
  });

  void it("shows no entry price when the quote side does not oppose the size", () => {
    const paidToHold = { assetId: TSLA, baseLots: 5n, virtualQuoteLots: 100n };
    const value = valuePosition(paidToHold, tsla);
    assert.equal(value?.entry, null);
    assert.equal(value.pnlBps, null);
    assert.equal(value.pnl, 5n * 416_390n + 100n);
  });

  void it("is nothing for an entry that only marks resting orders", () => {
    assert.equal(valuePosition({ assetId: TSLA, baseLots: 0n, virtualQuoteLots: 0n }, tsla), null);
  });

  void it("writes lots as shares", () => {
    assert.equal(formatLots(14n, 3), "0.014");
    assert.equal(formatLots(1_250n, 3), "1.250");
    assert.equal(formatLots(7n, 0), "7");
  });
});

void describe("Phoenix's margin view", () => {
  void it("reads the figures at their offsets and refuses another layout", () => {
    const data = new Uint8Array(112);
    data.set([0x3f, 0x25, 0xff, 0x3d, 0x9d, 0x5b, 0x5f, 0x95]);
    const view = new DataView(data.buffer);
    view.setUint16(8, 1, true);
    view.setUint16(10, 2, true);
    view.setBigInt64(16, 3_998_838n, true);
    view.setBigInt64(24, 3_990_000n, true);
    view.setBigUint64(40, 3_000_000n, true);
    view.setBigUint64(48, 40_000n, true);
    view.setBigUint64(56, 20_000n, true);
    view.setBigInt64(88, -8_838n, true);
    view.setBigInt64(104, -12n, true);
    assert.deepEqual(decodeViewMargin(data), {
      positionCount: 2,
      liquidatable: false,
      collateral: 3_998_838n,
      effectiveCollateral: 3_990_000n,
      withdrawable: 3_000_000n,
      initialMargin: 40_000n,
      maintenanceMargin: 20_000n,
      unrealizedPnl: -8_838n,
      unsettledFunding: -12n,
    });
    view.setUint16(8, 2, true);
    assert.throws(() => decodeViewMargin(data), /unknown layout version 2/);
    assert.throws(() => decodeViewMargin(data.slice(0, 111)), /not a margin view/);
  });
});
