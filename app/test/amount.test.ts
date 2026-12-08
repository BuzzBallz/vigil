import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { MIXED_SEPARATORS, amountProblem, decimalText, readAmount } from "../lib/amount.ts";

void describe("an amount as typed", () => {
  void it("reads a comma as the decimal separator", () => {
    assert.equal(decimalText("0,005"), "0.005");
    assert.equal(readAmount("0,005", 8), 500_000n);
    assert.equal(readAmount(" 12,5 ", 6), 12_500_000n);
    // The point keeps working, and a whole number needs neither.
    assert.equal(readAmount("0.005", 8), 500_000n);
    assert.equal(readAmount("3", 6), 3_000_000n);
  });

  void it("refuses a comma and a point together", () => {
    assert.equal(decimalText("1,000.5"), null);
    assert.equal(readAmount("1,000.5", 6), null);
    assert.equal(amountProblem("1,000.5", "USDC", 6), MIXED_SEPARATORS);
    assert.equal(amountProblem("1.000,5", "USDC", 6), MIXED_SEPARATORS);
  });

  void it("keeps the fields' message for too many decimals, and says nothing when empty", () => {
    assert.equal(
      amountProblem("0,000000001", "TSLAx", 8),
      "An amount in TSLAx has at most 8 decimals.",
    );
    assert.equal(amountProblem("0,00000001", "TSLAx", 8), null);
    assert.equal(amountProblem("", "USDC", 6), null);
    assert.equal(amountProblem("1,2,3", "USDC", 6), "An amount in USDC has at most 6 decimals.");
  });
});
