import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import { gunzipSync } from "node:zlib";

import { PERP_MAP_ENTRY_LEN, perpEntryOffset } from "@vigil/client";

import { leverageReason, sizingReason, targetReason } from "../lib/desk-gates.ts";
import {
  accountLeverage,
  decodeLeverageTiers,
  formatLeverage,
  formatLeverageShort,
  initialMarginOf,
  leverageOf,
  marketMaxLeverage,
  maxLeverageAt,
  parseLeverage,
  planOrder,
  sizeForLeverage,
} from "../lib/leverage.ts";
import type { Exposure, LeverageAccount, LeverageTier, OrderMarket } from "../lib/leverage.ts";

/** Phoenix's PerpAssetMap on mainnet at slot 478,313,293 (6 Dec 2026): `tests/fixtures/mainnet-state`. */
const map = Uint8Array.from(
  gunzipSync(
    readFileSync(
      new URL(
        "../../tests/fixtures/mainnet-state/20261206T201655Z/accounts/2nHGAaEw3D5dd4hVueaUNoygkQFmoeKqRQWnSPqSMFUC.bin.gz",
        import.meta.url,
      ),
    ),
  ),
);
const TSLA = 42;
const entry = map.slice(perpEntryOffset(TSLA), perpEntryOffset(TSLA) + PERP_MAP_ENTRY_LEN);

const TIERS: readonly LeverageTier[] = [
  { upperBoundLots: 13_602_112n, maxLeverage: 20n },
  { upperBoundLots: 13_602_113n, maxLeverage: 1n },
  { upperBoundLots: 13_602_114n, maxLeverage: 1n },
  { upperBoundLots: 13_602_115n, maxLeverage: 1n },
];
/** 0.001 TSLA at $366.80, as on the page on 8 Dec 2026. */
const PER_LOT = 366_800n;
const tsla: OrderMarket = { assetId: TSLA, perLot: PER_LOT, tiers: TIERS };
const held = (lots: bigint, assetId = TSLA, perLot = PER_LOT): Exposure => ({
  assetId,
  lots,
  perLot,
  tiers: TIERS,
});

void describe("the leverage tiers of a Phoenix market", () => {
  void it("reads TSLA's tiers from the map entry: 20x up to the open-interest cap, then 1x", () => {
    assert.deepEqual(decodeLeverageTiers(entry), TIERS);
    assert.equal(marketMaxLeverage(decodeLeverageTiers(entry)), 20n);
  });

  void it("shows no maximum for tiers Phoenix's own checks refuse, or a short entry", () => {
    const rising = Uint8Array.from(entry);
    // The second tier's leverage raised above the first's: not a valid set of tiers.
    new DataView(rising.buffer).setBigUint64(1_032 + 24 + 8, 25n, true);
    assert.equal(decodeLeverageTiers(rising), null);
    const zero = Uint8Array.from(entry);
    new DataView(zero.buffer).setBigUint64(1_032 + 8, 0n, true);
    assert.equal(decodeLeverageTiers(zero), null);
    assert.equal(decodeLeverageTiers(entry.slice(0, 1_100)), null);
    assert.equal(marketMaxLeverage(null), null);
  });

  void it("draws the line between two bounds as Phoenix does, rounding down", () => {
    const stepped: LeverageTier[] = [
      { upperBoundLots: 1_000_000n, maxLeverage: 20n },
      { upperBoundLots: 10_000_000n, maxLeverage: 10n },
      { upperBoundLots: 100_000_000n, maxLeverage: 5n },
      { upperBoundLots: 4_294_967_295n, maxLeverage: 1n },
    ];
    assert.equal(maxLeverageAt(stepped, 1_000_000n), 20n);
    assert.equal(maxLeverageAt(stepped, -5_500_000n), 15n);
    // 20 - 10 x 1/9 = 18.89: Phoenix truncates to 18.
    assert.equal(maxLeverageAt(stepped, 2_000_000n), 18n);
    assert.equal(maxLeverageAt(stepped, 10_000_000n), 10n);
    assert.equal(maxLeverageAt(stepped, 5_000_000_000n), 1n);
    assert.equal(maxLeverageAt(TIERS, 13_602_112n), 20n);
    assert.equal(maxLeverageAt(TIERS, 13_602_113n), 1n);
  });

  void it("asks the value at the mark over the tier's leverage, rounded up", () => {
    // The morning of 8 Dec: 0.001 TSLA worth $0.3668 held $0.01834 of initial margin.
    assert.equal(initialMarginOf(1n, PER_LOT, TIERS), 18_340n);
    assert.equal(initialMarginOf(-1n, PER_LOT + 1n, TIERS), 18_341n);
    assert.equal(initialMarginOf(0n, PER_LOT, TIERS), 0n);
  });
});

void describe("leverage as a figure", () => {
  void it("divides the notional by the equity, and has none without equity", () => {
    assert.equal(leverageOf(366_800n, 399_871n), 91n);
    assert.equal(leverageOf(-366_800n, 399_871n), 91n);
    assert.equal(leverageOf(366_800n, 0n), null);
    assert.equal(leverageOf(366_800n, -5n), null);
    assert.equal(formatLeverage(91n), "0.91x");
    assert.equal(formatLeverage(2_000n), "20.00x");
    assert.equal(formatLeverageShort(2_000n), "20x");
    assert.equal(formatLeverageShort(250n), "2.5x");
  });

  void it("counts every position unsigned against the account's equity", () => {
    const flat = accountLeverage({ equity: 399_871n, positions: [] });
    assert.deepEqual(flat, { notional: 0n, leverage: 0n, initialMargin: 0n, maxLeverage: null });
    assert.equal(accountLeverage({ equity: 0n, positions: [] }).leverage, 0n);
    // A long here and a short elsewhere: both add to the exposure.
    const both = accountLeverage({
      equity: 1_000_000n,
      positions: [held(5n), held(-2n, 7, 500_000n)],
    });
    assert.equal(both.notional, 5n * PER_LOT + 1_000_000n);
    assert.equal(both.leverage, 283n);
    assert.equal(both.initialMargin, 91_700n + 50_000n);
    assert.equal(both.maxLeverage, 20n);
    // A market whose tiers were not read: no margin and no maximum rather than a partial one.
    const unread = accountLeverage({
      equity: 1_000_000n,
      positions: [held(5n), { ...held(1n, 7), tiers: null }],
    });
    assert.equal(unread.initialMargin, null);
    assert.equal(unread.maxLeverage, null);
  });

  void it("shows a losing short at a higher leverage, and none once the equity is gone", () => {
    // Short 10 lots, $0.20 of loss on $1.00 of cash: equity $0.80.
    assert.equal(
      accountLeverage({ equity: 800_000n, positions: [held(-10n)] }).leverage,
      (10n * PER_LOT * 100n) / 800_000n,
    );
    assert.equal(accountLeverage({ equity: -1n, positions: [held(-10n)] }).leverage, null);
  });
});

void describe("an order sized by leverage", () => {
  void it("reads a target as typed: a point or a comma, an x or none", () => {
    assert.equal(parseLeverage("5"), 500n);
    assert.equal(parseLeverage(" 5x "), 500n);
    assert.equal(parseLeverage("2,5"), 250n);
    assert.equal(parseLeverage("2.55X"), 255n);
    assert.equal(parseLeverage("2.555"), null);
    assert.equal(parseLeverage("0"), null);
    assert.equal(parseLeverage("1,000.5"), null);
    assert.equal(parseLeverage("five"), null);
  });

  const account = (equity: bigint, positions: readonly Exposure[] = []): LeverageAccount => ({
    equity,
    positions,
  });

  void it("with no position: target x equity / mark, rounded down to the lot", () => {
    // 5x of $0.40 is $2.00: five lots of $0.3668 ($1.834), not six ($2.2008).
    assert.deepEqual(sizeForLeverage(account(400_000n), tsla, "buy", 500n), {
      lots: 5n,
      gap: null,
    });
    assert.deepEqual(sizeForLeverage(account(400_000n), tsla, "sell", 500n), {
      lots: 5n,
      gap: null,
    });
  });

  void it("counts from the position held, and through zero to the other side", () => {
    const long = account(400_000n, [held(2n)]);
    assert.deepEqual(sizeForLeverage(long, tsla, "buy", 500n), { lots: 3n, gap: null });
    // A sale at 5x closes the long of 2 and opens a short of 5.
    const flip = sizeForLeverage(long, tsla, "sell", 500n);
    assert.deepEqual(flip, { lots: 7n, gap: null });
    const after = planOrder(long, tsla, "sell", flip.lots, false);
    assert.equal(after.lotsAfter, -5n);
    assert.equal(after.leverageAfter, 458n);
  });

  void it("leaves room for the positions on other markets", () => {
    const other = account(400_000n, [held(-2n, 7, 500_000n)]);
    // $2.00 at 5x, $1.00 already on the other market: two lots here.
    assert.deepEqual(sizeForLeverage(other, tsla, "buy", 500n), { lots: 2n, gap: null });
  });

  void it("says why no order follows: no equity, already there, less than a lot", () => {
    assert.deepEqual(sizeForLeverage(account(0n), tsla, "buy", 500n), {
      lots: 0n,
      gap: "no-equity",
    });
    assert.deepEqual(sizeForLeverage(account(-3n, [held(1n)]), tsla, "buy", 500n).gap, "no-equity");
    assert.deepEqual(sizeForLeverage(account(400_000n, [held(6n)]), tsla, "buy", 500n), {
      lots: 0n,
      gap: "already-there",
    });
    assert.deepEqual(sizeForLeverage(account(400_000n), tsla, "buy", 50n), {
      lots: 0n,
      gap: "under-one-lot",
    });
    assert.equal(
      sizeForLeverage(account(400_000n), { ...tsla, perLot: 0n }, "buy", 500n).gap,
      "no-mark",
    );
  });
});

void describe("an order against Phoenix's limit", () => {
  void it("reads the margin and the leverage an order leaves, with no position before", () => {
    const plan = planOrder({ equity: 399_871n, positions: [] }, tsla, "buy", 1n, false);
    assert.equal(plan.notional, PER_LOT);
    assert.equal(plan.marginNeeded, 18_340n);
    assert.equal(plan.initialMarginAfter, 18_340n);
    assert.equal(plan.leverageBefore, 0n);
    assert.equal(plan.leverageAfter, 91n);
    assert.equal(plan.maxLeverage, 20n);
    assert.equal(plan.overLimit, false);
    assert.equal(plan.nearLimit, false);
  });

  void it("is over the limit past 20x, at it on the boundary, and near it just under", () => {
    // $1.00 of equity: 54 lots ask $0.99 of margin, 55 ask $1.0087.
    const equity = { equity: 1_000_000n, positions: [] };
    const at = planOrder(equity, tsla, "buy", 54n, false);
    assert.equal(at.overLimit, false);
    assert.equal(at.nearLimit, true);
    assert.equal(planOrder(equity, tsla, "buy", 51n, false).nearLimit, false);
    const over = planOrder(equity, tsla, "sell", 55n, false);
    assert.equal(over.overLimit, true);
    assert.equal(over.initialMarginAfter, 1_008_700n);
    assert.equal(
      leverageReason(over, 1_000_000n, "TSLA"),
      "Above the limit, 20.17x: the account would need $1.0087 of initial margin and its equity is $1.00. Phoenix allows 20x on TSLA.",
    );
    assert.equal(leverageReason(at, 1_000_000n, "TSLA"), null);
  });

  void it("lets an order that lowers the margin through, even under water", () => {
    const under = { equity: -10n, positions: [held(10n)] };
    const sale = planOrder(under, tsla, "sell", 4n, false);
    assert.equal(sale.overLimit, false);
    assert.equal(sale.marginNeeded, 0n);
    assert.equal(sale.leverageAfter, null);
    assert.equal(planOrder(under, tsla, "buy", 1n, false).overLimit, true);
  });

  void it("stops a reduce-only order at the position, and fills nothing on the wrong side", () => {
    const long = { equity: 1_000_000n, positions: [held(3n)] };
    const capped = planOrder(long, tsla, "sell", 10n, true);
    assert.equal(capped.lots, 3n);
    assert.equal(capped.lotsAfter, 0n);
    assert.equal(capped.leverageAfter, 0n);
    assert.equal(capped.marginNeeded, 0n);
    const wrong = planOrder(long, tsla, "buy", 2n, true);
    assert.equal(wrong.lots, 0n);
    assert.equal(wrong.lotsAfter, 3n);
  });

  void it("flips a short into a long and prices both sides at the mark", () => {
    const short = { equity: 1_000_000n, positions: [held(-4n)] };
    const plan = planOrder(short, tsla, "buy", 10n, false);
    assert.equal(plan.lotsAfter, 6n);
    assert.equal(plan.leverageBefore, 146n);
    assert.equal(plan.leverageAfter, 220n);
    assert.equal(plan.marginNeeded, 110_040n - 73_360n);
  });

  void it("shows no limit when the market's tiers were not read: Phoenix decides", () => {
    const plan = planOrder(
      { equity: 1_000_000n, positions: [] },
      { ...tsla, tiers: null },
      "buy",
      500n,
      false,
    );
    assert.equal(plan.maxLeverage, null);
    assert.equal(plan.initialMarginAfter, null);
    assert.equal(plan.overLimit, false);
  });

  void it("says the target and the gaps in words", () => {
    assert.equal(targetReason(2_100n, 20n, "TSLA"), "Phoenix allows up to 20x on TSLA.");
    assert.equal(targetReason(2_000n, 20n, "TSLA"), null);
    assert.equal(targetReason(5_000n, null, "TSLA"), null);
    assert.equal(
      sizingReason("under-one-lot", 50n, "buy", "TSLA", "0.001 TSLA"),
      "At 0.5x the account can hold less than one lot of TSLA (0.001 TSLA).",
    );
    assert.match(sizingReason("already-there", 500n, "sell", "TSLA", "0.001 TSLA"), /short/);
  });
});
