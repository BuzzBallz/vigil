/** The plain-words judgements: fee, valuation discount, failure explanations. Offline. */

import { describe, expect, it } from "vitest";

import {
  assertNotBelowValuation,
  discountToValuationBps,
  explainFailure,
  networkFeeLamports,
} from "../src/unwind/assess.ts";
import { UnwindRefusal } from "../src/unwind/errors.ts";
import { formatUnits, measuredLimit } from "../src/unwind/unwind-flow.ts";

describe("the network fee", () => {
  it("is 5,000 lamports for one signature with no priority fee", () => {
    expect(networkFeeLamports(272_500, 0n)).toBe(5_000n);
  });
  it("adds the priority fee on the limit requested, rounded up", () => {
    // 272,500 units × 1,000 micro-lamports = 272.5 lamports, rounded up to 273.
    expect(networkFeeLamports(272_500, 1_000n)).toBe(5_273n);
  });
});

describe("the discount to Vigil's valuation", () => {
  const position = { amount: 6_000_000n, value: 25_600_000n };
  it("is 8 bps for the canned 0.06 TSLAx route against a 25.60 USDC valuation", () => {
    expect(discountToValuationBps(position, 6_000_000n, 25_577_180n)).toBe(8n);
  });
  it("is pro rata for a partial sale, and negative above the valuation", () => {
    expect(discountToValuationBps(position, 3_000_000n, 12_800_000n)).toBe(0n);
    expect(discountToValuationBps(position, 3_000_000n, 13_000_000n)).toBeLessThan(0n);
  });
  it("is refused above the cap, accepted at it", () => {
    expect(() => {
      assertNotBelowValuation(301n, 300);
    }).toThrow(UnwindRefusal);
    expect(() => {
      assertNotBelowValuation(300n, 300);
    }).not.toThrow();
  });
  it("treats an unvalued position as the worst case", () => {
    expect(discountToValuationBps({ amount: 0n, value: 0n }, 1n, 1n)).toBe(10_000n);
  });
});

describe("failure explanations", () => {
  const labels = [
    "budget",
    "vigil begin_unwind(6000000)",
    "route route (Whirlpool)",
    "vigil end_unwind()",
  ];
  it("names the instruction and Vigil's error", () => {
    expect(explainFailure({ InstructionError: [3, { Custom: 6089 }] }, labels)).toBe(
      "instruction 3 (vigil end_unwind()) fails with custom error 6089: health after the transaction would be below the initial level (C_init + E < D): sell more, or repay more",
    );
  });
  it("does not read the route's error with Vigil's table", () => {
    expect(explainFailure({ InstructionError: [2, { Custom: 6001 }] }, labels)).toContain(
      "the route's own error",
    );
  });
  it("passes anything else through", () => {
    expect(explainFailure("BlockhashNotFound", labels)).toBe(
      'the transaction fails: "BlockhashNotFound"',
    );
    expect(explainFailure({ InstructionError: [1, "InvalidAccountData"] }, labels)).toBe(
      'instruction 1 (vigil begin_unwind(6000000)) fails: "InvalidAccountData"',
    );
  });
});

describe("formatting and the second-pass compute limit", () => {
  it("formats raw units without floating point", () => {
    expect(formatUnits(25_449_294n, 6)).toBe("25.449294");
    expect(formatUnits(6_000_000n, 8)).toBe("0.06000000");
    expect(formatUnits(-5n, 2)).toBe("-0.05");
  });
  it("adds 25 % and 10,000 units to the measured figure, capped at 1,400,000", () => {
    expect(measuredLimit(210_000)).toBe(272_500);
    expect(measuredLimit(1_300_000)).toBe(1_400_000);
  });
});
