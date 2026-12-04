import {
  address,
  appendTransactionMessageInstructions,
  compileTransaction,
  createSolanaRpc,
  createTransactionMessage,
  fetchEncodedAccount,
  getBase64EncodedWireTransaction,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import type { Address } from "@solana/kit";
import {
  MAINNET_USDC_MINT,
  PROGRAM_ID,
  accrueInstruction,
  decodePool,
  derivePool,
} from "@vigil/client";
import type { Pool } from "@vigil/client";

import { probeLiquidations } from "./liquidate.ts";
import type { LiquidationProbe } from "./liquidate.ts";
import { simulateRebalances } from "./rebalance.ts";
import type { RebalanceResult } from "./rebalance.ts";

const programId = address(PROGRAM_ID);
const CLOCK_SYSVAR = address("SysvarC1ock11111111111111111111111111111111");

export interface Chain {
  /** Null: no pool owned by the program at its address. */
  readonly readPool: () => Promise<{ readonly address: Address; readonly pool: Pool } | null>;
  /** Simulates `accrue`; never signs, never sends. */
  readonly simulateAccrue: (poolAddress: Address) => Promise<{
    readonly ok: boolean;
    readonly unitsConsumed: bigint | undefined;
    readonly logTail: string[];
  }>;
  /** Simulates `rebalance_hedge` on every hedged position; never signs, never sends. */
  readonly simulateRebalances: (poolAddress: Address, pool: Pool) => Promise<RebalanceResult[]>;
  /** Simulates `liquidate` on every account owing debt; never signs, never sends. */
  readonly probeLiquidations: (poolAddress: Address, pool: Pool) => Promise<LiquidationProbe[]>;
  readonly nowS: () => Promise<number>;
}

export function connect(
  rpcUrl: string,
  callerAddress: string,
  lookupTableAddress: string | null,
): Chain {
  const rpc = createSolanaRpc(rpcUrl);
  const caller = address(callerAddress);
  const lookupTable = lookupTableAddress === null ? null : address(lookupTableAddress);
  return {
    async readPool() {
      const { address: poolAddress } = await derivePool(programId, MAINNET_USDC_MINT);
      const account = await fetchEncodedAccount(rpc, poolAddress);
      if (!account.exists || account.programAddress !== programId) {
        return null;
      }
      return { address: poolAddress, pool: decodePool(account.data) };
    },
    async simulateAccrue(poolAddress) {
      const { value: blockhash } = await rpc.getLatestBlockhash().send();
      const message = pipe(
        createTransactionMessage({ version: 0 }),
        (m) => setTransactionMessageFeePayer(caller, m),
        (m) => setTransactionMessageLifetimeUsingBlockhash(blockhash, m),
        (m) => appendTransactionMessageInstructions([accrueInstruction(caller, poolAddress)], m),
      );
      const { value } = await rpc
        .simulateTransaction(getBase64EncodedWireTransaction(compileTransaction(message)), {
          encoding: "base64",
          sigVerify: false,
          replaceRecentBlockhash: true,
        })
        .send();
      return {
        ok: value.err === null,
        unitsConsumed: value.unitsConsumed,
        logTail: (value.logs ?? []).slice(-3),
      };
    },
    simulateRebalances: (poolAddress, pool) =>
      simulateRebalances(rpc, caller, poolAddress, pool, lookupTable),
    probeLiquidations: (poolAddress, pool) => probeLiquidations(rpc, caller, poolAddress, pool),
    async nowS() {
      // `getBlockTime` of a fresh slot often answers "block not available" (-32004).
      const clock = await fetchEncodedAccount(rpc, CLOCK_SYSVAR);
      if (!clock.exists) {
        throw new Error("the cluster has no Clock sysvar");
      }
      // `unix_timestamp`, after slot, epoch start, epoch and leader schedule epoch.
      return Number(Buffer.from(clock.data).readBigInt64LE(32));
    },
  };
}
