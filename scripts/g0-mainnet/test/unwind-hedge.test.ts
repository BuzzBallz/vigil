/**
 * The hedge account's cash: flatness and the event, pinned to the fixture's
 * `hedge_cash` flow; the transaction with Vigil's table; and the `hedge-cash`
 * command over a fake chain (flat with a debt, flat with none, not flat,
 * nothing to withdraw, program not deployed, a key that is not the owner's,
 * and the `--send` path with a throwaway key). Offline.
 */

import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { getAddressEncoder, getBase58Decoder } from "@solana/kit";
import type { Address } from "@solana/kit";
import { afterAll, describe, expect, it } from "vitest";

import { base64ToBytes, bytesToBase64, hexToBytes } from "../src/bytes.ts";
import { MAINNET_GENESIS_HASH, MAINNET_USDC_MINT } from "../src/constants.ts";
import { KeypairError, SimulationError } from "../src/errors.ts";
import { readKeyPairSigner } from "../src/keypair.ts";
import { createSilentLogger } from "../src/logger.ts";
import { createSolanaRpc } from "../src/rpc.ts";
import type { ChainWriter } from "../src/unwind/chain.ts";
import {
  HedgeNotFlatError,
  NothingToWithdrawError,
  ProgramNotDeployedError,
  UnwindRefusal,
} from "../src/unwind/errors.ts";
import { runHedgeCash } from "../src/unwind/hedge-flow.ts";
import type { HedgeCashDeps, HedgeCashReceipt } from "../src/unwind/hedge-flow.ts";
import {
  composeHedgeCash,
  decodeHedgeActivity,
  decodeHedgeCashWithdrawn,
  findHedgeCashWithdrawn,
  openItems,
  tableGaps,
} from "../src/unwind/hedge.ts";
import { TSLAX_MINT } from "../src/unwind/ids.ts";
import { withdrawFromHedge } from "../src/unwind/instructions.ts";
import { measure } from "../src/unwind/compose.ts";
import { compileFor } from "../src/unwind/lut-flow.ts";
import { encodeTraderAccount, syntheticAddress } from "./helpers.ts";
import { call, fixtureOwner, snapshotAccount } from "./unwind-fixture.ts";
import { deriveOwnerKeys } from "../src/unwind/keys.ts";
import { fixtureNetwork } from "./unwind-fixture.ts";
import {
  LIFETIME,
  PLACEHOLDER_OWNER,
  readCanned,
  scene,
  VIGIL_PROGRAM_ID,
} from "./unwind-setup.ts";
import {
  account,
  deployedWorld,
  failingWriter,
  marginData,
  simulation,
  throwawayKey,
} from "./unwind-world.ts";
import type { World } from "./unwind-world.ts";

const logger = createSilentLogger();
const noSleep = (): Promise<void> => Promise.resolve();
const directory = mkdtempSync(join(tmpdir(), "unwind-hedge-test-"));
afterAll(() => {
  rmSync(directory, { recursive: true, force: true });
});

const HEDGE_SNAPSHOT = "hedge trader account (Phoenix)";

describe("flatness, pinned to the fixture's hedge trader account", () => {
  it("before withdraw_from_hedge: flat, 2,733,766,900 quote lots of cash", () => {
    const activity = decodeHedgeActivity(
      snapshotAccount("hedge_cash", "before withdraw_from_hedge", HEDGE_SNAPSHOT),
    );
    expect(activity).toEqual({
      quoteLotCollateral: 2_733_766_900n,
      perpEntries: [],
      hot: false,
      flat: true,
    });
    expect(openItems(activity)).toEqual([]);
  });

  it("after it: flat and empty", () => {
    const activity = decodeHedgeActivity(
      snapshotAccount("hedge_cash", "after withdraw_from_hedge", HEDGE_SNAPSHOT),
    );
    expect(activity.quoteLotCollateral).toBe(0n);
    expect(activity.flat).toBe(true);
  });

  it("control: after a keeper's hedge, a short of 5,851 lots on perp 2 is open", () => {
    const activity = decodeHedgeActivity(
      snapshotAccount("borrower_and_weekend_hedge", "after rebalance_hedge", HEDGE_SNAPSHOT),
    );
    expect(activity.flat).toBe(false);
    expect(openItems(activity)).toEqual(["perp asset 2: -5851 base lots (short)"]);
  });

  it("a resting order alone (HOT set) is not flat either", () => {
    const data = snapshotAccount("hedge_cash", "before withdraw_from_hedge", HEDGE_SNAPSHOT);
    data[96] = (data[96] ?? 0) | 1;
    const activity = decodeHedgeActivity(data);
    expect(activity.flat).toBe(false);
    expect(openItems(activity)).toEqual(["an order rests (the HOT capability is set)"]);
  });
});

describe("the HedgeCashWithdrawn event", () => {
  const fixtureCall = call("hedge_cash", "withdraw_from_hedge");
  const eventBytes = base64ToBytes(
    (fixtureCall as unknown as { events_base64: string[] }).events_base64[0] ?? "",
  );

  it("decodes the fixture's: 2,733,766,900 withdrawn, nothing to the debt, all to the owner", async () => {
    const keys = await deriveOwnerKeys(fixtureNetwork, fixtureOwner);
    expect(decodeHedgeCashWithdrawn(eventBytes)).toEqual({
      marginAccount: keys.marginAccount,
      withdrawn: 2_733_766_900n,
      repaid: 0n,
      toOwner: 2_733_766_900n,
      debtAfter: 0n,
    });
  });

  it("is read only at Vigil's top level, for this margin account", async () => {
    const keys = await deriveOwnerKeys(fixtureNetwork, fixtureOwner);
    const line = `Program data: ${bytesToBase64(eventBytes)}`;
    const vigil = fixtureNetwork.programId;
    const logs = [
      `Program ${vigil} invoke [1]`,
      "Program EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih invoke [2]",
      line, // inside Phoenix: ignored
      "Program EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih success",
      line,
      `Program ${vigil} success`,
    ];
    expect(findHedgeCashWithdrawn(logs, vigil, keys.marginAccount)?.withdrawn).toBe(2_733_766_900n);
    expect(
      findHedgeCashWithdrawn(
        logs.filter((l, i) => i !== 4),
        vigil,
        keys.marginAccount,
      ),
    ).toBeNull();
    expect(findHedgeCashWithdrawn(logs, vigil, syntheticAddress(9))).toBeNull();
    expect(decodeHedgeCashWithdrawn(eventBytes.subarray(0, 40))).toBeNull();
  });
});

describe("the transaction and Vigil's table", () => {
  it("the 37-address table already covers every account of withdraw_from_hedge", async () => {
    const s = await scene();
    const withdraw = withdrawFromHedge(s.network, s.keys, {
      asset: s.position.asset,
      mint: s.position.mint,
      orderbook: s.position.orderbook,
      splineCollection: s.position.splineCollection,
      ownerUsdc: s.ownerUsdc,
    });
    expect(tableGaps(withdraw, s.vigilTableAddresses)).toEqual([]);
    const composed = composeHedgeCash({
      network: s.network,
      keys: s.keys,
      args: {
        asset: s.position.asset,
        mint: s.position.mint,
        orderbook: s.position.orderbook,
        splineCollection: s.position.splineCollection,
        ownerUsdc: s.ownerUsdc,
      },
      createOwnerUsdc: null,
      vigilLookupTable: s.vigilTable,
      lookupTableAddresses: s.vigilTableAddresses,
      computeUnitLimit: 400_000,
      lifetime: LIFETIME,
    });
    expect(composed.labels).toEqual([
      "ComputeBudget SetComputeUnitLimit(400000)",
      "vigil withdraw_from_hedge()",
    ]);
    expect(composed.metrics).toMatchObject({
      lockedAccounts: 34,
      staticAccounts: 3,
      sizeBytes: 316,
    });
    // Without the table every account is a 32-byte static key: 11 bytes over the 1,232 limit.
    expect(measure(compileFor(s.keys.owner, LIFETIME, [...composed.instructions])).sizeBytes).toBe(
      1243,
    );
  });

  it("refuses a table that lacks one of its accounts, naming the command that extends it", async () => {
    const s = await scene();
    expect(() =>
      composeHedgeCash({
        network: s.network,
        keys: s.keys,
        args: {
          asset: s.position.asset,
          mint: s.position.mint,
          orderbook: s.position.orderbook,
          splineCollection: s.position.splineCollection,
          ownerUsdc: s.ownerUsdc,
        },
        createOwnerUsdc: null,
        vigilLookupTable: s.vigilTable,
        lookupTableAddresses: s.vigilTableAddresses.filter((a) => a !== s.keys.hedgePhusd),
        computeUnitLimit: 400_000,
        lifetime: LIFETIME,
      }),
    ).toThrow(UnwindRefusal);
  });
});

// ---------------------------------------------------------------- the command

const encoder = getAddressEncoder();

function hedgeTrader(authority: Address, collateral: bigint, short = 0n, hot = false): Uint8Array {
  const data = encodeTraderAccount({
    key: syntheticAddress(0x55),
    authority,
    quoteLotCollateral: collateral,
    capabilityFlags: 0x3e | (hot ? 1 : 0),
  });
  const view = new DataView(data.buffer);
  view.setBigUint64(232, 128n, true); // capacity
  if (short !== 0n) {
    view.setBigUint64(224, 1n, true);
    view.setBigUint64(240, 2n, true); // perp asset 2
    view.setBigInt64(248, short, true);
  }
  return data;
}

function eventLog(margin: Address, withdrawn: bigint, repaid: bigint, debtAfter: bigint): string[] {
  const data = new Uint8Array(72);
  data.set(hexToBytes("16f00336772de6a7"), 0);
  data.set(encoder.encode(margin), 8);
  const view = new DataView(data.buffer);
  view.setBigUint64(40, withdrawn, true);
  view.setBigUint64(48, repaid, true);
  view.setBigUint64(56, withdrawn - repaid, true);
  view.setBigUint64(64, debtAfter, true);
  return [
    `Program ${VIGIL_PROGRAM_ID} invoke [1]`,
    "Program log: Instruction: WithdrawFromHedge",
    `Program data: ${bytesToBase64(data)}`,
    `Program ${VIGIL_PROGRAM_ID} success`,
  ];
}

async function hedgeWorld(
  owner: Address,
  opts: {
    debt: bigint;
    collateral: bigint;
    short?: bigint;
    hot?: boolean;
    positions?: { mint: Address; amount: bigint }[];
    fail?: unknown;
  },
): Promise<{ world: World; marginAccount: Address; hedgeTraderAddress: Address }> {
  const keys = await deriveOwnerKeys(
    { programId: VIGIL_PROGRAM_ID, usdcMint: MAINNET_USDC_MINT },
    owner,
  );
  const repaid = opts.debt < opts.collateral ? opts.debt : opts.collateral;
  const { world } = await deployedWorld(owner, {
    debt: opts.debt,
    ...(opts.positions === undefined ? {} : { positions: opts.positions }),
    hedgeTrader: hedgeTrader(
      keys.hedgeAuthority,
      opts.collateral,
      opts.short ?? 0n,
      opts.hot ?? false,
    ),
    simulate: () =>
      opts.fail === undefined
        ? simulation({
            logs: eventLog(keys.marginAccount, opts.collateral, repaid, opts.debt - repaid),
            accounts: [null, null],
            unitsConsumed: 130_000,
          })
        : simulation({ err: opts.fail, logs: [] }),
  });
  return { world, marginAccount: keys.marginAccount, hedgeTraderAddress: keys.hedgeTrader };
}

function hedgeDeps(
  world: World,
  lines: string[],
  extra: Partial<HedgeCashDeps> = {},
): HedgeCashDeps {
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
    now: () => new Date("2026-12-03T12:00:00Z"),
    ...extra,
  };
}

const options = (owner: Address, send = false): Parameters<typeof runHedgeCash>[0] => ({
  programId: VIGIL_PROGRAM_ID,
  usdcMint: MAINNET_USDC_MINT,
  owner,
  mint: TSLAX_MINT,
  lookupTable: syntheticAddress(0x77),
  send,
});

describe("hedge-cash, dry run", () => {
  it("flat with a debt: the debt first, the rest to the owner", async () => {
    const { world } = await hedgeWorld(PLACEHOLDER_OWNER, {
      debt: 10_000_000n,
      collateral: 2_733_766_900n,
    });
    const lines: string[] = [];
    expect(await runHedgeCash(options(PLACEHOLDER_OWNER), hedgeDeps(world, lines))).toBe(0);
    const text = lines.join("\n");
    expect(text).toContain("Phoenix lets out                  : 2733.766900 USDC");
    expect(text).toContain("to the debt                       : 10.000000 USDC");
    expect(text).toContain("to the owner's USDC account       : 2723.766900 USDC");
    expect(text).toContain("debt after                        : 0.000000 USDC");
    expect(text).toContain("DRY RUN");
    expect(world.simulated).toHaveLength(3); // view_health, then the withdrawal twice
  });

  it("flat with no debt and no position left (after a full exit): everything to the owner", async () => {
    const { world } = await hedgeWorld(PLACEHOLDER_OWNER, {
      debt: 0n,
      collateral: 500_000n,
      positions: [],
    });
    const lines: string[] = [];
    expect(await runHedgeCash(options(PLACEHOLDER_OWNER), hedgeDeps(world, lines))).toBe(0);
    const text = lines.join("\n");
    expect(text).toContain("to the debt                       : 0.000000 USDC");
    expect(text).toContain("to the owner's USDC account       : 0.500000 USDC");
  });

  it("not flat: refused, saying what is open, before any simulation", async () => {
    const { world } = await hedgeWorld(PLACEHOLDER_OWNER, {
      debt: 10_000_000n,
      collateral: 1_000_000n,
      short: -7_422n,
    });
    const run = runHedgeCash(options(PLACEHOLDER_OWNER), hedgeDeps(world, []));
    await expect(run).rejects.toBeInstanceOf(HedgeNotFlatError);
    await expect(run).rejects.toThrow(/perp asset 2: -7422 base lots \(short\)/);
    const hot = await hedgeWorld(PLACEHOLDER_OWNER, {
      debt: 0n,
      collateral: 1_000_000n,
      hot: true,
    });
    await expect(
      runHedgeCash(options(PLACEHOLDER_OWNER), hedgeDeps(hot.world, [])),
    ).rejects.toThrow(/HOT/);
    expect(world.simulated).toEqual([]);
  });

  it("nothing to withdraw: no cash, or Phoenix lets nothing out (6021)", async () => {
    const empty = await hedgeWorld(PLACEHOLDER_OWNER, { debt: 0n, collateral: 0n });
    await expect(
      runHedgeCash(options(PLACEHOLDER_OWNER), hedgeDeps(empty.world, [])),
    ).rejects.toBeInstanceOf(NothingToWithdrawError);
    const locked = await hedgeWorld(PLACEHOLDER_OWNER, {
      debt: 0n,
      collateral: 1_000n,
      // The owner has no USDC account in this world: its creation is instruction 1.
      fail: { InstructionError: [2, { Custom: 6021 }] },
    });
    const run = runHedgeCash(options(PLACEHOLDER_OWNER), hedgeDeps(locked.world, []));
    await expect(run).rejects.toBeInstanceOf(SimulationError);
    await expect(run).rejects.toThrow(/nothing to withdraw/);
  });

  it("program not deployed: stops at the check", async () => {
    const canned = readCanned("rpc-program-not-deployed.json") as { result: unknown };
    const rpc = createSolanaRpc({
      url: "https://rpc.invalid",
      logger,
      sleep: noSleep,
      fetch: (_url, init) => {
        const body = JSON.parse(typeof init.body === "string" ? init.body : "{}") as {
          id: number;
          method: string;
        };
        const result = body.method === "getGenesisHash" ? MAINNET_GENESIS_HASH : canned.result;
        return Promise.resolve(Response.json({ jsonrpc: "2.0", id: body.id, result }));
      },
    });
    const lines: string[] = [];
    await expect(
      runHedgeCash(
        options(PLACEHOLDER_OWNER),
        hedgeDeps({ rpc, accounts: new Map(), simulated: [] }, lines),
      ),
    ).rejects.toBeInstanceOf(ProgramNotDeployedError);
    expect(lines).toEqual([]);
  });
});

describe("hedge-cash --send with a throwaway key", () => {
  it("signs as the owner, sends once, reads back and writes the receipt", async () => {
    const key = await throwawayKey(directory, "hedge-owner.json");
    const { world, marginAccount, hedgeTraderAddress } = await hedgeWorld(key.address, {
      debt: 10_000_000n,
      collateral: 2_733_766_900n,
    });
    const keys = await deriveOwnerKeys(
      { programId: VIGIL_PROGRAM_ID, usdcMint: MAINNET_USDC_MINT },
      key.address,
    );
    const sent: string[] = [];
    const receipts: HedgeCashReceipt[] = [];
    const writer: ChainWriter = {
      getSlot: () => Promise.resolve(1n),
      sendTransaction: (wire) => {
        sent.push(wire);
        world.accounts.set(
          hedgeTraderAddress,
          account(
            "EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih" as Address,
            hedgeTrader(keys.hedgeAuthority, 0n),
          ),
        );
        world.accounts.set(
          marginAccount,
          account(VIGIL_PROGRAM_ID, marginData(keys, [{ mint: TSLAX_MINT, amount: 6_000_000n }])),
        );
        return Promise.resolve(getBase58Decoder().decode(base64ToBytes(wire).subarray(1, 65)));
      },
    };
    const lines: string[] = [];
    const code = await runHedgeCash(
      options(key.address, true),
      hedgeDeps(world, lines, {
        writer,
        loadSigner: () => readKeyPairSigner(key.path, "--keypair", logger),
        saveReceipt: (receipt) => {
          receipts.push(receipt);
          return join(directory, "hedge-receipt.json");
        },
      }),
    );
    expect(lines.join("\n")).not.toContain("NOT CONFIRMED");
    expect(code).toBe(0);
    expect(sent).toHaveLength(1);
    const wire = base64ToBytes(sent[0] ?? "");
    expect(
      await crypto.subtle.verify("Ed25519", key.publicKey, wire.slice(1, 65), wire.slice(65)),
    ).toBe(true);
    expect(receipts[0]).toMatchObject({
      schema: "vigil.hedge-cash-receipt/1",
      owner: key.address,
      debtBefore: "10000000",
      simulated: { withdrawn: "2733766900", repaid: "10000000", toOwner: "2723766900" },
      after: { hedgeCollateralQuoteLots: "0" },
    });
  });

  it("refuses a key that is not the owner's, before anything is sent", async () => {
    const key = await throwawayKey(directory, "hedge-owner-2.json");
    const other = await throwawayKey(directory, "hedge-stranger.json");
    const { world } = await hedgeWorld(key.address, { debt: 0n, collateral: 1_000_000n });
    const sent: string[] = [];
    await expect(
      runHedgeCash(
        options(key.address, true),
        hedgeDeps(world, [], {
          writer: {
            getSlot: () => Promise.resolve(1n),
            sendTransaction: (wire) => {
              sent.push(wire);
              return Promise.resolve("x");
            },
          },
          loadSigner: () => readKeyPairSigner(other.path, "--keypair", logger),
        }),
      ),
    ).rejects.toBeInstanceOf(KeypairError);
    expect(sent).toEqual([]);
  });
});
