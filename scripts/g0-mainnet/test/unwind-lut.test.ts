/**
 * Vigil's lookup table: what it holds, the instructions that create and
 * extend it, and the size of each transaction. Offline.
 */

import { getAddressEncoder, isSignerRole } from "@solana/kit";
import type { Address } from "@solana/kit";
import { describe, expect, it } from "vitest";

import { bytesToHex } from "../src/bytes.ts";
import { SYSTEM_PROGRAM_ID } from "../src/constants.ts";
import { composeUnwind, measure } from "../src/unwind/compose.ts";
import { ADDRESS_LOOKUP_TABLE_PROGRAM_ID } from "../src/unwind/ids.ts";
import { compileFor, lutTransactions } from "../src/unwind/lut-flow.ts";
import {
  closeLookupTable,
  createLookupTable,
  deactivateLookupTable,
  deriveLookupTableAddress,
  extendLookupTable,
  lookupTableSize,
  missingEntries,
  vigilLookupTableEntries,
} from "../src/unwind/lut.ts";
import { syntheticAddress } from "./helpers.ts";
import { launchRequest, LIFETIME, PLACEHOLDER_OWNER, scene } from "./unwind-setup.ts";

const s = await scene();
const entries = vigilLookupTableEntries({
  network: s.network,
  keys: s.keys,
  positions: [s.position],
  ownerUsdc: s.ownerUsdc,
});

describe("what the table holds", () => {
  it("37 addresses for one position, each once, never the owner", () => {
    expect(entries).toHaveLength(37);
    expect(new Set(entries.map((e) => e.address)).size).toBe(37);
    expect(entries.map((e) => e.address)).not.toContain(PLACEHOLDER_OWNER);
    for (const entry of entries) {
      expect(entry.reason.length).toBeGreaterThan(10);
    }
  });

  it("covers every account of the Vigil instructions except the signer", () => {
    const composed = composeUnwind(launchRequest(s));
    const vigilAccounts = composed.instructions
      .filter((ix) => ix.programAddress === s.network.programId)
      .flatMap((ix) => ix.accounts ?? [])
      .filter((meta) => !isSignerRole(meta.role))
      .map((meta) => meta.address);
    expect(missingEntries(entries, vigilAccounts).length).toBeGreaterThan(0); // the table holds more
    const held = new Set(entries.map((e) => e.address));
    expect(vigilAccounts.filter((a) => !held.has(a))).toEqual([]);
  });

  it("missingEntries names what a table lacks", () => {
    const without = entries.filter((e) => e.address !== s.keys.marginAccount).map((e) => e.address);
    expect(missingEntries(entries, without).map((e) => e.address)).toEqual([s.keys.marginAccount]);
    expect(
      missingEntries(
        entries,
        entries.map((e) => e.address),
      ),
    ).toEqual([]);
  });

  it("is 1,240 bytes; at the rate read on 3 Dec 2026 (5,080 lamports a byte with the 128-byte overhead) its rent is 0.00694944 SOL", () => {
    expect(lookupTableSize(37)).toBe(1240);
    expect((1240 + 128) * 5080).toBe(6_949_440);
  });
});

describe("the table program's instructions", () => {
  const table = syntheticAddress(0x61);
  const owner = PLACEHOLDER_OWNER;

  it("CreateLookupTable: tag 0, recent slot, bump; the authority signs, the owner pays", async () => {
    const derived = await deriveLookupTableAddress(owner, 476_830_000n);
    expect((await deriveLookupTableAddress(owner, 476_830_000n)).address).toBe(derived.address);
    expect((await deriveLookupTableAddress(owner, 476_830_001n)).address).not.toBe(derived.address);
    const ix = createLookupTable(derived.address, derived.bump, 476_830_000n, owner, owner);
    expect(ix.programAddress).toBe(ADDRESS_LOOKUP_TABLE_PROGRAM_ID);
    const slot = Buffer.alloc(8);
    slot.writeBigUInt64LE(476_830_000n);
    expect(bytesToHex(Uint8Array.from(ix.data ?? []))).toBe(
      `00000000${slot.toString("hex")}${derived.bump.toString(16).padStart(2, "0")}`,
    );
    expect(ix.accounts?.map((m) => m.address)).toEqual([
      derived.address,
      owner,
      owner,
      SYSTEM_PROGRAM_ID,
    ]);
  });

  it("ExtendLookupTable: tag 2, a u64 count, then the addresses", () => {
    const addresses: Address[] = [syntheticAddress(1), syntheticAddress(2)];
    const ix = extendLookupTable(table, owner, owner, addresses);
    const encoder = getAddressEncoder();
    expect(bytesToHex(Uint8Array.from(ix.data ?? []))).toBe(
      `020000000200000000000000${bytesToHex(Uint8Array.from(encoder.encode(addresses[0] ?? owner)))}${bytesToHex(Uint8Array.from(encoder.encode(addresses[1] ?? owner)))}`,
    );
  });

  it("Deactivate (tag 3) and Close (tag 4) return the rent to the owner", () => {
    expect(bytesToHex(Uint8Array.from(deactivateLookupTable(table, owner).data ?? []))).toBe(
      "03000000",
    );
    const close = closeLookupTable(table, owner, owner);
    expect(bytesToHex(Uint8Array.from(close.data ?? []))).toBe("04000000");
    expect(close.accounts?.map((m) => m.address)).toEqual([table, owner, owner]);
  });

  it("37 addresses take two transactions, both well under 1,232 bytes", async () => {
    const derived = await deriveLookupTableAddress(owner, 476_830_000n);
    const create = createLookupTable(derived.address, derived.bump, 476_830_000n, owner, owner);
    const plan = lutTransactions(
      derived.address,
      create,
      owner,
      entries.map((e) => e.address),
    );
    expect(plan.map((ixs) => ixs.length)).toEqual([2, 1]);
    const sizes = plan.map((ixs) => measure(compileFor(owner, LIFETIME, ixs)).sizeBytes);
    expect(sizes).toEqual([912, 796]);
    // Extending an existing table: no create, the chunks only.
    expect(
      lutTransactions(
        derived.address,
        null,
        owner,
        entries.slice(0, 5).map((e) => e.address),
      ),
    ).toHaveLength(1);
  });
});
