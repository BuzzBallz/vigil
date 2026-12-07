/**
 * The decision for one margin account, in the order of `docs/liquidator.md`:
 *
 * 1. skip an account with no debt or not decodable as layout v5;
 * 2. probe `liquidate` with twice the debt on every position: healthy (6115), a wait (6112 to
 *    6114), or the cap the program logs when it refuses (6117); anything else unknown;
 * 3. hedge first (`LIQUIDATOR_HEDGE_FIRST`): a `rebalance_hedge` the program accepts is the first
 *    remedy (sent and the account re-evaluated in send mode; reported in simulation mode);
 * 4. repay = min(cap less LIQUIDATOR_CAP_MARGIN_BPS, the liquidator's USDC, LIQUIDATOR_MAX_REPAY_USDC);
 * 5. exit = the position with the largest executable repayment, the first slot on a tie;
 * 6. simulate the exact repayment and read the `Liquidated` event;
 * 7. profit at the program's valuation, against LIQUIDATOR_MIN_PROFIT_USDC;
 * 8. the exit adapter (`hold`);
 * 9. send mode: re-simulate on a fresh blockhash, sign, send, confirm, receipt; then the trim.
 *
 * A transaction that does not fit 1,232 bytes and 64 accounts is compressed with the configured
 * lookup table (`compose.ts::prepare`), or refused with a typed reason.
 *
 * Every read and simulation goes through the injected `LiquidatorChain`; this module does no I/O
 * of its own.
 */

import type { Address, Signature } from "@solana/kit";
import {
  HEADER_ONLY_TRADER_LISTS,
  cashAccounts,
  decodeAsset,
  decodeMarginAccount,
  decodePool,
  deriveAddresses,
  deriveAllowed,
  deriveAsset,
  deriveAssociatedTokenAccount,
  deriveCalendar,
  deriveEscrow,
  deriveHedgePhusd,
} from "@vigil/client";
import type { Asset, MarginAccount, Pool, TraderLists } from "@vigil/client";
import type { Logger } from "pino";

import { describeError } from "../src/errors.ts";
import type { LiquidatorChain } from "./chain.ts";
import { SIMULATION_LIFETIME, liquidatePlan, prepare, rebalancePlan } from "./compose.ts";
import type { InstructionPlan, LiquidateInputs, PositionPair, Prepared } from "./compose.ts";
import { CompositionRefusal, ConfirmationError } from "./errors.ts";
import type { LiquidatedEvent } from "./events.ts";
import { hedgeRebalancedEvents, liquidatedEvents, parseLogs } from "./events.ts";
import type { Exit } from "./exit.ts";
import type { TableStatus } from "./lookup.ts";
import {
  chooseExit,
  chooseRepay,
  debtOf,
  estimateProfit,
  lamportsToUsdc,
  readExact,
  readHedge,
  probeAmount,
  readProbe,
  tokenAmount,
  valueOfSeized,
} from "./plan.ts";
import type {
  AccountSnapshot,
  HedgeVerdict,
  ProbeVerdict,
  ProfitEstimate,
  RefusalCode,
  SimulationFailure,
} from "./plan.ts";
import { LIQUIDATION_UNPROVEN, REBALANCE_UNPROVEN, RECEIPT_SCHEMA, jsonSafe } from "./receipts.ts";
import type { ReceiptKind, ReceiptWriter } from "./receipts.ts";
import type { LiquidatorSigner } from "./signer.ts";

/** Hedge-first rounds per account and pass: each sends at most one `rebalance_hedge`. */
export const MAX_HEDGE_ROUNDS = 8;

/** What the decision needs from the configuration. */
export interface DecisionSettings {
  readonly mode: "simulate" | "send";
  readonly liquidator: Address;
  readonly maxRepay: bigint | null;
  /** Bps taken off the cap when the cap sets the repayment (`LIQUIDATOR_CAP_MARGIN_BPS`). */
  readonly capMarginBps: bigint;
  readonly minProfit: bigint;
  readonly solPriceAtoms: bigint;
  readonly microLamportsPerUnit: bigint;
  readonly hedgeFirst: boolean;
  /** `LIQUIDATOR_LOOKUP_TABLE`: used only for a transaction that does not fit without it. */
  readonly lookupTable: Address | null;
}

export interface Context {
  readonly chain: LiquidatorChain;
  readonly log: Logger;
  readonly settings: DecisionSettings;
  /** Send mode only. */
  readonly signer: LiquidatorSigner | null;
  readonly exit: Exit;
  readonly receipts: ReceiptWriter;
  readonly now: () => Date;
  readonly genesisHash: string;
}

/** The pool as the pass read it, and the addresses every account shares. */
export interface PoolState {
  readonly address: Address;
  readonly pool: Pool;
  readonly calendar: Address;
  readonly lists: TraderLists;
  /** The liquidator's USDC associated token account (SPL Token). */
  readonly liquidatorUsdc: Address;
  /** The configured lookup table as this pass found it. */
  readonly lookupTable: TableStatus;
}

export interface PositionView {
  readonly slot: number;
  readonly mint: Address;
  readonly amount: bigint;
  readonly asset: Address;
  readonly escrow: Address;
  /** null: the asset account is missing or not decodable. */
  readonly assetData: Asset | null;
  /** The liquidator's token account of the mint under the asset's token program. */
  readonly liquidatorCollateral: Address | null;
  readonly collateralExists: boolean;
}

export interface AccountView {
  readonly address: Address;
  readonly margin: MarginAccount;
  readonly pool: Pool;
  readonly debt: bigint;
  readonly positions: readonly PositionView[];
  readonly pairs: readonly PositionPair[];
  readonly hedgeAuthority: Address;
  readonly hedgeTrader: Address;
  readonly tradeAuthority: Address;
  readonly allowed: Address;
  readonly hedgePhusd: Address;
  /** 0 when the account does not exist. */
  readonly usdcBalance: bigint;
  readonly usdcAccountExists: boolean;
}

export type PositionVerdict =
  | ProbeVerdict
  | {
      readonly kind: "unbuildable";
      readonly reason: RefusalCode | "NO_ASSET";
      /** The composition's own sentence (sizes, and the lookup table's part). */
      readonly detail: string | null;
    };

export interface PositionReport {
  readonly slot: number;
  readonly mint: Address;
  readonly verdict: PositionVerdict;
}

export interface HedgeReport {
  readonly mint: Address;
  readonly status:
    "would_be_accepted" | "sent" | "nothing_to_move" | "refused" | "send_failed" | "not_chainable";
  readonly code: number | null;
  readonly kind: string | null;
  readonly signature: Signature | null;
  readonly receipt: string | null;
  /** Why a composition refused it (sizes, and the lookup table's part), null otherwise. */
  readonly detail: string | null;
}

export interface LiquidationPlan {
  readonly marginAccount: Address;
  readonly owner: Address;
  readonly exitSlot: number;
  readonly mint: Address;
  readonly asset: Address;
  readonly tokenProgram: Address;
  readonly decimals: number;
  readonly exitKind: string;
  readonly exitNote: string;
  /** The cap the program logged at the probe, as it logged it (before any margin). */
  readonly cap: bigint;
  readonly repay: bigint;
  readonly limitedBy: "cap" | "balance" | "max";
  /** Bps taken off the cap to set `repay`: the configured margin when `limitedBy` is the cap, 0 otherwise. */
  readonly capMarginBps: bigint;
  readonly debt: bigint;
  readonly event: LiquidatedEvent;
  readonly profit: ProfitEstimate;
  readonly minProfit: bigint;
  readonly computeUnitLimit: number;
  readonly unitsConsumed: bigint | null;
  readonly sizeBytes: number;
  readonly accountCount: number;
  /** The lookup table the transaction uses (null: it fits without one), and its size without. */
  readonly lookupTable: Address | null;
  readonly sizeWithoutTable: number;
  readonly feeLamports: bigint;
  /** The collateral token account is created by this transaction: its rent is locked, recoverable by closing it. */
  readonly collateralAccountCreated: boolean;
  readonly rentLockedLamports: bigint;
  readonly simulatedBalances: {
    readonly usdcBefore: bigint;
    readonly usdcAfter: bigint | null;
    readonly collateralAfter: bigint | null;
  };
}

export type AccountStatus =
  | "skipped"
  | "healthy"
  | "waiting"
  | "unknown"
  | "refused"
  | "would_liquidate"
  | "liquidated"
  | "failed";

export interface AccountOutcome {
  readonly marginAccount: Address;
  readonly status: AccountStatus;
  /** The typed reason (a refusal code, a wait, a skip), null when the status says it all. */
  readonly reason: string | null;
  readonly mint: Address | null;
  readonly positions: readonly PositionReport[];
  readonly hedges: readonly HedgeReport[];
  readonly plan: LiquidationPlan | null;
  readonly failure: SimulationFailure | null;
  readonly signature: Signature | null;
  readonly receipt: string | null;
  readonly trim: HedgeReport | null;
  readonly note: string | null;
}

function outcome(
  marginAccount: Address,
  status: AccountStatus,
  fields: Partial<Omit<AccountOutcome, "marginAccount" | "status">> = {},
): AccountOutcome {
  return {
    marginAccount,
    status,
    reason: null,
    mint: null,
    positions: [],
    hedges: [],
    plan: null,
    failure: null,
    signature: null,
    receipt: null,
    trim: null,
    note: null,
    ...fields,
  };
}

/** Read everything the decision names for one margin account. */
export async function loadAccount(
  ctx: Context,
  state: PoolState,
  address: Address,
  margin: MarginAccount,
  pool: Pool,
): Promise<AccountView> {
  const { programId } = ctx.chain;
  const derived = await deriveAddresses(programId, pool.usdcMint, margin.owner);
  const assets = await Promise.all(
    margin.positions.map(
      async (p) => (await deriveAsset(programId, state.address, p.mint)).address,
    ),
  );
  const firstRead = await ctx.chain.readAccounts([...assets, state.liquidatorUsdc]);
  const assetData = assets.map((_, i) => {
    const account = firstRead[i];
    if (account?.owner !== programId) {
      return null;
    }
    try {
      return decodeAsset(account.data);
    } catch (error: unknown) {
      ctx.log.warn(
        { marginAccount: address, asset: assets[i], error: describeError(error) },
        "asset account not decodable",
      );
      return null;
    }
  });
  const usdcAccount = firstRead[assets.length] ?? null;
  const collateralAccounts = await Promise.all(
    margin.positions.map(async (p, i) => {
      const data = assetData[i];
      return data === null || data === undefined
        ? null
        : (await deriveAssociatedTokenAccount(ctx.settings.liquidator, p.mint, data.tokenProgram))
            .address;
    }),
  );
  const present = collateralAccounts.filter((a): a is Address => a !== null);
  const secondRead = await ctx.chain.readAccounts(present);
  const exists = new Map(
    present.map((a, i) => [a, secondRead[i] !== null && secondRead[i] !== undefined]),
  );
  const positions: PositionView[] = [];
  for (const [slot, p] of margin.positions.entries()) {
    const asset = assets[slot];
    if (asset === undefined) {
      continue;
    }
    const collateral = collateralAccounts[slot] ?? null;
    positions.push({
      slot,
      mint: p.mint,
      amount: p.amount,
      asset,
      escrow: (await deriveEscrow(programId, address, p.mint)).address,
      assetData: assetData[slot] ?? null,
      liquidatorCollateral: collateral,
      collateralExists: collateral !== null && exists.get(collateral) === true,
    });
  }
  return {
    address,
    margin,
    pool,
    debt: debtOf(margin.debtShares, pool.ledger.borrowIndex),
    positions,
    pairs: positions.map(({ asset, mint }) => ({ asset, mint })),
    hedgeAuthority: derived.hedgeAuthority.address,
    hedgeTrader: derived.hedgeTrader.address,
    tradeAuthority: derived.tradeAuthority.address,
    allowed: (await deriveAllowed(programId, state.address, margin.owner)).address,
    hedgePhusd: (await deriveHedgePhusd(programId, address)).address,
    usdcBalance: tokenAmount(usdcAccount) ?? 0n,
    usdcAccountExists: usdcAccount !== null,
  };
}

export function liquidateInputs(
  ctx: Context,
  state: PoolState,
  view: AccountView,
  position: PositionView,
  repay: bigint,
  exitInstructions: LiquidateInputs["exitInstructions"],
): LiquidateInputs | null {
  if (position.assetData === null || position.liquidatorCollateral === null) {
    return null;
  }
  return {
    liquidator: ctx.settings.liquidator,
    pool: state.address,
    usdcMint: view.pool.usdcMint,
    usdcVault: view.pool.usdcVault,
    perpAssetMap: view.pool.perpAssetMap,
    calendar: state.calendar,
    marginAccount: view.address,
    hedgeTrader: view.hedgeTrader,
    exit: {
      asset: position.asset,
      mint: position.mint,
      tokenProgram: position.assetData.tokenProgram,
      escrow: position.escrow,
    },
    liquidatorCollateral: position.liquidatorCollateral,
    liquidatorUsdc: state.liquidatorUsdc,
    createCollateralAccount: !position.collateralExists,
    positions: view.pairs,
    lists: state.lists,
    repay,
    microLamportsPerUnit: ctx.settings.microLamportsPerUnit,
    exitInstructions,
  };
}

/** Compile, or a typed refusal when the transaction would not fit. */
function prepareOrRefuse(
  ctx: Context,
  state: PoolState,
  plan: InstructionPlan,
  lifetime = SIMULATION_LIFETIME,
): Prepared | CompositionRefusal {
  try {
    return prepare(plan, ctx.settings.liquidator, lifetime, state.lookupTable);
  } catch (error: unknown) {
    if (error instanceof CompositionRefusal) {
      return error;
    }
    throw error;
  }
}

/** Step 2: the probe of every position with a non-zero amount. */
async function probePositions(
  ctx: Context,
  state: PoolState,
  view: AccountView,
): Promise<PositionReport[]> {
  const reports: PositionReport[] = [];
  for (const position of view.positions) {
    if (position.amount === 0n) {
      continue;
    }
    const inputs = liquidateInputs(ctx, state, view, position, probeAmount(view.debt), []);
    if (inputs === null) {
      reports.push({
        slot: position.slot,
        mint: position.mint,
        verdict: { kind: "unbuildable", reason: "NO_ASSET", detail: null },
      });
      continue;
    }
    const prepared = prepareOrRefuse(ctx, state, liquidatePlan(inputs));
    if (prepared instanceof CompositionRefusal) {
      reports.push({
        slot: position.slot,
        mint: position.mint,
        verdict: { kind: "unbuildable", reason: prepared.refusal, detail: prepared.message },
      });
      continue;
    }
    const simulated = await ctx.chain.simulate(prepared, [], { replaceBlockhash: true });
    reports.push({
      slot: position.slot,
      mint: position.mint,
      verdict: readProbe(simulated, prepared.mainIndex, ctx.chain.programId),
    });
  }
  return reports;
}

type Candidate = PositionReport & {
  readonly verdict: Extract<ProbeVerdict, { kind: "capped" }>;
};

/** Aggregate the probes: the account-level status when it is not liquidatable. */
function aggregate(
  address: Address,
  reports: readonly PositionReport[],
): { readonly candidates: Candidate[] } | { readonly final: AccountOutcome } {
  if (reports.some((r) => r.verdict.kind === "healthy")) {
    return { final: outcome(address, "healthy", { positions: reports }) };
  }
  const candidates = reports.filter((r): r is Candidate => r.verdict.kind === "capped");
  if (candidates.length > 0) {
    return { candidates };
  }
  const unknown = reports.find((r) => r.verdict.kind === "unknown");
  if (unknown?.verdict.kind === "unknown") {
    return {
      final: outcome(address, "unknown", {
        reason: "SIMULATION_FAILED",
        mint: unknown.mint,
        positions: reports,
        failure: unknown.verdict.failure,
        note: unknown.verdict.note,
      }),
    };
  }
  const unbuildable = reports.find((r) => r.verdict.kind === "unbuildable");
  if (unbuildable?.verdict.kind === "unbuildable") {
    return {
      final: outcome(address, "refused", {
        reason: unbuildable.verdict.reason,
        mint: unbuildable.mint,
        positions: reports,
        note: unbuildable.verdict.detail,
      }),
    };
  }
  const dust = reports.find((r) => r.verdict.kind === "dust");
  if (dust !== undefined) {
    return {
      final: outcome(address, "refused", {
        reason: "BELOW_ONE_RAW_UNIT",
        mint: dust.mint,
        positions: reports,
      }),
    };
  }
  const wait = reports.find((r) => r.verdict.kind === "wait");
  if (wait?.verdict.kind === "wait") {
    return {
      final: outcome(address, "waiting", {
        reason: wait.verdict.reason,
        mint: wait.mint,
        positions: reports,
      }),
    };
  }
  return {
    final: outcome(address, "skipped", { reason: "NO_COLLATERAL", positions: reports }),
  };
}

function rebalanceFor(
  ctx: Context,
  state: PoolState,
  view: AccountView,
  position: PositionView,
  pairs: readonly PositionPair[],
): InstructionPlan | null {
  const asset = position.assetData;
  if (asset === null) {
    return null;
  }
  const cash = cashAccounts({
    owner: view.margin.owner,
    poolAddress: state.address,
    pool: view.pool,
    marginAddress: view.address,
    margin: view.margin,
    allowed: view.allowed,
    tradeAuthority: view.tradeAuthority,
    calendar: state.calendar,
    ownerUsdc: state.liquidatorUsdc,
  }).cash;
  return rebalancePlan({
    caller: ctx.settings.liquidator,
    callerUsdc: state.liquidatorUsdc,
    pool: state.address,
    marginAccount: view.address,
    asset: position.asset,
    mint: position.mint,
    hedgeAuthority: view.hedgeAuthority,
    hedgeTrader: view.hedgeTrader,
    hedgePhusd: view.hedgePhusd,
    orderbook: asset.perp.orderbook,
    splineCollection: asset.perp.splineCollection,
    cash,
    calendar: state.calendar,
    positions: pairs,
    lists: state.lists,
    microLamportsPerUnit: ctx.settings.microLamportsPerUnit,
  });
}

/** Simulate one `rebalance_hedge`; a composition refusal reads as `refused`. */
async function simulateRebalance(
  ctx: Context,
  state: PoolState,
  plan: InstructionPlan,
): Promise<{
  verdict: HedgeVerdict;
  refusal: CompositionRefusal | null;
  logs: readonly string[];
}> {
  const prepared = prepareOrRefuse(ctx, state, plan);
  if (prepared instanceof CompositionRefusal) {
    return {
      verdict: {
        kind: "refused",
        failure: { instructionIndex: null, code: null, kind: prepared.refusal },
      },
      refusal: prepared,
      logs: [],
    };
  }
  const simulated = await ctx.chain.simulate(prepared, [], { replaceBlockhash: true });
  return { verdict: readHedge(simulated), refusal: null, logs: simulated.logs };
}

/**
 * Why an accepted `rebalance_hedge` after a liquidation is not a trim, or null when it is one.
 * A trim only shortens the short and lends nothing: on an account still below its initial level
 * the program answers the same call by growing or topping up the hedge (`docs/liquidator.md`,
 * "The trim"), which the bot must not send in a trim's name.
 */
export function notATrim(logs: readonly string[], programId: Address): string | null {
  const events = hedgeRebalancedEvents(parseLogs(logs), programId);
  const event = events.at(-1);
  if (event === undefined) {
    return "the simulation shows no HedgeRebalanced event: what the rebalance would do is unknown";
  }
  if (event.lotsAfter > event.lotsBefore || event.marginAdded > 0n) {
    return `the rebalance would grow or top up the hedge (short ${event.lotsBefore.toString()} -> ${event.lotsAfter.toString()} lots, margin lent ${event.marginAdded.toString()} atoms), not trim it: left to a keeper`;
  }
  return null;
}

function hedgeReport(
  mint: Address,
  status: HedgeReport["status"],
  verdict: HedgeVerdict | null,
  extra: Partial<Pick<HedgeReport, "signature" | "receipt" | "detail">> = {},
): HedgeReport {
  const failure = verdict?.kind === "refused" ? verdict.failure : null;
  return {
    mint,
    status,
    code: failure?.code ?? null,
    kind: failure?.kind ?? null,
    signature: extra.signature ?? null,
    receipt: extra.receipt ?? null,
    detail: extra.detail ?? null,
  };
}

/** Step 3: the first position (slot order) whose `rebalance_hedge` the program accepts. */
async function findHedge(
  ctx: Context,
  state: PoolState,
  view: AccountView,
): Promise<{ readonly accepted: PositionView | null; readonly tried: HedgeReport[] }> {
  const tried: HedgeReport[] = [];
  for (const position of view.positions) {
    const plan = rebalanceFor(ctx, state, view, position, view.pairs);
    if (plan === null) {
      continue;
    }
    const { verdict, refusal } = await simulateRebalance(ctx, state, plan);
    if (verdict.kind === "accepted") {
      return { accepted: position, tried };
    }
    tried.push(
      hedgeReport(
        position.mint,
        verdict.kind === "nothing_to_move" ? "nothing_to_move" : "refused",
        verdict,
        { detail: refusal?.message ?? null },
      ),
    );
  }
  return { accepted: null, tried };
}

interface Snapshot {
  readonly usdc: bigint | null;
  readonly collateral: bigint | null;
  readonly lamports: bigint | null;
}

function snapshotOf(accounts: readonly (AccountSnapshot | null)[]): Snapshot {
  return {
    usdc: tokenAmount(accounts[0] ?? null),
    collateral: tokenAmount(accounts[1] ?? null),
    lamports: accounts[2]?.lamports ?? null,
  };
}

function describeInstructions(prepared: Prepared): unknown[] {
  return prepared.instructions.map((instruction) => ({
    program: instruction.programAddress,
    dataHex: Buffer.from(instruction.data ?? new Uint8Array()).toString("hex"),
    accounts: (instruction.accounts ?? []).map((meta) => ({
      address: meta.address,
      role: meta.role,
    })),
  }));
}

/** Sign, send, confirm and read back one prepared transaction (send mode only). */
async function sendPrepared(
  ctx: Context,
  prepared: Prepared,
): Promise<
  | {
      readonly kind: "landed";
      readonly signature: Signature;
      readonly landed: Awaited<ReturnType<LiquidatorChain["readTransaction"]>>;
    }
  | { readonly kind: "not_confirmed"; readonly signature: Signature | null; readonly code: string }
> {
  const { signer } = ctx;
  if (signer === null) {
    throw new Error("internal: send mode without a signer");
  }
  const signed = await signer.sign(prepared.transaction);
  const signature = await ctx.chain.send(signed);
  try {
    await ctx.chain.confirm(signature, prepared.lifetime.lastValidBlockHeight);
  } catch (error: unknown) {
    if (!(error instanceof ConfirmationError) || error.code !== "LANDED_WITH_ERROR") {
      return {
        kind: "not_confirmed",
        signature,
        code: error instanceof ConfirmationError ? error.code : describeError(error).name,
      };
    }
  }
  return { kind: "landed", signature, landed: await ctx.chain.readTransaction(signature) };
}

/** Write a receipt; when it cannot be written, log its JSON so that it can be saved by hand. */
async function writeReceipt(
  ctx: Context,
  kind: ReceiptKind,
  signature: Signature,
  receipt: unknown,
): Promise<string | null> {
  try {
    return await ctx.receipts.write(kind, signature, receipt);
  } catch (error: unknown) {
    ctx.log.error(
      { signature, error: describeError(error), receipt: jsonSafe(receipt) },
      "receipt not written: save this JSON under docs/receipts by hand",
    );
    return null;
  }
}

/** Send one `rebalance_hedge` (hedge first or trim): fresh blockhash, re-simulation, receipt. */
async function sendRebalance(
  ctx: Context,
  state: PoolState,
  kind: "hedge" | "trim",
  view: AccountView,
  position: PositionView,
  plan: InstructionPlan,
): Promise<HedgeReport> {
  const liquidatorUsdc = state.liquidatorUsdc;
  const watch = [liquidatorUsdc, ctx.settings.liquidator];
  const balances = (
    accounts: readonly (AccountSnapshot | null)[],
  ): { usdc: bigint | null; lamports: bigint | null } => ({
    usdc: tokenAmount(accounts[0] ?? null),
    lamports: accounts[1]?.lamports ?? null,
  });
  const lifetime = await ctx.chain.latestLifetime();
  const prepared = prepareOrRefuse(ctx, state, plan, lifetime);
  if (prepared instanceof CompositionRefusal) {
    return hedgeReport(
      position.mint,
      "refused",
      { kind: "refused", failure: { instructionIndex: null, code: null, kind: prepared.refusal } },
      { detail: prepared.message },
    );
  }
  const fresh = readHedge(await ctx.chain.simulate(prepared, [], { replaceBlockhash: false }));
  if (fresh.kind !== "accepted") {
    return hedgeReport(
      position.mint,
      fresh.kind === "nothing_to_move" ? "nothing_to_move" : "refused",
      fresh,
    );
  }
  const before = balances(await ctx.chain.readAccounts(watch));
  const sent = await sendPrepared(ctx, prepared);
  if (sent.kind === "not_confirmed") {
    ctx.log.error(
      {
        marginAccount: view.address,
        mint: position.mint,
        signature: sent.signature,
        code: sent.code,
      },
      `${kind} rebalance_hedge sent but not confirmed`,
    );
    return {
      ...hedgeReport(position.mint, "send_failed", null),
      signature: sent.signature,
      kind: sent.code,
    };
  }
  const after = balances(await ctx.chain.readAccounts(watch));
  const receipt = await writeReceipt(ctx, kind, sent.signature, {
    schema: RECEIPT_SCHEMA,
    writtenAt: ctx.now().toISOString(),
    genesisHash: ctx.genesisHash,
    programId: ctx.chain.programId,
    kind:
      kind === "hedge" ? "rebalance_hedge (hedge first)" : "rebalance_hedge (trim after liquidate)",
    outcome: sent.landed.failure === null ? "success" : "failed",
    signer: ctx.settings.liquidator,
    marginAccount: view.address,
    owner: view.margin.owner,
    mint: position.mint,
    transaction: {
      signature: sent.signature,
      slot: sent.landed.slot,
      error: sent.landed.failure,
      computeUnitsConsumed: sent.landed.unitsConsumed,
      computeUnitLimit: prepared.computeUnitLimit,
      computeUnitPriceMicroLamports: prepared.microLamportsPerUnit,
      feeLamports: sent.landed.feeLamports,
      sizeBytes: prepared.sizeBytes,
      accountCount: prepared.accountCount,
      lookupTable: prepared.lookupTable,
      lookedUpAccounts: prepared.lookedUpAccounts,
      sizeWithoutTable: prepared.sizeWithoutTable,
      instructions: describeInstructions(prepared),
    },
    balances: { accounts: { usdc: liquidatorUsdc, sol: ctx.settings.liquidator }, before, after },
    unproven: REBALANCE_UNPROVEN,
  });
  return {
    ...hedgeReport(position.mint, sent.landed.failure === null ? "sent" : "send_failed", null, {
      signature: sent.signature,
      receipt,
    }),
    code: sent.landed.failure?.code ?? null,
    kind: sent.landed.failure?.kind ?? null,
  };
}

/** Re-read the pool and the margin account after a transaction of ours changed them. */
async function reread(
  ctx: Context,
  state: PoolState,
  address: Address,
): Promise<{ margin: MarginAccount; pool: Pool }> {
  const [poolAccount, marginAccount] = await ctx.chain.readAccounts([state.address, address]);
  if (
    poolAccount === null ||
    poolAccount === undefined ||
    marginAccount === null ||
    marginAccount === undefined
  ) {
    throw new Error("the pool or the margin account disappeared");
  }
  return { pool: decodePool(poolAccount.data), margin: decodeMarginAccount(marginAccount.data) };
}

/** Steps 4 to 7 on the chosen exit: the exact simulation and the profit. */
async function planLiquidation(
  ctx: Context,
  state: PoolState,
  view: AccountView,
  candidates: readonly Candidate[],
  lifetime = SIMULATION_LIFETIME,
): Promise<
  | { readonly kind: "plan"; readonly plan: LiquidationPlan; readonly prepared: Prepared }
  | { readonly kind: "final"; readonly outcome: AccountOutcome }
> {
  const scored = [];
  for (const candidate of candidates) {
    const choice = chooseRepay(
      candidate.verdict.cap,
      view.usdcBalance,
      ctx.settings.maxRepay,
      ctx.settings.capMarginBps,
    );
    if (choice.kind === "refused") {
      if (choice.reason === "ZERO_BALANCE") {
        return {
          kind: "final",
          outcome: outcome(view.address, "refused", {
            reason: "ZERO_BALANCE",
            mint: candidate.mint,
            note: view.usdcAccountExists
              ? "the liquidator's USDC account is empty"
              : "the liquidator has no USDC account",
          }),
        };
      }
      continue;
    }
    scored.push({
      ...candidate,
      executable: choice.amount,
      limitedBy: choice.limitedBy,
      capMarginBps: choice.capMarginBps,
    });
  }
  const exit = chooseExit(scored);
  if (exit === null) {
    return {
      kind: "final",
      outcome: outcome(view.address, "refused", {
        reason: "CAP_ZERO",
        mint: candidates[0]?.mint ?? null,
      }),
    };
  }
  const position = view.positions.find((p) => p.slot === exit.slot);
  const asset = position?.assetData ?? null;
  if (position === undefined || asset === null || position.liquidatorCollateral === null) {
    throw new Error("internal: a candidate without its asset");
  }
  const collateralAccount = position.liquidatorCollateral;
  const watch = [state.liquidatorUsdc, collateralAccount, ctx.settings.liquidator];
  const simulateExact = async (
    exitInstructions: LiquidateInputs["exitInstructions"],
  ): Promise<
    | {
        kind: "ok";
        prepared: Prepared;
        event: LiquidatedEvent;
        accounts: readonly (AccountSnapshot | null)[];
        units: bigint | null;
      }
    | { kind: "final"; outcome: AccountOutcome }
  > => {
    const inputs = liquidateInputs(ctx, state, view, position, exit.executable, exitInstructions);
    if (inputs === null) {
      throw new Error("internal: a candidate without its asset");
    }
    const prepared = prepareOrRefuse(ctx, state, liquidatePlan(inputs), lifetime);
    if (prepared instanceof CompositionRefusal) {
      return {
        kind: "final",
        outcome: outcome(view.address, "refused", {
          reason: prepared.refusal,
          mint: exit.mint,
          note: prepared.message,
        }),
      };
    }
    const simulated = await ctx.chain.simulate(prepared, watch, {
      replaceBlockhash: lifetime === SIMULATION_LIFETIME,
    });
    const verdict = readExact(
      simulated,
      prepared.mainIndex,
      {
        repay: exit.executable,
        marginAccount: view.address,
        mint: exit.mint,
        liquidator: ctx.settings.liquidator,
      },
      ctx.chain.programId,
    );
    if (verdict.kind === "unknown") {
      return {
        kind: "final",
        outcome: outcome(view.address, "unknown", {
          reason: "SIMULATION_FAILED",
          mint: exit.mint,
          failure: verdict.failure,
        }),
      };
    }
    if (verdict.kind === "refused") {
      return {
        kind: "final",
        outcome: outcome(view.address, "refused", {
          reason: verdict.reason,
          mint: exit.mint,
          note: verdict.cap === null ? null : `cap ${verdict.cap.toString()} atoms`,
        }),
      };
    }
    return {
      kind: "ok",
      prepared,
      event: verdict.event,
      accounts: simulated.accounts,
      units: simulated.unitsConsumed,
    };
  };
  let exact = await simulateExact([]);
  if (exact.kind === "final") {
    return exact;
  }
  const value = valueOfSeized(exact.event, asset.decimals);
  const exitPlan = await ctx.exit.plan({
    mint: exit.mint,
    tokenProgram: asset.tokenProgram,
    liquidatorCollateral: collateralAccount,
    seizedRaw: exact.event.seized,
    valueOfSeized: value,
  });
  if (exitPlan.instructions.length > 0) {
    exact = await simulateExact(exitPlan.instructions);
    if (exact.kind === "final") {
      return exact;
    }
  }
  const profit = estimateProfit({
    event: exact.event,
    decimals: asset.decimals,
    saleCost: exitPlan.saleCost,
    networkFee: lamportsToUsdc(exact.prepared.feeLamports, ctx.settings.solPriceAtoms),
  });
  const after = snapshotOf(exact.accounts);
  const created = !position.collateralExists;
  const plan: LiquidationPlan = {
    marginAccount: view.address,
    owner: view.margin.owner,
    exitSlot: exit.slot,
    mint: exit.mint,
    asset: position.asset,
    tokenProgram: asset.tokenProgram,
    decimals: asset.decimals,
    exitKind: exitPlan.kind,
    exitNote: exitPlan.note,
    cap: exit.verdict.cap,
    repay: exit.executable,
    limitedBy: exit.limitedBy,
    capMarginBps: exit.capMarginBps,
    debt: view.debt,
    event: exact.event,
    profit,
    minProfit: ctx.settings.minProfit,
    computeUnitLimit: exact.prepared.computeUnitLimit,
    unitsConsumed: exact.units,
    sizeBytes: exact.prepared.sizeBytes,
    accountCount: exact.prepared.accountCount,
    lookupTable: exact.prepared.lookupTable,
    sizeWithoutTable: exact.prepared.sizeWithoutTable,
    feeLamports: exact.prepared.feeLamports,
    collateralAccountCreated: created,
    rentLockedLamports: created ? (exact.accounts[1]?.lamports ?? 0n) : 0n,
    simulatedBalances: {
      usdcBefore: view.usdcBalance,
      usdcAfter: after.usdc,
      collateralAfter: after.collateral,
    },
  };
  if (profit.profit < ctx.settings.minProfit) {
    return {
      kind: "final",
      outcome: outcome(view.address, "refused", { reason: "UNPROFITABLE", mint: exit.mint, plan }),
    };
  }
  return { kind: "plan", plan, prepared: exact.prepared };
}

/** One margin account, from its raw data to a decision (and, in send mode, the transactions). */
export async function processAccount(
  ctx: Context,
  state: PoolState,
  raw: { readonly address: Address; readonly data: Uint8Array },
): Promise<AccountOutcome> {
  let margin: MarginAccount;
  try {
    margin = decodeMarginAccount(raw.data);
  } catch (error: unknown) {
    ctx.log.debug(
      { marginAccount: raw.address, error: describeError(error) },
      "not a v5 margin account",
    );
    return outcome(raw.address, "skipped", { reason: "UNDECODABLE" });
  }
  if (margin.debtShares === 0n) {
    return outcome(raw.address, "skipped", { reason: "NO_DEBT" });
  }
  let pool = state.pool;
  const hedges: HedgeReport[] = [];
  for (let round = 0; ; round++) {
    const view = await loadAccount(ctx, state, raw.address, margin, pool);
    const reports = await probePositions(ctx, state, view);
    const aggregated = aggregate(raw.address, reports);
    if ("final" in aggregated) {
      return { ...aggregated.final, hedges };
    }
    if (ctx.settings.hedgeFirst && round < MAX_HEDGE_ROUNDS) {
      const found = await findHedge(ctx, state, view);
      hedges.push(...found.tried);
      if (found.accepted !== null) {
        const position = found.accepted;
        if (ctx.settings.mode === "simulate") {
          hedges.push(hedgeReport(position.mint, "would_be_accepted", null));
        } else {
          const plan = rebalanceFor(ctx, state, view, position, view.pairs);
          if (plan === null) {
            throw new Error("internal: a hedge candidate without its asset");
          }
          const report = await sendRebalance(ctx, state, "hedge", view, position, plan);
          hedges.push(report);
          if (report.status === "send_failed") {
            // It may still land: liquidating on top of an unknown hedge is not a decision.
            return outcome(raw.address, "failed", {
              reason: "HEDGE_NOT_CONFIRMED",
              mint: position.mint,
              hedges,
              signature: report.signature,
            });
          }
          if (report.status === "sent") {
            ({ margin, pool } = await reread(ctx, state, raw.address));
            if (margin.debtShares === 0n) {
              return outcome(raw.address, "skipped", { reason: "NO_DEBT", hedges });
            }
            continue;
          }
        }
      }
    }
    return await liquidateAccount(ctx, state, view, reports, aggregated.candidates, hedges);
  }
}

async function liquidateAccount(
  ctx: Context,
  state: PoolState,
  view: AccountView,
  reports: readonly PositionReport[],
  candidates: readonly Candidate[],
  hedges: readonly HedgeReport[],
): Promise<AccountOutcome> {
  const hedgedInSimulation = hedges.some((h) => h.status === "would_be_accepted");
  const planned = await planLiquidation(ctx, state, view, candidates);
  if (planned.kind === "final") {
    return { ...planned.outcome, positions: reports, hedges };
  }
  const { plan } = planned;
  if (ctx.settings.mode === "simulate") {
    return outcome(view.address, "would_liquidate", {
      mint: plan.mint,
      positions: reports,
      hedges,
      plan,
      trim: hedgeReport(plan.mint, "not_chainable", null),
      note: hedgedInSimulation
        ? "a hedge would be accepted first; this plan is on the state before that hedge (two simulations cannot be chained)"
        : null,
    });
  }
  // Send mode: a fresh blockhash, the same decision again, then sign and send.
  const lifetime = await ctx.chain.latestLifetime();
  const fresh = await planLiquidation(ctx, state, view, candidates, lifetime);
  if (fresh.kind === "final") {
    return {
      ...fresh.outcome,
      reason: `STALE_PLAN:${fresh.outcome.reason ?? fresh.outcome.status}`,
      positions: reports,
      hedges,
    };
  }
  const position = view.positions.find((p) => p.slot === fresh.plan.exitSlot);
  if (position?.liquidatorCollateral === null || position === undefined) {
    throw new Error("internal: the exit has no collateral account");
  }
  const watch = [state.liquidatorUsdc, position.liquidatorCollateral, ctx.settings.liquidator];
  const before = snapshotOf(await ctx.chain.readAccounts(watch));
  const sent = await sendPrepared(ctx, fresh.prepared);
  if (sent.kind === "not_confirmed") {
    return outcome(view.address, "failed", {
      reason: `NOT_CONFIRMED:${sent.code}`,
      mint: fresh.plan.mint,
      positions: reports,
      hedges,
      plan: fresh.plan,
      signature: sent.signature,
    });
  }
  const after = snapshotOf(await ctx.chain.readAccounts(watch));
  const landedEvents = liquidatedEvents(parseLogs(sent.landed.logs), ctx.chain.programId);
  const receipt = await writeReceipt(ctx, "liquidate", sent.signature, {
    schema: RECEIPT_SCHEMA,
    writtenAt: ctx.now().toISOString(),
    genesisHash: ctx.genesisHash,
    programId: ctx.chain.programId,
    kind: "liquidate",
    outcome: sent.landed.failure === null ? "success" : "failed",
    signer: ctx.settings.liquidator,
    marginAccount: view.address,
    owner: view.margin.owner,
    planned: {
      exit: {
        slot: fresh.plan.exitSlot,
        mint: fresh.plan.mint,
        asset: fresh.plan.asset,
        kind: fresh.plan.exitKind,
        note: fresh.plan.exitNote,
      },
      debt: fresh.plan.debt,
      cap: fresh.plan.cap,
      repay: fresh.plan.repay,
      limitedBy: fresh.plan.limitedBy,
      capMarginBps: fresh.plan.capMarginBps,
      expectedSeized: fresh.plan.event.seized,
      profit: fresh.plan.profit,
      minProfit: fresh.plan.minProfit,
      collateralAccountCreated: fresh.plan.collateralAccountCreated,
      rentLockedLamports: fresh.plan.rentLockedLamports,
      hedgesSentBefore: hedges.filter((h) => h.status === "sent").map((h) => h.signature),
    },
    simulationBeforeSigning: { unitsConsumed: fresh.plan.unitsConsumed, event: fresh.plan.event },
    event: landedEvents[0] ?? null,
    transaction: {
      signature: sent.signature,
      slot: sent.landed.slot,
      error: sent.landed.failure,
      computeUnitsConsumed: sent.landed.unitsConsumed,
      computeUnitLimit: fresh.prepared.computeUnitLimit,
      computeUnitPriceMicroLamports: fresh.prepared.microLamportsPerUnit,
      feeLamports: sent.landed.feeLamports,
      sizeBytes: fresh.prepared.sizeBytes,
      accountCount: fresh.prepared.accountCount,
      lookupTable: fresh.prepared.lookupTable,
      lookedUpAccounts: fresh.prepared.lookedUpAccounts,
      sizeWithoutTable: fresh.prepared.sizeWithoutTable,
      instructions: describeInstructions(fresh.prepared),
    },
    balances: {
      accounts: {
        usdc: state.liquidatorUsdc,
        collateral: position.liquidatorCollateral,
        sol: ctx.settings.liquidator,
      },
      before,
      after,
    },
    unproven: LIQUIDATION_UNPROVEN,
  });
  if (sent.landed.failure !== null) {
    return outcome(view.address, "failed", {
      reason: "LANDED_WITH_ERROR",
      mint: fresh.plan.mint,
      positions: reports,
      hedges,
      plan: fresh.plan,
      failure: sent.landed.failure,
      signature: sent.signature,
      receipt,
    });
  }
  const trim = await trimAfter(ctx, state, view.address, position);
  return outcome(view.address, "liquidated", {
    mint: fresh.plan.mint,
    positions: reports,
    hedges,
    plan: fresh.plan,
    signature: sent.signature,
    receipt,
    trim,
  });
}

/** Step 9: the trim of the hedge to the collateral left, as its own transaction. */
async function trimAfter(
  ctx: Context,
  state: PoolState,
  address: Address,
  exit: PositionView,
): Promise<HedgeReport> {
  const { margin, pool } = await reread(ctx, state, address);
  const view = await loadAccount(ctx, state, address, margin, pool);
  // The exit's slot may be cleared: `rebalance_hedge` on its asset then closes the orphaned
  // short, with the pairs of the positions left.
  const position = exit;
  const plan = rebalanceFor(ctx, state, view, position, view.pairs);
  if (plan === null) {
    return hedgeReport(exit.mint, "refused", null);
  }
  const { verdict, refusal, logs } = await simulateRebalance(ctx, state, plan);
  if (verdict.kind === "nothing_to_move") {
    return hedgeReport(exit.mint, "nothing_to_move", verdict);
  }
  if (verdict.kind === "refused") {
    return hedgeReport(exit.mint, "refused", verdict, { detail: refusal?.message ?? null });
  }
  const notTrim = notATrim(logs, ctx.chain.programId);
  if (notTrim !== null) {
    ctx.log.warn({ marginAccount: address, mint: exit.mint, detail: notTrim }, "trim not sent");
    return hedgeReport(exit.mint, "refused", null, { detail: notTrim });
  }
  return sendRebalance(ctx, state, "trim", view, position, plan);
}

/** The shared addresses of a pass. */
export async function poolState(
  liquidator: Address,
  address: Address,
  pool: Pool,
  programId: Address,
  lookupTable: TableStatus,
): Promise<PoolState> {
  return {
    lookupTable,
    address,
    pool,
    calendar: (await deriveCalendar(programId, address)).address,
    lists: HEADER_ONLY_TRADER_LISTS,
    liquidatorUsdc: (await deriveAssociatedTokenAccount(liquidator, pool.usdcMint)).address,
  };
}
