import {
  address,
  appendTransactionMessageInstructions,
  compileTransaction,
  createTransactionMessage,
  fetchEncodedAccounts,
  getBase64Decoder,
  getBase64EncodedWireTransaction,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import type { Address, Base64EncodedBytes, Rpc, SolanaRpcApi } from "@solana/kit";
import {
  ACCOUNT_DISCRIMINATORS,
  HEADER_ONLY_TRADER_LISTS,
  HAWKEYE_PROGRAM_ID,
  MARGIN_ACCOUNT_LEN,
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

import { describeError } from "./errors.ts";

const programId = address(PROGRAM_ID);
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

/** `InstructionError: [index, { Custom: code }]` → code. */
function customCode(err: unknown): number | null {
  if (typeof err !== "object" || err === null || !("InstructionError" in err)) {
    return null;
  }
  const detail = (err.InstructionError as unknown[])[1];
  if (typeof detail === "object" && detail !== null && "Custom" in detail) {
    return Number(detail.Custom);
  }
  return null;
}

/** Simulates `rebalance_hedge` for every position of every linked margin account. */
export async function simulateRebalances(
  rpc: Rpc<SolanaRpcApi>,
  caller: Address,
  poolAddress: Address,
  pool: Pool,
): Promise<RebalanceResult[]> {
  const accounts = await rpc
    .getProgramAccounts(programId, {
      encoding: "base64",
      filters: [
        { dataSize: BigInt(MARGIN_ACCOUNT_LEN) },
        {
          memcmp: {
            offset: 0n,
            bytes: getBase64Decoder().decode(
              ACCOUNT_DISCRIMINATORS.MarginAccount,
            ) as Base64EncodedBytes,
            encoding: "base64",
          },
        },
      ],
    })
    .send();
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
    const margin = decodeMarginAccount(Buffer.from(entry.account.data[0], "base64"));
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
        const message = pipe(
          createTransactionMessage({ version: 0 }),
          (m) => setTransactionMessageFeePayer(caller, m),
          (m) => setTransactionMessageLifetimeUsingBlockhash(blockhash, m),
          (m) =>
            appendTransactionMessageInstructions(
              [setComputeUnitLimit(REBALANCE_UNITS), instruction],
              m,
            ),
        );
        const { value } = await rpc
          .simulateTransaction(getBase64EncodedWireTransaction(compileTransaction(message)), {
            encoding: "base64",
            sigVerify: false,
            replaceRecentBlockhash: true,
          })
          .send();
        out.push({
          marginAccount: entry.pubkey,
          mint: slot.mint,
          ok: value.err === null,
          code: customCode(value.err),
          unitsConsumed: value.unitsConsumed,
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
