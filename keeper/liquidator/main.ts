/**
 * The liquidator's entry point: `node liquidator/main.ts [--once] [--send]` from `keeper/`.
 *
 * Default: simulation only. Nothing is signed or sent and no key is read; the fee payer of the
 * simulations is `LIQUIDATOR_ADDRESS`. `--send` also needs `LIQUIDATOR_KEYPAIR_PATH` and
 * `LIQUIDATOR_MAX_REPAY_USDC`. Exit codes: 0 normal end (`--once`, or a signal), 2 configuration
 * or key file refused, 1 any other failure (`--once`: the pass failed).
 */

import { setTimeout as sleep } from "node:timers/promises";

import pino from "pino";

import { describeError } from "../src/errors.ts";
import type { Context } from "./account.ts";
import { connect } from "./chain.ts";
import { readSettings } from "./config.ts";
import type { Settings } from "./config.ts";
import { ConfigError, KeyFileError } from "./errors.ts";
import { holdExit } from "./exit.ts";
import { fileReceiptWriter } from "./receipts.ts";
import { runPass } from "./run.ts";
import { loadKeyFile } from "./signer.ts";
import type { LiquidatorSigner } from "./signer.ts";

const bootLog = pino({ name: "vigil-liquidator" });

async function main(): Promise<number> {
  let settings: Settings;
  try {
    settings = readSettings(process.argv.slice(2), process.env);
  } catch (error: unknown) {
    if (error instanceof ConfigError) {
      bootLog.error({ problems: error.problems }, error.message);
      return 2;
    }
    throw error;
  }
  const log = pino({ name: "vigil-liquidator", level: settings.logLevel });

  let signer: LiquidatorSigner | null = null;
  if (settings.mode === "send" && settings.keypairPath !== null) {
    try {
      signer = await loadKeyFile(settings.keypairPath, settings.liquidator);
    } catch (error: unknown) {
      if (error instanceof KeyFileError) {
        log.error({ error: describeError(error) }, "send mode refused: the key file");
        return 2;
      }
      throw error;
    }
  }

  const chain = connect(settings.rpcUrl, log);
  const genesisHash = await chain.genesisHash();
  const ctx: Context = {
    chain,
    log,
    settings,
    signer,
    exit: holdExit(settings.saleCostBps),
    receipts: fileReceiptWriter(settings.receiptDir),
    now: () => new Date(),
    genesisHash,
  };
  log.info(
    {
      mode: settings.mode,
      once: settings.once,
      liquidator: settings.liquidator,
      genesisHash,
      programId: chain.programId,
      maxRepayAtoms: settings.maxRepay?.toString() ?? null,
      capMarginBps: settings.capMarginBps.toString(),
      minProfitAtoms: settings.minProfit.toString(),
      saleCostBps: settings.saleCostBps.toString(),
      solPriceAtoms: settings.solPriceAtoms.toString(),
      computeUnitPriceMicroLamports: settings.microLamportsPerUnit.toString(),
      hedgeFirst: settings.hedgeFirst,
      lookupTable: settings.lookupTable,
      tickMs: settings.tickMs,
      exit: ctx.exit.kind,
    },
    settings.mode === "send"
      ? "liquidator started in SEND mode: profitable liquidations are signed and sent"
      : "liquidator started in simulation-only mode: no transaction is signed or sent",
  );

  if (settings.once) {
    try {
      await runPass(ctx);
      return 0;
    } catch (error: unknown) {
      log.error({ error: describeError(error) }, "pass failed");
      return 1;
    }
  }

  const stop = new AbortController();
  for (const signal of ["SIGINT", "SIGTERM"] as const) {
    process.on(signal, () => {
      log.info({ signal }, "stopping after the current pass");
      stop.abort();
    });
  }
  while (!stop.signal.aborted) {
    try {
      await runPass(ctx);
    } catch (error: unknown) {
      log.error({ error: describeError(error) }, "pass failed; next attempt at the next tick");
    }
    // An abort wakes the sleep early; the loop condition then ends the process.
    await sleep(settings.tickMs, undefined, { signal: stop.signal }).catch(() => undefined);
  }
  return 0;
}

try {
  process.exitCode = await main();
} catch (error: unknown) {
  bootLog.error({ error: describeError(error) }, "liquidator failed");
  process.exitCode = 1;
}
