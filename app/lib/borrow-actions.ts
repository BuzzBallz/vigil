/**
 * What the Borrow page asks a wallet to sign: each step as the list of instructions it sends.
 *
 * This wiring was moved here from the page's panels without a change of content. Mainnet accepted
 * these transactions from build 3606a99 on 7 Dec 2026, and `test/borrow-actions.test.ts` rebuilds
 * each one from the same inputs and compares it with what the cluster stored: change nothing here
 * that the test does not let through.
 */

import {
  HEADER_ONLY_TRADER_LISTS,
  PROGRAM_ID,
  borrowInstruction,
  cashAccounts,
  depositCollateralInstruction,
  deriveAsset,
  deriveAssociatedTokenAccount,
  deriveCalendar,
  limitTicks,
  linkPhoenixInstruction,
  openMarginAccountInstruction,
  parseTokenAmount,
  placeMarketOrderInstruction,
  repayInstruction,
  setComputeUnitLimit,
  withdrawFromTradeInstruction,
} from "@vigil/client";
import type { PerpMarket } from "@vigil/client";
import type { Address, Instruction } from "@solana/kit";

import type { BorrowerState, Collateral } from "./chain.ts";

/** Compute units: LiteSVM measured 135k for borrow, plus Phoenix's margin view on mainnet. */
export const CASH_UNITS = 400_000;
/** How far past the mark an order may fill, in basis points. */
export const TOLERANCE_BPS = 100;
export const ORDER_UNITS = 400_000;

export type CashAction = "borrow" | "repayWallet" | "repayTrade" | "withdraw";

export function openAccountInstructions(state: BorrowerState): readonly Instruction[] {
  const { derived } = state;
  return [
    openMarginAccountInstruction({
      owner: derived.owner,
      pool: derived.pool.address,
      marginAccount: derived.marginAccount.address,
      tradeAuthority: derived.tradeAuthority.address,
      hedgeAuthority: derived.hedgeAuthority.address,
      phusdMint: state.pool.phusdMint,
      tradePhusd: state.tradePhusd,
      allowed: state.allowed,
    }),
  ];
}

export function linkPhoenixInstructions(state: BorrowerState): readonly Instruction[] {
  const { derived } = state;
  return [
    linkPhoenixInstruction({
      owner: derived.owner,
      pool: derived.pool.address,
      marginAccount: derived.marginAccount.address,
      tradeAuthority: derived.tradeAuthority.address,
      hedgeAuthority: derived.hedgeAuthority.address,
      tradeTrader: derived.tradeTrader.address,
      hedgeTrader: derived.hedgeTrader.address,
    }),
  ];
}

/** `raw` in the token's own units. */
export function depositInstructions(
  state: BorrowerState,
  collateral: Collateral,
  raw: bigint,
): readonly Instruction[] {
  const { derived } = state;
  return [
    depositCollateralInstruction(
      {
        owner: derived.owner,
        pool: derived.pool.address,
        marginAccount: derived.marginAccount.address,
        allowed: state.allowed,
        asset: collateral.assetAddress,
        mint: collateral.asset.mint,
        source: collateral.source,
        escrow: collateral.escrow,
        tokenProgram: collateral.asset.tokenProgram,
      },
      raw,
    ),
  ];
}

/** Borrow, repay or withdraw `value` atoms of USDC. Throws without a margin account. */
export async function cashInstructions(
  state: BorrowerState,
  action: CashAction,
  value: bigint,
): Promise<readonly Instruction[]> {
  const { margin, pool, derived } = state;
  if (margin === null) {
    throw new Error("there is no margin account to move cash for");
  }
  const positions = await Promise.all(
    margin.positions.map(async (position) => ({
      asset: (await deriveAsset(PROGRAM_ID as Address, derived.pool.address, position.mint))
        .address,
      mint: position.mint,
    })),
  );
  const accounts = cashAccounts({
    owner: derived.owner,
    poolAddress: derived.pool.address,
    pool,
    marginAddress: derived.marginAccount.address,
    margin,
    allowed: state.allowed,
    tradeAuthority: derived.tradeAuthority.address,
    calendar: (await deriveCalendar(PROGRAM_ID as Address, derived.pool.address)).address,
    ownerUsdc: (await deriveAssociatedTokenAccount(derived.owner, pool.usdcMint)).address,
  });
  const build = (): Instruction => {
    switch (action) {
      case "borrow":
        return borrowInstruction(accounts, value, positions, HEADER_ONLY_TRADER_LISTS);
      case "withdraw":
        return withdrawFromTradeInstruction(accounts, value, positions, HEADER_ONLY_TRADER_LISTS);
      case "repayWallet":
        return repayInstruction(accounts, value, null);
      case "repayTrade":
        return repayInstruction(accounts, value, HEADER_ONLY_TRADER_LISTS);
    }
  };
  return [setComputeUnitLimit(CASH_UNITS), build()];
}

export interface OrderRequest {
  readonly side: "buy" | "sell";
  /** Shares, as typed. */
  readonly size: string;
  readonly reduceOnly: boolean;
}

export interface BuiltOrder {
  readonly lots: bigint;
  /** The worst price the order accepts, in ticks. */
  readonly limitTicks: bigint;
  readonly instructions: readonly Instruction[];
}

/**
 * A market order of the trading account on `collateral`'s perp, at most `TOLERANCE_BPS` from
 * `market`'s mark. Throws when the size is not a whole number of lots, or without a margin account.
 */
export function orderInstructions(
  state: BorrowerState,
  collateral: Collateral,
  market: PerpMarket,
  order: OrderRequest,
): BuiltOrder {
  const { margin, pool, derived } = state;
  if (margin === null) {
    throw new Error("there is no trading account to place an order from");
  }
  const lots = parseTokenAmount(order.size, market.baseLotDecimals);
  if (lots === null || lots === 0n) {
    throw new Error(`the size has at most ${String(market.baseLotDecimals)} decimals`);
  }
  const limit = limitTicks(market.markTicks, order.side, TOLERANCE_BPS);
  return {
    lots,
    limitTicks: limit,
    instructions: [
      setComputeUnitLimit(ORDER_UNITS),
      placeMarketOrderInstruction(
        {
          signer: derived.owner,
          traderAccount: margin.tradeTrader,
          perpAssetMap: pool.perpAssetMap,
          orderbook: collateral.asset.perp.orderbook,
          splineCollection: collateral.asset.perp.splineCollection,
        },
        { side: order.side, lots, limitTicks: limit, reduceOnly: order.reduceOnly },
        HEADER_ONLY_TRADER_LISTS,
      ),
    ],
  };
}
