/**
 * Hand-written decoders, one per account the client reads. Layouts and sizes:
 * `docs/contracts/program-interface.md`, "Accounts" and "Lender pool".
 */

import type { Address, ReadonlyUint8Array } from "@solana/kit";

import { ACCOUNT_DISCRIMINATORS } from "./generated.ts";
import { openAccount } from "./reader.ts";
import type { Reader } from "./reader.ts";

export const POOL_LEN = 472;
export const MARGIN_ACCOUNT_LEN = 543;
/** A new listing: an asset listed before the hedging slice (508 bytes) is not decoded. */
export const ASSET_LEN = 534;
export const LENDER_POSITION_LEN = 89;
const MARGIN_ACCOUNT_LAYOUT_VERSION = 5;
const COLLATERAL_SLOTS = 8;
const EMPTY_MINT = "11111111111111111111111111111111";
/** `sha256("account:LenderPosition")[..8]`: the IDL does not carry this account. */
export const LENDER_POSITION_DISCRIMINATOR = Uint8Array.of(165, 98, 244, 204, 209, 158, 88, 19);

export interface Pool {
  readonly admin: Address;
  readonly usdcMint: Address;
  readonly phusdMint: Address;
  readonly usdcVault: Address;
  readonly phusdTransit: Address;
  readonly phoenixGlobalVault: Address;
  readonly perpAssetMap: Address;
  readonly withdrawQueue: Address;
  readonly usdcFunded: bigint;
  readonly usdcDefunded: bigint;
  readonly bump: number;
  readonly usdcVaultBump: number;
  readonly phusdTransitBump: number;
  readonly guarded: boolean;
  readonly depositsPaused: boolean;
  readonly borrowingPaused: boolean;
  readonly riskParamsVersion: number;
  readonly riskParamsHash: Uint8Array;
  readonly pendingAdmin: Address;
  readonly lending: {
    readonly curve: {
      readonly baseRateBps: number;
      readonly slopeBelowBps: number;
      readonly kinkUtilisationBps: number;
      readonly slopeAboveBps: number;
    };
    readonly reserveFactorBps: number;
    readonly maxTotalLent: bigint;
    readonly maxTotalDebt: bigint;
    readonly maxDebtPerAccount: bigint;
    readonly maxUtilisationBps: number;
    readonly sweepSlippageBps: number;
  };
  readonly ledger: {
    readonly cash: bigint;
    readonly totalShares: bigint;
    readonly totalDebtShares: bigint;
    /** × 10^18 */
    readonly borrowIndex: bigint;
    /** Atoms × 10^18 */
    readonly reserveScaled: bigint;
    readonly lastAccrualTs: bigint;
  };
}

export function decodePool(data: ReadonlyUint8Array): Pool {
  const r = openAccount(data, "Pool", ACCOUNT_DISCRIMINATORS.Pool, POOL_LEN);
  return {
    admin: r.pubkey(),
    usdcMint: r.pubkey(),
    phusdMint: r.pubkey(),
    usdcVault: r.pubkey(),
    phusdTransit: r.pubkey(),
    phoenixGlobalVault: r.pubkey(),
    perpAssetMap: r.pubkey(),
    withdrawQueue: r.pubkey(),
    usdcFunded: r.u64(),
    usdcDefunded: r.u64(),
    bump: r.u8(),
    usdcVaultBump: r.u8(),
    phusdTransitBump: r.u8(),
    guarded: r.bool(),
    depositsPaused: r.bool(),
    borrowingPaused: r.bool(),
    riskParamsVersion: r.u32(),
    riskParamsHash: r.bytes(32),
    pendingAdmin: r.pubkey(),
    lending: {
      curve: {
        baseRateBps: r.u16(),
        slopeBelowBps: r.u16(),
        kinkUtilisationBps: r.u16(),
        slopeAboveBps: r.u16(),
      },
      reserveFactorBps: r.u16(),
      maxTotalLent: r.u64(),
      maxTotalDebt: r.u64(),
      maxDebtPerAccount: r.u64(),
      maxUtilisationBps: r.u16(),
      sweepSlippageBps: r.u16(),
    },
    ledger: {
      cash: r.u64(),
      totalShares: r.u128(),
      totalDebtShares: r.u128(),
      borrowIndex: r.u128(),
      reserveScaled: r.u128(),
      lastAccrualTs: r.i64(),
    },
  };
}

export interface CollateralPosition {
  readonly mint: Address;
  /** Raw token units. */
  readonly amount: bigint;
  /** The carry floor of this slot, in basis points of the position (0: none). */
  readonly hedgeFloorBps: number;
}

const RECOVERY_STATES = ["Active", "Sweeping", "Swept"] as const;
export type RecoveryState = (typeof RECOVERY_STATES)[number];

export interface MarginAccount {
  readonly pool: Address;
  readonly owner: Address;
  readonly tradePhusd: Address;
  readonly tradeTrader: Address;
  readonly hedgeTrader: Address;
  readonly usdcFunded: bigint;
  readonly usdcDefunded: bigint;
  readonly linked: boolean;
  readonly bump: number;
  readonly tradeBump: number;
  readonly hedgeBump: number;
  readonly tradePhusdBump: number;
  /** The occupied slots, in slot order (the order `view_collateral` expects its accounts in). */
  readonly positions: readonly CollateralPosition[];
  readonly debtShares: bigint;
  readonly recovery: RecoveryState;
}

/** Version 5 only: an older account must go through `migrate_margin_account` first. */
export function decodeMarginAccount(data: ReadonlyUint8Array): MarginAccount {
  const r = openAccount(
    data,
    "MarginAccount",
    ACCOUNT_DISCRIMINATORS.MarginAccount,
    MARGIN_ACCOUNT_LEN,
  );
  const head = {
    pool: r.pubkey(),
    owner: r.pubkey(),
    tradePhusd: r.pubkey(),
    tradeTrader: r.pubkey(),
    hedgeTrader: r.pubkey(),
    usdcFunded: r.u64(),
    usdcDefunded: r.u64(),
    linked: r.bool(),
    bump: r.u8(),
    tradeBump: r.u8(),
    hedgeBump: r.u8(),
    tradePhusdBump: r.u8(),
  };
  const version = r.u8();
  if (version !== MARGIN_ACCOUNT_LAYOUT_VERSION) {
    throw new RangeError(`MarginAccount: layout version ${String(version)}, expected 5`);
  }
  const slots = Array.from({ length: COLLATERAL_SLOTS }, () => ({
    mint: r.pubkey(),
    amount: r.u64(),
  }));
  const debtShares = r.u128();
  const floors = Array.from({ length: COLLATERAL_SLOTS }, () => r.u16());
  const recoveryIndex = r.u8();
  const recovery = RECOVERY_STATES[recoveryIndex];
  if (recovery === undefined) {
    throw new RangeError(`MarginAccount: unknown recovery state ${String(recoveryIndex)}`);
  }
  const positions = slots.flatMap((slot, index) =>
    slot.mint === EMPTY_MINT ? [] : [{ ...slot, hedgeFloorBps: floors[index] ?? 0 }],
  );
  return { ...head, positions, debtShares, recovery };
}

const ASSET_CLASSES = ["Stock", "Etf", "LeveragedEtf", "StakedSol", "Gold", "TBill"] as const;
export type AssetClass = (typeof ASSET_CLASSES)[number];

export type ValuationKind =
  | { readonly kind: "PhoenixIndex"; readonly perpAssetIndex: number }
  | {
      readonly kind: "RateTimesIndex";
      readonly perpAssetIndex: number;
      readonly rateAccount: Address;
    };

export interface WeightPair {
  readonly initial: number;
  readonly maintenance: number;
}

/** Rows in the order OPEN, EXTENDED, NIGHT, WEEKEND, EVENT. */
export interface WeightRow {
  readonly tiers: readonly [WeightPair, WeightPair, WeightPair];
  readonly hedged: WeightPair;
}

export interface TimeWindow {
  readonly start: bigint;
  readonly end: bigint;
}

export interface HedgeParams {
  /** Hedge margin per row, in the order of the weight table's rows. */
  readonly marginBps: readonly WeightPair[];
  readonly maxSlippageBps: number;
  readonly rebalanceFeeBps: number;
  readonly liqBonusBps: number;
}

export interface Asset {
  readonly pool: Address;
  readonly mint: Address;
  readonly tokenProgram: Address;
  readonly decimals: number;
  readonly class: AssetClass;
  readonly issuerId: number;
  readonly valuation: ValuationKind;
  readonly perp: {
    readonly perpAssetIndex: number;
    readonly orderbook: Address;
    readonly splineCollection: Address;
  };
  readonly status: {
    readonly depositsPaused: boolean;
    readonly borrowingFrozen: boolean;
    readonly delisted: boolean;
  };
  readonly capRaw: bigint;
  readonly totalEscrowedRaw: bigint;
  readonly paramsVersion: number;
  readonly weights: {
    readonly sizeThresholdsUsd: readonly [bigint, bigint];
    readonly rows: readonly WeightRow[];
  };
  /** Only the entries in use. */
  readonly eventWindows: readonly TimeWindow[];
  readonly corporateAction: TimeWindow;
  readonly bump: number;
  /** floor(multiplier × 10^12) */
  readonly lastMultiplier: bigint;
  readonly corporateActionUntil: bigint;
  readonly corporateActionMultiplier: bigint;
  readonly deviationLimitBps: number;
  readonly bandMarginBps: number;
  readonly corporateActionThresholdBps: number;
  readonly hedge: HedgeParams;
}

const readPair = (r: Reader): WeightPair => ({ initial: r.u16(), maintenance: r.u16() });
const readWindow = (r: Reader): TimeWindow => ({ start: r.i64(), end: r.i64() });

function readValuation(r: Reader): ValuationKind {
  const variant = r.u8();
  switch (variant) {
    case 0:
      return { kind: "PhoenixIndex", perpAssetIndex: r.u32() };
    case 1:
      return { kind: "RateTimesIndex", perpAssetIndex: r.u32(), rateAccount: r.pubkey() };
    default:
      throw new RangeError(`Asset: unknown valuation variant ${String(variant)}`);
  }
}

/**
 * The account is allocated for the largest `valuation` variant (37 bytes) but Borsh writes only
 * the bytes of the variant in use, so every later field sits right after it and the unused
 * bytes are zero padding at the very end. Hence the sequential read.
 */
export function decodeAsset(data: ReadonlyUint8Array): Asset {
  const r = openAccount(data, "Asset", ACCOUNT_DISCRIMINATORS.Asset, ASSET_LEN);
  const pool = r.pubkey();
  const mint = r.pubkey();
  const tokenProgram = r.pubkey();
  const decimals = r.u8();
  const classIndex = r.u8();
  const assetClass = ASSET_CLASSES[classIndex];
  if (assetClass === undefined) {
    throw new RangeError(`Asset: unknown class ${String(classIndex)}`);
  }
  const issuerId = r.u16();
  const valuation = readValuation(r);
  const perp = { perpAssetIndex: r.u32(), orderbook: r.pubkey(), splineCollection: r.pubkey() };
  const status = { depositsPaused: r.bool(), borrowingFrozen: r.bool(), delisted: r.bool() };
  const capRaw = r.u64();
  const totalEscrowedRaw = r.u64();
  const paramsVersion = r.u32();
  const sizeThresholdsUsd: readonly [bigint, bigint] = [r.u64(), r.u64()];
  const rows: WeightRow[] = [];
  for (let row = 0; row < 5; row++) {
    rows.push({ tiers: [readPair(r), readPair(r), readPair(r)], hedged: readPair(r) });
  }
  const windows = Array.from({ length: 8 }, () => readWindow(r));
  const windowCount = r.u8();
  if (windowCount > windows.length) {
    throw new RangeError(`Asset: ${String(windowCount)} event windows`);
  }
  return {
    pool,
    mint,
    tokenProgram,
    decimals,
    class: assetClass,
    issuerId,
    valuation,
    perp,
    status,
    capRaw,
    totalEscrowedRaw,
    paramsVersion,
    weights: { sizeThresholdsUsd, rows },
    eventWindows: windows.slice(0, windowCount),
    corporateAction: readWindow(r),
    bump: r.u8(),
    lastMultiplier: r.u64(),
    corporateActionUntil: r.i64(),
    corporateActionMultiplier: r.u64(),
    deviationLimitBps: r.u16(),
    bandMarginBps: r.u16(),
    corporateActionThresholdBps: r.u16(),
    hedge: {
      marginBps: Array.from({ length: 5 }, () => readPair(r)),
      maxSlippageBps: r.u16(),
      rebalanceFeeBps: r.u16(),
      liqBonusBps: r.u16(),
    },
  };
}

export interface LenderPosition {
  readonly pool: Address;
  readonly owner: Address;
  readonly shares: bigint;
  readonly bump: number;
}

export function decodeLenderPosition(data: ReadonlyUint8Array): LenderPosition {
  const r = openAccount(data, "LenderPosition", LENDER_POSITION_DISCRIMINATOR, LENDER_POSITION_LEN);
  return { pool: r.pubkey(), owner: r.pubkey(), shares: r.u128(), bump: r.u8() };
}
