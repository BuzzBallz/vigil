import { fetchEncodedAccount, fetchEncodedAccounts } from "@solana/kit";
import type { Address, Rpc, SolanaRpcApi } from "@solana/kit";
import {
  HEADER_ONLY_TRADER_LISTS,
  HAWKEYE_PROGRAM_ID,
  PROGRAM_ID,
  cashAccounts,
  decodeAsset,
  decodeMarginAccount,
  deriveAddresses,
  deriveAllowed,
  deriveAsset,
  deriveAssociatedTokenAccount,
  deriveCalendar,
  deriveHedgePhusd,
  rebalanceHedgeInstruction,
  setComputeUnitLimit,
} from "@vigil/client";
import type { Pool } from "@vigil/client";

import { checkLookupTable } from "../liquidator/lookup.ts";
import type { AddressTable } from "../liquidator/lookup.ts";
import { describeError } from "./errors.ts";
import { fetchMarginAccountData, programId, simulate } from "./scan.ts";

/** LiteSVM measured 329k; Phoenix's margin view adds up to three calls on mainnet. */
const REBALANCE_UNITS = 600_000;

export interface RebalanceResult {
  readonly marginAccount: Address;
  readonly mint: Address;
  readonly ok: boolean;
  /** The program's custom error code, when the simulation failed with one. */
  readonly code: number | null;
  readonly unitsConsumed: bigint | undefined;
  /** Set when the position could not even be simulated (undecodable account, RPC or size error). */
  readonly failure?: { readonly name: string; readonly code?: string | number };
}

class LookupTableUnusable extends Error {
  override readonly name = "LookupTableUnusable";
  /** The refusal of `checkLookupTable`: addresses and slots only, safe to log. */
  readonly code: string;
  constructor(reason: string) {
    super(reason);
    this.code = reason;
  }
}

async function readTable(rpc: Rpc<SolanaRpcApi>, tableAddress: Address): Promise<AddressTable> {
  const [account, slot] = await Promise.all([
    fetchEncodedAccount(rpc, tableAddress),
    rpc.getSlot().send(),
  ]);
  const status = checkLookupTable(
    tableAddress,
    account.exists
      ? {
          lamports: account.lamports,
          owner: account.programAddress,
          data: Uint8Array.from(account.data),
        }
      : null,
    slot,
  );
  if (status.kind !== "ready") {
    throw new LookupTableUnusable(status.kind === "refused" ? status.reason : "none");
  }
  return status.table;
}

/** Simulates `rebalance_hedge` for every position of every linked margin account. */
export async function simulateRebalances(
  rpc: Rpc<SolanaRpcApi>,
  caller: Address,
  poolAddress: Address,
  pool: Pool,
  lookupTable: Address | null,
): Promise<RebalanceResult[]> {
  const table = lookupTable === null ? null : await readTable(rpc, lookupTable);
  const accounts = await fetchMarginAccountData(rpc);
  const calendar = (await deriveCalendar(programId, poolAddress)).address;
  const callerUsdc = (await deriveAssociatedTokenAccount(caller, pool.usdcMint)).address;
  const { value: blockhash } = await rpc.getLatestBlockhash().send();
  const results: RebalanceResult[] = [];
  for (const entry of accounts) {
    try {
      results.push(...(await simulateAccount(entry)));
    } catch (error: unknown) {
      results.push({
        marginAccount: entry.pubkey,
        mint: PROGRAM_ID as Address,
        ok: false,
        code: null,
        unitsConsumed: undefined,
        failure: describeError(error),
      });
    }
  }
  return results;

  async function simulateAccount(entry: (typeof accounts)[number]): Promise<RebalanceResult[]> {
    const out: RebalanceResult[] = [];
    const margin = decodeMarginAccount(entry.data);
    if (!margin.linked || margin.positions.length === 0) {
      return out;
    }
    const derived = await deriveAddresses(programId, pool.usdcMint, margin.owner);
    const assetAddresses = await Promise.all(
      margin.positions.map(async (position) => ({
        mint: position.mint,
        asset: (await deriveAsset(programId, poolAddress, position.mint)).address,
      })),
    );
    const fetched = await fetchEncodedAccounts(
      rpc,
      assetAddresses.map((entry) => entry.asset),
    );
    const base = {
      owner: margin.owner,
      poolAddress,
      pool,
      marginAddress: entry.pubkey,
      margin,
      allowed: (await deriveAllowed(programId, poolAddress, margin.owner)).address,
      tradeAuthority: derived.tradeAuthority.address,
      calendar,
      ownerUsdc: callerUsdc,
    };
    const cash = cashAccounts(base).cash;
    const hedgePhusd = (await deriveHedgePhusd(programId, entry.pubkey)).address;
    for (const [index, slot] of assetAddresses.entries()) {
      try {
        const account = fetched[index];
        if (!account?.exists) {
          continue;
        }
        const asset = decodeAsset(account.data);
        const instruction = rebalanceHedgeInstruction(
          {
            caller,
            pool: poolAddress,
            marginAccount: entry.pubkey,
            asset: slot.asset,
            mint: slot.mint,
            hedgeAuthority: derived.hedgeAuthority.address,
            hedgeTrader: derived.hedgeTrader.address,
            hedgePhusd,
            orderbook: asset.perp.orderbook,
            splineCollection: asset.perp.splineCollection,
            callerUsdc,
            cash,
            calendar,
            hawkeyeProgram: HAWKEYE_PROGRAM_ID,
          },
          assetAddresses,
          HEADER_ONLY_TRADER_LISTS,
        );
        const outcome = await simulate(
          rpc,
          caller,
          blockhash,
          [setComputeUnitLimit(REBALANCE_UNITS), instruction],
          table,
        );
        out.push({
          marginAccount: entry.pubkey,
          mint: slot.mint,
          ...outcome,
        });
      } catch (error: unknown) {
        out.push({
          marginAccount: entry.pubkey,
          mint: slot.mint,
          ok: false,
          code: null,
          unitsConsumed: undefined,
          failure: describeError(error),
        });
      }
    }
    return out;
  }
}
