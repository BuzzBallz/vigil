/**
 * Leverage on Phoenix, from what the app already reads: the trader account's positions, the marks
 * and the leverage tiers of each market in Phoenix's `PerpAssetMap`. No I/O, no floating point:
 * micro-USD and base lots as bigints, leverage in hundredths (92n is 0.92x).
 *
 * The rule is Phoenix's own (rise-public 930d600, `rust/math/src/margin_calc.rs` and
 * `leverage_tiers.rs`): a position's initial margin is its value at the mark, `|lots| x markTicks
 * x tickSize`, divided by the maximum leverage of its size tier and rounded up; an order that adds
 * margin is refused when the account's initial margin would exceed its effective collateral.
 */

import type { PerpMarket } from "@vigil/client";
import type { ReadonlyUint8Array } from "@solana/kit";

/**
 * `RiskParams.leverage_tiers` inside one 1,584-byte entry of the map: four tiers of 24 bytes
 * (upper bound in base lots u64, maximum leverage u64, limit-order risk factor u64). The entry's
 * metadata starts after its 16-byte symbol and `RiskParams` sits 1,016 bytes into it (the SDK's
 * `PerpAssetMetadataLayout`); `test/leverage.test.ts` reads TSLA's tiers from the repository's
 * mainnet snapshot of 6 Dec 2026.
 */
const TIERS_OFFSET = 1_032;
const TIER_LEN = 24;
const TIER_COUNT = 4;

export interface LeverageTier {
  /** The tier applies to a position of up to this many base lots. */
  readonly upperBoundLots: bigint;
  /** A whole number: 20n is 20x. */
  readonly maxLeverage: bigint;
}

/** A perp market as the terminal reads it: its price fields and its leverage tiers. */
export interface DeskMarket extends PerpMarket {
  /** Null: the tiers do not pass Phoenix's own checks, so no maximum is shown. */
  readonly leverageTiers: readonly LeverageTier[] | null;
}

/** The leverage tiers of a map entry. Null: they fail `LeverageTiers::validate` or a tier is below 1x. */
export function decodeLeverageTiers(entry: ReadonlyUint8Array): readonly LeverageTier[] | null {
  if (entry.length < TIERS_OFFSET + TIER_LEN * TIER_COUNT) {
    return null;
  }
  const bytes = Uint8Array.from(entry.slice(TIERS_OFFSET, TIERS_OFFSET + TIER_LEN * TIER_COUNT));
  const view = new DataView(bytes.buffer);
  const tiers = Array.from({ length: TIER_COUNT }, (_, index) => ({
    upperBoundLots: view.getBigUint64(index * TIER_LEN, true),
    maxLeverage: view.getBigUint64(index * TIER_LEN + 8, true),
  }));
  const valid = tiers.every((tier, index) => {
    const before = tiers[index - 1];
    return (
      tier.upperBoundLots > 0n &&
      tier.maxLeverage >= 1n &&
      (before === undefined ||
        (tier.upperBoundLots > before.upperBoundLots && tier.maxLeverage <= before.maxLeverage))
    );
  });
  return valid ? tiers : null;
}

const abs = (value: bigint): bigint => (value < 0n ? -value : value);
const ceilDiv = (numerator: bigint, denominator: bigint): bigint =>
  (numerator + denominator - 1n) / denominator;

/** The most the market allows: its first tier, which covers every size up to its bound. */
export const marketMaxLeverage = (tiers: readonly LeverageTier[] | null): bigint | null =>
  tiers?.[0]?.maxLeverage ?? null;

/**
 * `LeverageTiers::get_leverage_constant`: a tier's leverage up to its bound, a straight line from
 * the tier before between two bounds, 1x past the last. Phoenix draws the line in f64 and
 * truncates; here it is drawn in integers and rounded down, which is the same on whole results.
 */
export function maxLeverageAt(tiers: readonly LeverageTier[], lots: bigint): bigint {
  const size = abs(lots);
  for (const [index, tier] of tiers.entries()) {
    if (size > tier.upperBoundLots) continue;
    const before = tiers[index - 1];
    if (before === undefined || before.maxLeverage === tier.maxLeverage) {
      return before?.maxLeverage ?? tier.maxLeverage;
    }
    const drop = before.maxLeverage - tier.maxLeverage;
    const span = tier.upperBoundLots - before.upperBoundLots;
    return before.maxLeverage - ceilDiv(drop * (size - before.upperBoundLots), span);
  }
  return 1n;
}

/** `existing_position_margin`: the value at the mark over the tier's leverage, rounded up. */
export function initialMarginOf(
  lots: bigint,
  perLot: bigint,
  tiers: readonly LeverageTier[],
): bigint {
  if (lots === 0n) return 0n;
  return ceilDiv(abs(lots) * perLot, maxLeverageAt(tiers, lots));
}

/** `notional` over `equity` in hundredths, rounded down. Null: there is no equity to divide by. */
export const leverageOf = (notional: bigint, equity: bigint): bigint | null =>
  equity <= 0n ? null : (abs(notional) * 100n) / equity;

/** An account's leverage: holding nothing is 0x, whatever the equity. */
const exposureLeverage = (notional: bigint, equity: bigint): bigint | null =>
  notional === 0n ? 0n : leverageOf(notional, equity);

/** `0.92x`. */
export function formatLeverage(hundredths: bigint): string {
  return `${(hundredths / 100n).toString()}.${(hundredths % 100n).toString().padStart(2, "0")}x`;
}

/** `20x`, or `2.5x`: a target or a maximum, without trailing zeros. */
export function formatLeverageShort(hundredths: bigint): string {
  const fraction = (hundredths % 100n).toString().padStart(2, "0").replace(/0+$/, "");
  return `${(hundredths / 100n).toString()}${fraction === "" ? "" : `.${fraction}`}x`;
}

/** One perp position, as leverage sees it. */
export interface Exposure {
  readonly assetId: number;
  /** Signed base lots: negative is short. */
  readonly lots: bigint;
  /** Micro-USD of one base lot at the mark: `markTicks x tickSize`. */
  readonly perLot: bigint;
  /** Null: the market's tiers were not read, so its margin is not known. */
  readonly tiers: readonly LeverageTier[] | null;
}

export interface LeverageAccount {
  /** Micro-USD that backs the positions: collateral plus unrealised PnL. */
  readonly equity: bigint;
  readonly positions: readonly Exposure[];
}

const sum = (values: readonly bigint[]): bigint =>
  values.reduce((total, value) => total + value, 0n);

const notionalOf = (positions: readonly Exposure[]): bigint =>
  sum(positions.map((position) => abs(position.lots) * position.perLot));

/** Null as soon as one market's tiers are missing: a partial margin would read as a full one. */
function marginOf(positions: readonly Exposure[]): bigint | null {
  let total = 0n;
  for (const position of positions) {
    if (position.lots === 0n) continue;
    if (position.tiers === null) return null;
    total += initialMarginOf(position.lots, position.perLot, position.tiers);
  }
  return total;
}

export interface AccountLeverage {
  /** Micro-USD at the marks, every position counted unsigned. */
  readonly notional: bigint;
  /** Hundredths. Null: no equity. */
  readonly leverage: bigint | null;
  readonly initialMargin: bigint | null;
  /** The lowest maximum among the markets held, at the sizes held. Null: none held, or not read. */
  readonly maxLeverage: bigint | null;
}

export function accountLeverage(account: LeverageAccount): AccountLeverage {
  const held = account.positions.filter((position) => position.lots !== 0n);
  const maxima = held.map((position) =>
    position.tiers === null ? null : maxLeverageAt(position.tiers, position.lots),
  );
  const notional = notionalOf(held);
  return {
    notional,
    leverage: exposureLeverage(notional, account.equity),
    initialMargin: marginOf(held),
    maxLeverage:
      maxima.length === 0 || maxima.includes(null)
        ? null
        : maxima.reduce((low, value) =>
            value !== null && low !== null && value < low ? value : low,
          ),
  };
}
