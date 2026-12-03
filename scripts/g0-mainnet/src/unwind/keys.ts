/**
 * Every address an unwind names, derived from the seeds of `programs/vigil`
 * (`docs/contracts/program-interface.md`, "Addresses"). No I/O: derivation is
 * hashing only. Pinned against the fixture's accounts by
 * `test/unwind-builders.test.ts`.
 */

import { getAddressEncoder, getProgramDerivedAddress } from "@solana/kit";
import type { Address } from "@solana/kit";

import {
  ACTIVE_TRADER_BUFFER,
  ASSOCIATED_TOKEN_PROGRAM_ID,
  GLOBAL_TRADER_INDEX,
  PHOENIX_PROGRAM_ID,
} from "../constants.ts";
import { deriveTraderAccount } from "../pda.ts";
import {
  MAINNET_PERP_ASSET_MAP,
  MAINNET_PHUSD_GLOBAL_VAULT,
  MAINNET_PHUSD_MINT,
  MAINNET_WITHDRAW_QUEUE,
} from "./ids.ts";

/**
 * The cluster-dependent addresses (`tools/vigil-ix`'s `Network`). On mainnet
 * the last five are the ones recorded in the pool at `init_pool`, and the
 * lists are what the headers' `num_arenas` say.
 */
export interface UnwindNetwork {
  readonly programId: Address;
  readonly usdcMint: Address;
  readonly phusdMint: Address;
  readonly phusdGlobalVault: Address;
  readonly perpAssetMap: Address;
  readonly withdrawQueue: Address;
  /** Global trader index list, header first. */
  readonly globalTraderIndex: readonly Address[];
  /** Active trader buffer list, header first. */
  readonly activeTraderBuffer: readonly Address[];
}

/** Mainnet with the single-header lists of today; replace the lists with what the headers say. */
export function mainnetNetwork(programId: Address, usdcMint: Address): UnwindNetwork {
  return {
    programId,
    usdcMint,
    phusdMint: MAINNET_PHUSD_MINT,
    phusdGlobalVault: MAINNET_PHUSD_GLOBAL_VAULT,
    perpAssetMap: MAINNET_PERP_ASSET_MAP,
    withdrawQueue: MAINNET_WITHDRAW_QUEUE,
    globalTraderIndex: [GLOBAL_TRADER_INDEX],
    activeTraderBuffer: [ACTIVE_TRADER_BUFFER],
  };
}

/** The pool's addresses and one owner's. */
export interface OwnerKeys {
  readonly owner: Address;
  readonly pool: Address;
  readonly usdcVault: Address;
  readonly phusdTransit: Address;
  readonly calendar: Address;
  readonly marginAccount: Address;
  readonly tradeAuthority: Address;
  readonly hedgeAuthority: Address;
  readonly tradePhusd: Address;
  readonly hedgePhusd: Address;
  readonly allowed: Address;
  readonly tradeTrader: Address;
  readonly hedgeTrader: Address;
}

const text = new TextEncoder();
const encoder = getAddressEncoder();

function raw(value: Address): Uint8Array {
  return Uint8Array.from(encoder.encode(value));
}

async function pda(program: Address, seeds: readonly Uint8Array[]): Promise<Address> {
  const [found] = await getProgramDerivedAddress({ programAddress: program, seeds: [...seeds] });
  return found;
}

export async function deriveOwnerKeys(
  network: Pick<UnwindNetwork, "programId" | "usdcMint">,
  owner: Address,
): Promise<OwnerKeys> {
  const program = network.programId;
  const pool = await pda(program, [text.encode("pool"), raw(network.usdcMint)]);
  const perOwner = (seed: string): Promise<Address> =>
    pda(program, [text.encode(seed), raw(pool), raw(owner)]);
  const marginAccount = await perOwner("margin");
  const tradeAuthority = await perOwner("trade");
  const hedgeAuthority = await perOwner("hedge");
  return {
    owner,
    pool,
    usdcVault: await pda(program, [text.encode("pool_usdc"), raw(pool)]),
    phusdTransit: await pda(program, [text.encode("pool_phusd"), raw(pool)]),
    calendar: await pda(program, [text.encode("calendar"), raw(pool)]),
    marginAccount,
    tradeAuthority,
    hedgeAuthority,
    tradePhusd: await pda(program, [text.encode("trade_phusd"), raw(marginAccount)]),
    hedgePhusd: await pda(program, [text.encode("hedge_phusd"), raw(marginAccount)]),
    allowed: await perOwner("allowed"),
    tradeTrader: (await deriveTraderAccount(tradeAuthority)).address,
    hedgeTrader: (await deriveTraderAccount(hedgeAuthority)).address,
  };
}

/** `["asset", pool, mint]`. */
export function deriveAssetAddress(
  programId: Address,
  pool: Address,
  mint: Address,
): Promise<Address> {
  return pda(programId, [text.encode("asset"), raw(pool), raw(mint)]);
}

/** `["escrow", margin_account, mint]`: the escrow token account (not an ATA). */
export function deriveEscrowAddress(
  programId: Address,
  marginAccount: Address,
  mint: Address,
): Promise<Address> {
  return pda(programId, [text.encode("escrow"), raw(marginAccount), raw(mint)]);
}

/** The associated token account of `owner` for `mint` under `tokenProgram`. */
export function deriveAssociatedTokenAddress(
  owner: Address,
  mint: Address,
  tokenProgram: Address,
): Promise<Address> {
  return pda(ASSOCIATED_TOKEN_PROGRAM_ID, [raw(owner), raw(tokenProgram), raw(mint)]);
}

/** Overflow arena `index` (1-based) of Phoenix's global trader index or active trader buffer. */
export function deriveTraderIndexArena(
  list: "global_trader_index" | "active_trader_buffer",
  index: number,
): Promise<Address> {
  const le = new Uint8Array(2);
  new DataView(le.buffer).setUint16(0, index, true);
  return pda(PHOENIX_PROGRAM_ID, [text.encode(list), le]);
}

/** The lists for `gtiArenas` and `atbArenas` registered arenas (headers' `num_arenas`, at least 1). */
export async function traderIndexLists(
  gtiArenas: number,
  atbArenas: number,
): Promise<{ globalTraderIndex: Address[]; activeTraderBuffer: Address[] }> {
  const list = async (
    header: Address,
    count: number,
    name: "global_trader_index" | "active_trader_buffer",
  ): Promise<Address[]> => {
    const keys = [header];
    for (let i = 1; i < Math.max(count, 1); i += 1) {
      keys.push(await deriveTraderIndexArena(name, i));
    }
    return keys;
  };
  return {
    globalTraderIndex: await list(GLOBAL_TRADER_INDEX, gtiArenas, "global_trader_index"),
    activeTraderBuffer: await list(ACTIVE_TRADER_BUFFER, atbArenas, "active_trader_buffer"),
  };
}
