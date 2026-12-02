import { AccountRole, address } from "@solana/kit";
import type { Address, Instruction } from "@solana/kit";

import {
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
