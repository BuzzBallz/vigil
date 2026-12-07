import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  formatPercentSigned,
  formatUsdExact,
  formatUsdShort,
  formatUsdSigned,
  shortSignature,
} from "../lib/format.ts";

const usd = (dollars: bigint): bigint => dollars * 1_000_000n;

void describe("short dollars", () => {
  void it("leaves a figure under a million exact", () => {
    assert.equal(formatUsdShort(usd(100n)), "$100.00");
    assert.equal(formatUsdShort(usd(999_999n)), "$999,999.00");
  });

  void it("abbreviates a million or more and keeps the leading digits", () => {
    assert.equal(formatUsdShort(usd(1_000_000n)), "$1M");
    assert.equal(formatUsdShort(usd(1_250_000n)), "$1.25M");
    assert.equal(formatUsdShort(usd(250_000_000n)), "$250M");
    assert.equal(formatUsdShort(usd(3_500_000_000n)), "$3.5B");
  });
});

void describe("exact dollars", () => {
  void it("rounds nothing away below ten dollars", () => {
    assert.equal(formatUsdExact(400_001n), "$0.400001");
    assert.equal(formatUsdExact(400_000n), "$0.40");
    assert.equal(formatUsdExact(369_890n), "$0.36989");
    assert.equal(formatUsdExact(0n), "$0.00");
    assert.equal(formatUsdExact(5_829_460n), "$5.82946");
    assert.equal(formatUsdExact(-69_300n), "-$0.0693");
  });

  void it("goes back to cents from ten dollars", () => {
    assert.equal(formatUsdExact(10_000_000n), "$10.00");
    assert.equal(formatUsdExact(usd(10_000n) + 123_456n), "$10,000.12");
  });

  void it("writes the sign of a profit and of a loss", () => {
    assert.equal(formatUsdSigned(5_110n), "+$0.00511");
    assert.equal(formatUsdSigned(-9_890n), "-$0.00989");
    assert.equal(formatUsdSigned(0n), "$0.00");
    assert.equal(formatPercentSigned(138.14), "+1.38%");
    assert.equal(formatPercentSigned(-267.37), "-2.67%");
    assert.equal(formatPercentSigned(0), "0.00%");
  });

  void it("shortens a signature to its two ends", () => {
    const signature =
      "2MXVM2KHPi9A5HrM1NbkPKdacUE2qRqhMWP8PUXUFjU3k1CCosXAZum6WkSCcY8SZvrjGFRJrCN9LzibNRZRHN7";
    assert.equal(shortSignature(signature), "2MXVM2…RZRHN7");
    assert.equal(shortSignature("short"), "short");
  });
});
