/**
 * A real-shaped unwind request for the tests: the routes the public quote
 * service returned on 3 Dec 2026 for a placeholder wallet (not ours), with
 * Vigil's accounts derived for that same placeholder owner on mainnet's
 * addresses. Nothing here touches the network or a key.
 */

import { readFileSync } from "node:fs";

import { address } from "@solana/kit";
import type { Address } from "@solana/kit";

import { base64ToBytes } from "../src/bytes.ts";
import {
  MAINNET_USDC_MINT,
  SPL_TOKEN_2022_PROGRAM_ID,
  SPL_TOKEN_PROGRAM_ID,
} from "../src/constants.ts";
import type { HeldPosition, UnwindRequest } from "../src/unwind/compose.ts";
import { decodeLookupTable } from "../src/unwind/accounts.ts";
import { TSLAX_MINT } from "../src/unwind/ids.ts";
import {
  deriveAssetAddress,
  deriveAssociatedTokenAddress,
  deriveEscrowAddress,
  deriveOwnerKeys,
  mainnetNetwork,
} from "../src/unwind/keys.ts";
import type { OwnerKeys, UnwindNetwork } from "../src/unwind/keys.ts";
import { deriveLookupTableAddress, vigilLookupTableEntries } from "../src/unwind/lut.ts";
import type { LookupPosition } from "../src/unwind/lut.ts";
import { parseQuote, parseSwapInstructions } from "../src/unwind/route.ts";
import type { Quote, SwapInstructions } from "../src/unwind/route.ts";
import { fixturePath, syntheticAddress } from "./helpers.ts";

/** The placeholder wallet the canned routes were requested for. */
export const PLACEHOLDER_OWNER: Address = address("US517G5965aydkZ46HS38QLi7UQiSojurfbQfKCELFx");
/** `declare_id!` of `programs/vigil`. */
export const VIGIL_PROGRAM_ID: Address = address("BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY");

export function readCanned(name: string): unknown {
  return JSON.parse(readFileSync(fixturePath(`unwind/${name}`), "utf8")) as unknown;
}

export function cannedRoute(size: "0.06" | "2.4-max29" | "2.4-unbounded"): {
  quote: Quote;
  swap: SwapInstructions;
} {
  return {
    quote: parseQuote(readCanned(`quote-tslax-${size}.json`)),
    swap: parseSwapInstructions(readCanned(`swap-instructions-tslax-${size}.json`)),
  };
}

export function cannedLookupTable(name: "E28C" | "BK82"): {
  address: Address;
  addresses: readonly Address[];
  data: Uint8Array;
} {
  const raw = readCanned(`lookup-table-${name}.json`) as { address: string; data_base64: string };
  const data = base64ToBytes(raw.data_base64);
  return { address: address(raw.address), addresses: decodeLookupTable(data).addresses, data };
}

export interface Scene {
  readonly network: UnwindNetwork;
  readonly keys: OwnerKeys;
  readonly position: LookupPosition;
  readonly ownerUsdc: Address;
  readonly vigilTable: Address;
  readonly vigilTableAddresses: readonly Address[];
}

export async function scene(): Promise<Scene> {
  const network = mainnetNetwork(VIGIL_PROGRAM_ID, MAINNET_USDC_MINT);
  const keys = await deriveOwnerKeys(network, PLACEHOLDER_OWNER);
  const asset = await deriveAssetAddress(network.programId, keys.pool, TSLAX_MINT);
  const position: LookupPosition = {
    label: "TSLAx",
    asset,
    mint: TSLAX_MINT,
    tokenProgram: SPL_TOKEN_2022_PROGRAM_ID,
    escrow: await deriveEscrowAddress(network.programId, keys.marginAccount, TSLAX_MINT),
    ownerAccount: await deriveAssociatedTokenAddress(
      PLACEHOLDER_OWNER,
      TSLAX_MINT,
      SPL_TOKEN_2022_PROGRAM_ID,
    ),
    // The asset is not listed on mainnet: its perp link is unknown. Synthetic stand-ins; they
    // are only in the table (for withdraw_from_hedge), never in the unwind transaction.
    orderbook: syntheticAddress(0x41),
    splineCollection: syntheticAddress(0x42),
  };
  const ownerUsdc = await deriveAssociatedTokenAddress(
    PLACEHOLDER_OWNER,
    MAINNET_USDC_MINT,
    SPL_TOKEN_PROGRAM_ID,
  );
  const vigilTable = (await deriveLookupTableAddress(PLACEHOLDER_OWNER, 476_830_000n)).address;
  const vigilTableAddresses = vigilLookupTableEntries({
    network,
    keys,
    positions: [position],
    ownerUsdc,
  }).map((entry) => entry.address);
  return { network, keys, position, ownerUsdc, vigilTable, vigilTableAddresses };
}

export const LIFETIME = {
  blockhash: "4uhcVJyU9pJkvQyS88uRDiswHXSCkY3zQawwpjk2NsNY",
  lastValidBlockHeight: 454_380_555n,
};

/** The launch's case: 0.06 TSLAx (about $25) held and sold, a debt of 10 USDC. */
export function launchRequest(
  s: Scene,
  overrides: Partial<UnwindRequest> = {},
  heldAmount = 6_000_000n,
): UnwindRequest {
  const { quote, swap } = cannedRoute("0.06");
  const route = cannedLookupTable("E28C");
  const held: HeldPosition[] = [
    { asset: s.position.asset, mint: s.position.mint, amount: heldAmount },
  ];
  return {
    network: s.network,
    keys: s.keys,
    position: s.position,
    held,
    ownerUsdc: s.ownerUsdc,
    amount: 6_000_000n,
    debt: 10_000_000n,
    quote,
    swap,
    vigilLookupTable: s.vigilTable,
    lookupTables: { [s.vigilTable]: s.vigilTableAddresses, [route.address]: route.addresses },
    caps: { maxSlippageBps: 100, maxPriceImpactBps: 50 },
    computeUnitLimit: 600_000,
    computeUnitPriceMicroLamports: 0n,
    lifetime: LIFETIME,
    ...overrides,
  };
}
