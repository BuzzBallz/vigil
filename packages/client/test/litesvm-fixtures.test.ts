import { readFileSync } from "node:fs";

import { address, getBase64Encoder } from "@solana/kit";
import type { ReadonlyUint8Array } from "@solana/kit";
import { describe, expect, it } from "vitest";

import {
  ASSET_LEN,
  LENDER_POSITION_LEN,
  MARGIN_ACCOUNT_LEN,
  POOL_LEN,
  decodeAsset,
  decodeLenderPosition,
  decodeMarginAccount,
  decodePool,
} from "../src/accounts.ts";
import { PROGRAM_ID } from "../src/generated.ts";
import { setComputeUnitLimit, viewCollateralInstruction } from "../src/instructions.ts";
import { decodeViewCollateral } from "../src/view-collateral.ts";

interface FixtureAccount {
  readonly index: number;
  readonly pubkey: string;
  readonly signer: boolean;
  readonly writable: boolean;
}
interface FixtureInstruction {
  readonly accounts: readonly FixtureAccount[];
  readonly data_hex: string;
  readonly instruction: string;
  readonly program_id: string;
}
interface Fixture {
  readonly program_id: string;
  readonly calls: readonly {
    readonly step: string;
    readonly instructions: readonly FixtureInstruction[];
    readonly return_data_base64?: string;
  }[];
  readonly snapshots: readonly {
    readonly step: string;
    readonly accounts: readonly { readonly name: string; readonly data_base64: string }[];
  }[];
}

const fixture = JSON.parse(
  readFileSync(
    new URL("../../../docs/contracts/fixtures/litesvm-flow.json", import.meta.url),
    "utf8",
  ),
) as Fixture;

const bytes = (base64: string): ReadonlyUint8Array => getBase64Encoder().encode(base64);
const hex = (data: ReadonlyUint8Array): string => Buffer.from(data).toString("hex");

const snapshotAccount = (step: string, name: string): ReadonlyUint8Array => {
  const found = fixture.snapshots
    .find((snapshot) => snapshot.step === step)
    ?.accounts.find((account) => account.name.startsWith(name));
  if (!found) throw new Error(`no ${name} in snapshot ${step}`);
  return bytes(found.data_base64);
};

describe("LiteSVM fixtures: account snapshots", () => {
  it("uses the program id the client is built for", () => {
    expect(fixture.program_id).toBe(PROGRAM_ID);
  });

  it("decodes every snapshot at the documented length", () => {
    for (const { step } of fixture.snapshots) {
      expect(snapshotAccount(step, "pool")).toHaveLength(POOL_LEN);
      expect(snapshotAccount(step, "margin_account")).toHaveLength(MARGIN_ACCOUNT_LEN);
      expect(snapshotAccount(step, "asset")).toHaveLength(ASSET_LEN);
      expect(snapshotAccount(step, "lender_position")).toHaveLength(LENDER_POSITION_LEN);
      expect(() => decodePool(snapshotAccount(step, "pool"))).not.toThrow();
      expect(() => decodeMarginAccount(snapshotAccount(step, "margin_account"))).not.toThrow();
      expect(() => decodeAsset(snapshotAccount(step, "asset"))).not.toThrow();
      expect(() => decodeLenderPosition(snapshotAccount(step, "lender_position"))).not.toThrow();
    }
  });

  it("shows the borrow in the pool and on the margin account", () => {
    const before = decodeMarginAccount(snapshotAccount("after deposit", "margin_account"));
    const after = decodeMarginAccount(snapshotAccount("after borrow", "margin_account"));
    expect(before.debtShares).toBe(0n);
    expect(after.debtShares).toBeGreaterThan(0n);
    expect(after.positions).toHaveLength(1);
  });
});

describe("LiteSVM fixtures: view_collateral", () => {
  const call = fixture.calls.find((candidate) => candidate.step.startsWith("view_collateral"));

  it("is built with the same bytes and accounts as the program was called with", () => {
    const [budget, view] = call?.instructions ?? [];
    if (!budget || !view) throw new Error("fixture lacks the budget and view instructions");
    const [pool, marginAccount, calendar, perpAssetMap, asset, mint] = view.accounts.map(
      (account) => address(account.pubkey),
    );
    if (!pool || !marginAccount || !calendar || !perpAssetMap || !asset || !mint) {
      throw new Error("fixture lacks an account");
    }
    const built = viewCollateralInstruction({
      pool,
      marginAccount,
      calendar,
      perpAssetMap,
      positions: [{ asset, mint }],
    });
    expect(hex(built.data ?? new Uint8Array())).toBe(view.data_hex);
    expect((built.accounts ?? []).map((account) => account.address)).toEqual(
      view.accounts.map((account) => account.pubkey),
    );
    expect(hex(setComputeUnitLimit(0x061a80).data ?? new Uint8Array())).toBe(budget.data_hex);
  });

  it("decodes the return data of the program", () => {
    const view = decodeViewCollateral(bytes(call?.return_data_base64 ?? ""));
    expect(view.positions).toHaveLength(1);
    expect(view.positions[0]?.mint).toBe("XsDoVfqeBukxuZHWhdvWHBhgEHjGNst4MLodqsJHzoB");
    expect(view.value).toBeGreaterThan(0n);
    expect(view.creditInit).toBeLessThanOrEqual(view.value);
  });
});
