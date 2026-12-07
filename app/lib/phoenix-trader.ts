/**
 * A Phoenix trader account read from its bytes: cash, perp positions, and what a position is worth
 * at a mark. No I/O.
 *
 * Layout: `crates/phoenix-cpi/src/trader.rs` and `perp_asset_map.rs`, pinned there against the
 * Phoenix SDK. The arithmetic was checked against Phoenix's own figure: on two live accounts (one
 * with 95 open positions, 7 Dec 2026), the sum of `baseLots x markTicks x tickSize + virtualQuote`
 * over the positions equals the `unrealized_pnl` that Hawkeye's `view_margin` returns at the same
 * slot, to the atom. `test/phoenix-trader.test.ts` replays the decoding on the repository's
 * snapshot of 6 Dec and the arithmetic on both sides and signs.
 */

import { AccountRole, getAddressDecoder } from "@solana/kit";
import type { Address, Instruction, ReadonlyUint8Array } from "@solana/kit";
import { HAWKEYE_PROGRAM_ID, PHOENIX_GLOBAL_CONFIG, PHOENIX_PROGRAM_ID } from "@vigil/client";
import type { PerpMarket, TraderLists } from "@vigil/client";

const TRADER_DISCRIMINATOR = Uint8Array.of(0x29, 0x61, 0x49, 0x69, 0x6e, 0xd6, 0x70, 0x09);
const AUTHORITY_OFFSET = 56;
const CASH_OFFSET = 88;
const CAPABILITY_OFFSET = 96;
const POSITION_MAP_OFFSET = 224;
const POSITION_ENTRIES_START = 240;
const POSITION_ENTRY_LEN = 40;
/** Keys at or above this are not perp assets. */
const PERP_ASSET_BOUND = 0xff00_0000;
const CAPABILITY_HOT = 1;

export interface PerpPosition {
  /** The asset's index in Phoenix's perp asset map. */
  readonly assetId: number;
  /** Negative: short. Zero with an entry: orders resting on that market. */
  readonly baseLots: bigint;
  /** Quote lots (micro-USD) received minus paid to hold `baseLots`: positive for a short. */
  readonly virtualQuoteLots: bigint;
}

export interface TraderAccount {
  readonly authority: Address;
  /** Cash collateral, micro-USD (PhUSD atoms, converted 1:1 to USDC by Ember). */
  readonly cash: bigint;
  /** An order rests somewhere. */
  readonly hot: boolean;
  readonly positions: readonly PerpPosition[];
}

export function decodeTrader(data: ReadonlyUint8Array): TraderAccount {
  if (
    data.length < POSITION_ENTRIES_START ||
    TRADER_DISCRIMINATOR.some((byte, index) => data[index] !== byte)
  ) {
    throw new RangeError("not a Phoenix trader account");
  }
  const bytes = Uint8Array.from(data);
  const view = new DataView(bytes.buffer);
  const length = view.getBigUint64(POSITION_MAP_OFFSET, true);
  const capacity = view.getBigUint64(POSITION_MAP_OFFSET + 8, true);
  const end = POSITION_ENTRIES_START + Number(length) * POSITION_ENTRY_LEN;
  if (length > capacity || end > bytes.length) {
    throw new RangeError(
      `trader account: a position map of ${String(length)} entries does not fit`,
    );
  }
  const positions: PerpPosition[] = [];
  for (let offset = POSITION_ENTRIES_START; offset < end; offset += POSITION_ENTRY_LEN) {
    // The low 32 bits of the key, as the SDK reads it.
    const assetId = view.getUint32(offset, true);
    if (assetId < PERP_ASSET_BOUND) {
      positions.push({
        assetId,
        baseLots: view.getBigInt64(offset + 8, true),
        virtualQuoteLots: view.getBigInt64(offset + 16, true),
      });
    }
  }
  return {
    authority: getAddressDecoder().decode(bytes.slice(AUTHORITY_OFFSET, AUTHORITY_OFFSET + 32)),
    cash: view.getBigInt64(CASH_OFFSET, true),
    hot: (view.getUint32(CAPABILITY_OFFSET, true) & CAPABILITY_HOT) !== 0,
    positions,
  };
}

/** The asset id an entry of the perp asset map declares: it must be the index it was read at. */
export function perpEntryAssetId(entry: ReadonlyUint8Array): number {
  const view = new DataView(Uint8Array.from(entry.slice(960, 966)).buffer);
  return view.getUint16(0, true) | (view.getUint16(4, true) << 16);
}

const abs = (value: bigint): bigint => (value < 0n ? -value : value);

/** `numerator / denominator` to the nearest integer, halves away from zero. Positive operands. */
const roundedDiv = (numerator: bigint, denominator: bigint): bigint =>
  (numerator + denominator / 2n) / denominator;

export type Mark = Pick<PerpMarket, "markTicks" | "tickSize" | "baseLotDecimals">;

export interface PositionValue {
  readonly side: "long" | "short";
  /** Size in base lots, unsigned. */
  readonly lots: bigint;
  /** Micro-USD per share that the position breaks even at. Null: nothing was paid or received. */
  readonly entry: bigint | null;
  /** Micro-USD per share. */
  readonly mark: bigint;
  /** Micro-USD at the mark, unsigned. */
  readonly notional: bigint;
  /** Unrealised profit in micro-USD (USDC atoms), exact: positive is a gain. */
  readonly pnl: bigint;
  /** `pnl` over what the position cost, in basis points to two decimals. Null without a cost. */
  readonly pnlBps: number | null;
}

/** Null: no size (the entry only marks resting orders). */
export function valuePosition(position: PerpPosition, market: Mark): PositionValue | null {
  const { baseLots, virtualQuoteLots } = position;
  if (baseLots === 0n) {
    return null;
  }
  const lots = abs(baseLots);
  const scale = 10n ** BigInt(market.baseLotDecimals);
  const perLot = market.markTicks * market.tickSize;
  const cost = abs(virtualQuoteLots);
  // A long paid (negative quote), a short received (positive): the same sign means no entry price.
  const opposed = baseLots > 0n !== virtualQuoteLots > 0n && cost > 0n;
  const pnl = baseLots * perLot + virtualQuoteLots;
  return {
    side: baseLots > 0n ? "long" : "short",
    lots,
    entry: opposed ? roundedDiv(cost * scale, lots) : null,
    mark: perLot * scale,
    notional: lots * perLot,
    pnl,
    pnlBps: opposed ? Number((pnl * 1_000_000n) / cost) / 100 : null,
  };
}

/** Shares as a decimal string: `lots` base lots of `10^-baseLotDecimals` share each. */
export function formatLots(lots: bigint, baseLotDecimals: number): string {
  const unit = 10n ** BigInt(baseLotDecimals);
  const fraction = (lots % unit).toString().padStart(baseLotDecimals, "0");
  return baseLotDecimals === 0 ? lots.toString() : `${(lots / unit).toString()}.${fraction}`;
}

/** `sha256("global:view_margin")[..8]` of Phoenix's Hawkeye program. */
const VIEW_MARGIN = Uint8Array.of(0xb2, 0x0a, 0x7c, 0xad, 0xec, 0xd2, 0x75, 0x06);
const MARGIN_MAGIC = Uint8Array.of(0x3f, 0x25, 0xff, 0x3d, 0x9d, 0x5b, 0x5f, 0x95);
const MARGIN_LEN = 112;

/** Phoenix's own margin view of one trader: simulated, never sent. Every account is read only. */
export function viewMarginInstruction(
  perpAssetMap: Address,
  trader: Address,
  lists: TraderLists,
): Instruction {
  return {
    programAddress: HAWKEYE_PROGRAM_ID,
    accounts: [
      PHOENIX_PROGRAM_ID,
      PHOENIX_GLOBAL_CONFIG,
      ...lists.globalTraderIndex,
      ...lists.activeTraderBuffer,
      perpAssetMap,
      trader,
    ].map((key) => ({ address: key, role: AccountRole.READONLY })),
    data: VIEW_MARGIN,
  };
}

/** What a position costs to simulate, measured on mainnet: 537k units for 95 positions. */
export const viewMarginUnits = (positions: number): number =>
  Math.min(1_400_000, 200_000 + 8_000 * positions);

/** Micro-USD throughout. */
export interface TraderMargin {
  readonly positionCount: number;
  readonly liquidatable: boolean;
  readonly collateral: bigint;
  /** Collateral plus unrealised profit, as Phoenix discounts it. */
  readonly effectiveCollateral: bigint;
  readonly withdrawable: bigint;
  readonly initialMargin: bigint;
  readonly maintenanceMargin: bigint;
  readonly unrealizedPnl: bigint;
  readonly unsettledFunding: bigint;
}

export function decodeViewMargin(data: ReadonlyUint8Array): TraderMargin {
  if (data.length !== MARGIN_LEN || MARGIN_MAGIC.some((byte, index) => data[index] !== byte)) {
    throw new RangeError(`view_margin: ${String(data.length)} bytes, not a margin view`);
  }
  const view = new DataView(Uint8Array.from(data).buffer);
  const version = view.getUint16(8, true);
  if (version !== 1) {
    throw new RangeError(`view_margin: unknown layout version ${String(version)}`);
  }
  return {
    positionCount: view.getUint16(10, true),
    liquidatable: view.getUint8(14) !== 0,
    collateral: view.getBigInt64(16, true),
    effectiveCollateral: view.getBigInt64(24, true),
    withdrawable: view.getBigUint64(40, true),
    initialMargin: view.getBigUint64(48, true),
    maintenanceMargin: view.getBigUint64(56, true),
    unrealizedPnl: view.getBigInt64(88, true),
    unsettledFunding: view.getBigInt64(104, true),
  };
}
