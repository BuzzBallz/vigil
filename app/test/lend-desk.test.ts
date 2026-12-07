import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";

import { address, getBase64Encoder } from "@solana/kit";
import { decodePool } from "@vigil/client";

import { lenderAccounts } from "../lib/chain.ts";
import { lendGates, poolFigures } from "../lib/lend-desk.ts";
import type { LendDeskState, LenderRead } from "../lib/lend-desk.ts";

interface Fixture {
  readonly owner: string;
  readonly accounts: { readonly pool: { readonly address: string; readonly dataBase64: string } };
}

/** The pool as mainnet held it on 7 Dec 2026, after the exit: guarded, capped at 12 USDC, empty. */
const fixture = JSON.parse(
  readFileSync(new URL("./fixtures/mainnet-transactions-20261207.json", import.meta.url), "utf8"),
) as Fixture;
const pool = decodePool(
  Uint8Array.from(getBase64Encoder().encode(fixture.accounts.pool.dataBase64)),
);
const owner = address(fixture.owner);

async function state(
  lender: Partial<Omit<LenderRead, "accounts">> | null,
  change: Partial<typeof pool> = {},
): Promise<LendDeskState> {
  const held = { ...pool, ...change };
  return {
    pool: held,
    figures: poolFigures(held),
    lender:
      lender === null
        ? null
        : {
            accounts: await lenderAccounts(owner, address(fixture.accounts.pool.address), held),
            shares: 0n,
            worth: 0n,
            walletUsdc: 14_867_764n,
            allowlisted: true,
            ...lender,
          },
  };
}

void describe("the pool's figures", () => {
  void it("are the pool account's own, in the units the page shows", () => {
    assert.deepEqual(poolFigures(pool), {
      utilisationBps: 0,
      borrowRateBps: 200,
      headroom: 11_999_996n,
      cash: 255n,
      cap: 12_000_000n,
      guarded: true,
      depositsPaused: false,
    });
  });
});

void describe("why a lend or a redeem cannot run", () => {
  void it("asks for a wallet first", async () => {
    const gates = lendGates(await state(null));
    assert.equal(gates.lend, "Connect a wallet to lend or redeem.");
    assert.equal(gates.redeem, "Connect a wallet to lend or redeem.");
  });

  void it("lets an allowed wallet lend and says it holds nothing to redeem", async () => {
    const gates = lendGates(await state({}));
    assert.equal(gates.lend, null);
    assert.equal(gates.redeem, "You hold no share of the pool.");
  });

  void it("stops a wallet off the allowlist from lending, never from redeeming", async () => {
    const gates = lendGates(await state({ allowlisted: false, shares: 1_000_000n }));
    assert.match(gates.lend ?? "", /not on the pool's allowlist/);
    assert.equal(gates.redeem, null);
  });

  void it("ignores the allowlist once the pool is no longer guarded", async () => {
    const gates = lendGates(await state({ allowlisted: false }, { guarded: false }));
    assert.equal(gates.lend, null);
  });

  void it("reports paused deposits and a wallet with no USDC account", async () => {
    assert.equal(
      lendGates(await state({ shares: 1n }, { depositsPaused: true })).lend,
      "Deposits are paused on the pool.",
    );
    const none = lendGates(await state({ walletUsdc: null, shares: 1n }));
    assert.match(none.lend ?? "", /no USDC token account/);
    assert.match(none.redeem ?? "", /no USDC token account/);
  });
});
