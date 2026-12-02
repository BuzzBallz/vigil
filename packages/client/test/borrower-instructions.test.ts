import { AccountRole } from "@solana/kit";
import type { Instruction, ReadonlyUint8Array } from "@solana/kit";
import { describe, expect, it } from "vitest";

import {
  accrueInstruction,
  depositCollateralInstruction,
  linkPhoenixInstruction,
  openMarginAccountInstruction,
} from "../src/instructions.ts";
import { key } from "./helpers.ts";

const hex = (data: ReadonlyUint8Array | undefined): string =>
  Buffer.from(data ?? []).toString("hex");
const roles = (instruction: Instruction): AccountRole[] =>
  (instruction.accounts ?? []).map((account) => account.role);

describe("open_margin_account", () => {
  const instruction = openMarginAccountInstruction({
    owner: key(1),
    pool: key(2),
    marginAccount: key(3),
    tradeAuthority: key(4),
    hedgeAuthority: key(5),
    phusdMint: key(6),
    tradePhusd: key(7),
    allowed: key(8),
  });

  it("carries only its discriminator", () => {
    expect(hex(instruction.data)).toBe("fb3636e9b47dcb6b");
  });

  it("lists the ten accounts of the interface with the allowlist entry last", () => {
    expect(instruction.accounts?.map((account) => account.address)).toEqual([
      key(1),
      key(2),
      key(3),
      key(4),
      key(5),
      key(6),
      key(7),
      "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA",
      "11111111111111111111111111111111",
      key(8),
    ]);
    expect(roles(instruction)).toEqual([
      AccountRole.WRITABLE_SIGNER,
      AccountRole.READONLY,
      AccountRole.WRITABLE,
      AccountRole.READONLY,
      AccountRole.READONLY,
      AccountRole.READONLY,
      AccountRole.WRITABLE,
      AccountRole.READONLY,
      AccountRole.READONLY,
      AccountRole.READONLY,
    ]);
  });
});

describe("link_phoenix", () => {
  const instruction = linkPhoenixInstruction({
    owner: key(1),
    pool: key(2),
    marginAccount: key(3),
    tradeAuthority: key(4),
    hedgeAuthority: key(5),
    tradeTrader: key(6),
    hedgeTrader: key(7),
  });

  it("signs read-only and writes the margin account and the trade trader only", () => {
    expect(hex(instruction.data)).toBe("725f70de589026a6");
    expect(roles(instruction)).toEqual([
      AccountRole.READONLY_SIGNER,
      AccountRole.READONLY,
      AccountRole.WRITABLE,
      AccountRole.READONLY,
      AccountRole.READONLY,
      AccountRole.WRITABLE,
      AccountRole.READONLY,
      AccountRole.READONLY,
      AccountRole.READONLY,
      AccountRole.READONLY,
    ]);
    expect(instruction.accounts?.slice(7).map((account) => account.address)).toEqual([
      "EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih",
      "GdxfTLSsdSY37G6fZoYtdGDSfgFnbT2EmRpuePZxWShS",
      "2zskx2iyCvb6Stg7RBZkt1f6MrF4dpYtMG3yMvKwqtUZ",
    ]);
  });
});

describe("deposit_collateral", () => {
  const instruction = depositCollateralInstruction(
    {
      owner: key(1),
      pool: key(2),
      marginAccount: key(3),
      allowed: key(4),
      asset: key(5),
      mint: key(6),
      source: key(7),
      escrow: key(8),
      tokenProgram: key(9),
    },
    0x0102n,
  );

  it("encodes the amount as a little-endian u64", () => {
    expect(hex(instruction.data)).toBe("9c838e7492f7a278" + "0201000000000000");
  });

  it("writes the margin account, the asset, the source and the escrow", () => {
    expect(roles(instruction)).toEqual([
      AccountRole.WRITABLE_SIGNER,
      AccountRole.READONLY,
      AccountRole.WRITABLE,
      AccountRole.READONLY,
      AccountRole.WRITABLE,
      AccountRole.READONLY,
      AccountRole.WRITABLE,
      AccountRole.WRITABLE,
      AccountRole.READONLY,
      AccountRole.READONLY,
    ]);
    expect(instruction.accounts?.[8]?.address).toBe(key(9));
  });
});

describe("accrue", () => {
  it("takes a read-only signer and the writable pool", () => {
    const instruction = accrueInstruction(key(1), key(2));
    expect(hex(instruction.data)).toBe("174c8095e5f748e4");
    expect(instruction.accounts?.map((account) => account.role)).toEqual([
      AccountRole.READONLY_SIGNER,
      AccountRole.WRITABLE,
    ]);
  });
});
