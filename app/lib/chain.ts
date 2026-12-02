import { createSolanaRpc, fetchEncodedAccount } from "@solana/kit";
import type { Address } from "@solana/kit";
import {
  MAINNET_USDC_MINT,
  PROGRAM_ID,
  decodeMarginAccount,
  decodePool,
  deriveMarginAccount,
  derivePool,
} from "@vigil/client";
import type { MarginAccount, Pool } from "@vigil/client";

function rpc(): ReturnType<typeof createSolanaRpc> {
  const url = process.env.NEXT_PUBLIC_RPC_URL;
  if (url === undefined) {
    throw new Error("NEXT_PUBLIC_RPC_URL is not set (see app/.env.example)");
  }
  return createSolanaRpc(url);
}
const programId = PROGRAM_ID as Address;

export interface Fetched<T> {
  readonly address: Address;
  readonly account: T | null;
}

async function fetchDecoded<T>(
  address: Address,
  decode: (data: Uint8Array) => T,
): Promise<Fetched<T>> {
  const encoded = await fetchEncodedAccount(rpc(), address);
  return { address, account: encoded.exists ? decode(encoded.data) : null };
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
