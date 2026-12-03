import { AccountRole, address } from "@solana/kit";
import type { Address, Instruction } from "@solana/kit";

import {
  PHOENIX_GLOBAL_CONFIG,
  PHOENIX_LOG_AUTHORITY,
  PHOENIX_PROGRAM_ID,
  SPL_TOKEN_PROGRAM_ID,
  SYSTEM_PROGRAM_ID,
} from "../../../scripts/g0-mainnet/src/constants.ts";
import { INSTRUCTION_DISCRIMINATORS, PROGRAM_ID } from "./generated.ts";

const COMPUTE_BUDGET_PROGRAM = address("ComputeBudget111111111111111111111111111111");

/** Compute units to request for `view_collateral` (docs/contracts/program-interface.md). */
export function viewCollateralUnits(positionCount: number): number {
  if (positionCount <= 1) return 80_000;
  return positionCount <= 4 ? 150_000 : 250_000;
}

export function setComputeUnitLimit(units: number): Instruction {
  const data = new Uint8Array(5);
  data[0] = 2;
  new DataView(data.buffer).setUint32(1, units, true);
  return { programAddress: COMPUTE_BUDGET_PROGRAM, data };
}

export interface ViewCollateralAccounts {
  readonly pool: Address;
  readonly marginAccount: Address;
  readonly calendar: Address;
  readonly perpAssetMap: Address;
  /** One pair per occupied position, in slot order. */
  readonly positions: readonly { readonly asset: Address; readonly mint: Address }[];
}

/** Read-only: meant to be simulated, its return data is decoded by `decodeViewCollateral`. */
export function viewCollateralInstruction(accounts: ViewCollateralAccounts): Instruction {
  const readonly = (account: Address): { address: Address; role: AccountRole.READONLY } => ({
    address: account,
    role: AccountRole.READONLY,
  });
  return {
    programAddress: address(PROGRAM_ID),
    accounts: [
      accounts.pool,
      accounts.marginAccount,
      accounts.calendar,
      accounts.perpAssetMap,
      ...accounts.positions.flatMap((position) => [position.asset, position.mint]),
    ].map(readonly),
    data: INSTRUCTION_DISCRIMINATORS.view_collateral,
  };
}

export interface LenderAccounts {
  readonly lender: Address;
  readonly pool: Address;
  readonly lenderPosition: Address;
  readonly allowed: Address;
  readonly usdcMint: Address;
  readonly usdcVault: Address;
  /** The lender's USDC token account: the source of `lend`, the destination of `redeem`. */
  readonly lenderUsdc: Address;
}

function lenderInstruction(
  accounts: LenderAccounts,
  discriminator: Uint8Array,
  amount: bigint,
  size: number,
): Instruction {
  const data = new Uint8Array(8 + size);
  data.set(discriminator);
  let rest = amount;
  for (let i = 0; i < size; i++) {
    data[8 + i] = Number(rest & 0xffn);
    rest >>= 8n;
  }
  const account = (key: Address, role: AccountRole): { address: Address; role: AccountRole } => ({
    address: key,
    role,
  });
  return {
    programAddress: address(PROGRAM_ID),
    accounts: [
      account(accounts.lender, AccountRole.WRITABLE_SIGNER),
      account(accounts.pool, AccountRole.WRITABLE),
      account(accounts.lenderPosition, AccountRole.WRITABLE),
      account(accounts.allowed, AccountRole.READONLY),
      account(accounts.usdcMint, AccountRole.READONLY),
      account(accounts.usdcVault, AccountRole.WRITABLE),
      account(accounts.lenderUsdc, AccountRole.WRITABLE),
      account(SPL_TOKEN_PROGRAM_ID, AccountRole.READONLY),
      account(SYSTEM_PROGRAM_ID, AccountRole.READONLY),
    ],
    data,
  };
}

/** Lend `amount` USDC atoms (u64). */
export const lendInstruction = (accounts: LenderAccounts, amount: bigint): Instruction =>
  lenderInstruction(accounts, INSTRUCTION_DISCRIMINATORS.lend, amount, 8);

/** Burn `shares` lender shares (u128). */
export const redeemInstruction = (accounts: LenderAccounts, shares: bigint): Instruction =>
  lenderInstruction(accounts, INSTRUCTION_DISCRIMINATORS.redeem, shares, 16);

const meta = (key: Address, role: AccountRole): { address: Address; role: AccountRole } => ({
  address: key,
  role,
});

export interface OpenMarginAccountAccounts {
  readonly owner: Address;
  readonly pool: Address;
  readonly marginAccount: Address;
  readonly tradeAuthority: Address;
  readonly hedgeAuthority: Address;
  readonly phusdMint: Address;
  readonly tradePhusd: Address;
  readonly allowed: Address;
}

export function openMarginAccountInstruction(accounts: OpenMarginAccountAccounts): Instruction {
  return {
    programAddress: address(PROGRAM_ID),
    accounts: [
      meta(accounts.owner, AccountRole.WRITABLE_SIGNER),
      meta(accounts.pool, AccountRole.READONLY),
      meta(accounts.marginAccount, AccountRole.WRITABLE),
      meta(accounts.tradeAuthority, AccountRole.READONLY),
      meta(accounts.hedgeAuthority, AccountRole.READONLY),
      meta(accounts.phusdMint, AccountRole.READONLY),
      meta(accounts.tradePhusd, AccountRole.WRITABLE),
      meta(SPL_TOKEN_PROGRAM_ID, AccountRole.READONLY),
      meta(SYSTEM_PROGRAM_ID, AccountRole.READONLY),
      meta(accounts.allowed, AccountRole.READONLY),
    ],
    data: INSTRUCTION_DISCRIMINATORS.open_margin_account,
  };
}

export interface LinkPhoenixAccounts {
  readonly owner: Address;
  readonly pool: Address;
  readonly marginAccount: Address;
  readonly tradeAuthority: Address;
  readonly hedgeAuthority: Address;
  readonly tradeTrader: Address;
  readonly hedgeTrader: Address;
}

/** Both Phoenix trader accounts must exist and be activated before this. */
export function linkPhoenixInstruction(accounts: LinkPhoenixAccounts): Instruction {
  return {
    programAddress: address(PROGRAM_ID),
    accounts: [
      meta(accounts.owner, AccountRole.READONLY_SIGNER),
      meta(accounts.pool, AccountRole.READONLY),
      meta(accounts.marginAccount, AccountRole.WRITABLE),
      meta(accounts.tradeAuthority, AccountRole.READONLY),
      meta(accounts.hedgeAuthority, AccountRole.READONLY),
      meta(accounts.tradeTrader, AccountRole.WRITABLE),
      meta(accounts.hedgeTrader, AccountRole.READONLY),
      meta(PHOENIX_PROGRAM_ID, AccountRole.READONLY),
      meta(PHOENIX_LOG_AUTHORITY, AccountRole.READONLY),
      meta(PHOENIX_GLOBAL_CONFIG, AccountRole.READONLY),
    ],
    data: INSTRUCTION_DISCRIMINATORS.link_phoenix,
  };
}

export interface DepositCollateralAccounts {
  readonly owner: Address;
  readonly pool: Address;
  readonly marginAccount: Address;
  readonly allowed: Address;
  readonly asset: Address;
  readonly mint: Address;
  /** The owner's token account of `mint`. */
  readonly source: Address;
  readonly escrow: Address;
  /** `asset.tokenProgram`: SPL Token or Token-2022. */
  readonly tokenProgram: Address;
}

/** Deposit `amount` raw token units (u64) into the margin account's escrow. */
export function depositCollateralInstruction(
  accounts: DepositCollateralAccounts,
  amount: bigint,
): Instruction {
  const data = new Uint8Array(16);
  data.set(INSTRUCTION_DISCRIMINATORS.deposit_collateral);
  new DataView(data.buffer).setBigUint64(8, amount, true);
  return {
    programAddress: address(PROGRAM_ID),
    accounts: [
      meta(accounts.owner, AccountRole.WRITABLE_SIGNER),
      meta(accounts.pool, AccountRole.READONLY),
      meta(accounts.marginAccount, AccountRole.WRITABLE),
      meta(accounts.allowed, AccountRole.READONLY),
      meta(accounts.asset, AccountRole.WRITABLE),
      meta(accounts.mint, AccountRole.READONLY),
      meta(accounts.source, AccountRole.WRITABLE),
      meta(accounts.escrow, AccountRole.WRITABLE),
      meta(accounts.tokenProgram, AccountRole.READONLY),
      meta(SYSTEM_PROGRAM_ID, AccountRole.READONLY),
    ],
    data,
  };
}

/** Anyone: accrue interest up to the Clock's timestamp. */
export function accrueInstruction(caller: Address, pool: Address): Instruction {
  return {
    programAddress: address(PROGRAM_ID),
    accounts: [meta(caller, AccountRole.READONLY_SIGNER), meta(pool, AccountRole.WRITABLE)],
    data: INSTRUCTION_DISCRIMINATORS.accrue,
  };
}

/** Accounts 6 to 21 of the cash path, in the program's order. */
export interface CashPathAccounts {
  readonly usdcMint: Address;
  readonly phusdMint: Address;
  readonly usdcVault: Address;
  readonly phusdTransit: Address;
  readonly tradePhusd: Address;
  readonly tradeTrader: Address;
  readonly emberProgram: Address;
  readonly emberState: Address;
  readonly emberVault: Address;
  readonly phoenixProgram: Address;
  readonly phoenixLogAuthority: Address;
  readonly phoenixGlobalConfig: Address;
  readonly phoenixGlobalVault: Address;
  readonly perpAssetMap: Address;
  readonly withdrawQueue: Address;
  readonly tokenProgram: Address;
}

export interface CashAccounts {
  readonly owner: Address;
  readonly pool: Address;
  readonly marginAccount: Address;
  readonly allowed: Address;
  readonly tradeAuthority: Address;
  /** Read by `repay` from the wallet only; `borrow` takes any account (the owner's). */
  readonly ownerUsdc: Address;
  readonly cash: CashPathAccounts;
  readonly calendar: Address;
  readonly hedgeTrader: Address;
  readonly hawkeyeProgram: Address;
}

/** Phoenix's trader lists: each header first, then the arenas its header counts. */
export interface TraderLists {
  readonly globalTraderIndex: readonly Address[];
  readonly activeTraderBuffer: readonly Address[];
}

function cashInstruction(
  accounts: CashAccounts,
  discriminator: Uint8Array,
  args: Uint8Array,
  positions: ViewCollateralAccounts["positions"],
  lists: TraderLists | null,
): Instruction {
  const { cash } = accounts;
  const data = new Uint8Array(8 + args.length);
  data.set(discriminator);
  data.set(args, 8);
  return {
    programAddress: address(PROGRAM_ID),
    accounts: [
      meta(accounts.owner, AccountRole.READONLY_SIGNER),
      meta(accounts.pool, AccountRole.WRITABLE),
      meta(accounts.marginAccount, AccountRole.WRITABLE),
      meta(accounts.allowed, AccountRole.READONLY),
      meta(accounts.tradeAuthority, AccountRole.READONLY),
      meta(accounts.ownerUsdc, AccountRole.WRITABLE),
      meta(cash.usdcMint, AccountRole.READONLY),
      meta(cash.phusdMint, AccountRole.WRITABLE),
      meta(cash.usdcVault, AccountRole.WRITABLE),
      meta(cash.phusdTransit, AccountRole.WRITABLE),
      meta(cash.tradePhusd, AccountRole.WRITABLE),
      meta(cash.tradeTrader, AccountRole.WRITABLE),
      meta(cash.emberProgram, AccountRole.READONLY),
      meta(cash.emberState, AccountRole.READONLY),
      meta(cash.emberVault, AccountRole.WRITABLE),
      meta(cash.phoenixProgram, AccountRole.READONLY),
      meta(cash.phoenixLogAuthority, AccountRole.READONLY),
      meta(cash.phoenixGlobalConfig, AccountRole.WRITABLE),
      meta(cash.phoenixGlobalVault, AccountRole.WRITABLE),
      meta(cash.perpAssetMap, AccountRole.WRITABLE),
      meta(cash.withdrawQueue, AccountRole.WRITABLE),
      meta(cash.tokenProgram, AccountRole.READONLY),
      meta(accounts.calendar, AccountRole.READONLY),
      meta(accounts.hedgeTrader, AccountRole.READONLY),
      meta(accounts.hawkeyeProgram, AccountRole.READONLY),
      ...positions.flatMap((position) => [
        meta(position.asset, AccountRole.READONLY),
        meta(position.mint, AccountRole.READONLY),
      ]),
      ...(lists
        ? [...lists.globalTraderIndex, ...lists.activeTraderBuffer].map((key) =>
            meta(key, AccountRole.WRITABLE),
          )
        : []),
    ],
    data,
  };
}

function u64(amount: bigint, extra: readonly number[] = []): Uint8Array {
  const args = new Uint8Array(8 + extra.length);
  new DataView(args.buffer).setBigUint64(0, amount, true);
  args.set(extra, 8);
  return args;
}

/** Borrow `amount` USDC atoms into the trading account: one (asset, mint) pair per occupied slot. */
export const borrowInstruction = (
  accounts: CashAccounts,
  amount: bigint,
  positions: ViewCollateralAccounts["positions"],
  lists: TraderLists,
): Instruction =>
  cashInstruction(accounts, INSTRUCTION_DISCRIMINATORS.borrow, u64(amount), positions, lists);

/** Withdraw `amount` USDC atoms from the trading account to the owner. */
export const withdrawFromTradeInstruction = (
  accounts: CashAccounts,
  amount: bigint,
  positions: ViewCollateralAccounts["positions"],
  lists: TraderLists,
): Instruction =>
  cashInstruction(
    accounts,
    INSTRUCTION_DISCRIMINATORS.withdraw_from_trade,
    u64(amount),
    positions,
    lists,
  );

/** Repay from the wallet (no remaining account) or, with `lists`, from the trading account. */
export const repayInstruction = (
  accounts: CashAccounts,
  amount: bigint,
  lists: TraderLists | null,
): Instruction =>
  cashInstruction(
    accounts,
    INSTRUCTION_DISCRIMINATORS.repay,
    u64(amount, [lists ? 1 : 0]),
    [],
    lists,
  );

export interface RebalanceHedgeAccounts {
  readonly caller: Address;
  readonly pool: Address;
  readonly marginAccount: Address;
  readonly asset: Address;
  readonly mint: Address;
  readonly hedgeAuthority: Address;
  readonly hedgeTrader: Address;
  readonly hedgePhusd: Address;
  /** `asset.perp.orderbook` and `asset.perp.splineCollection`. */
  readonly orderbook: Address;
  readonly splineCollection: Address;
  /** The caller's USDC account: it receives the keeper fee. */
  readonly callerUsdc: Address;
  readonly cash: CashPathAccounts;
  readonly calendar: Address;
  readonly hawkeyeProgram: Address;
}

function hedgeInstruction(
  discriminator: Uint8Array,
  accounts: RebalanceHedgeAccounts,
  positions: ViewCollateralAccounts["positions"],
  lists: TraderLists,
): Instruction {
  const { cash } = accounts;
  return {
    programAddress: address(PROGRAM_ID),
    accounts: [
      meta(accounts.caller, AccountRole.WRITABLE_SIGNER),
      meta(accounts.pool, AccountRole.WRITABLE),
      meta(accounts.marginAccount, AccountRole.WRITABLE),
      meta(accounts.asset, AccountRole.READONLY),
      meta(accounts.mint, AccountRole.READONLY),
      meta(accounts.hedgeAuthority, AccountRole.READONLY),
      meta(accounts.hedgeTrader, AccountRole.WRITABLE),
      meta(accounts.hedgePhusd, AccountRole.WRITABLE),
      meta(accounts.orderbook, AccountRole.WRITABLE),
      meta(accounts.splineCollection, AccountRole.WRITABLE),
      meta(accounts.callerUsdc, AccountRole.WRITABLE),
      meta(cash.usdcMint, AccountRole.READONLY),
      meta(cash.phusdMint, AccountRole.WRITABLE),
      meta(cash.usdcVault, AccountRole.WRITABLE),
      meta(cash.phusdTransit, AccountRole.WRITABLE),
      meta(cash.tradePhusd, AccountRole.WRITABLE),
      meta(cash.tradeTrader, AccountRole.WRITABLE),
      meta(cash.emberProgram, AccountRole.READONLY),
      meta(cash.emberState, AccountRole.READONLY),
      meta(cash.emberVault, AccountRole.WRITABLE),
      meta(cash.phoenixProgram, AccountRole.READONLY),
      meta(cash.phoenixLogAuthority, AccountRole.READONLY),
      meta(cash.phoenixGlobalConfig, AccountRole.WRITABLE),
      meta(cash.phoenixGlobalVault, AccountRole.WRITABLE),
      meta(cash.perpAssetMap, AccountRole.WRITABLE),
      meta(cash.withdrawQueue, AccountRole.WRITABLE),
      meta(cash.tokenProgram, AccountRole.READONLY),
      meta(accounts.calendar, AccountRole.READONLY),
      meta(accounts.hawkeyeProgram, AccountRole.READONLY),
      meta(SYSTEM_PROGRAM_ID, AccountRole.READONLY),
      ...positions.flatMap((position) => [
        meta(position.asset, AccountRole.READONLY),
        meta(position.mint, AccountRole.READONLY),
      ]),
      ...[...lists.globalTraderIndex, ...lists.activeTraderBuffer].map((key) =>
        meta(key, AccountRole.WRITABLE),
      ),
    ],
    data: discriminator,
  };
}

/** Anyone: bring the hedge of one position to its target (the fee goes to `callerUsdc`). */
export const rebalanceHedgeInstruction = (
  accounts: RebalanceHedgeAccounts,
  positions: ViewCollateralAccounts["positions"],
  lists: TraderLists,
): Instruction =>
  hedgeInstruction(INSTRUCTION_DISCRIMINATORS.rebalance_hedge, accounts, positions, lists);

/** Owner only (`caller` and `callerUsdc` are the owner's): take the hedge account's cash back once no short is open. */
export const withdrawFromHedgeInstruction = (
  accounts: RebalanceHedgeAccounts,
  lists: TraderLists,
): Instruction =>
  hedgeInstruction(INSTRUCTION_DISCRIMINATORS.withdraw_from_hedge, accounts, [], lists);

export interface LiquidateAccounts {
  readonly liquidator: Address;
  readonly pool: Address;
  readonly marginAccount: Address;
  /** The collateral asset the liquidator takes (its exit). */
  readonly asset: Address;
  readonly mint: Address;
  readonly escrow: Address;
  readonly collateralTokenProgram: Address;
  readonly liquidatorCollateral: Address;
  readonly liquidatorUsdc: Address;
  readonly usdcMint: Address;
  readonly usdcVault: Address;
  readonly perpAssetMap: Address;
  readonly phoenixGlobalConfig: Address;
  readonly calendar: Address;
  readonly hedgeTrader: Address;
  readonly hawkeyeProgram: Address;
}

/** Anyone: repay `repayAmount` USDC atoms of an unhealthy account's debt, take `asset` collateral with the bonus. */
export function liquidateInstruction(
  accounts: LiquidateAccounts,
  repayAmount: bigint,
  positions: ViewCollateralAccounts["positions"],
  lists: TraderLists,
): Instruction {
  const data = new Uint8Array(16);
  data.set(INSTRUCTION_DISCRIMINATORS.liquidate);
  new DataView(data.buffer).setBigUint64(8, repayAmount, true);
  return {
    programAddress: address(PROGRAM_ID),
    accounts: [
      meta(accounts.liquidator, AccountRole.READONLY_SIGNER),
      meta(accounts.pool, AccountRole.WRITABLE),
      meta(accounts.marginAccount, AccountRole.WRITABLE),
      meta(accounts.asset, AccountRole.WRITABLE),
      meta(accounts.mint, AccountRole.READONLY),
      meta(accounts.escrow, AccountRole.WRITABLE),
      meta(accounts.collateralTokenProgram, AccountRole.READONLY),
      meta(accounts.liquidatorCollateral, AccountRole.WRITABLE),
      meta(accounts.liquidatorUsdc, AccountRole.WRITABLE),
      meta(accounts.usdcMint, AccountRole.READONLY),
      meta(accounts.usdcVault, AccountRole.WRITABLE),
      meta(SPL_TOKEN_PROGRAM_ID, AccountRole.READONLY),
      meta(accounts.perpAssetMap, AccountRole.READONLY),
      meta(accounts.phoenixGlobalConfig, AccountRole.READONLY),
      meta(PHOENIX_PROGRAM_ID, AccountRole.READONLY),
      meta(accounts.calendar, AccountRole.READONLY),
      meta(accounts.hedgeTrader, AccountRole.READONLY),
      meta(accounts.hawkeyeProgram, AccountRole.READONLY),
      ...positions.flatMap((position) => [
        meta(position.asset, AccountRole.READONLY),
        meta(position.mint, AccountRole.READONLY),
      ]),
      ...[...lists.globalTraderIndex, ...lists.activeTraderBuffer].map((key) =>
        meta(key, AccountRole.READONLY),
      ),
    ],
    data,
  };
}

const INSTRUCTIONS_SYSVAR = address("Sysvar1nstructions1111111111111111111111111");

export interface UnwindAccounts {
  readonly owner: Address;
  readonly pool: Address;
  readonly marginAccount: Address;
  readonly asset: Address;
  readonly mint: Address;
  /** The owner's token account of `mint`: where the collateral goes before the swap. */
  readonly destination: Address;
  readonly escrow: Address;
  readonly collateralTokenProgram: Address;
  readonly perpAssetMap: Address;
  readonly phoenixGlobalConfig: Address;
  readonly calendar: Address;
  readonly hedgeTrader: Address;
  readonly hawkeyeProgram: Address;
}

/**
 * First instruction of sell-to-repay: releases `amount` raw collateral units to `destination`.
 * The transaction must be: budget, this, the swap, `repay` from the wallet, `endUnwindInstruction`.
 */
export function beginUnwindInstruction(accounts: UnwindAccounts, amount: bigint): Instruction {
  const data = new Uint8Array(16);
  data.set(INSTRUCTION_DISCRIMINATORS.begin_unwind);
  new DataView(data.buffer).setBigUint64(8, amount, true);
  return {
    programAddress: address(PROGRAM_ID),
    accounts: [
      meta(accounts.owner, AccountRole.READONLY_SIGNER),
      meta(accounts.pool, AccountRole.READONLY),
      meta(accounts.marginAccount, AccountRole.WRITABLE),
      meta(accounts.asset, AccountRole.WRITABLE),
      meta(accounts.mint, AccountRole.READONLY),
      meta(accounts.destination, AccountRole.WRITABLE),
      meta(accounts.escrow, AccountRole.WRITABLE),
      meta(accounts.collateralTokenProgram, AccountRole.READONLY),
      meta(accounts.perpAssetMap, AccountRole.READONLY),
      meta(accounts.phoenixGlobalConfig, AccountRole.READONLY),
      meta(PHOENIX_PROGRAM_ID, AccountRole.READONLY),
      meta(accounts.calendar, AccountRole.READONLY),
      meta(accounts.hedgeTrader, AccountRole.READONLY),
      meta(accounts.hawkeyeProgram, AccountRole.READONLY),
      meta(INSTRUCTIONS_SYSVAR, AccountRole.READONLY),
    ],
    data,
  };
}

export type EndUnwindAccounts = Pick<
  UnwindAccounts,
  | "pool"
  | "marginAccount"
  | "perpAssetMap"
  | "phoenixGlobalConfig"
  | "calendar"
  | "hedgeTrader"
  | "hawkeyeProgram"
>;

/** Last instruction of sell-to-repay: fails, and the whole transaction with it, unless `C_init + E >= D`. */
export function endUnwindInstruction(
  accounts: EndUnwindAccounts,
  positions: ViewCollateralAccounts["positions"],
  lists: TraderLists,
): Instruction {
  return {
    programAddress: address(PROGRAM_ID),
    accounts: [
      meta(accounts.pool, AccountRole.READONLY),
      meta(accounts.marginAccount, AccountRole.READONLY),
      meta(accounts.perpAssetMap, AccountRole.READONLY),
      meta(accounts.phoenixGlobalConfig, AccountRole.READONLY),
      meta(PHOENIX_PROGRAM_ID, AccountRole.READONLY),
      meta(accounts.calendar, AccountRole.READONLY),
      meta(accounts.hedgeTrader, AccountRole.READONLY),
      meta(accounts.hawkeyeProgram, AccountRole.READONLY),
      ...positions.flatMap((position) => [
        meta(position.asset, AccountRole.READONLY),
        meta(position.mint, AccountRole.READONLY),
      ]),
      ...[...lists.globalTraderIndex, ...lists.activeTraderBuffer].map((key) =>
        meta(key, AccountRole.READONLY),
      ),
    ],
    data: INSTRUCTION_DISCRIMINATORS.end_unwind,
  };
}
