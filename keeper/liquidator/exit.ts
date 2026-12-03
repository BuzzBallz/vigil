/**
 * What the liquidator does with the collateral it receives. One adapter is built, `hold`: the
 * seized tokens stay in the liquidator's token account and the profit check charges a configured
 * sale cost. A second adapter (an atomic sale appended to the liquidation) would implement the
 * same interface; it is not built.
 */

import type { Address, Instruction } from "@solana/kit";

import { saleCost } from "./plan.ts";

export interface ExitInput {
  readonly mint: Address;
  readonly tokenProgram: Address;
  /** The liquidator's token account of `mint`, where the seizure lands. */
  readonly liquidatorCollateral: Address;
  /** Raw units the simulation seized, and their value at the program's valuation (USDC atoms). */
  readonly seizedRaw: bigint;
  readonly valueOfSeized: bigint;
}

export interface ExitPlan {
  readonly kind: string;
  /** Appended after `liquidate` in its transaction (and simulated with it before sending). */
  readonly instructions: readonly Instruction[];
  /** What the profit check subtracts for turning the seizure into USDC, USDC atoms. */
  readonly saleCost: bigint;
  readonly note: string;
}

export interface Exit {
  readonly kind: string;
  plan(input: ExitInput): Promise<ExitPlan>;
}

/** Keep the seized tokens; charge `saleCostBps` of their value (rounded up) as the cost of a later sale. */
export function holdExit(saleCostBps: bigint): Exit {
  return {
    kind: "hold",
    plan(input: ExitInput): Promise<ExitPlan> {
      return Promise.resolve({
        kind: "hold",
        instructions: [],
        saleCost: saleCost(input.valueOfSeized, saleCostBps),
        note: `the seized tokens stay in ${input.liquidatorCollateral}; no sale is sent`,
      });
    },
  };
}
