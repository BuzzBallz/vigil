import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { formatUsdShort } from "../lib/format.ts";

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
