export interface Config {
  readonly rpcUrl: string;
  /** Fee payer of the simulations: an address, never a key. */
  readonly caller: string;
  readonly tickMs: number;
  readonly accrueIntervalS: number;
  readonly stateFile: string;
  /** Address lookup table for the fixed accounts: `rebalance_hedge` does not fit a packet without one. */
  readonly lookupTable: string | null;
}

function required(env: NodeJS.ProcessEnv, name: string): string {
  const value = env[name];
  if (value === undefined || value === "") {
    throw new Error(`${name} is not set`);
  }
  return value;
}

function positiveInt(env: NodeJS.ProcessEnv, name: string, fallback: number): number {
  const raw = env[name];
  if (raw === undefined) {
    return fallback;
  }
  const value = Number(raw);
  if (!Number.isInteger(value) || value <= 0) {
    throw new Error(`${name} must be a positive integer`);
  }
  return value;
}

export function readConfig(env: NodeJS.ProcessEnv): Config {
  return {
    rpcUrl: required(env, "KEEPER_RPC_URL"),
    caller: required(env, "KEEPER_CALLER"),
    tickMs: positiveInt(env, "KEEPER_TICK_MS", 30_000),
    accrueIntervalS: positiveInt(env, "KEEPER_ACCRUE_INTERVAL_S", 3_600),
    stateFile: env["KEEPER_STATE_FILE"] ?? "keeper-state.json",
    lookupTable: env["KEEPER_LOOKUP_TABLE"] === "" ? null : (env["KEEPER_LOOKUP_TABLE"] ?? null),
  };
}
