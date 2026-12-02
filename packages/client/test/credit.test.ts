import { AccountRole } from "@solana/kit";
import { describe, expect, it } from "vitest";

import type { Asset, WeightPair } from "../src/accounts.ts";
import { bracketCredit, buyingPower, creditForRows, flagNames } from "../src/credit.ts";
import { viewCollateralInstruction, viewCollateralUnits } from "../src/instructions.ts";
import { COLLATERAL_FLAGS } from "../src/view-collateral.ts";
import type { CollateralView } from "../src/view-collateral.ts";
import { key } from "./helpers.ts";

const pair = (initial: number, maintenance = initial): WeightPair => ({ initial, maintenance });
const row = (w0: number, w1: number, w2: number): Asset["weights"]["rows"][number] => ({
  tiers: [pair(w0), pair(w1), pair(w2)],
  hedged: pair(w0),
});
// Thresholds 1,000 and 5,000 USD in micro-USD; OPEN 98/95/90%, EXTENDED 97/94/88%,
// NIGHT 96/93/85%, WEEKEND 90/80/0%, EVENT 80/70/0%.
const weights: Asset["weights"] = {
  sizeThresholdsUsd: [1_000_000_000n, 5_000_000_000n],
  rows: [
    row(9800, 9500, 9000),
    row(9700, 9400, 8800),
    row(9600, 9300, 8500),
    row(9000, 8000, 0),
    row(8000, 7000, 0),
  ],
};

describe("bracketCredit", () => {
  const tiers = row(9000, 5000, 1000).tiers;
  const thresholds = [1_000n, 3_000n] as const;

  it("weights each slice of the value by its tier, rounding down", () => {
    expect(bracketCredit(0n, thresholds, tiers, "initial")).toBe(0n);
    expect(bracketCredit(500n, thresholds, tiers, "initial")).toBe(450n);
    expect(bracketCredit(1_000n, thresholds, tiers, "initial")).toBe(900n);
    // 1000·0.9 + 1000·0.5 = 1400
    expect(bracketCredit(2_000n, thresholds, tiers, "initial")).toBe(1_400n);
    // 1000·0.9 + 2000·0.5 + 1000·0.1 = 2000
    expect(bracketCredit(4_000n, thresholds, tiers, "initial")).toBe(2_000n);
    // floor((9000·3) / 10000) = 2
    expect(bracketCredit(3n, thresholds, tiers, "initial")).toBe(2n);
  });

  it("uses the weight of the requested level", () => {
    const mixed: Asset["weights"]["rows"][number]["tiers"] = [pair(9000, 8000), pair(0), pair(0)];
    expect(bracketCredit(1_000n, thresholds, mixed, "maintenance")).toBe(800n);
  });
});

describe("creditForRows", () => {
  it("takes the lowest credit over the rows", () => {
    const value = 2_000_000_000n; // 1,000 USD in tier 0 and 1,000 in tier 1
    expect(creditForRows(weights, ["OPEN"], value, "initial")).toBe(1_930_000_000n);
    expect(creditForRows(weights, ["EXTENDED"], value, "initial")).toBe(1_910_000_000n);
    expect(creditForRows(weights, ["EXTENDED", "NIGHT"], value, "initial")).toBe(1_890_000_000n);
  });
});

describe("buyingPower", () => {
  const spyx = key(1);
  const view: CollateralView = {
    flags: COLLATERAL_FLAGS.PRE | COLLATERAL_FLAGS.EVENT_ACTIVE,
    sessionNow: "OPEN",
    nextSession: "EXTENDED",
    unixTimestamp: 1_700_000_000n,
    slot: 1n,
    value: 2_000_000_000n,
    valueInit: 2_000_000_000n,
    creditInit: 1_930_000_000n,
    creditMaint: 1_940_000_000n,
    positions: [
      {
        mint: spyx,
        amountRaw: 1n,
        multiplier: 10n ** 12n,
        priceInit: 1n,
        priceMaint: 1n,
        valueInit: 2_000_000_000n,
        value: 2_000_000_000n,
        creditInit: 1_930_000_000n,
        creditMaint: 1_940_000_000n,
        flags: 0,
      },
    ],
  };

  it("reports the program's credit now, then tonight and the weekend from the table", () => {
    const power = buyingPower(view, new Map([[spyx, weights]]));
    expect(power.now).toBe(1_930_000_000n);
    expect(power.tonight).toBe(1_890_000_000n);
    // 1000·0.90 + 1000·0.80
    expect(power.weekend).toBe(1_700_000_000n);
    expect(power.flags).toEqual(["EVENT_ACTIVE", "PRE"]);
    expect([power.sessionNow, power.nextSession]).toEqual(["OPEN", "EXTENDED"]);
  });

  it("refuses a position whose asset table is missing", () => {
    expect(() => buyingPower(view, new Map())).toThrow(/no weight table/);
  });

  it("names the flags of the header", () => {
    expect(
      flagNames(COLLATERAL_FLAGS.BORROWING_FROZEN | COLLATERAL_FLAGS.CORPORATE_ACTION),
    ).toEqual(["CORPORATE_ACTION", "BORROWING_FROZEN"]);
  });
});

describe("viewCollateralInstruction", () => {
  it("lists the four fixed accounts then an asset and a mint per position, all read-only", () => {
    const instruction = viewCollateralInstruction({
      pool: key(1),
      marginAccount: key(2),
      calendar: key(3),
      perpAssetMap: key(4),
      positions: [{ asset: key(5), mint: key(6) }],
    });
    expect(instruction.accounts?.map((account) => account.address)).toEqual([
      key(1),
      key(2),
      key(3),
      key(4),
      key(5),
      key(6),
    ]);
    expect(instruction.accounts?.every((account) => account.role === AccountRole.READONLY)).toBe(
      true,
    );
    expect(Array.from(instruction.data ?? [])).toEqual([124, 188, 148, 201, 44, 58, 178, 109]);
  });

  it("asks for the compute units the interface lists", () => {
    expect([0, 1, 4, 8].map(viewCollateralUnits)).toEqual([80_000, 80_000, 150_000, 250_000]);
  });
});
