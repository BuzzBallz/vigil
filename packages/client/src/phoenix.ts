/**
 * What a trade ticket needs from Phoenix: one entry of the `PerpAssetMap` (offsets of
 * crates/phoenix-cpi/src/perp_asset_map.rs) and the immediate-or-cancel order of `PlaceMarketOrder`
 * (crates/phoenix-cpi/src/ix.rs). The wallet signs the order itself, as the trading account's
 * position authority: Vigil is not in the path.
 */

import { AccountRole } from "@solana/kit";
import type { Address, Instruction, ReadonlyUint8Array } from "@solana/kit";

import { bytesEqual } from "../../../scripts/g0-mainnet/src/bytes.ts";
import {
  PHOENIX_GLOBAL_CONFIG,
  PHOENIX_LOG_AUTHORITY,
  PHOENIX_PROGRAM_ID,
} from "../../../scripts/g0-mainnet/src/constants.ts";
import type { TraderLists } from "./instructions.ts";
import { Reader } from "./reader.ts";

export const PERP_MAP_HEADER_LEN = 48;
export const PERP_MAP_ENTRY_LEN = 1_584;
const MARKET_ORDER_DISCRIMINATOR = Uint8Array.of(90, 118, 192, 252, 192, 99, 39, 145);
const MAP_DISCRIMINATOR = Uint8Array.of(142, 54, 115, 223, 124, 239, 108, 38);

export const perpEntryOffset = (perpAssetIndex: number): number =>
  PERP_MAP_HEADER_LEN + PERP_MAP_ENTRY_LEN * perpAssetIndex;

export interface PerpMarket {
  readonly symbol: string;
  readonly markTicks: bigint;
  readonly orderbook: Address;
  /** Micro-USD of one base lot per tick. */
  readonly tickSize: bigint;
  /** One base lot is `10^-baseLotDecimals` shares. */
  readonly baseLotDecimals: number;
  /** Phoenix prices the perp internally, inside a band around the last index. */
  readonly afterHours: boolean;
}

/** `header` is the map's first 48 bytes, `entry` the 1,584 bytes at `perpEntryOffset`. */
export function decodePerpMarket(
  header: ReadonlyUint8Array,
  entry: ReadonlyUint8Array,
): PerpMarket {
  if (!bytesEqual(header.slice(0, 8), MAP_DISCRIMINATOR) || entry.length !== PERP_MAP_ENTRY_LEN) {
    throw new RangeError("not a PerpAssetMap header and entry");
  }
  const at = (offset: number): Reader => new Reader(entry.slice(offset));
  if (at(1_583).u8() !== 0 || at(1_466).u8() !== 0) {
    throw new RangeError("this slot of the PerpAssetMap is not a live perp");
  }
  const baseLotDecimals = (at(962).u8() << 24) >> 24;
  if (baseLotDecimals < 0) {
    throw new RangeError(`unsupported base lot decimals ${String(baseLotDecimals)}`);
  }
  return {
    symbol: new TextDecoder().decode(Uint8Array.from(entry.slice(0, 16))).replace(/\0+$/, ""),
    markTicks: at(40).u64(),
    orderbook: at(920).pubkey(),
    tickSize: at(952).u64(),
    baseLotDecimals,
    afterHours: (at(1_472).u8() & 4) !== 0,
  };
}

/** Micro-USD per share of a price in ticks. */
export const microUsdPerShare = (market: PerpMarket, ticks: bigint): bigint =>
  ticks * market.tickSize * 10n ** BigInt(market.baseLotDecimals);

/** The worst price an order accepts: `toleranceBps` past the mark, above for a buy, below for a sell. */
export function limitTicks(markTicks: bigint, side: "buy" | "sell", toleranceBps: number): bigint {
  const bps = BigInt(10_000 + (side === "buy" ? toleranceBps : -toleranceBps));
  const scaled = markTicks * bps;
  return side === "buy" ? (scaled + 9_999n) / 10_000n : scaled / 10_000n;
}

export interface MarketOrderAccounts {
  /** The trading account's authority or position authority. */
  readonly signer: Address;
  readonly traderAccount: Address;
  readonly perpAssetMap: Address;
  readonly orderbook: Address;
  readonly splineCollection: Address;
}

export interface MarketOrder {
  readonly side: "buy" | "sell";
  readonly lots: bigint;
  readonly limitTicks: bigint;
  readonly reduceOnly: boolean;
}

/** Immediate or cancel: what does not fill at `limitTicks` or better is dropped. */
export function placeMarketOrderInstruction(
  accounts: MarketOrderAccounts,
  order: MarketOrder,
  lists: TraderLists,
): Instruction {
  if (order.lots <= 0n || order.limitTicks <= 0n) {
    throw new RangeError("an order needs a positive size and a positive limit price");
  }
  const data = new Uint8Array(65);
  const view = new DataView(data.buffer);
  data.set(MARKET_ORDER_DISCRIMINATOR);
  data[8] = 2; // OrderPacket::ImmediateOrCancel
  data[9] = order.side === "buy" ? 0 : 1;
  data[10] = 1; // price_in_ticks: Some
  view.setBigUint64(11, order.limitTicks, true);
  view.setBigUint64(19, order.lots, true);
  // 27..64 stay zero: no quote size, no minimum fill, abort on self trade, no match limit,
  // no client order id, no expiry.
  data[63] = order.reduceOnly ? 0x80 : 0;
  const writable = (key: Address): { address: Address; role: AccountRole.WRITABLE } => ({
    address: key,
    role: AccountRole.WRITABLE,
  });
  return {
    programAddress: PHOENIX_PROGRAM_ID,
    accounts: [
      { address: PHOENIX_PROGRAM_ID, role: AccountRole.READONLY },
      { address: PHOENIX_LOG_AUTHORITY, role: AccountRole.READONLY },
      writable(PHOENIX_GLOBAL_CONFIG),
      { address: accounts.signer, role: AccountRole.READONLY_SIGNER },
      writable(accounts.traderAccount),
      writable(accounts.perpAssetMap),
      ...lists.globalTraderIndex.map(writable),
      ...lists.activeTraderBuffer.map(writable),
      writable(accounts.orderbook),
      writable(accounts.splineCollection),
    ],
    data,
  };
}
