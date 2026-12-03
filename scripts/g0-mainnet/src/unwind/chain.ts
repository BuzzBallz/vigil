/**
 * What the unwind and lookup-table commands read from the chain, and the two
 * calls the shared RPC client does not make (`getSlot`, `sendTransaction`).
 *
 * Reads are read-only JSON-RPC calls and `simulateTransaction`. The only
 * write is `sendTransaction`, reached by the commands' `--send` path alone.
 */

import {
  appendTransactionMessageInstructions,
  blockhash as toBlockhash,
  compileTransaction,
  createTransactionMessage,
  getBase64EncodedWireTransaction,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import type { Address } from "@solana/kit";
import { z } from "zod";

import {
  ACTIVE_TRADER_BUFFER,
  GLOBAL_TRADER_INDEX,
  SPL_TOKEN_2022_PROGRAM_ID,
  SPL_TOKEN_PROGRAM_ID,
} from "../constants.ts";
import { ResponseShapeError, RpcError, SimulationError } from "../errors.ts";
import { postJson } from "../http.ts";
import type { FetchLike } from "../http.ts";
import type { Logger } from "../logger.ts";
import { withRetry } from "../retry.ts";
import type { Sleep } from "../retry.ts";
import type { AccountInfo, SolanaRpc } from "../rpc.ts";
import {
  decodeAsset,
  decodeHealthRecord,
  decodeLookupTable,
  decodeMarginAccount,
  decodeNumArenas,
  decodePool,
  decodeTokenAccount,
  LOOKUP_TABLE_ACTIVE,
} from "./accounts.ts";
import type {
  AssetView,
  HealthRecord,
  LookupTableView,
  MarginAccountView,
  PoolView,
  TokenAccountView,
} from "./accounts.ts";
import { LookupTableError, ProgramNotDeployedError, UnwindStateError } from "./errors.ts";
import { ADDRESS_LOOKUP_TABLE_PROGRAM_ID, BPF_LOADER_UPGRADEABLE_ID } from "./ids.ts";
import { computeUnitLimit, viewHealth } from "./instructions.ts";
import type { PositionPair } from "./instructions.ts";
import {
  deriveAssetAddress,
  deriveAssociatedTokenAddress,
  deriveEscrowAddress,
  deriveOwnerKeys,
  traderIndexLists,
} from "./keys.ts";
import type { OwnerKeys, UnwindNetwork } from "./keys.ts";
import type { LookupPosition } from "./lut.ts";

/** `getSlot` and `sendTransaction`, over the same transport and backoff as `rpc.ts`. */
export interface ChainWriter {
  getSlot(commitment: "confirmed" | "finalized"): Promise<bigint>;
  /** Sends once (no retry here: the caller polls the signature). Returns the signature. */
  sendTransaction(wireBase64: string): Promise<string>;
}

const envelope = z.looseObject({
  result: z.unknown().optional(),
  error: z
    .looseObject({ code: z.int(), message: z.string(), data: z.unknown().optional() })
    .optional(),
});

export function createChainWriter(options: {
  readonly url: string;
  readonly logger: Logger;
  readonly fetch?: FetchLike;
  readonly sleep?: Sleep;
}): ChainWriter {
  const transport = options.fetch === undefined ? {} : { fetch: options.fetch };
  const retry = options.sleep === undefined ? {} : { sleep: options.sleep };
  async function call(
    method: string,
    params: readonly unknown[],
    retried: boolean,
  ): Promise<unknown> {
    const label = `rpc ${method}`;
    const send = (): Promise<unknown> =>
      postJson(options.url, { jsonrpc: "2.0", id: 1, method, params }, label, transport);
    const raw = retried
      ? await withRetry(send, { label, logger: options.logger, ...retry })
      : await send();
    const parsed = envelope.safeParse(raw);
    if (!parsed.success) {
      throw new ResponseShapeError(`${label}: not a JSON-RPC response`);
    }
    if (parsed.data.error !== undefined) {
      throw new RpcError(`${label}: ${parsed.data.error.message}`, {
        code: parsed.data.error.code,
        data: parsed.data.error.data,
      });
    }
    return parsed.data.result;
  }
  return {
    async getSlot(commitment) {
      const result = z
        .int()
        .nonnegative()
        .safeParse(await call("getSlot", [{ commitment }], true));
      if (!result.success) {
        throw new ResponseShapeError("rpc getSlot: not a slot number");
      }
      return BigInt(result.data);
    },
    async sendTransaction(wireBase64) {
      const result = z
        .string()
        .min(64)
        .safeParse(
          await call(
            "sendTransaction",
            [
              wireBase64,
              { encoding: "base64", skipPreflight: false, preflightCommitment: "confirmed" },
            ],
            false,
          ),
        );
      if (!result.success) {
        throw new ResponseShapeError("rpc sendTransaction: not a signature");
      }
      return result.data;
    },
  };
}

/** Throw `ProgramNotDeployedError` unless the program account exists and is executable. */
export async function assertProgramDeployed(rpc: SolanaRpc, programId: Address): Promise<void> {
  const { account } = await rpc.getAccount(programId, "confirmed");
  if (account === null) {
    throw new ProgramNotDeployedError(
      `the Vigil program ${programId} is not deployed on this cluster (no account at that address): ` +
        "nothing can be unwound, and no lookup table is worth creating, until it is deployed and its pool initialised",
    );
  }
  if (!account.executable || account.owner !== BPF_LOADER_UPGRADEABLE_ID) {
    throw new ProgramNotDeployedError(
      `the account at ${programId} is not an executable program of the upgradeable loader (owner ${account.owner}, executable ${account.executable})`,
    );
  }
}

/** One collateral position with the addresses the unwind names. */
export interface PositionState {
  readonly slot: number;
  readonly mint: Address;
  readonly amount: bigint;
  readonly asset: Address;
  readonly assetView: AssetView;
  readonly escrow: Address;
  /** The owner's associated token account of the mint under the asset's token program. */
  readonly ownerAccount: Address;
}

export interface UnwindState {
  readonly slot: number;
  readonly network: UnwindNetwork;
  readonly keys: OwnerKeys;
  readonly pool: PoolView;
  readonly margin: MarginAccountView;
  /** Every non-empty position, slot order. */
  readonly positions: readonly PositionState[];
  readonly ownerUsdc: Address;
  /** `null`: the account does not exist yet (the route's setup creates it). */
  readonly ownerUsdcAccount: TokenAccountView | null;
}

function owned(account: AccountInfo | null | undefined, owner: Address): account is AccountInfo {
  return account?.owner === owner;
}

/**
 * Read the pool, the owner's margin account, its assets, the trader index
 * headers and the owner's USDC account. Throws `UnwindStateError` with the
 * reason when one of them is not what an unwind needs.
 */
export async function readUnwindState(
  rpc: SolanaRpc,
  programId: Address,
  usdcMint: Address,
  owner: Address,
): Promise<UnwindState> {
  const keys = await deriveOwnerKeys({ programId, usdcMint }, owner);
  const { slot, accounts } = await rpc.getMultipleAccounts(
    [keys.pool, keys.marginAccount],
    "confirmed",
  );
  const [poolAccount, marginAccount] = accounts;
  if (!owned(poolAccount, programId)) {
    throw new UnwindStateError(`no pool at ${keys.pool}: init_pool has not run for this USDC mint`);
  }
  if (!owned(marginAccount, programId)) {
    throw new UnwindStateError(`the owner ${owner} has no margin account (${keys.marginAccount})`);
  }
  const pool = decodePool(poolAccount.data);
  const margin = decodeMarginAccount(marginAccount.data);
  if (
    pool.usdcMint !== usdcMint ||
    pool.usdcVault !== keys.usdcVault ||
    pool.phusdTransit !== keys.phusdTransit
  ) {
    throw new UnwindStateError("the pool's recorded USDC mint or vaults are not the derived ones");
  }
  if (margin.owner !== owner || margin.pool !== keys.pool) {
    throw new UnwindStateError("the margin account's owner or pool field is not the expected one");
  }
  if (
    !margin.linked ||
    margin.hedgeTrader !== keys.hedgeTrader ||
    margin.tradeTrader !== keys.tradeTrader ||
    margin.tradePhusd !== keys.tradePhusd
  ) {
    throw new UnwindStateError(
      "the margin account is not linked to the derived Phoenix accounts (link_phoenix first)",
    );
  }
  const assets = await Promise.all(
    margin.positions.map((p) => deriveAssetAddress(programId, keys.pool, p.mint)),
  );
  const read = await rpc.getMultipleAccounts(
    [...assets, GLOBAL_TRADER_INDEX, ACTIVE_TRADER_BUFFER],
    "confirmed",
  );
  const assetViews = margin.positions.map((position, i) => {
    const account = read.accounts[i];
    if (!owned(account, programId)) {
      throw new UnwindStateError(`no asset account for ${position.mint} (${assets[i] ?? "?"})`);
    }
    const view = decodeAsset(account.data);
    if (view.mint !== position.mint || view.pool !== keys.pool) {
      throw new UnwindStateError(
        `the asset account of ${position.mint} names another mint or pool`,
      );
    }
    if (
      view.tokenProgram !== SPL_TOKEN_PROGRAM_ID &&
      view.tokenProgram !== SPL_TOKEN_2022_PROGRAM_ID
    ) {
      throw new UnwindStateError(
        `the asset of ${position.mint} has token program ${view.tokenProgram}`,
      );
    }
    return view;
  });
  const gtiHeader = read.accounts[assets.length];
  const atbHeader = read.accounts[assets.length + 1];
  if (gtiHeader == null || atbHeader == null) {
    throw new UnwindStateError("Phoenix's trader index headers are missing");
  }
  const lists = await traderIndexLists(
    decodeNumArenas(gtiHeader.data),
    decodeNumArenas(atbHeader.data),
  );
  const network: UnwindNetwork = {
    programId,
    usdcMint,
    phusdMint: pool.phusdMint,
    phusdGlobalVault: pool.phoenixGlobalVault,
    perpAssetMap: pool.perpAssetMap,
    withdrawQueue: pool.withdrawQueue,
    ...lists,
  };
  const positions: PositionState[] = [];
  for (const [i, position] of margin.positions.entries()) {
    const assetView = assetViews[i];
    const asset = assets[i];
    if (assetView === undefined || asset === undefined) {
      throw new UnwindStateError("internal: asset list shorter than the positions");
    }
    positions.push({
      slot: position.slot,
      mint: position.mint,
      amount: position.amount,
      asset,
      assetView,
      escrow: await deriveEscrowAddress(programId, keys.marginAccount, position.mint),
      ownerAccount: await deriveAssociatedTokenAddress(
        owner,
        position.mint,
        assetView.tokenProgram,
      ),
    });
  }
  const ownerUsdc = await deriveAssociatedTokenAddress(owner, usdcMint, SPL_TOKEN_PROGRAM_ID);
  const usdc = (await rpc.getAccount(ownerUsdc, "confirmed")).account;
  return {
    slot: Math.max(slot, read.slot),
    network,
    keys,
    pool,
    margin,
    positions,
    ownerUsdc,
    ownerUsdcAccount: owned(usdc, SPL_TOKEN_PROGRAM_ID) ? decodeTokenAccount(usdc.data) : null,
  };
}

/** The position of `mint` and the lookup-table view of it. */
export function lookupPositionOf(position: PositionState, label: string): LookupPosition {
  return {
    label,
    asset: position.asset,
    mint: position.mint,
    tokenProgram: position.assetView.tokenProgram,
    escrow: position.escrow,
    ownerAccount: position.ownerAccount,
    orderbook: position.assetView.orderbook,
    splineCollection: position.assetView.splineCollection,
  };
}

/**
 * Simulate `view_health` (budget first, view last) and decode its record:
 * `D` (the debt now, rounded up), `C_init`, `E` and each position's value.
 */
export async function simulateHealth(
  rpc: SolanaRpc,
  state: UnwindState,
): Promise<{ record: HealthRecord; unitsConsumed: number | undefined }> {
  const pairs: PositionPair[] = state.positions.map(({ asset, mint }) => ({ asset, mint }));
  const lifetime = await rpc.getLatestBlockhash("confirmed");
  const message = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayer(state.keys.owner, m),
    (m) =>
      setTransactionMessageLifetimeUsingBlockhash(
        {
          blockhash: toBlockhash(lifetime.blockhash),
          lastValidBlockHeight: lifetime.lastValidBlockHeight,
        },
        m,
      ),
    (m) =>
      appendTransactionMessageInstructions(
        [computeUnitLimit(400_000), viewHealth(state.network, state.keys, pairs)],
        m,
      ),
  );
  const result = await rpc.simulateTransaction(
    getBase64EncodedWireTransaction(compileTransaction(message)),
    [],
  );
  if (result.err !== null) {
    throw new SimulationError(
      `view_health failed in simulation: ${JSON.stringify(result.err)}`,
      result.logs,
    );
  }
  if (result.returnData?.programId !== state.network.programId) {
    throw new SimulationError("view_health returned no data from the Vigil program", result.logs);
  }
  return {
    record: decodeHealthRecord(result.returnData.data),
    unitsConsumed: result.unitsConsumed,
  };
}

/** Read a lookup table; `null` when the account does not exist. */
export async function readLookupTable(
  rpc: SolanaRpc,
  table: Address,
): Promise<LookupTableView | null> {
  const { account } = await rpc.getAccount(table, "confirmed");
  if (account === null) {
    return null;
  }
  if (account.owner !== ADDRESS_LOOKUP_TABLE_PROGRAM_ID) {
    throw new LookupTableError(`${table} is not an address lookup table (owner ${account.owner})`);
  }
  return decodeLookupTable(account.data);
}

/** Vigil's table: it must exist, be active, and belong to the owner. */
export async function readVigilLookupTable(
  rpc: SolanaRpc,
  table: Address,
  owner: Address,
): Promise<LookupTableView> {
  const view = await readLookupTable(rpc, table);
  if (view === null) {
    throw new LookupTableError(
      `Vigil's lookup table ${table} does not exist: create it with \`pnpm run lut\` (then \`pnpm run lut --send\`)`,
    );
  }
  if (view.deactivationSlot !== LOOKUP_TABLE_ACTIVE) {
    throw new LookupTableError(
      `Vigil's lookup table ${table} is deactivated: create a new one with \`pnpm run lut\``,
    );
  }
  if (view.authority !== owner) {
    throw new LookupTableError(
      `Vigil's lookup table ${table} belongs to ${view.authority ?? "nobody (frozen)"}, not to the owner ${owner}`,
    );
  }
  return view;
}
