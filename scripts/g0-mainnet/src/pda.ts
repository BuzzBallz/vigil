/**
 * Address derivation, mirrored from Rust.
 *
 * - pool            `["pool", usdc_mint]`             under the Vigil program
 * - margin account  `["margin", pool, owner]`         under the Vigil program
 * - trade authority `["trade", pool, owner]`          under the Vigil program
 * - hedge authority `["hedge", pool, owner]`          under the Vigil program
 * - trader account  `["trader", authority, [0, 0]]`   under Phoenix
 *
 * `test/pda.test.ts` recomputes `pda-vectors.json`, which the Rust workspace
 * generates from the program's own seed constants.
 */

import { getAddressEncoder, getProgramDerivedAddress, isOffCurveAddress } from "@solana/kit";
import type { Address } from "@solana/kit";

import {
  HEDGE_SEED,
  MARGIN_SEED,
  PHOENIX_PROGRAM_ID,
  POOL_SEED,
  TRADER_PDA_INDEX,
  TRADER_SEED,
  TRADER_SUBACCOUNT_INDEX,
  TRADE_SEED,
} from "./constants.ts";
import { G0Error } from "./errors.ts";

export interface Pda {
  readonly address: Address;
  readonly bump: number;
}

/** The two Phoenix accounts of one owner. */
export type Role = "trade" | "hedge";
/** Registration order: the trade authority first, then the hedge authority. */
export const ROLES: readonly Role[] = ["trade", "hedge"];

export interface DerivedAddresses {
  readonly programId: Address;
  readonly usdcMint: Address;
  readonly owner: Address;
  readonly pool: Pda;
  readonly marginAccount: Pda;
  readonly tradeAuthority: Pda;
  readonly hedgeAuthority: Pda;
  /** Phoenix trader account of the trade authority. */
  readonly tradeTrader: Pda;
  /** Phoenix trader account of the hedge authority. */
  readonly hedgeTrader: Pda;
}

const textEncoder = new TextEncoder();
const addressEncoder = getAddressEncoder();

async function derive(programAddress: Address, seeds: readonly Uint8Array[]): Promise<Pda> {
  const [address, bump] = await getProgramDerivedAddress({ programAddress, seeds: [...seeds] });
  return { address, bump };
}

function addressBytes(value: Address): Uint8Array {
  return Uint8Array.from(addressEncoder.encode(value));
}

/** Phoenix trader account `["trader", authority, [pda_index, subaccount_index]]`. */
export async function deriveTraderAccount(
  authority: Address,
  pdaIndex: number = TRADER_PDA_INDEX,
  subaccountIndex: number = TRADER_SUBACCOUNT_INDEX,
): Promise<Pda> {
  return derive(PHOENIX_PROGRAM_ID, [
    textEncoder.encode(TRADER_SEED),
    addressBytes(authority),
    Uint8Array.of(pdaIndex, subaccountIndex),
  ]);
}

/** Every address this step needs, from the program id, the USDC mint and the owner. */
export async function deriveAddresses(
  programId: Address,
  usdcMint: Address,
  owner: Address,
): Promise<DerivedAddresses> {
  const pool = await derive(programId, [textEncoder.encode(POOL_SEED), addressBytes(usdcMint)]);
  const perOwner = (seed: string): Promise<Pda> =>
    derive(programId, [textEncoder.encode(seed), addressBytes(pool.address), addressBytes(owner)]);
  const marginAccount = await perOwner(MARGIN_SEED);
  const tradeAuthority = await perOwner(TRADE_SEED);
  const hedgeAuthority = await perOwner(HEDGE_SEED);
  for (const authority of [tradeAuthority, hedgeAuthority]) {
    // True by construction; checked because the whole check is about off-curve authorities.
    if (!isOffCurveAddress(authority.address)) {
      throw new G0Error(`derived authority ${authority.address} is on the ed25519 curve`);
    }
  }
  return {
    programId,
    usdcMint,
    owner,
    pool,
    marginAccount,
    tradeAuthority,
    hedgeAuthority,
    tradeTrader: await deriveTraderAccount(tradeAuthority.address),
    hedgeTrader: await deriveTraderAccount(hedgeAuthority.address),
  };
}

/** The authority PDA and the trader account of one role. */
export function addressesOfRole(
  derived: DerivedAddresses,
  role: Role,
): { readonly authority: Pda; readonly trader: Pda } {
  return role === "trade"
    ? { authority: derived.tradeAuthority, trader: derived.tradeTrader }
    : { authority: derived.hedgeAuthority, trader: derived.hedgeTrader };
}
