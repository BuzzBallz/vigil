import { describe, expect, it } from "vitest";

import { COLLATERAL_FLAGS, decodeViewCollateral } from "../src/view-collateral.ts";
import { Writer, key } from "./helpers.ts";

function build(sessionNow: number, count: number): Uint8Array {
  const w = new Writer().uint(1, 1).uint(count, 1);
  w.uint(COLLATERAL_FLAGS.STALE | COLLATERAL_FLAGS.BORROWING_FROZEN, 2);
  w.uint(sessionNow, 1).uint(2, 1).uint(0, 2); // session now, next session, reserved
  w.int64(1_700_000_000n).uint(250_000_000, 8); // unix_timestamp, slot
  w.uint(1_000, 8).uint(900, 8).uint(800, 8).uint(700, 8); // totals
  for (let k = 0; k < count; k++) {
    w.pubkey(0x10 + k)
      .uint(5 + k, 8)
      .uint(10n ** 12n, 8);
    w.uint(100 + k, 8)
      .uint(90 + k, 8)
      .uint(50 + k, 8)
      .uint(60 + k, 8)
      .uint(40 + k, 8)
      .uint(30 + k, 8);
    w.uint(COLLATERAL_FLAGS.PRE, 2).uint(0, 6);
  }
  return w.padTo(0);
}

describe("decodeViewCollateral", () => {
  it("reads the header and each 104-byte position", () => {
    const data = build(0, 2);
    expect(data).toHaveLength(56 + 104 * 2);
    const view = decodeViewCollateral(data);
    expect(view.flags).toBe(0x8001);
    expect([view.sessionNow, view.nextSession]).toEqual(["OPEN", "NIGHT"]);
    expect([view.unixTimestamp, view.slot]).toEqual([1_700_000_000n, 250_000_000n]);
    expect([view.value, view.valueInit, view.creditInit, view.creditMaint]).toEqual([
      1000n,
      900n,
      800n,
      700n,
    ]);
    expect(view.positions).toHaveLength(2);
    expect(view.positions[1]).toEqual({
      mint: key(0x11),
      amountRaw: 6n,
      multiplier: 10n ** 12n,
      priceInit: 101n,
      priceMaint: 91n,
      valueInit: 51n,
      value: 61n,
      creditInit: 41n,
      creditMaint: 31n,
      flags: COLLATERAL_FLAGS.PRE,
    });
  });

  it("reports an uncovered instant as no session", () => {
    expect(decodeViewCollateral(build(255, 0)).sessionNow).toBeNull();
  });

  it("refuses a length that does not match the count, or another layout version", () => {
    expect(() => decodeViewCollateral(build(0, 2).subarray(0, 56 + 104))).toThrow(/2 positions/);
    const data = build(0, 0);
    data[0] = 2;
    expect(() => decodeViewCollateral(data)).toThrow(/version 2/);
    expect(() => decodeViewCollateral(new Uint8Array(10))).toThrow(/header/);
  });
});
