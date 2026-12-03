/**
 * Vigil addresses. Pool, margin account, trade and hedge authorities and the Phoenix trader
 * accounts come from `scripts/g0-mainnet` (pinned by its `pda-vectors.json`); the seeds added
 * since are derived here (pinned by `tests/collateral_pda_vectors.rs`).
 */

import { getAddressEncoder, getProgramDerivedAddress } from "@solana/kit";
import type { Address } from "@solana/kit";

import {
  ASSOCIATED_TOKEN_PROGRAM_ID,
  SPL_TOKEN_PROGRAM_ID,
} from "../../../scripts/g0-mainnet/src/constants.ts";
import type { Pda } from "../../../scripts/g0-mainnet/src/pda.ts";

export {
  addressesOfRole,
  deriveAddresses,
  deriveTraderAccount,
} from "../../../scripts/g0-mainnet/src/pda.ts";
export type { DerivedAddresses, Pda, Role } from "../../../scripts/g0-mainnet/src/pda.ts";

export const POOL_SEED = "pool";
export const MARGIN_SEED = "margin";
export const ASSET_SEED = "asset";
export const CALENDAR_SEED = "calendar";
export const ESCROW_SEED = "escrow";
export const ALLOWED_SEED = "allowed";
export const LENDER_SEED = "lender";
export const TRADE_PHUSD_SEED = "trade_phusd";
export const HEDGE_PHUSD_SEED = "hedge_phusd";

const textEncoder = new TextEncoder();
const addressEncoder = getAddressEncoder();

async function derive(programId: Address, seed: string, keys: readonly Address[]): Promise<Pda> {
  const [address, bump] = await getProgramDerivedAddress({
    programAddress: programId,
    seeds: [
      textEncoder.encode(seed),
      ...keys.map((key) => Uint8Array.from(addressEncoder.encode(key))),
    ],
  });
  return { address, bump };
}

/** `["asset", pool, mint]` */
export const deriveAsset = (programId: Address, pool: Address, mint: Address): Promise<Pda> =>
  derive(programId, ASSET_SEED, [pool, mint]);

/** `["calendar", pool]` */
export const deriveCalendar = (programId: Address, pool: Address): Promise<Pda> =>
  derive(programId, CALENDAR_SEED, [pool]);

/** `["escrow", margin_account, mint]`: a token account whose authority is the margin account. */
export const deriveEscrow = (
  programId: Address,
  marginAccount: Address,
  mint: Address,
): Promise<Pda> => derive(programId, ESCROW_SEED, [marginAccount, mint]);

/** `["allowed", pool, owner]` */
export const deriveAllowed = (programId: Address, pool: Address, owner: Address): Promise<Pda> =>
  derive(programId, ALLOWED_SEED, [pool, owner]);

/** `["lender", pool, lender]` */
export const deriveLenderPosition = (
  programId: Address,
  pool: Address,
  lender: Address,
): Promise<Pda> => derive(programId, LENDER_SEED, [pool, lender]);

/** `["pool", usdc_mint]` */
export const derivePool = (programId: Address, usdcMint: Address): Promise<Pda> =>
  derive(programId, POOL_SEED, [usdcMint]);

/** `["margin", pool, owner]` */
export const deriveMarginAccount = (
  programId: Address,
  pool: Address,
  owner: Address,
): Promise<Pda> => derive(programId, MARGIN_SEED, [pool, owner]);

/** The associated token account of `owner` for `mint` under `tokenProgram` (default: SPL Token, as USDC). */
export async function deriveAssociatedTokenAccount(
  owner: Address,
  mint: Address,
  tokenProgram: Address = SPL_TOKEN_PROGRAM_ID,
): Promise<Pda> {
  const [address, bump] = await getProgramDerivedAddress({
    programAddress: ASSOCIATED_TOKEN_PROGRAM_ID,
    seeds: [owner, tokenProgram, mint].map((key) => Uint8Array.from(addressEncoder.encode(key))),
  });
  return { address, bump };
}

/** `["trade_phusd", margin_account]`: the trade authority's PhUSD account. */
export const deriveTradePhusd = (programId: Address, marginAccount: Address): Promise<Pda> =>
  derive(programId, TRADE_PHUSD_SEED, [marginAccount]);

/** `["hedge_phusd", margin_account]`: the hedge authority's PhUSD account. */
export const deriveHedgePhusd = (programId: Address, marginAccount: Address): Promise<Pda> =>
  derive(programId, HEDGE_PHUSD_SEED, [marginAccount]);
