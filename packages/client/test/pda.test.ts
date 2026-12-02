import { address } from "@solana/kit";
import { describe, expect, it } from "vitest";

import vectors from "../../../scripts/g0-mainnet/pda-vectors.json" with { type: "json" };
import {
  deriveAddresses,
  deriveAllowed,
  deriveAsset,
  deriveCalendar,
  deriveEscrow,
  deriveLenderPosition,
  deriveMarginAccount,
  derivePool,
} from "../src/pda.ts";
import { key } from "./helpers.ts";

describe("addresses of scripts/g0-mainnet", () => {
  it("match pda-vectors.json", async () => {
    for (const v of vectors.vectors) {
      const derived = await deriveAddresses(
        address(v.programId),
        address(v.usdcMint),
        address(v.owner),
      );
      expect(derived.pool).toEqual(v.pool);
      expect(await derivePool(address(v.programId), address(v.usdcMint))).toEqual(v.pool);
      expect(
        await deriveMarginAccount(address(v.programId), derived.pool.address, address(v.owner)),
      ).toEqual(v.marginAccount);
      expect(derived.marginAccount).toEqual(v.marginAccount);
      expect(derived.tradeAuthority).toEqual(v.tradeAuthority);
      expect(derived.hedgeAuthority).toEqual(v.hedgeAuthority);
      expect(derived.tradeTrader).toEqual(v.tradeTrader);
      expect(derived.hedgeTrader).toEqual(v.hedgeTrader);
    }
  });
});

// The literals of tests/collateral_pda_vectors.rs: mainnet USDC pool, the spike's program id,
// owner [2; 32].
describe("seeds added with the collateral side", () => {
  const program = address("BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY");
  const usdc = address("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v");
  const spyx = address("XsoCS1TfEyfFhfvj8EtZ528L3CaKBDBRqRapnBbDF2W");
  const jitosol = address("J1toso1uCk3RLmjorhTtrVwY9HJ7X8V9yYac6Y7kGCPn");
  const owner = key(2);

  it("match the Rust vectors", async () => {
    const { pool, marginAccount } = await deriveAddresses(program, usdc, owner);
    const at = (a: string, bump: number): { address: string; bump: number } => ({
      address: a,
      bump,
    });
    expect(await deriveAsset(program, pool.address, spyx)).toEqual(
      at("DMBUk2Fci1onEUPfuCvejMKMbQQiLeeghRChrEwTCWno", 255),
    );
    expect(await deriveAsset(program, pool.address, jitosol)).toEqual(
      at("4HiKdCJc6miKv7dsaYwNdTBfncFSJYoHioKkVQLbNemx", 252),
    );
    expect(await deriveCalendar(program, pool.address)).toEqual(
      at("4MznYgGcjTrLCy1NCwUw9x4wNdeoaUMXneJ4YU4gyeoB", 249),
    );
    expect(await deriveEscrow(program, marginAccount.address, spyx)).toEqual(
      at("6qDypMhsuPbrv4pPsAKWkxef7miHiGrfK1cm49ozVbkX", 253),
    );
    expect(await deriveEscrow(program, marginAccount.address, jitosol)).toEqual(
      at("2jxWiAv2QrYsqygGeZceRwXh1cYgjeMLD8KPht9y4EtZ", 254),
    );
    expect(await deriveAllowed(program, pool.address, owner)).toEqual(
      at("BXzoFUwjiuRu57Q1GEsV2tTPAFvQrrgBszcMiy4ZLqtb", 255),
    );
  });

  // No Rust vector exists for ["lender", pool, owner] yet: this only checks it is its own seed.
  it("derives a lender position apart from the allowlist entry", async () => {
    const { pool } = await deriveAddresses(program, usdc, owner);
    const lender = await deriveLenderPosition(program, pool.address, owner);
    expect(lender.address).not.toBe((await deriveAllowed(program, pool.address, owner)).address);
    expect(await deriveLenderPosition(program, pool.address, key(3))).not.toEqual(lender);
  });
});
