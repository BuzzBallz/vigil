/** What the three commands share: startup checks and the way they end. */

import { parseArgs } from "node:util";
import type { ParseArgsOptionsConfig } from "node:util";

import type { Address } from "@solana/kit";

import { MAINNET_USDC_MINT } from "../constants.ts";
import type { EnvFor } from "../env.ts";
import { ConfigError, describeError, G0Error } from "../errors.ts";
import { createLogger } from "../logger.ts";
import type { Logger } from "../logger.ts";
import { deriveAddresses } from "../pda.ts";
import type { DerivedAddresses } from "../pda.ts";
import { assertProgramIdMatchesRepository } from "../program-id.ts";

/** What every command needs from the environment. */
type BaseEnv = EnvFor<"derive">;

export interface Startup {
  readonly logger: Logger;
  readonly derived: DerivedAddresses;
}

/**
 * Check the program id against the program source and derive every address.
 * Nothing here touches the network.
 */
export async function startup(env: BaseEnv, module: string): Promise<Startup> {
  const logger = createLogger(env.APP_LOG_LEVEL, module);
  const programId: Address = env.VIGIL_PROGRAM_ID;
  const declared = assertProgramIdMatchesRepository(programId);
  logger.info({ programId: declared }, "VIGIL_PROGRAM_ID matches declare_id! in programs/vigil");
  const derived = await deriveAddresses(programId, MAINNET_USDC_MINT, env.VIGIL_OWNER_PUBKEY);
  return { logger, derived };
}

/**
 * `parseArgs` in strict mode, with its errors (unknown option, missing value)
 * reported as configuration errors: a mistyped flag must stop the command.
 */
export function parseCliArgs<T extends ParseArgsOptionsConfig>(
  options: T,
): ReturnType<typeof parseArgs<{ options: T; strict: true; allowPositionals: false }>>["values"] {
  try {
    return parseArgs({ options, strict: true, allowPositionals: false }).values;
  } catch (error: unknown) {
    throw new ConfigError(
      `invalid command line: ${error instanceof Error ? error.message : String(error)} (try --help)`,
    );
  }
}

/** Host of a URL, for logs: the path and query of an RPC URL can carry an API key. */
export function hostOf(url: string): string {
  return new URL(url).host;
}

/**
 * Run a command and turn anything thrown into one stderr line and a non-zero
 * exit code. `process.exit` is never called, so pending output is flushed.
 */
export function runCli(main: () => Promise<number>): void {
  main().then(
    (code) => {
      process.exitCode = code;
    },
    (error: unknown) => {
      const expected = error instanceof G0Error;
      const prefix = error instanceof ConfigError ? "configuration error" : "error";
      process.stderr.write(`${prefix}: ${describeError(error)}\n`);
      if (!expected && error instanceof Error && error.stack !== undefined) {
        process.stderr.write(`${error.stack}\n`);
      }
      process.exitCode = 1;
    },
  );
}
