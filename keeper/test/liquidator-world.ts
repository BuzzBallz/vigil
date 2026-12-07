/**
 * A scriptable chain for the liquidator's tests: account bytes from the LiteSVM fixture
 * (`docs/contracts/fixtures/litesvm-flow.json`, snapshot "after sweep step C", the state right
 * before the recorded `liquidate`), simulations answered by a function of the call, transactions
 * "sent" into a list. No network.
 */

import { readFileSync } from "node:fs";

import {
  address,
  getAddressDecoder,
  getAddressEncoder,
  getBase64Encoder,
  getSignatureFromTransaction,
} from "@solana/kit";
import type { Address, Blockhash, Signature, Transaction } from "@solana/kit";
import {
  INSTRUCTION_DISCRIMINATORS,
  PROGRAM_ID,
  decodeAsset,
  decodePool,
  deriveAsset,
  deriveAssociatedTokenAccount,
} from "@vigil/client";
import pino from "pino";

import type { Context, DecisionSettings, PoolState } from "../liquidator/account.ts";
import { poolState } from "../liquidator/account.ts";
import type { LandedTransaction, LiquidatorChain, RawAccount } from "../liquidator/chain.ts";
import type { Lifetime, Prepared } from "../liquidator/compose.ts";
import { LIQUIDATED_DISCRIMINATOR } from "../liquidator/events.ts";
import type { LiquidatedEvent } from "../liquidator/events.ts";
import { holdExit } from "../liquidator/exit.ts";
import { ADDRESS_LOOKUP_TABLE_PROGRAM } from "../liquidator/lookup.ts";
import type { AccountSnapshot, SimulationOutcome } from "../liquidator/plan.ts";
import type { ReceiptKind, ReceiptWriter } from "../liquidator/receipts.ts";
import { lookupTableStatus } from "../liquidator/run.ts";
import type { LiquidatorSigner } from "../liquidator/signer.ts";

export const PROGRAM = address(PROGRAM_ID);
export const SPL_TOKEN = address("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
export const TOKEN_2022 = address("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
/** The fixture's keeper, the signer of the recorded `liquidate`. */
export const DESK_KEEPER = address("3yFRoDuMNLCinEv3cS87ZkhcBWNp5CVPSwwDiCmFXVzz");

interface FixtureAccount {
  readonly index: number;
  readonly name: string;
  readonly pubkey: string;
  readonly signer: boolean;
  readonly writable: boolean;
}
export interface FixtureInstruction {
  readonly accounts: readonly FixtureAccount[];
  readonly data_hex: string;
  readonly instruction: string;
  readonly program_id: string;
}
interface Fixture {
  readonly calls: readonly {
    readonly step: string;
    readonly instructions: readonly FixtureInstruction[];
    readonly events_base64: readonly string[];
  }[];
  readonly snapshots: readonly {
    readonly step: string;
    readonly accounts: readonly {
      readonly name: string;
      readonly address: string;
      readonly data_base64: string;
      readonly lamports: number;
      readonly owner: string;
    }[];
  }[];
}

export const fixture = JSON.parse(
  readFileSync(new URL("../../docs/contracts/fixtures/litesvm-flow.json", import.meta.url), "utf8"),
) as Fixture;

export const BEFORE_LIQUIDATE = "after sweep step C";

export function snapshotAccount(
  step: string,
  name: string,
): { readonly address: Address; readonly data: Uint8Array; readonly lamports: bigint } {
  const found = fixture.snapshots
    .find((snapshot) => snapshot.step === step)
    ?.accounts.find((account) => account.name.startsWith(name));
  if (!found) throw new Error(`no ${name} in snapshot ${step}`);
  return {
    address: address(found.address),
    data: Uint8Array.from(getBase64Encoder().encode(found.data_base64)),
    lamports: BigInt(found.lamports),
  };
}

export function recordedCall(stepPrefix: string): Fixture["calls"][number] {
  const call = fixture.calls.find((candidate) => candidate.step.startsWith(stepPrefix));
  if (!call) throw new Error(`no call ${stepPrefix}`);
  return call;
}

const addressEncoder = getAddressEncoder();
const addressDecoder = getAddressDecoder();

/** A synthetic address: 32 identical bytes. */
export const key = (fill: number): Address => addressDecoder.decode(new Uint8Array(32).fill(fill));

/** An SPL Token / Token-2022 base account: mint, owner, amount (165 bytes). */
export function tokenAccountData(mint: Address, owner: Address, amount: bigint): Uint8Array {
  const data = new Uint8Array(165);
  data.set(addressEncoder.encode(mint), 0);
  data.set(addressEncoder.encode(owner), 32);
  new DataView(data.buffer).setBigUint64(64, amount, true);
  data[108] = 1; // initialized
  return data;
}

/** Margin account layout v5: slots start at byte 190, 40 bytes each; debt shares at 510 (u128). */
const SLOTS_OFFSET = 190;
const DEBT_SHARES_OFFSET = 510;

export function withSlot(
  margin: Uint8Array,
  slot: number,
  mint: Address,
  amount: bigint,
): Uint8Array {
  const data = Uint8Array.from(margin);
  const at = SLOTS_OFFSET + slot * 40;
  data.set(addressEncoder.encode(mint), at);
  new DataView(data.buffer).setBigUint64(at + 32, amount, true);
  return data;
}

export function withDebtShares(margin: Uint8Array, shares: bigint): Uint8Array {
  const data = Uint8Array.from(margin);
  const view = new DataView(data.buffer);
  view.setBigUint64(DEBT_SHARES_OFFSET, shares & (2n ** 64n - 1n), true);
  view.setBigUint64(DEBT_SHARES_OFFSET + 8, shares >> 64n, true);
  return data;
}

/** The TSLAx asset account of the fixture, for another mint (asset layout: mint at byte 40). */
export function assetForMint(asset: Uint8Array, mint: Address): Uint8Array {
  const data = Uint8Array.from(asset);
  data.set(addressEncoder.encode(mint), 40);
  return data;
}

/** Encode a `Liquidated` event as the program does: discriminator, then Borsh in field order. */
export function encodeLiquidated(event: LiquidatedEvent): Uint8Array {
  const data = new Uint8Array(209);
  const view = new DataView(data.buffer);
  data.set(LIQUIDATED_DISCRIMINATOR, 0);
  let offset = 8;
  for (const pubkey of [event.marginAccount, event.liquidator, event.mint]) {
    data.set(addressEncoder.encode(pubkey), offset);
    offset += 32;
  }
  for (const value of [event.repay, event.received, event.cap]) {
    view.setBigUint64(offset, value, true);
    offset += 8;
  }
  data[offset] = event.restoresInitial ? 1 : 0;
  offset += 1;
  for (const value of [
    event.seized,
    event.positionAfter,
    event.priceMaint,
    event.multiplier,
    event.debtBefore,
    event.debtAfter,
  ]) {
    view.setBigUint64(offset, value, true);
    offset += 8;
  }
  for (const value of [
    event.maintMarginBefore,
    event.maintMarginAfter,
    event.initialExcessBefore,
    event.initialExcessAfter,
  ]) {
    view.setBigInt64(offset, value, true);
    offset += 8;
  }
  return data;
}

/** The program's seizure: `floor(repay · (10,000 + bonus) · 10^d · 10^12 / (10,000 · P · m))`. */
export function seizure(
  repay: bigint,
  bonusBps: bigint,
  decimals: number,
  price: bigint,
  multiplier: bigint,
): bigint {
  return (
    (repay * (10_000n + bonusBps) * 10n ** BigInt(decimals) * 10n ** 12n) /
    (10_000n * price * multiplier)
  );
}

// ---------------------------------------------------------------- simulation answers

const hex = (value: number): string => `0x${value.toString(16)}`;

export function okOutcome(
  extraLogs: readonly string[] = [],
  accounts: readonly (AccountSnapshot | null)[] = [],
): SimulationOutcome {
  return {
    failure: null,
    logs: [`Program ${PROGRAM} invoke [1]`, ...extraLogs, `Program ${PROGRAM} success`],
    unitsConsumed: 140_096n,
    accounts,
  };
}

export function refusedOutcome(
  index: number,
  code: number,
  extraLogs: readonly string[] = [],
): SimulationOutcome {
  return {
    failure: { instructionIndex: index, code, kind: "Custom" },
    logs: [
      `Program ${PROGRAM} invoke [1]`,
      ...extraLogs,
      `Program ${PROGRAM} failed: custom program error: ${hex(code)}`,
    ],
    unitsConsumed: 90_000n,
    accounts: [],
  };
}

export const eventLine = (event: LiquidatedEvent): string =>
  `Program data: ${Buffer.from(encodeLiquidated(event)).toString("base64")}`;

/** What the fake reads from a prepared transaction's main instruction. */
export type Call =
  | {
      readonly kind: "liquidate";
      readonly repay: bigint;
      readonly asset: Address;
      readonly mint: Address;
      readonly index: number;
      readonly createsAccount: boolean;
    }
  | {
      readonly kind: "rebalance_hedge";
      readonly asset: Address;
      readonly mint: Address;
      readonly index: number;
    };

const same = (a: Uint8Array, b: Uint8Array): boolean =>
  a.length >= b.length && b.every((byte, i) => a[i] === byte);

export function callOf(prepared: Prepared): Call {
  const main = prepared.instructions[prepared.mainIndex];
  const data = Uint8Array.from(main?.data ?? []);
  const accounts = main?.accounts ?? [];
  const asset = accounts[3]?.address;
  const mint = accounts[4]?.address;
  if (asset === undefined || mint === undefined) throw new Error("no main instruction");
  if (same(data, INSTRUCTION_DISCRIMINATORS.liquidate)) {
    return {
      kind: "liquidate",
      repay: new DataView(data.buffer).getBigUint64(8, true),
      asset,
      mint,
      index: prepared.mainIndex,
      createsAccount: prepared.instructions.some(
        (ix) => ix.programAddress === "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL",
      ),
    };
  }
  if (same(data, INSTRUCTION_DISCRIMINATORS.rebalance_hedge)) {
    return { kind: "rebalance_hedge", asset, mint, index: prepared.mainIndex };
  }
  throw new Error("unexpected instruction");
}

// ---------------------------------------------------------------- the world

export interface WorldOptions {
  /** The liquidator's address (the in-memory signer's in send mode). */
  readonly liquidator: Address;
  readonly usdcBalance: bigint | null;
  /** Extra positions: slot 1.. with synthetic mints (TSLAx's asset bytes, another mint). */
  readonly extraPositions?: readonly { readonly mint: Address; readonly amount: bigint }[];
  readonly debtShares?: bigint;
  readonly collateralAccountExists?: boolean;
  /** A lookup table at `TABLE` built from the fixture's accounts. */
  readonly table?: boolean;
}

export class World implements LiquidatorChain {
  readonly programId = PROGRAM;
  readonly accounts = new Map<Address, AccountSnapshot>();
  readonly simulations: {
    readonly prepared: Prepared;
    readonly call: Call;
    readonly replaceBlockhash: boolean;
    readonly watch: readonly Address[];
  }[] = [];
  readonly sent: { readonly call: Call; readonly transaction: Transaction }[] = [];
  readonly landed = new Map<Signature, LandedTransaction>();
  poolAddress: Address;
  marginAddress: Address;
  liquidatorUsdc: Address = key(0);
  respond: (call: Call, world: World) => SimulationOutcome = () => okOutcome();
  /** After a send: the logs the landed transaction carries, and the state it leaves. */
  onSend: (call: Call, world: World) => readonly string[] = () => [];
  failReads = 0;

  private constructor(poolAddress: Address, marginAddress: Address) {
    this.poolAddress = poolAddress;
    this.marginAddress = marginAddress;
  }

  static async create(options: WorldOptions): Promise<World> {
    const pool = snapshotAccount(BEFORE_LIQUIDATE, "pool");
    let margin = snapshotAccount(BEFORE_LIQUIDATE, "margin_account").data;
    const asset = snapshotAccount(BEFORE_LIQUIDATE, "asset");
    const world = new World(
      pool.address,
      snapshotAccount(BEFORE_LIQUIDATE, "margin_account").address,
    );
    const put = (
      at: Address,
      data: Uint8Array,
      owner: Address = PROGRAM,
      lamports = 1_000_000n,
    ): void => {
      world.accounts.set(at, { lamports, owner, data });
    };
    put(pool.address, pool.data);
    put(asset.address, asset.data);
    for (const [i, extra] of (options.extraPositions ?? []).entries()) {
      margin = withSlot(margin, i + 1, extra.mint, extra.amount);
      put(
        (await deriveAsset(PROGRAM, pool.address, extra.mint)).address,
        assetForMint(asset.data, extra.mint),
      );
    }
    if (options.debtShares !== undefined) {
      margin = withDebtShares(margin, options.debtShares);
    }
    put(world.marginAddress, margin);
    const usdcMint = decodePool(pool.data).usdcMint;
    world.liquidatorUsdc = (
      await deriveAssociatedTokenAccount(options.liquidator, usdcMint)
    ).address;
    if (options.usdcBalance !== null) {
      put(
        world.liquidatorUsdc,
        tokenAccountData(usdcMint, options.liquidator, options.usdcBalance),
        SPL_TOKEN,
        2_039_280n,
      );
    }
    put(
      options.liquidator,
      new Uint8Array(),
      address("11111111111111111111111111111111"),
      1_000_000_000n,
    );
    if (options.collateralAccountExists === true) {
      const tsla = decodeAsset(asset.data).mint;
      const collateral = await deriveAssociatedTokenAccount(options.liquidator, tsla, TOKEN_2022);
      put(
        collateral.address,
        tokenAccountData(tsla, options.liquidator, 0n),
        TOKEN_2022,
        2_074_080n,
      );
    }
    if (options.table === true) {
      world.putTable(fixtureTableAddresses());
    }
    return world;
  }

  genesisHash(): Promise<string> {
    return Promise.resolve("fixture");
  }

  readPool(): Promise<{ address: Address; pool: ReturnType<typeof decodePool> } | null> {
    const account = this.accounts.get(this.poolAddress);
    return Promise.resolve(
      account === undefined ? null : { address: this.poolAddress, pool: decodePool(account.data) },
    );
  }

  listMarginAccounts(): Promise<readonly RawAccount[]> {
    const margin = this.accounts.get(this.marginAddress);
    return Promise.resolve(
      margin === undefined ? [] : [{ address: this.marginAddress, data: margin.data }],
    );
  }

  readAccounts(addresses: readonly Address[]): Promise<readonly (AccountSnapshot | null)[]> {
    if (this.failReads > 0) {
      this.failReads -= 1;
      return Promise.reject(new Error("read failed"));
    }
    return Promise.resolve(addresses.map((at) => this.accounts.get(at) ?? null));
  }

  currentSlot(): Promise<bigint> {
    return Promise.resolve(CURRENT_SLOT);
  }

  latestLifetime(): Promise<Lifetime> {
    return Promise.resolve({
      blockhash: "4uQeVj5tqViQh7yWWGStvkEG1Zmhx6uasJtWCJziofM" as Blockhash,
      lastValidBlockHeight: 1_000n,
    });
  }

  simulate(
    prepared: Prepared,
    watch: readonly Address[],
    options: { readonly replaceBlockhash: boolean },
  ): Promise<SimulationOutcome> {
    const call = callOf(prepared);
    this.simulations.push({ prepared, call, replaceBlockhash: options.replaceBlockhash, watch });
    const answer = this.respond(call, this);
    return Promise.resolve({
      ...answer,
      accounts:
        answer.accounts.length > 0
          ? answer.accounts
          : watch.map(
              (at) =>
                this.accounts.get(at) ?? {
                  lamports: 2_074_080n,
                  owner: TOKEN_2022,
                  data: new Uint8Array(170),
                },
            ),
    });
  }

  send(transaction: Transaction): Promise<Signature> {
    const signature = getSignatureFromTransaction(transaction);
    const call = this.lastSimulatedCall();
    this.sent.push({ call, transaction });
    const logs = this.onSend(call, this);
    this.landed.set(signature, {
      slot: 400_000_000n + BigInt(this.sent.length),
      feeLamports: 5_000n,
      unitsConsumed: 300_000n,
      failure: null,
      logs: [`Program ${PROGRAM} invoke [1]`, ...logs, `Program ${PROGRAM} success`],
    });
    return Promise.resolve(signature);
  }

  confirm(): Promise<void> {
    return Promise.resolve();
  }

  readTransaction(signature: Signature): Promise<LandedTransaction> {
    const landed = this.landed.get(signature);
    return landed === undefined ? Promise.reject(new Error("not landed")) : Promise.resolve(landed);
  }

  private lastSimulatedCall(): Call {
    const last = this.simulations.at(-1);
    if (last === undefined) throw new Error("sent without a simulation");
    return last.call;
  }

  putTable(
    addresses: readonly Address[],
    options: Parameters<typeof lookupTableData>[1] = {},
    owner: Address = ADDRESS_LOOKUP_TABLE_PROGRAM,
  ): void {
    this.accounts.set(TABLE, {
      lamports: 1_000_000n,
      owner,
      data: lookupTableData(addresses, options),
    });
  }

  setMargin(data: Uint8Array): void {
    const current = this.accounts.get(this.marginAddress);
    if (current === undefined) throw new Error("no margin account");
    this.accounts.set(this.marginAddress, { ...current, data });
  }

  margin(): Uint8Array {
    const current = this.accounts.get(this.marginAddress);
    if (current === undefined) throw new Error("no margin account");
    return current.data;
  }
}

export class MemoryReceipts implements ReceiptWriter {
  readonly written: {
    readonly kind: ReceiptKind;
    readonly signature: string;
    readonly receipt: unknown;
  }[] = [];

  write(kind: ReceiptKind, signature: string, receipt: unknown): Promise<string> {
    this.written.push({ kind, signature, receipt });
    return Promise.resolve(`memory/${kind}-${signature.slice(0, 16)}.json`);
  }
}

/** Where the tests put a lookup table. */
export const TABLE = key(200);
export const CURRENT_SLOT = 400_000_000n;

/** A lookup table account: 56-byte header, then the addresses. */
export function lookupTableData(
  addresses: readonly Address[],
  options: { readonly deactivationSlot?: bigint; readonly lastExtendedSlot?: bigint } = {},
): Uint8Array {
  const data = new Uint8Array(56 + 32 * addresses.length);
  const view = new DataView(data.buffer);
  view.setUint32(0, 1, true);
  view.setBigUint64(4, options.deactivationSlot ?? 0xffff_ffff_ffff_ffffn, true);
  view.setBigUint64(12, options.lastExtendedSlot ?? CURRENT_SLOT - 10n, true);
  data[20] = 0;
  data[21] = 1;
  data.set(addressEncoder.encode(DESK_KEEPER), 22);
  for (const [i, entry] of addresses.entries()) {
    data.set(addressEncoder.encode(entry), 56 + 32 * i);
  }
  return data;
}

/**
 * A table built from the fixture's accounts: every non-signer account of the recorded
 * `liquidate` and `rebalance_hedge` calls (the same margin account, pool and asset), deduplicated.
 */
export function fixtureTableAddresses(): Address[] {
  const seen = new Set<Address>();
  for (const step of ["liquidate", "rebalance_hedge"]) {
    for (const instruction of recordedCall(step).instructions) {
      for (const account of instruction.accounts) {
        if (!account.signer) seen.add(address(account.pubkey));
      }
    }
  }
  return [...seen];
}

export const silentLog = pino({ level: "silent" });

export const baseSettings = (liquidator: Address): DecisionSettings => ({
  mode: "simulate",
  liquidator,
  maxRepay: null,
  capMarginBps: 0n,
  minProfit: 0n,
  solPriceAtoms: 200_000_000n,
  microLamportsPerUnit: 0n,
  hedgeFirst: true,
  lookupTable: null,
});

export function contextFor(
  world: World,
  settings: DecisionSettings,
  options: {
    readonly signer?: LiquidatorSigner | null;
    readonly receipts?: ReceiptWriter;
    readonly saleCostBps?: bigint;
  } = {},
): Context {
  return {
    chain: world,
    log: silentLog,
    settings,
    signer: options.signer ?? null,
    exit: holdExit(options.saleCostBps ?? 100n),
    receipts: options.receipts ?? new MemoryReceipts(),
    now: () => new Date("2026-12-03T15:00:00.000Z"),
    genesisHash: "fixture",
  };
}

/** The pass's state for `ctx`, the configured table read and checked as a pass does. */
export async function stateOf(world: World, ctx: Context): Promise<PoolState> {
  const found = await world.readPool();
  if (found === null) throw new Error("no pool");
  return poolState(
    ctx.settings.liquidator,
    found.address,
    found.pool,
    PROGRAM,
    await lookupTableStatus(ctx),
  );
}
