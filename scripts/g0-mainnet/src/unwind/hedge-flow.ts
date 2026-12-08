/**
 * The `hedge-cash` command, as a function of its dependencies: the cash left
 * in a flat hedge account, out through `withdraw_from_hedge`, debt first.
 *
 *   mainnet? -> program deployed? -> pool, margin account, an asset
 *   -> Vigil's table -> the hedge trader account: flat? cash?
 *   -> view_health (D) -> compose -> simulate (the program's own event says
 *   what Phoenix let out, what goes to the debt, what to the owner)
 *   -> compose with the measured compute -> simulate -> print
 *   -> only with --send: the owner's key -> sign -> send -> confirm
 *   -> read back -> receipt under docs/receipts/
 *
 * The program is deployed on mainnet since 4 Dec 2026 (docs/launch-facts.md); the second step stops the
 * command if the program account is absent on the cluster read.
 */

import type { Address, KeyPairSigner } from "@solana/kit";

import { formatSol } from "../bytes.ts";
import { PHOENIX_PROGRAM_ID, SPL_TOKEN_PROGRAM_ID } from "../constants.ts";
import { describeError, SimulationError } from "../errors.ts";
import type { Logger } from "../logger.ts";
import { field } from "../output.ts";
import type { Out } from "../output.ts";
import type { Sleep } from "../retry.ts";
import type { SolanaRpc } from "../rpc.ts";
import { assertMainnet } from "../rpc.ts";
import { wireBase64 } from "../transaction.ts";
import { decodeAsset, decodeMarginAccount, decodeTokenAccount } from "./accounts.ts";
import type { AssetView } from "./accounts.ts";
import { explainFailure, networkFeeLamports } from "./assess.ts";
import {
  assertProgramDeployed,
  readUnwindState,
  readVigilLookupTable,
  simulateHealth,
} from "./chain.ts";
import type { ChainWriter } from "./chain.ts";
import { HedgeNotFlatError, NothingToWithdrawError, UnwindStateError } from "./errors.ts";
import {
  composeHedgeCash,
  decodeHedgeActivity,
  findHedgeCashWithdrawn,
  openItems,
} from "./hedge.ts";
import type { ComposedHedgeCash, HedgeCashWithdrawn } from "./hedge.ts";
import { MAX_COMPUTE_UNITS } from "./ids.ts";
import { createAssociatedTokenAccountIdempotent } from "./instructions.ts";
import { deriveAssetAddress } from "./keys.ts";
import { assertSignerIs, sendAndConfirm, signAsOwner } from "./send.ts";
import { formatUnits, measuredLimit } from "./unwind-flow.ts";

export interface HedgeCashOptions {
  readonly programId: Address;
  readonly usdcMint: Address;
  readonly owner: Address;
  /** Any listed asset of the pool: the instruction names it and its perp link, and reads neither. */
  readonly mint: Address;
  readonly lookupTable: Address;
  readonly send: boolean;
}

export interface HedgeCashDeps {
  readonly rpc: SolanaRpc;
  readonly writer: ChainWriter;
  readonly logger: Logger;
  readonly out: Out;
  readonly loadSigner: () => Promise<KeyPairSigner>;
  readonly saveReceipt: (receipt: HedgeCashReceipt) => string;
  readonly sleep: Sleep;
  readonly now: () => Date;
}

export const HEDGE_CASH_RECEIPT_SCHEMA = "vigil.hedge-cash-receipt/1";

export interface HedgeCashReceipt {
  readonly schema: typeof HEDGE_CASH_RECEIPT_SCHEMA;
  readonly writtenAt: string;
  readonly cluster: "mainnet-beta";
  readonly programId: string;
  readonly owner: string;
  readonly marginAccount: string;
  readonly hedgeTrader: string;
  readonly debtBefore: string;
  readonly simulated: {
    readonly withdrawn: string;
    readonly repaid: string;
    readonly toOwner: string;
  };
  readonly transaction: {
    readonly signature: string;
    readonly slot: number;
    readonly blockTime: number | null;
    readonly feeLamports: string;
    readonly computeUnitsConsumed: number | null;
  };
  readonly after: {
    readonly debtShares: string;
    readonly hedgeCollateralQuoteLots: string;
    readonly ownerUsdc: string | null;
  };
}

const usdc = (atoms: bigint): string => `${formatUnits(atoms, 6)} USDC`;

export async function runHedgeCash(
  options: HedgeCashOptions,
  deps: HedgeCashDeps,
): Promise<number> {
  const { rpc, out, logger } = deps;
  await assertMainnet(rpc);
  await assertProgramDeployed(rpc, options.programId);
  const state = await readUnwindState(rpc, options.programId, options.usdcMint, options.owner);
  const table = await readVigilLookupTable(rpc, options.lookupTable, options.owner);

  // The asset the instruction names (any listed one).
  const held = state.positions.find((p) => p.mint === options.mint);
  let asset: Address;
  let assetView: AssetView;
  if (held === undefined) {
    asset = await deriveAssetAddress(options.programId, state.keys.pool, options.mint);
    const account = (await rpc.getAccount(asset, "confirmed")).account;
    if (account?.owner !== options.programId) {
      throw new UnwindStateError(`no asset listed for ${options.mint} (${asset})`);
    }
    assetView = decodeAsset(account.data);
    if (assetView.mint !== options.mint || assetView.pool !== state.keys.pool) {
      throw new UnwindStateError(`the asset account of ${options.mint} names another mint or pool`);
    }
  } else {
    asset = held.asset;
    assetView = held.assetView;
  }

  // The hedge account: flat, with cash.
  const trader = (await rpc.getAccount(state.keys.hedgeTrader, "confirmed")).account;
  if (trader?.owner !== PHOENIX_PROGRAM_ID) {
    throw new UnwindStateError(`no Phoenix trader account at ${state.keys.hedgeTrader}`);
  }
  const activity = decodeHedgeActivity(trader.data);
  if (!activity.flat) {
    throw new HedgeNotFlatError(
      `the hedge account is not flat, so its cash cannot come out yet: ${openItems(activity).join("; ")}. ` +
        "A keeper's rebalance_hedge closes the short (anyone may send it); run this command again once it is flat",
    );
  }
  if (activity.quoteLotCollateral <= 0n) {
    throw new NothingToWithdrawError(
      `the hedge account holds no cash (${activity.quoteLotCollateral.toString()} quote lots): nothing to withdraw`,
    );
  }
  const { record } = await simulateHealth(rpc, state);

  const createOwnerUsdc =
    state.ownerUsdcAccount === null
      ? createAssociatedTokenAccountIdempotent(
          options.owner,
          state.ownerUsdc,
          options.owner,
          options.usdcMint,
          SPL_TOKEN_PROGRAM_ID,
        )
      : null;
  const compose = (
    limit: number,
    lifetime: { blockhash: string; lastValidBlockHeight: bigint },
  ): ComposedHedgeCash =>
    composeHedgeCash({
      network: state.network,
      keys: state.keys,
      args: {
        asset,
        mint: options.mint,
        orderbook: assetView.orderbook,
        splineCollection: assetView.splineCollection,
        ownerUsdc: state.ownerUsdc,
      },
      createOwnerUsdc,
      vigilLookupTable: options.lookupTable,
      lookupTableAddresses: table.addresses,
      computeUnitLimit: limit,
      lifetime,
    });
  const simulate = async (
    composed: ComposedHedgeCash,
  ): Promise<{ event: HedgeCashWithdrawn; units: number }> => {
    const result = await rpc.simulateTransaction(wireBase64(composed.transaction), [
      state.keys.marginAccount,
      state.ownerUsdc,
    ]);
    if (result.err !== null) {
      throw new SimulationError(explainFailure(result.err, composed.labels), result.logs);
    }
    const event = findHedgeCashWithdrawn(result.logs, options.programId, state.keys.marginAccount);
    if (event === null) {
      throw new SimulationError(
        "the simulation passed but emitted no HedgeCashWithdrawn event",
        result.logs,
      );
    }
    if (event.repaid + event.toOwner !== event.withdrawn) {
      throw new SimulationError(
        "the event's repaid and to-owner amounts do not add up to what was withdrawn",
      );
    }
    return { event, units: result.unitsConsumed ?? MAX_COMPUTE_UNITS };
  };
  const first = await simulate(compose(400_000, await rpc.getLatestBlockhash("confirmed")));
  const lifetime = await rpc.getLatestBlockhash("confirmed");
  const composed = compose(measuredLimit(first.units), lifetime);
  const { event, units } = await simulate(composed);
  logger.info({ units }, "withdraw_from_hedge simulated twice, both passed");

  out("Hedge cash: the cash of a flat hedge account, debt first, the rest to the owner");
  out(field("owner", options.owner));
  out(field("hedge trader account", state.keys.hedgeTrader));
  out(field("hedge account", `flat; ${activity.quoteLotCollateral.toString()} quote lots of cash`));
  out(field("debt now (D, rounded up)", usdc(record.debt)));
  out("");
  out("What the transaction does, in order");
  composed.labels.forEach((label, i) => {
    out(`  ${i}. ${label}`);
  });
  out("");
  out("In plain words (from the simulation's own event)");
  out(field("Phoenix lets out", usdc(event.withdrawn)));
  out(field("to the debt", usdc(event.repaid)));
  out(field("to the owner's USDC account", usdc(event.toOwner)));
  out(field("debt after", usdc(event.debtAfter)));
  if (createOwnerUsdc !== null) {
    out(
      field(
        "owner's USDC account",
        "missing: created first (its rent is locked, back when it is closed)",
      ),
    );
  }
  out(field("accounts locked", `${composed.metrics.lockedAccounts} of 64`));
  out(field("size", `${composed.metrics.sizeBytes} of 1,232 bytes`));
  out(field("compute", `${units} units simulated`));
  out(field("network fee", `${formatSol(networkFeeLamports(composed.computeUnitLimit, 0n))} SOL`));
  out(
    "  If the state changes before landing (an order rests again, the cash moves), the program refuses and only the fee is spent.",
  );
  if (!options.send) {
    out("");
    out(
      "DRY RUN: nothing was signed or sent. Add --send --keypair <path> to send it (real funds).",
    );
    return 0;
  }

  const signer = await deps.loadSigner();
  assertSignerIs(signer, options.owner);
  const signed = await signAsOwner(signer, composed.transaction);
  out(field("signed", signed.signature));
  let sent: Awaited<ReturnType<typeof sendAndConfirm>>;
  try {
    sent = await sendAndConfirm(
      { rpc, writer: deps.writer, logger, sleep: deps.sleep, now: deps.now },
      signed,
      lifetime.lastValidBlockHeight,
    );
  } catch (error: unknown) {
    out(field("result", `NOT CONFIRMED: ${describeError(error)}`));
    return 1;
  }
  const readBack = await rpc.getMultipleAccounts(
    [state.keys.marginAccount, state.keys.hedgeTrader, state.ownerUsdc],
    "confirmed",
  );
  const [margin, hedge, ownerUsdc] = readBack.accounts;
  if (margin == null || hedge == null) {
    throw new UnwindStateError("the margin or hedge account cannot be read back");
  }
  const marginAfter = decodeMarginAccount(margin.data);
  const hedgeAfter = decodeHedgeActivity(hedge.data);
  const receipt: HedgeCashReceipt = {
    schema: HEDGE_CASH_RECEIPT_SCHEMA,
    writtenAt: deps.now().toISOString(),
    cluster: "mainnet-beta",
    programId: options.programId,
    owner: options.owner,
    marginAccount: state.keys.marginAccount,
    hedgeTrader: state.keys.hedgeTrader,
    debtBefore: record.debt.toString(),
    simulated: {
      withdrawn: event.withdrawn.toString(),
      repaid: event.repaid.toString(),
      toOwner: event.toOwner.toString(),
    },
    transaction: {
      signature: sent.signature,
      slot: sent.transaction.slot,
      blockTime: sent.transaction.blockTime ?? null,
      feeLamports: sent.transaction.fee.toString(),
      computeUnitsConsumed: sent.transaction.computeUnitsConsumed ?? null,
    },
    after: {
      debtShares: marginAfter.debtShares.toString(),
      hedgeCollateralQuoteLots: hedgeAfter.quoteLotCollateral.toString(),
      ownerUsdc: ownerUsdc == null ? null : decodeTokenAccount(ownerUsdc.data).amount.toString(),
    },
  };
  out(field("confirmed", `${sent.signature} at slot ${sent.transaction.slot}`));
  out(field("hedge cash after", `${hedgeAfter.quoteLotCollateral.toString()} quote lots`));
  out(field("debt shares after", marginAfter.debtShares.toString()));
  try {
    out(field("receipt", deps.saveReceipt(receipt)));
  } catch (error: unknown) {
    out(field("receipt", `NOT WRITTEN: ${describeError(error)}`));
    return 1;
  }
  return 0;
}
