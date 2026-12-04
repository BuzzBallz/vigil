import { describe, expect, it } from "vitest";

import type { AccountInfo, SolanaRpc } from "../src/rpc.ts";
import type { ChainWriter } from "../src/unwind/chain.ts";
import { recentSlotForTable } from "../src/unwind/lut-flow.ts";

/** A SlotHashes sysvar holding `count` entries, newest first, the newest being `newest`. */
function slotHashes(count: number, newest: bigint): Uint8Array {
  const data = new Uint8Array(8 + 40 * count);
  const view = new DataView(data.buffer);
  view.setBigUint64(0, BigInt(count), true);
  for (let i = 0; i < count; i += 1) {
    // Every third slot is skipped: the entries are the slots that had a block.
    view.setBigUint64(8 + 40 * i, newest - BigInt(i) - BigInt(Math.floor(i / 3)), true);
  }
  return data;
}

function rpcHolding(data: Uint8Array | null): SolanaRpc {
  const account: AccountInfo | null =
    data === null
      ? null
      : {
          lamports: 1n,
          owner: "Sysvar1111111111111111111111111111111111111" as AccountInfo["owner"],
          data,
          executable: false,
        };
  return {
    getAccount: () => Promise.resolve({ slot: 1, account }),
  } as unknown as SolanaRpc;
}

const writer: ChainWriter = {
  getSlot: () => Promise.resolve(7n),
  sendTransaction: () => Promise.reject(new Error("never sent in this test")),
};

describe("the slot a new lookup table is derived from", () => {
  it("is the entry 64 places back in the finalized SlotHashes, a slot that had a block", async () => {
    const newest = 477_408_000n;
    await expect(recentSlotForTable(rpcHolding(slotHashes(512, newest)), writer)).resolves.toBe(
      newest - 64n - 21n,
    );
  });

  it("falls back to the finalized slot when the sysvar cannot be read or is too short", async () => {
    await expect(recentSlotForTable(rpcHolding(null), writer)).resolves.toBe(7n);
    await expect(recentSlotForTable(rpcHolding(slotHashes(64, 100n)), writer)).resolves.toBe(7n);
    await expect(recentSlotForTable(rpcHolding(slotHashes(65, 1_000n)), writer)).resolves.toBe(
      1_000n - 64n - 21n,
    );
  });
});
