/**
 * Getting the lookup table's rent back: the program's status rule, and
 * `lut --deactivate` / `lut --close` over canned chain answers (an active
 * table, one deactivated too recently, a closable one, one already closed,
 * someone else's, a frozen one) and the `--send` path with a throwaway key.
 * Offline.
 */

import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { getAddressEncoder, getBase58Decoder } from "@solana/kit";
import type { Address } from "@solana/kit";
import { afterAll, describe, expect, it } from "vitest";

import { base64ToBytes } from "../src/bytes.ts";
import { KeypairError } from "../src/errors.ts";
import { readKeyPairSigner } from "../src/keypair.ts";
import { createSilentLogger } from "../src/logger.ts";
import { decodeSlotHashes } from "../src/unwind/accounts.ts";
import type { ChainWriter } from "../src/unwind/chain.ts";
import { AccountDecodeError, LookupTableError } from "../src/unwind/errors.ts";
import {
  ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
  SLOT_HASHES_SYSVAR_ID,
  TSLAX_MINT,
} from "../src/unwind/ids.ts";
import { runLut, runLutRelease } from "../src/unwind/lut-flow.ts";
import type { LutReleaseOptions, LutReleaseReceipt } from "../src/unwind/lut-flow.ts";
import { lookupTableStatus } from "../src/unwind/lut.ts";
import { syntheticAddress } from "./helpers.ts";
import { PLACEHOLDER_OWNER, VIGIL_PROGRAM_ID } from "./unwind-setup.ts";
import {
  account,
  deployedWorld,
  failingWriter,
  fakeRpc,
  simulation,
  throwawayKey,
} from "./unwind-world.ts";
import type { World } from "./unwind-world.ts";
import { MAINNET_USDC_MINT } from "../src/constants.ts";

const logger = createSilentLogger();
const noSleep = (): Promise<void> => Promise.resolve();
const directory = mkdtempSync(join(tmpdir(), "unwind-lut-release-test-"));
afterAll(() => {
  rmSync(directory, { recursive: true, force: true });
});

const ACTIVE = 0xffff_ffff_ffff_ffffn;
const NEWEST = 476_900_000n;
/** The SlotHashes sysvar's 512 slots, newest first. */
const SLOTS = Array.from({ length: 512 }, (_, i) => NEWEST - BigInt(i));
const TABLE = syntheticAddress(0x77);
const RENT = 6_949_440n;

function tableData(authority: Address | null, deactivationSlot: bigint, count = 37): Uint8Array {
  const data = new Uint8Array(56 + 32 * count);
  const view = new DataView(data.buffer);
  view.setUint32(0, 1, true);
  view.setBigUint64(4, deactivationSlot, true);
  if (authority !== null) {
    data[21] = 1;
    data.set(getAddressEncoder().encode(authority), 22);
  }
  for (let i = 0; i < count; i += 1) {
    data.set(getAddressEncoder().encode(syntheticAddress(i + 1)), 56 + 32 * i);
  }
  return data;
}

function slotHashesData(slots: readonly bigint[]): Uint8Array {
  const data = new Uint8Array(8 + 40 * slots.length);
  const view = new DataView(data.buffer);
  view.setBigUint64(0, BigInt(slots.length), true);
  slots.forEach((slot, i) => {
    view.setBigUint64(8 + 40 * i, slot, true);
  });
  return data;
}

function releaseWorld(table: Uint8Array | null): World {
  const accounts = new Map([
    [SLOT_HASHES_SYSVAR_ID, account(syntheticAddress(0), slotHashesData(SLOTS))],
  ]);
  if (table !== null) {
    accounts.set(TABLE, { ...account(ADDRESS_LOOKUP_TABLE_PROGRAM_ID, table), lamports: RENT });
  }
  return fakeRpc(accounts, () => simulation({ accounts: [null], unitsConsumed: 3_000 }));
}

function deps(
  world: World,
  lines: string[],
  extra: Partial<Parameters<typeof runLutRelease>[1]> = {},
): Parameters<typeof runLutRelease>[1] {
  return {
    rpc: world.rpc,
    writer: failingWriter,
    logger,
    out: (line) => lines.push(line),
    loadSigner: () => Promise.reject(new Error("the dry run must not read a key")),
    saveReceipt: () => {
      throw new Error("the dry run must not write a receipt");
    },
    sleep: noSleep,
    now: () => new Date("2026-12-16T12:00:00Z"),
    ...extra,
  };
}

const release = (
  action: "deactivate" | "close",
  owner: Address = PLACEHOLDER_OWNER,
  send = false,
): LutReleaseOptions => ({
  owner,
  table: TABLE,
  action,
  send,
});

describe("the program's status rule (solana-program/address-lookup-table, get_lookup_table_status)", () => {
  it("active, same slot, in the slot hashes, gone", () => {
    expect(lookupTableStatus(ACTIVE, SLOTS)).toEqual({ kind: "active" });
    expect(lookupTableStatus(NEWEST + 1n, SLOTS)).toEqual({
      kind: "deactivating",
      remainingSlots: 513,
    });
    expect(lookupTableStatus(NEWEST, SLOTS)).toEqual({ kind: "deactivating", remainingSlots: 512 });
    expect(lookupTableStatus(NEWEST - 100n, SLOTS)).toEqual({
      kind: "deactivating",
      remainingSlots: 412,
    });
    expect(lookupTableStatus(NEWEST - 511n, SLOTS)).toEqual({
      kind: "deactivating",
      remainingSlots: 1,
    });
    expect(lookupTableStatus(NEWEST - 512n, SLOTS)).toEqual({ kind: "deactivated" });
  });

  it("reads the SlotHashes sysvar's slots, newest first", () => {
    expect(decodeSlotHashes(slotHashesData(SLOTS)).slice(0, 2)).toEqual([NEWEST, NEWEST - 1n]);
    expect(() => decodeSlotHashes(slotHashesData(SLOTS).subarray(0, 100))).toThrow(
      AccountDecodeError,
    );
  });
});

describe("lut --deactivate", () => {
  it("an active table: planned and simulated; nothing comes back yet", async () => {
    const world = releaseWorld(tableData(PLACEHOLDER_OWNER, ACTIVE));
    const lines: string[] = [];
    expect(await runLutRelease(release("deactivate"), deps(world, lines))).toBe(0);
    const text = lines.join("\n");
    expect(text).toContain("lamports in the table             : 0.006949440 SOL");
    expect(text).toContain("nothing yet: after 512 slots");
    expect(text).toContain("DRY RUN");
    expect(world.simulated).toHaveLength(1);
  });

  it("refuses a table already deactivated, pointing to --close", async () => {
    const world = releaseWorld(tableData(PLACEHOLDER_OWNER, NEWEST - 600n));
    await expect(runLutRelease(release("deactivate"), deps(world, []))).rejects.toThrow(/--close/);
  });
});

describe("lut --close", () => {
  it("an active table: refused, deactivate first", async () => {
    const world = releaseWorld(tableData(PLACEHOLDER_OWNER, ACTIVE));
    await expect(runLutRelease(release("close"), deps(world, []))).rejects.toThrow(
      /deactivate it first/,
    );
    expect(world.simulated).toEqual([]);
  });

  it("deactivated too recently: refused, saying how long remains", async () => {
    const world = releaseWorld(tableData(PLACEHOLDER_OWNER, NEWEST - 10n));
    const run = runLutRelease(release("close"), deps(world, []));
    await expect(run).rejects.toBeInstanceOf(LookupTableError);
    await expect(run).rejects.toThrow(/can be closed in 502 slots \(about 201 s\)/);
    expect(world.simulated).toEqual([]);
  });

  it("closable: all of the table's lamports go back to the owner", async () => {
    const world = releaseWorld(tableData(PLACEHOLDER_OWNER, NEWEST - 600n));
    const lines: string[] = [];
    expect(await runLutRelease(release("close"), deps(world, lines))).toBe(0);
    expect(lines.join("\n")).toContain(
      `comes back                        : 0.006949440 SOL, all of the table's lamports, to the owner ${PLACEHOLDER_OWNER}`,
    );
    expect(world.simulated).toHaveLength(1);
  });

  it("already closed: refused, the rent came back then", async () => {
    const world = releaseWorld(null);
    await expect(runLutRelease(release("close"), deps(world, []))).rejects.toThrow(
      /already closed/,
    );
  });

  it("someone else's table, or a frozen one: refused", async () => {
    const theirs = releaseWorld(tableData(syntheticAddress(0x99), NEWEST - 600n));
    await expect(runLutRelease(release("close"), deps(theirs, []))).rejects.toThrow(/belongs to/);
    const frozen = releaseWorld(tableData(null, ACTIVE));
    await expect(runLutRelease(release("deactivate"), deps(frozen, []))).rejects.toThrow(/frozen/);
  });
});

describe("--send with a throwaway key", () => {
  function sendingWriter(world: World, after: () => void, sent: string[]): ChainWriter {
    return {
      getSlot: () => Promise.resolve(1n),
      sendTransaction: (wire) => {
        sent.push(wire);
        after();
        return Promise.resolve(getBase58Decoder().decode(base64ToBytes(wire).subarray(1, 65)));
      },
    };
  }

  it("deactivates, reads the deactivation slot back, writes the receipt", async () => {
    const key = await throwawayKey(directory, "lut-owner.json");
    const world = releaseWorld(tableData(key.address, ACTIVE));
    const sent: string[] = [];
    const receipts: LutReleaseReceipt[] = [];
    const writer = sendingWriter(
      world,
      () => {
        world.accounts.set(
          TABLE,
          account(ADDRESS_LOOKUP_TABLE_PROGRAM_ID, tableData(key.address, NEWEST + 1n)),
        );
      },
      sent,
    );
    const code = await runLutRelease(
      release("deactivate", key.address, true),
      deps(world, [], {
        writer,
        loadSigner: () => readKeyPairSigner(key.path, "--keypair", logger),
        saveReceipt: (receipt) => {
          receipts.push(receipt);
          return "receipt.json";
        },
      }),
    );
    expect(code).toBe(0);
    expect(sent).toHaveLength(1);
    expect(receipts[0]).toMatchObject({
      action: "deactivate",
      deactivationSlotAfter: (NEWEST + 1n).toString(),
    });
  });

  it("closes, reads the account back gone, writes the receipt with what came back", async () => {
    const key = await throwawayKey(directory, "lut-owner-2.json");
    const world = releaseWorld(tableData(key.address, NEWEST - 600n));
    const sent: string[] = [];
    const receipts: LutReleaseReceipt[] = [];
    const writer = sendingWriter(world, () => world.accounts.delete(TABLE), sent);
    const code = await runLutRelease(
      release("close", key.address, true),
      deps(world, [], {
        writer,
        loadSigner: () => readKeyPairSigner(key.path, "--keypair", logger),
        saveReceipt: (receipt) => {
          receipts.push(receipt);
          return "receipt.json";
        },
      }),
    );
    expect(code).toBe(0);
    const wire = base64ToBytes(sent[0] ?? "");
    expect(
      await crypto.subtle.verify("Ed25519", key.publicKey, wire.slice(1, 65), wire.slice(65)),
    ).toBe(true);
    expect(receipts[0]).toMatchObject({
      action: "close",
      tableLamportsBefore: RENT.toString(),
      deactivationSlotAfter: null,
    });
  });

  it("refuses a key that is not the owner's, before anything is sent", async () => {
    const key = await throwawayKey(directory, "lut-owner-3.json");
    const other = await throwawayKey(directory, "lut-stranger.json");
    const world = releaseWorld(tableData(key.address, NEWEST - 600n));
    const sent: string[] = [];
    await expect(
      runLutRelease(
        release("close", key.address, true),
        deps(world, [], {
          writer: sendingWriter(world, () => undefined, sent),
          loadSigner: () => readKeyPairSigner(other.path, "--keypair", logger),
        }),
      ),
    ).rejects.toBeInstanceOf(KeypairError);
    expect(sent).toEqual([]);
  });
});

describe("a deactivated table can no longer be extended", () => {
  it("lut --lut <deactivated> is refused", async () => {
    const { world, vigilTable } = await deployedWorld(PLACEHOLDER_OWNER);
    world.accounts.set(
      vigilTable,
      account(ADDRESS_LOOKUP_TABLE_PROGRAM_ID, tableData(PLACEHOLDER_OWNER, NEWEST - 600n, 3)),
    );
    await expect(
      runLut(
        {
          programId: VIGIL_PROGRAM_ID,
          usdcMint: MAINNET_USDC_MINT,
          owner: PLACEHOLDER_OWNER,
          existing: vigilTable,
          send: false,
        },
        { ...deps(world, []), saveReceipt: () => "" },
      ),
    ).rejects.toThrow(/deactivated: it cannot be extended/);
  });
});

describe("after a full exit the table still covers withdraw_from_hedge", () => {
  it("with no position left, --mint's listed asset keeps the 37 addresses; without it, 30", async () => {
    const { world } = await deployedWorld(PLACEHOLDER_OWNER, { positions: [] });
    const run = async (alsoMints: readonly Address[]): Promise<string> => {
      const lines: string[] = [];
      await runLut(
        {
          programId: VIGIL_PROGRAM_ID,
          usdcMint: MAINNET_USDC_MINT,
          owner: PLACEHOLDER_OWNER,
          existing: null,
          send: false,
          alsoMints,
        },
        { ...deps(world, lines), saveReceipt: () => "" },
      );
      return lines.join("\n");
    };
    expect(await run([TSLAX_MINT])).toContain("Addresses it must hold (37), and why");
    expect(await run([])).toContain("Addresses it must hold (30), and why");
  });
});
