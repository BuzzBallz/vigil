/** What the trade ticket reads: one market of Phoenix's perp map. */

import { getBase64Encoder } from "@solana/kit";
import type { Address } from "@solana/kit";
import {
  PERP_MAP_ENTRY_LEN,
  PERP_MAP_HEADER_LEN,
  decodePerpMarket,
  perpEntryOffset,
} from "@vigil/client";
import type { PerpMarket } from "@vigil/client";

import { rpc } from "./chain.ts";

/** The map is 1.6 MB: only its header and the one entry are read. */
export async function fetchPerpMarket(
  perpAssetMap: Address,
  perpAssetIndex: number,
): Promise<PerpMarket> {
  const slice = async (offset: number, length: number): Promise<Uint8Array> => {
    const { value } = await rpc()
      .getAccountInfo(perpAssetMap, { encoding: "base64", dataSlice: { offset, length } })
      .send();
    if (value === null) {
      throw new Error("the perp asset map account does not exist");
    }
    return Uint8Array.from(getBase64Encoder().encode(value.data[0]));
  };
  const [header, entry] = await Promise.all([
    slice(0, PERP_MAP_HEADER_LEN),
    slice(perpEntryOffset(perpAssetIndex), PERP_MAP_ENTRY_LEN),
  ]);
  return decodePerpMarket(header, entry);
}
