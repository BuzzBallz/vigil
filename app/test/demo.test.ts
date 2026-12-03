import assert from "node:assert/strict";
import { describe, it } from "node:test";

import type { SessionState } from "@vigil/client";

import type { ClockAsset } from "../lib/clock.ts";
import { applyDemo, startingBook } from "../lib/demo.ts";
import type { DemoAction, DemoBook } from "../lib/demo.ts";
import { toWeights } from "../lib/weights.ts";
import riskParams from "../../risk/out/risk-params.json" with { type: "json" };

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
