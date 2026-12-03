import { readFileSync } from "node:fs";

import { AccountRole, address, blockhash, getTransactionEncoder } from "@solana/kit";
import type { Instruction } from "@solana/kit";
import { setComputeUnitLimit } from "@vigil/client";
import { describe, expect, it } from "vitest";

import { compile } from "../src/scan.ts";

interface Fixture {
  readonly calls: readonly {
    readonly instructions: readonly {
      readonly instruction: string;
      readonly program_id: string;
      readonly data_hex: string;
      readonly accounts: readonly { pubkey: string; signer: boolean; writable: boolean }[];
    }[];
  }[];
}

const PACKET_LIMIT = 1232;

describe("rebalance_hedge transaction size", () => {
  const fixture = JSON.parse(
    readFileSync(
      new URL("../../docs/contracts/fixtures/litesvm-flow.json", import.meta.url),
      "utf8",
    ),
  ) as Fixture;
  const recorded = fixture.calls
    .flatMap((call) => call.instructions)
    .find((candidate) => candidate.instruction === "rebalance_hedge");
  if (!recorded) throw new Error("no rebalance_hedge in the fixture");

  const instruction: Instruction = {
    programAddress: address(recorded.program_id),
    data: Buffer.from(recorded.data_hex, "hex"),
    accounts: recorded.accounts.map((account) => ({
      address: address(account.pubkey),
      role: account.signer
        ? AccountRole.WRITABLE_SIGNER
        : account.writable
          ? AccountRole.WRITABLE
          : AccountRole.READONLY,
    })),
  };
  const [caller] = recorded.accounts;
  if (!caller) throw new Error("the recorded call has no caller");
  const lifetime = {
    blockhash: blockhash("11111111111111111111111111111111"),
    lastValidBlockHeight: 0n,
  };
  const size = (table: Parameters<typeof compile>[3]): number =>
    getTransactionEncoder().encode(
      compile(address(caller.pubkey), lifetime, [setComputeUnitLimit(600_000), instruction], table),
    ).length;

  it("does not fit a packet alone, and does with a table of its non-signer accounts", () => {
    expect(size(null)).toBeGreaterThan(PACKET_LIMIT);
    const addresses = recorded.accounts
      .filter((account) => !account.signer)
      .map((account) => address(account.pubkey));
    expect(
      size({ address: address("AddressLookupTab1e1111111111111111111111111"), addresses }),
    ).toBeLessThanOrEqual(PACKET_LIMIT);
  });
});
