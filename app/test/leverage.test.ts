import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import { gunzipSync } from "node:zlib";

import { PERP_MAP_ENTRY_LEN, perpEntryOffset } from "@vigil/client";

import {
  accountLeverage,
  decodeLeverageTiers,
  formatLeverage,
  formatLeverageShort,
  initialMarginOf,
  leverageOf,
  marketMaxLeverage,
  maxLeverageAt,
} from "../lib/leverage.ts";
import type { Exposure, LeverageTier } from "../lib/leverage.ts";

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
