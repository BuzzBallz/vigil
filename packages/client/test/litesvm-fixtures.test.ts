import { readFileSync } from "node:fs";

import { AccountRole, address, getBase64Encoder } from "@solana/kit";
import type { Address, Instruction, ReadonlyUint8Array } from "@solana/kit";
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
import { HEADER_ONLY_TRADER_LISTS, cashAccounts } from "../src/cash.ts";
import { PROGRAM_ID } from "../src/generated.ts";
import { deriveHedgePhusd } from "../src/pda.ts";
import {
  beginUnwindInstruction,
  borrowInstruction,
  endUnwindInstruction,
  liquidateInstruction,
  rebalanceHedgeInstruction,
  repayInstruction,
  setComputeUnitLimit,
  viewCollateralInstruction,
  withdrawFromHedgeInstruction,
  withdrawFromTradeInstruction,
} from "../src/instructions.ts";
import type { CashAccounts, TraderLists } from "../src/instructions.ts";
import { decodeViewCollateral } from "../src/view-collateral.ts";

interface FixtureAccount {
  readonly index: number;
  readonly name: string;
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
const hex = (data: ReadonlyUint8Array | undefined): string =>
  Buffer.from(data ?? []).toString("hex");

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

describe("LiteSVM fixtures: borrower calls", () => {
  const instructionOf = (step: string): FixtureInstruction => {
    const found = fixture.calls
      .find((call) => call.step.startsWith(step))
      ?.instructions.find((candidate) => candidate.program_id === PROGRAM_ID);
    if (!found) throw new Error(`no ${step} in the fixture`);
    return found;
  };
  const pubkeys = (instruction: FixtureInstruction): Address[] =>
    instruction.accounts.map((account) => address(account.pubkey));

  const split = (
    instruction: FixtureInstruction,
  ): {
    accounts: CashAccounts;
    positions: { asset: Address; mint: Address }[];
    lists: TraderLists;
  } => {
    const k = pubkeys(instruction);
    const at = (index: number): Address => {
      const found = k[index];
      if (!found) throw new Error(`fixture lacks account ${String(index)}`);
      return found;
    };
    const rest = instruction.accounts.slice(25);
    const named = (prefix: string): Address[] =>
      rest.filter((a) => a.name.startsWith(prefix)).map((a) => address(a.pubkey));
    const pairs = rest.filter((a) => a.name.startsWith("position["));
    const positions = [];
    for (let i = 0; i < pairs.length; i += 2) {
      positions.push({
        asset: address(pairs[i]?.pubkey ?? ""),
        mint: address(pairs[i + 1]?.pubkey ?? ""),
      });
    }
    return {
      accounts: {
        owner: at(0),
        pool: at(1),
        marginAccount: at(2),
        allowed: at(3),
        tradeAuthority: at(4),
        ownerUsdc: at(5),
        cash: {
          usdcMint: at(6),
          phusdMint: at(7),
          usdcVault: at(8),
          phusdTransit: at(9),
          tradePhusd: at(10),
          tradeTrader: at(11),
          emberProgram: at(12),
          emberState: at(13),
          emberVault: at(14),
          phoenixProgram: at(15),
          phoenixLogAuthority: at(16),
          phoenixGlobalConfig: at(17),
          phoenixGlobalVault: at(18),
          perpAssetMap: at(19),
          withdrawQueue: at(20),
          tokenProgram: at(21),
        },
        calendar: at(22),
        hedgeTrader: at(23),
        hawkeyeProgram: at(24),
      },
      positions,
      lists: {
        globalTraderIndex: named("global_trader_index"),
        activeTraderBuffer: named("active_trader_buffer"),
      },
    };
  };

  const expectSameCall = (built: Instruction, expected: FixtureInstruction): void => {
    expect(hex(built.data)).toBe(expected.data_hex);
    expect(
      (built.accounts ?? []).map((account) => [
        account.address,
        account.role === AccountRole.WRITABLE || account.role === AccountRole.WRITABLE_SIGNER,
        account.role === AccountRole.READONLY_SIGNER ||
          account.role === AccountRole.WRITABLE_SIGNER,
      ]),
    ).toEqual(
      expected.accounts.map((account) => [account.pubkey, account.writable, account.signer]),
    );
  };

  it("builds borrow", () => {
    const call = instructionOf("borrow");
    const { accounts, positions, lists } = split(call);
    expectSameCall(borrowInstruction(accounts, 11_500_000_000n, positions, lists), call);
  });

  it("builds withdraw_from_trade", () => {
    const call = instructionOf("withdraw_from_trade");
    const { accounts, positions, lists } = split(call);
    expectSameCall(withdrawFromTradeInstruction(accounts, 100_000_000n, positions, lists), call);
  });

  it("builds repay from the wallet and from the trading account", () => {
    const wallet = instructionOf("repay from the wallet");
    expectSameCall(repayInstruction(split(wallet).accounts, 100_000_000n, null), wallet);
    const trade = instructionOf("repay from the trading account");
    const { accounts, lists } = split(trade);
    expectSameCall(repayInstruction(accounts, 50_000_000n, lists), trade);
  });

  it("derives the cash path from the decoded pool and margin account", () => {
    const call = instructionOf("borrow");
    const { accounts, lists } = split(call);
    const k = pubkeys(call);
    const derived = cashAccounts({
      owner: accounts.owner,
      poolAddress: accounts.pool,
      pool: decodePool(snapshotAccount("after deposit", "pool")),
      marginAddress: accounts.marginAccount,
      margin: decodeMarginAccount(snapshotAccount("after deposit", "margin_account")),
      allowed: accounts.allowed,
      tradeAuthority: accounts.tradeAuthority,
      calendar: accounts.calendar,
      ownerUsdc: accounts.ownerUsdc,
    });
    expect(derived).toEqual(accounts);
    expect(HEADER_ONLY_TRADER_LISTS).toEqual(lists);
    expect(k).toHaveLength(29);
  });

  it("builds rebalance_hedge", async () => {
    const call = instructionOf("rebalance_hedge");
    const k = pubkeys(call);
    const at = (index: number): Address => {
      const found = k[index];
      if (!found) throw new Error(`fixture lacks account ${String(index)}`);
      return found;
    };
    const borrow = split(instructionOf("borrow"));
    const asset = decodeAsset(snapshotAccount("after rebalance_hedge", "asset"));
    expect(asset.perp.orderbook).toBe(at(8));
    expect(asset.perp.splineCollection).toBe(at(9));
    const hedgePhusd = await deriveHedgePhusd(address(PROGRAM_ID), at(2));
    expect(hedgePhusd.address).toBe(at(7));
    expectSameCall(
      rebalanceHedgeInstruction(
        {
          caller: at(0),
          pool: at(1),
          marginAccount: at(2),
          asset: at(3),
          mint: at(4),
          hedgeAuthority: at(5),
          hedgeTrader: at(6),
          hedgePhusd: at(7),
          orderbook: at(8),
          splineCollection: at(9),
          callerUsdc: at(10),
          cash: borrow.accounts.cash,
          calendar: at(27),
          hawkeyeProgram: at(28),
        },
        borrow.positions,
        borrow.lists,
      ),
      call,
    );
  });

  it("builds liquidate", () => {
    const call = instructionOf("liquidate");
    const k = pubkeys(call);
    const at = (index: number): Address => {
      const found = k[index];
      if (!found) throw new Error(`fixture lacks account ${String(index)}`);
      return found;
    };
    const borrow = split(instructionOf("borrow"));
    expectSameCall(
      liquidateInstruction(
        {
          liquidator: at(0),
          pool: at(1),
          marginAccount: at(2),
          asset: at(3),
          mint: at(4),
          escrow: at(5),
          collateralTokenProgram: at(6),
          liquidatorCollateral: at(7),
          liquidatorUsdc: at(8),
          usdcMint: at(9),
          usdcVault: at(10),
          perpAssetMap: at(12),
          phoenixGlobalConfig: at(13),
          calendar: at(15),
          hedgeTrader: at(16),
          hawkeyeProgram: at(17),
        },
        1_000_000_000n,
        borrow.positions,
        borrow.lists,
      ),
      call,
    );
  });

  const byName = (name: string): FixtureInstruction => {
    const found = fixture.calls
      .flatMap((call) => call.instructions)
      .find((candidate) => candidate.instruction === name);
    if (!found) throw new Error(`no ${name} in the fixture`);
    return found;
  };
  const atOf =
    (call: FixtureInstruction) =>
    (index: number): Address => {
      const found = call.accounts[index]?.pubkey;
      if (!found) throw new Error(`fixture lacks account ${String(index)}`);
      return address(found);
    };

  it("builds begin_unwind and end_unwind", () => {
    const begin = byName("begin_unwind");
    const b = atOf(begin);
    expectSameCall(
      beginUnwindInstruction(
        {
          owner: b(0),
          pool: b(1),
          marginAccount: b(2),
          asset: b(3),
          mint: b(4),
          destination: b(5),
          escrow: b(6),
          collateralTokenProgram: b(7),
          perpAssetMap: b(8),
          phoenixGlobalConfig: b(9),
          calendar: b(11),
          hedgeTrader: b(12),
          hawkeyeProgram: b(13),
        },
        2_000_000_000n,
      ),
      begin,
    );
    const end = byName("end_unwind");
    const e = atOf(end);
    const { positions, lists } = split(instructionOf("borrow"));
    expectSameCall(
      endUnwindInstruction(
        {
          pool: e(0),
          marginAccount: e(1),
          perpAssetMap: e(2),
          phoenixGlobalConfig: e(3),
          calendar: e(5),
          hedgeTrader: e(6),
          hawkeyeProgram: e(7),
        },
        positions,
        lists,
      ),
      end,
    );
  });

  it("builds withdraw_from_hedge", () => {
    const call = byName("withdraw_from_hedge");
    const at = atOf(call);
    const { accounts, lists } = split(instructionOf("borrow"));
    expectSameCall(
      withdrawFromHedgeInstruction(
        {
          caller: at(0),
          pool: at(1),
          marginAccount: at(2),
          asset: at(3),
          mint: at(4),
          hedgeAuthority: at(5),
          hedgeTrader: at(6),
          hedgePhusd: at(7),
          orderbook: at(8),
          splineCollection: at(9),
          callerUsdc: at(10),
          cash: accounts.cash,
          calendar: at(27),
          hawkeyeProgram: at(28),
        },
        lists,
      ),
      call,
    );
  });
});
