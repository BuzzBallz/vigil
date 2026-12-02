import { describe, expect, it } from "vitest";

import { parseUsdc } from "../src/units.ts";

describe("parseUsdc", () => {
  it("reads whole and fractional amounts into atoms", () => {
    expect(parseUsdc("12")).toBe(12_000_000n);
    expect(parseUsdc("12.5")).toBe(12_500_000n);
    expect(parseUsdc("0.000001")).toBe(1n);
    expect(parseUsdc(" 100.000000 ")).toBe(100_000_000n);
  });

  it("refuses anything else, including more than six decimals", () => {
    for (const text of ["", "-1", "1e3", "1,5", "0.0000001", ".5", "1.", "abc"]) {
      expect(parseUsdc(text), text).toBeNull();
    }
  });
});
