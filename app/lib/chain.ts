import { address, createSolanaRpc, fetchEncodedAccount, fetchEncodedAccounts } from "@solana/kit";
import type { Address, MaybeEncodedAccount } from "@solana/kit";
import {
  MAINNET_USDC_MINT,
  PROGRAM_ID,
  decodeAsset,
  decodeMarginAccount,
  decodePool,
  deriveAsset,
  deriveMarginAccount,
  derivePool,
} from "@vigil/client";
import type { Asset, MarginAccount, Pool } from "@vigil/client";

function rpc(): ReturnType<typeof createSolanaRpc> {
  const url = process.env.NEXT_PUBLIC_RPC_URL;
  if (url === undefined) {
    throw new Error("NEXT_PUBLIC_RPC_URL is not set (see app/.env.example)");
  }
  return createSolanaRpc(url);
}
const programId = PROGRAM_ID as Address;

/** A PDA can also exist as a lamport-only system account: only the program's data is decoded. */
function ownedByProgram(
  account: MaybeEncodedAccount,
): account is Extract<MaybeEncodedAccount, { exists: true }> {
  return account.exists && account.programAddress === programId;
}

export interface Fetched<T> {
  readonly address: Address;
  readonly account: T | null;
}

async function fetchDecoded<T>(
  address: Address,
  decode: (data: Uint8Array) => T,
): Promise<Fetched<T>> {
  const encoded = await fetchEncodedAccount(rpc(), address);
  return { address, account: ownedByProgram(encoded) ? decode(encoded.data) : null };
}

export async function fetchPool(): Promise<Fetched<Pool>> {
  const pool = await derivePool(programId, MAINNET_USDC_MINT);
  return fetchDecoded(pool.address, decodePool);
}

export async function fetchMarginAccount(owner: Address): Promise<Fetched<MarginAccount>> {
  const pool = await derivePool(programId, MAINNET_USDC_MINT);
  const margin = await deriveMarginAccount(programId, pool.address, owner);
  return fetchDecoded(margin.address, decodeMarginAccount);
}

/** The listed Asset of each collateral mint (null: not listed), in the order of `mints`. */
export async function fetchAssets(mints: readonly string[]): Promise<Fetched<Asset>[]> {
  const pool = await derivePool(programId, MAINNET_USDC_MINT);
  const derived = await Promise.all(
    mints.map((mint) => deriveAsset(programId, pool.address, address(mint))),
  );
  const encoded = await fetchEncodedAccounts(
    rpc(),
    derived.map((pda) => pda.address),
  );
  return encoded.map((account) => ({
    address: account.address,
    account: ownedByProgram(account) ? decodeAsset(account.data) : null,
  }));
}
