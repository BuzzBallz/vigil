import assert from "node:assert/strict";
import { describe, it } from "node:test";

import type { SessionState } from "@vigil/client";

import type { ClockAsset } from "../lib/clock.ts";
import { applyDemo, startingBook } from "../lib/demo.ts";
import type { DemoAction, DemoBook, DemoMarket } from "../lib/demo.ts";
import { toWeights } from "../lib/weights.ts";
import { riskParams } from "../lib/risk-params.ts";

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
const book = startingBook(aapl.mint);
const run = (action: DemoAction, from: DemoBook = book): ReturnType<typeof applyDemo> =>
  applyDemo(from, action, assets, state);

void describe("demo books", () => {
  void it("refuses to borrow past the credit, or to withdraw what carries the debt", () => {
    assert.equal(run({ kind: "borrow", amount: "9000" }).ok, false);
    assert.equal(run({ kind: "withdraw", mint: aapl.mint, amount: "9000" }).ok, false);
    assert.equal(applyDemo(book, { kind: "borrow", amount: "1" }, assets, null).ok, false);
  });

  void it("moves debt, wallet and pool together", () => {
    const borrowed = run({ kind: "borrow", amount: "100" });
    assert.ok(borrowed.ok);
    assert.equal(borrowed.book.debt, book.debt + 100_000_000n);
    assert.equal(borrowed.book.cash + borrowed.book.poolDebt, book.cash + book.poolDebt);
    const repaid = run({ kind: "repay", amount: "100" }, borrowed.book);
    assert.ok(repaid.ok);
    assert.deepEqual(repaid.book, book);
  });

  void it("redeems no more than was lent and than the pool holds", () => {
    assert.equal(run({ kind: "redeem", amount: "1" }).ok, false);
    const lent = { ...book, lent: 100_000_000n, cash: 50_000_000n };
    assert.equal(run({ kind: "redeem", amount: "100" }, lent).ok, false);
    assert.equal(run({ kind: "redeem", amount: "50" }, lent).ok, true);
  });
});

void describe("the demo's trading account", () => {
  // No tiers: the demo keeps a position at one times the trading cash.
  const tsla: DemoMarket = {
    index: 42,
    symbol: "TSLA",
    markTicks: 36_700n,
    tickSize: 10n,
    baseLotDecimals: 3,
    leverageTiers: null,
  };
  const funded = run({ kind: "borrowTrade", amount: "1000" });
  assert.ok(funded.ok);
  const order = (
    side: "buy" | "sell",
    size: string,
    from: DemoBook,
    change: { readonly markTicks?: bigint; readonly reduceOnly?: boolean } = {},
  ): ReturnType<typeof applyDemo> =>
    run(
      {
        kind: "order",
        market: { ...tsla, markTicks: change.markTicks ?? tsla.markTicks },
        side,
        size,
        reduceOnly: change.reduceOnly ?? false,
      },
      from,
    );

  void it("borrows into the trading account, as the program does", () => {
    assert.equal(funded.book.tradeCash, 1_000_000_000n);
    assert.equal(funded.book.wallet, book.wallet);
    assert.equal(funded.book.debt, book.debt + 1_000_000_000n);
    assert.equal(run({ kind: "borrowTrade", amount: "9000" }).ok, false);
  });

  void it("fills at the mark it is given and holds the position as Phoenix does", () => {
    const bought = order("buy", "2", funded.book);
    assert.ok(bought.ok);
    assert.deepEqual(bought.book.perps[42], {
      baseLots: 2_000n,
      virtualQuote: -734_000_000n,
      margin: 734_000_000n,
    });
    assert.equal(bought.book.tradeCash, funded.book.tradeCash);
    assert.match(bought.message, /Bought 2 TSLA at \$367\.00/);
  });

  void it("realises the profit of the lots it closes, to the atom", () => {
    const bought = order("buy", "2", funded.book);
    assert.ok(bought.ok);
    const half = order("sell", "1", bought.book, { markTicks: 37_000n, reduceOnly: true });
    assert.ok(half.ok);
    assert.deepEqual(half.book.perps[42], {
      baseLots: 1_000n,
      virtualQuote: -367_000_000n,
      margin: 367_000_000n,
    });
    assert.equal(half.book.tradeCash, funded.book.tradeCash + 3_000_000n);
    const flat = order("sell", "1", half.book, { markTicks: 36_000n, reduceOnly: true });
    assert.ok(flat.ok);
    assert.deepEqual(flat.book.perps, {});
    assert.equal(flat.book.tradeCash, funded.book.tradeCash + 3_000_000n - 7_000_000n);
  });

  void it("goes through zero: closes at the mark and opens the rest there", () => {
    const bought = order("buy", "1", funded.book);
    assert.ok(bought.ok);
    const flipped = order("sell", "1.5", bought.book, { markTicks: 37_700n });
    assert.ok(flipped.ok);
    assert.deepEqual(flipped.book.perps[42], {
      baseLots: -500n,
      virtualQuote: 188_500_000n,
      margin: 188_500_000n,
    });
    assert.equal(flipped.book.tradeCash, funded.book.tradeCash + 10_000_000n);
  });

  void it("refuses what Phoenix's reduce only refuses, and a size finer than a lot", () => {
    assert.equal(order("sell", "1", funded.book, { reduceOnly: true }).ok, false);
    const bought = order("buy", "1", funded.book);
    assert.ok(bought.ok);
    assert.equal(order("buy", "1", bought.book, { reduceOnly: true }).ok, false);
    assert.equal(order("sell", "2", bought.book, { reduceOnly: true }).ok, false);
    assert.equal(order("buy", "0.0001", funded.book).ok, false);
  });

  void it("without tiers, lets a position cost no more than the trading cash, and holds it back", () => {
    assert.equal(order("buy", "3", funded.book).ok, false);
    assert.equal(order("buy", "1", book).ok, false);
    const bought = order("buy", "2", funded.book);
    assert.ok(bought.ok);
    assert.equal(run({ kind: "withdrawTrade", amount: "300" }, bought.book).ok, false);
    const out = run({ kind: "withdrawTrade", amount: "266" }, bought.book);
    assert.ok(out.ok);
    assert.equal(out.book.wallet, book.wallet + 266_000_000n);
    assert.equal(run({ kind: "repayTrade", amount: "266" }, bought.book).ok, true);
    assert.equal(run({ kind: "repayTrade", amount: "267" }, bought.book).ok, false);
  });
});

void describe("the demo with Phoenix's leverage tiers", () => {
  const tsla: DemoMarket = {
    index: 42,
    symbol: "TSLA",
    markTicks: 36_700n,
    tickSize: 10n,
    baseLotDecimals: 3,
    leverageTiers: [
      { upperBoundLots: 13_602_112n, maxLeverage: 20n },
      { upperBoundLots: 13_602_113n, maxLeverage: 1n },
      { upperBoundLots: 13_602_114n, maxLeverage: 1n },
      { upperBoundLots: 13_602_115n, maxLeverage: 1n },
    ],
  };
  const funded = run({ kind: "borrowTrade", amount: "1000" });
  assert.ok(funded.ok);
  const order = (
    side: "buy" | "sell",
    size: string,
    from: DemoBook,
    markTicks: bigint = tsla.markTicks,
  ): ReturnType<typeof applyDemo> =>
    run({ kind: "order", market: { ...tsla, markTicks }, side, size, reduceOnly: false }, from);

  void it("fills up to 20x the equity and refuses the lot past it", () => {
    // 54 shares at $367 are $19,818: $990.90 of initial margin on $1,000.
    const most = order("buy", "54", funded.book);
    assert.ok(most.ok);
    assert.equal(most.book.perps[42]?.margin, 990_900_000n);
    const over = order("buy", "55", funded.book);
    assert.equal(over.ok, false);
    assert.match(over.message, /\$1,009\.25 of initial margin.*\$1,000\.00.*20x at most on TSLA/);
  });

  void it("holds back the initial margin, not the whole cost, from a withdrawal", () => {
    const bought = order("buy", "2", funded.book);
    assert.ok(bought.ok);
    assert.equal(run({ kind: "withdrawTrade", amount: "963.3" }, bought.book).ok, true);
    assert.equal(run({ kind: "withdrawTrade", amount: "963.300001" }, bought.book).ok, false);
  });

  void it("lets an order that lowers the margin through when the account is under it", () => {
    const most = order("buy", "54", funded.book);
    assert.ok(most.ok);
    // At $360 the equity is $622 and the margin $972: a sale goes through, a purchase does not.
    assert.equal(order("sell", "10", most.book, 36_000n).ok, true);
    assert.equal(order("buy", "1", most.book, 36_000n).ok, false);
  });

  void it("reads a comma as the decimal separator and refuses both separators", () => {
    const bought = order("buy", "0,5", funded.book);
    assert.ok(bought.ok);
    assert.equal(bought.book.perps[42]?.baseLots, 500n);
    assert.equal(run({ kind: "borrowTrade", amount: "1,5" }).ok, true);
    assert.equal(run({ kind: "borrowTrade", amount: "1,000.5" }).ok, false);
  });
});
