import { setTimeout as sleep } from "node:timers/promises";

import pino from "pino";

import { connect } from "./chain.ts";
import { readConfig } from "./config.ts";
import { describeError, secretsOf } from "./errors.ts";
import { readState, writeState } from "./state.ts";
import type { KeeperState } from "./state.ts";
import { tick } from "./tick.ts";

const log = pino({ name: "vigil-keeper", level: process.env["LOG_LEVEL"] ?? "info" });
const config = readConfig(process.env);
const secrets = secretsOf(config.rpcUrl);
const chain = connect(config.rpcUrl, config.caller);

let state: KeeperState | null = await readState(config.stateFile);
log.info(
  {
    tickMs: config.tickMs,
    accrueIntervalS: config.accrueIntervalS,
    resumedFrom: state?.lastTickS ?? null,
  },
  "keeper started in simulation-only mode: no transaction is signed or sent",
);

const stop = new AbortController();
for (const signal of ["SIGINT", "SIGTERM"] as const) {
  process.on(signal, () => {
    log.info({ signal }, "stopping after the current tick");
    stop.abort();
  });
}

while (!stop.signal.aborted) {
  try {
    state = await tick(chain, log, state, config.accrueIntervalS);
    await writeState(config.stateFile, state);
  } catch (error: unknown) {
    log.error({ error: describeError(error, secrets) }, "tick failed");
  }
  // An abort wakes the sleep early; the loop condition then ends the process.
  await sleep(config.tickMs, undefined, { signal: stop.signal }).catch(() => undefined);
}
