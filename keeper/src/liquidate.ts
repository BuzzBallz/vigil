import { fetchEncodedAccount } from "@solana/kit";
import type { Address, Rpc, SolanaRpcApi } from "@solana/kit";
import {
  HAWKEYE_PROGRAM_ID,
  PHOENIX_GLOBAL_CONFIG,
  HEADER_ONLY_TRADER_LISTS,
  decodeAsset,
  decodeMarginAccount,
  deriveAddresses,
  deriveAsset,
  deriveAssociatedTokenAccount,
  deriveCalendar,
  deriveEscrow,
  liquidateInstruction,
  setComputeUnitLimit,
} from "@vigil/client";
import type { Pool } from "@vigil/client";

import { describeError } from "./errors.ts";
import { fetchMarginAccountData, programId, simulate } from "./scan.ts";

/** LiquidationAccountHealthy: the program's health gate, checked before any transfer. */
const ACCOUNT_HEALTHY = 6115;
/** A small probe: the real amount is the cap the program computes, never more than the debt. */
const PROBE_USDC_ATOMS = 1_000_000n;
const LIQUIDATE_UNITS = 600_000;

export interface LiquidationProbe {
  readonly marginAccount: Address;
  /** `healthy`: refused 6115. `liquidatable`: the simulation passed. `unknown`: it failed for another reason (code kept): never read as healthy. */
  readonly status: "healthy" | "liquidatable" | "unknown" | "failed";
  readonly mint: Address | null;
  readonly code: number | null;
  readonly failure?: { readonly name: string; readonly code?: string | number };
}

/**
 * Simulates `liquidate` on every account that owes debt, taking the first position as the exit.
 * shortcut: the exit is the first slot, pick the best-valued one with `view_collateral` when a
 * liquidation is worth sending.
 */
export async function probeLiquidations(
  rpc: Rpc<SolanaRpcApi>,
  caller: Address,
  poolAddress: Address,
  pool: Pool,
): Promise<LiquidationProbe[]> {
  const accounts = await fetchMarginAccountData(rpc);
  const calendar = (await deriveCalendar(programId, poolAddress)).address;
  const liquidatorUsdc = (await deriveAssociatedTokenAccount(caller, pool.usdcMint)).address;
  const { value: blockhash } = await rpc.getLatestBlockhash().send();
  const probes: LiquidationProbe[] = [];
  for (const entry of accounts) {
    let mint: Address | null = null;
    try {
      const margin = decodeMarginAccount(entry.data);
      const exit = margin.positions[0];
      if (!margin.linked || margin.debtShares === 0n || exit === undefined) {
        continue;
      }
      mint = exit.mint;
      const derived = await deriveAddresses(programId, pool.usdcMint, margin.owner);
      const positions = await Promise.all(
        margin.positions.map(async (position) => ({
          mint: position.mint,
          asset: (await deriveAsset(programId, poolAddress, position.mint)).address,
        })),
      );
      const exitPosition = positions[0];
      if (exitPosition === undefined) {
        continue;
      }
      const fetched = await fetchEncodedAccount(rpc, exitPosition.asset);
      if (!fetched.exists) {
        continue;
      }
      const asset = decodeAsset(fetched.data);
      const instruction = liquidateInstruction(
        {
          liquidator: caller,
          pool: poolAddress,
          marginAccount: entry.pubkey,
          asset: exitPosition.asset,
          mint: exit.mint,
          escrow: (await deriveEscrow(programId, entry.pubkey, exit.mint)).address,
          collateralTokenProgram: asset.tokenProgram,
          liquidatorCollateral: (
            await deriveAssociatedTokenAccount(caller, exit.mint, asset.tokenProgram)
          ).address,
          liquidatorUsdc,
          usdcMint: pool.usdcMint,
          usdcVault: pool.usdcVault,
          perpAssetMap: pool.perpAssetMap,
          phoenixGlobalConfig: PHOENIX_GLOBAL_CONFIG,
          calendar,
          hedgeTrader: derived.hedgeTrader.address,
          hawkeyeProgram: HAWKEYE_PROGRAM_ID,
        },
        PROBE_USDC_ATOMS,
        positions,
        HEADER_ONLY_TRADER_LISTS,
      );
      const outcome = await simulate(rpc, caller, blockhash, [
        setComputeUnitLimit(LIQUIDATE_UNITS),
        instruction,
      ]);
      probes.push({
        marginAccount: entry.pubkey,
        mint,
        code: outcome.code,
        status: outcome.ok
          ? "liquidatable"
          : outcome.code === ACCOUNT_HEALTHY
            ? "healthy"
            : "unknown",
      });
    } catch (error: unknown) {
      probes.push({
        marginAccount: entry.pubkey,
        mint,
        code: null,
        status: "failed",
        failure: describeError(error),
      });
    }
  }
  return probes;
}
