import { describe, expect, it } from "vitest";

import { MAX_CAP_MARGIN_BPS, capLessMargin, chooseRepay } from "../liquidator/plan.ts";

// The caps of 7 Dec 2026 on mainnet [E]: probed at 1,229,222 atoms, met a second later at
// 1,229,210, so a repayment of the probed cap was refused 6117 for 12 atoms.
const PROBED = 1_229_222n;
const MET = 1_229_210n;

describe("the cap margin", () => {
  it("takes the margin off the cap, rounded down", () => {
    // 1,229,222 × 9,950 / 10,000 = 1,223,075.889
    expect(capLessMargin(PROBED, 50n)).toBe(1_223_075n);
    expect(capLessMargin(PROBED, 0n)).toBe(PROBED);
    // 199 × 9,950 / 10,000 = 198.005
    expect(capLessMargin(199n, 50n)).toBe(198n);
    expect(capLessMargin(10_000n, 1_000n)).toBe(9_000n);
  });

  it("never goes below 1 atom for a cap of at least 1", () => {
    expect(capLessMargin(1n, 50n)).toBe(1n);
    expect(capLessMargin(1n, 1_000n)).toBe(1n);
    expect(capLessMargin(0n, 50n)).toBe(0n);
  });

  it("with the default margin, the repayment of 7 Dec is below the cap met a second later", () => {
    const choice = chooseRepay(PROBED, 10_000_000n, null, 50n);
    expect(choice).toEqual({
      kind: "repay",
      amount: 1_223_075n,
      limitedBy: "cap",
      capMarginBps: 50n,
    });
    if (choice.kind !== "repay") throw new Error("unreachable");
    expect(choice.amount).toBeLessThan(MET);
    // Without a margin it is the probed cap, above the cap met: the refusal of that day.
    const exact = chooseRepay(PROBED, 10_000_000n, null, 0n);
    expect(exact).toMatchObject({ amount: PROBED, limitedBy: "cap", capMarginBps: 0n });
    if (exact.kind !== "repay") throw new Error("unreachable");
    expect(exact.amount).toBeGreaterThan(MET);
  });

  it("takes no margin when the balance binds", () => {
    expect(chooseRepay(PROBED, 1_000_000n, null, 50n)).toEqual({
      kind: "repay",
      amount: 1_000_000n,
      limitedBy: "balance",
      capMarginBps: 0n,
    });
  });

  it("takes no margin when the maximum binds", () => {
    expect(chooseRepay(PROBED, 10_000_000n, 500_000n, 50n)).toEqual({
      kind: "repay",
      amount: 500_000n,
      limitedBy: "max",
      capMarginBps: 0n,
    });
  });

  it("compares the bounds with the cap after its margin", () => {
    // A balance or a maximum between the cap less the margin and the cap meets the same moving
    // cap: the margined cap is the bound.
    expect(chooseRepay(PROBED, 1_225_000n, null, 50n)).toMatchObject({
      amount: 1_223_075n,
      limitedBy: "cap",
      capMarginBps: 50n,
    });
    expect(chooseRepay(PROBED, 10_000_000n, 1_225_000n, 50n)).toMatchObject({
      amount: 1_223_075n,
      limitedBy: "cap",
    });
    // A tie goes to the cap, first in the order.
    expect(chooseRepay(PROBED, 1_223_075n, 1_223_075n, 50n)).toMatchObject({
      amount: 1_223_075n,
      limitedBy: "cap",
      capMarginBps: 50n,
    });
  });

  it("still refuses a zero balance or a zero cap", () => {
    expect(chooseRepay(PROBED, 0n, null, 50n)).toEqual({ kind: "refused", reason: "ZERO_BALANCE" });
    expect(chooseRepay(0n, 10n, null, 50n)).toEqual({ kind: "refused", reason: "CAP_ZERO" });
  });

  it("refuses a margin outside 0 to 1,000 bps", () => {
    expect(MAX_CAP_MARGIN_BPS).toBe(1_000n);
    expect(() => chooseRepay(PROBED, 10n, null, 1_001n)).toThrow(RangeError);
    expect(() => chooseRepay(PROBED, 10n, null, -1n)).toThrow(RangeError);
    expect(chooseRepay(PROBED, 10_000_000n, null, 1_000n)).toMatchObject({
      amount: 1_106_299n,
      limitedBy: "cap",
    });
  });
});
