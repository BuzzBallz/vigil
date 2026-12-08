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

import { parseTokenAmount } from "@vigil/client";
import type { PerpMarket } from "@vigil/client";
import type { ReadonlyUint8Array } from "@solana/kit";

import { decimalText } from "./amount.ts";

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

/** "5", "5x", "2.5", "2,5x" as hundredths. Null: not a number above zero with two decimals at most. */
export function parseLeverage(text: string): bigint | null {
  const plain = decimalText(text.trim().replace(/x$/i, ""));
  const value = plain === null ? null : parseTokenAmount(plain, 2);
  return value === null || value === 0n ? null : value;
}

/** The market an order goes to. */
export interface OrderMarket {
  readonly assetId: number;
  readonly perLot: bigint;
  readonly tiers: readonly LeverageTier[] | null;
}

export interface OrderPlan {
  /** Base lots the order fills: a reduce-only order stops at the position. */
  readonly lots: bigint;
  /** Signed lots held on the market after it. */
  readonly lotsAfter: bigint;
  /** Micro-USD of the order at the mark. */
  readonly notional: bigint;
  readonly leverageBefore: bigint | null;
  /** The account's leverage once it filled at the mark. Null: no equity. */
  readonly leverageAfter: bigint | null;
  readonly initialMarginBefore: bigint | null;
  readonly initialMarginAfter: bigint | null;
  /** What the order adds to the account's initial margin; zero when it lowers it. */
  readonly marginNeeded: bigint | null;
  /** The market's maximum at the size after the order. Null: the tiers were not read. */
  readonly maxLeverage: bigint | null;
  /** It adds initial margin beyond the equity: Phoenix refuses it. */
  readonly overLimit: boolean;
  /** Within 5% of the limit: the taker fee or the fill price can still tip it over. */
  readonly nearLimit: boolean;
}

/** What an order of `lots` does to the account, filled at the mark. */
export function planOrder(
  account: LeverageAccount,
  market: OrderMarket,
  side: "buy" | "sell",
  lots: bigint,
  reduceOnly: boolean,
): OrderPlan {
  const held = account.positions.find((position) => position.assetId === market.assetId);
  const heldLots = held?.lots ?? 0n;
  const reduces = heldLots !== 0n && heldLots > 0n !== (side === "buy");
  const filled = !reduceOnly ? lots : !reduces ? 0n : lots < abs(heldLots) ? lots : abs(heldLots);
  const lotsAfter = heldLots + (side === "buy" ? filled : -filled);
  const after = [
    ...account.positions.filter((position) => position.assetId !== market.assetId),
    { assetId: market.assetId, lots: lotsAfter, perLot: market.perLot, tiers: market.tiers },
  ];
  const before = account.positions.map((position) =>
    position.assetId === market.assetId ? { ...position, perLot: market.perLot } : position,
  );
  const marginBefore = marginOf(before);
  const marginAfter = marginOf(after);
  const adds = marginBefore !== null && marginAfter !== null && marginAfter > marginBefore;
  const overLimit = adds && marginAfter > account.equity;
  return {
    lots: filled,
    lotsAfter,
    notional: filled * market.perLot,
    leverageBefore: exposureLeverage(notionalOf(before), account.equity),
    leverageAfter: exposureLeverage(notionalOf(after), account.equity),
    initialMarginBefore: marginBefore,
    initialMarginAfter: marginAfter,
    marginNeeded:
      marginBefore === null || marginAfter === null ? null : adds ? marginAfter - marginBefore : 0n,
    maxLeverage: market.tiers === null ? null : maxLeverageAt(market.tiers, lotsAfter),
    overLimit,
    nearLimit: adds && !overLimit && marginAfter * 100n > account.equity * 95n,
  };
}

export type SizingGap = "no-equity" | "no-mark" | "already-there" | "under-one-lot";

export interface Sizing {
  /** Base lots to send, rounded down to whole lots. Zero: see `gap`. */
  readonly lots: bigint;
  readonly gap: SizingGap | null;
}

/**
 * The order that leaves the account at `target` (hundredths) with its position on `side`:
 * size = target x equity / mark, less what the other markets already hold, rounded down to the
 * lot, counted from the position held. A buy on a short closes it and opens the long.
 */
export function sizeForLeverage(
  account: LeverageAccount,
  market: OrderMarket,
  side: "buy" | "sell",
  target: bigint,
): Sizing {
  if (account.equity <= 0n) return { lots: 0n, gap: "no-equity" };
  if (market.perLot <= 0n) return { lots: 0n, gap: "no-mark" };
  const others = notionalOf(
    account.positions.filter((position) => position.assetId !== market.assetId),
  );
  const room = (target * account.equity) / 100n - others;
  const wanted = room <= 0n ? 0n : room / market.perLot;
  const held =
    account.positions.find((position) => position.assetId === market.assetId)?.lots ?? 0n;
  const lots = side === "buy" ? wanted - held : held + wanted;
  if (lots > 0n) return { lots, gap: null };
  const sameSide = side === "buy" ? held > 0n : held < 0n;
  return { lots: 0n, gap: wanted === 0n && !sameSide ? "under-one-lot" : "already-there" };
}
