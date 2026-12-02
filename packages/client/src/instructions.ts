import { AccountRole, address } from "@solana/kit";
import type { Address, Instruction } from "@solana/kit";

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
