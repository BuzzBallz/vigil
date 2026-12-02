/**
 * Environment: read `.env` next to `package.json`, validate with zod, stop
 * with the list of what is missing.
 *
 * Each command validates only the variables it uses, so the read-only
 * commands never need the path of a keypair.
 */

import { existsSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { isAbsolute, join } from "node:path";
import { fileURLToPath } from "node:url";
import { parseEnv } from "node:util";

import { isAddress } from "@solana/kit";
import type { Address } from "@solana/kit";
import { z } from "zod";

import { ConfigError } from "./errors.ts";
import type { LogLevel } from "./logger.ts";

/** Every key of `.env.example`. */
export const ENV_KEYS = [
  "SOLANA_RPC_URL",
  "PHOENIX_API_BASE_URL",
  "VIGIL_PROGRAM_ID",
  "VIGIL_OWNER_PUBKEY",
  "WALLET_KEYPAIR_PATH",
  "APP_LOG_LEVEL",
] as const;

export type EnvKey = (typeof ENV_KEYS)[number];

export type Command = "derive" | "status" | "register" | "register-send";

/** What each command needs. `register-send` is `register --send`. */
export const REQUIRED_KEYS: Readonly<Record<Command, readonly EnvKey[]>> = {
  derive: ["VIGIL_PROGRAM_ID", "VIGIL_OWNER_PUBKEY", "APP_LOG_LEVEL"],
  status: ["SOLANA_RPC_URL", "VIGIL_PROGRAM_ID", "VIGIL_OWNER_PUBKEY", "APP_LOG_LEVEL"],
  register: [
    "SOLANA_RPC_URL",
    "PHOENIX_API_BASE_URL",
    "VIGIL_PROGRAM_ID",
    "VIGIL_OWNER_PUBKEY",
    "APP_LOG_LEVEL",
  ],
  "register-send": [
    "SOLANA_RPC_URL",
    "PHOENIX_API_BASE_URL",
    "VIGIL_PROGRAM_ID",
    "VIGIL_OWNER_PUBKEY",
    "WALLET_KEYPAIR_PATH",
    "APP_LOG_LEVEL",
  ],
};

const httpsUrl = (name: string): z.ZodType<string> =>
  z.string().refine(
    (value) => {
      if (!URL.canParse(value)) {
        return false;
      }
      const url = new URL(value);
      return url.protocol === "https:" && url.username === "" && url.password === "";
    },
    { error: `${name} must be an https:// URL without embedded credentials` },
  );

const solanaAddress = (name: string): z.ZodType<Address> =>
  z.string().refine((value) => isAddress(value), {
    error: `${name} must be a base58 Solana address (32 bytes)`,
  });

const fieldSchemas = {
  SOLANA_RPC_URL: httpsUrl("SOLANA_RPC_URL"),
  PHOENIX_API_BASE_URL: httpsUrl("PHOENIX_API_BASE_URL")
    .refine(
      (value) => {
        const url = new URL(value);
        return (
          url.search === "" && url.hash === "" && (url.pathname === "/" || url.pathname === "")
        );
      },
      { error: "PHOENIX_API_BASE_URL must be a bare origin, without path, query or fragment" },
    )
    .transform((value) => new URL(value).origin),
  VIGIL_PROGRAM_ID: solanaAddress("VIGIL_PROGRAM_ID"),
  VIGIL_OWNER_PUBKEY: solanaAddress("VIGIL_OWNER_PUBKEY"),
  WALLET_KEYPAIR_PATH: z
    .string()
    .transform((value) => expandHome(value))
    .refine((value) => isAbsolute(value), {
      error: "WALLET_KEYPAIR_PATH must be absolute, or start with ~/ or $HOME/",
    }),
  APP_LOG_LEVEL: z.enum(["debug", "info", "warn", "error"], {
    error: "APP_LOG_LEVEL must be one of debug, info, warn, error",
  }),
} as const;

export interface Env {
  readonly SOLANA_RPC_URL: string;
  readonly PHOENIX_API_BASE_URL: string;
  readonly VIGIL_PROGRAM_ID: Address;
  readonly VIGIL_OWNER_PUBKEY: Address;
  readonly WALLET_KEYPAIR_PATH: string;
  readonly APP_LOG_LEVEL: LogLevel;
}

/** The validated variables of one command: the keys it requires, and only those. */
export type EnvFor<C extends Command> = Pick<Env, RequiredKeyOf<C>>;

interface RequiredKeyMap {
  derive: "VIGIL_PROGRAM_ID" | "VIGIL_OWNER_PUBKEY" | "APP_LOG_LEVEL";
  status: RequiredKeyMap["derive"] | "SOLANA_RPC_URL";
  register: RequiredKeyMap["status"] | "PHOENIX_API_BASE_URL";
  "register-send": RequiredKeyMap["register"] | "WALLET_KEYPAIR_PATH";
}
type RequiredKeyOf<C extends Command> = RequiredKeyMap[C];

/** `~/x` and `$HOME/x` become absolute; anything else is returned unchanged. */
export function expandHome(path: string): string {
  for (const prefix of ["~/", "$HOME/", "${HOME}/"]) {
    if (path.startsWith(prefix)) {
      return join(homedir(), path.slice(prefix.length));
    }
  }
  return path;
}

/**
 * Validate the variables `command` needs out of `source`.
 *
 * Throws one `ConfigError` naming every missing variable and every invalid
 * one. An empty value counts as missing: `.env.example` ships with empty values.
 */
export function parseEnvFor<C extends Command>(
  command: C,
  source: Readonly<Record<string, string | undefined>>,
): EnvFor<C> {
  const missing: string[] = [];
  const invalid: string[] = [];
  const values: Partial<Record<EnvKey, unknown>> = {};
  for (const key of REQUIRED_KEYS[command]) {
    const raw = source[key]?.trim();
    if (raw === undefined || raw === "") {
      missing.push(key);
      continue;
    }
    const parsed = fieldSchemas[key].safeParse(raw);
    if (parsed.success) {
      values[key] = parsed.data;
    } else {
      invalid.push(parsed.error.issues.map((issue) => issue.message).join("; "));
    }
  }
  if (missing.length > 0 || invalid.length > 0) {
    const parts: string[] = [];
    if (missing.length > 0) {
      parts.push(`missing environment variables: ${missing.join(", ")}`);
    }
    if (invalid.length > 0) {
      parts.push(`invalid environment variables: ${invalid.join(" | ")}`);
    }
    throw new ConfigError(
      `${parts.join(". ")}. Copy .env.example to .env in scripts/g0-mainnet and fill it in.`,
    );
  }
  return values as EnvFor<C>;
}

/** Path of the `.env` file: next to this package's `package.json`. */
export function dotEnvPath(): string {
  return fileURLToPath(new URL("../.env", import.meta.url));
}

/**
 * The variables of the `.env` file, overridden by the process environment.
 * A missing file is not an error: the variables may all come from the shell.
 */
export function readEnvSource(
  path: string = dotEnvPath(),
  processEnv: Readonly<Record<string, string | undefined>> = process.env,
): Record<string, string | undefined> {
  const fromFile: Record<string, string | undefined> = existsSync(path)
    ? parseEnv(readFileSync(path, "utf8"))
    : {};
  const merged: Record<string, string | undefined> = {};
  for (const key of ENV_KEYS) {
    const fromProcess = processEnv[key];
    merged[key] = fromProcess !== undefined && fromProcess !== "" ? fromProcess : fromFile[key];
  }
  return merged;
}

/** Read `.env` and the process environment, then validate for `command`. */
export function loadEnv<C extends Command>(command: C): EnvFor<C> {
  return parseEnvFor(command, readEnvSource());
}
