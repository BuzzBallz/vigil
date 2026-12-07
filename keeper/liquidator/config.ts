/**
 * Configuration from the environment and the command line, validated at startup. Every missing or
 * invalid variable is listed in one `ConfigError`; no value is ever echoed (the RPC URL can carry
 * an API key).
 *
 * Send mode needs all three of `--send`, `LIQUIDATOR_KEYPAIR_PATH` and `LIQUIDATOR_MAX_REPAY_USDC`;
 * any of them alone is refused. Without `--send` nothing is signed and the key file is not read.
 */

import { fileURLToPath } from "node:url";

import { address, isAddress } from "@solana/kit";
import type { Address } from "@solana/kit";
import { z } from "zod";

import { ConfigError } from "./errors.ts";
import { MAX_CAP_MARGIN_BPS } from "./plan.ts";

export interface Settings {
  readonly mode: "simulate" | "send";
  readonly once: boolean;
  readonly rpcUrl: string;
  /** The liquidator's address: fee payer, signer of `liquidate`, owner of its token accounts. */
  readonly liquidator: Address;
  /** Send mode only (null otherwise): read once, at startup. */
  readonly keypairPath: string | null;
  /** USDC atoms; null: no maximum (simulation mode only). */
  readonly maxRepay: bigint | null;
  /** Bps taken off the program's cap when the cap sets the repayment (0 to 1,000). */
  readonly capMarginBps: bigint;
  /** USDC atoms, may be negative. */
  readonly minProfit: bigint;
  readonly saleCostBps: bigint;
  /** USDC atoms per SOL, to value the network fee. */
  readonly solPriceAtoms: bigint;
  readonly microLamportsPerUnit: bigint;
  readonly hedgeFirst: boolean;
  /** Used only for a transaction that does not fit 1,232 bytes and 64 accounts without it. */
  readonly lookupTable: Address | null;
  readonly tickMs: number;
  readonly receiptDir: string;
  readonly logLevel: string;
}

const U64_MAX = 2n ** 64n - 1n;
const DEFAULT_RECEIPT_DIR = fileURLToPath(new URL("../../docs/receipts/", import.meta.url));

/** `"12.5"` or `"-0.25"` with at most 6 decimals, as USDC atoms. */
export function parseSignedUsdc(text: string): bigint | null {
  const match = /^(-?)(\d+)(?:\.(\d{1,6}))?$/.exec(text.trim());
  if (match?.[2] === undefined) {
    return null;
  }
  const atoms = BigInt(match[2]) * 1_000_000n + BigInt((match[3] ?? "").padEnd(6, "0"));
  if (atoms > U64_MAX) {
    return null;
  }
  return match[1] === "-" ? -atoms : atoms;
}

const usdc = (what: string, positive: boolean): z.ZodType<bigint, string> =>
  z.string().transform((text, ctx) => {
    const atoms = parseSignedUsdc(text);
    if (atoms === null || (positive && atoms <= 0n)) {
      ctx.addIssue({
        code: "custom",
        message: `${what}: a USDC amount${positive ? " above zero" : ""} with at most 6 decimals`,
      });
      return z.NEVER;
    }
    return atoms;
  });

const integer = (what: string, min: bigint, max: bigint): z.ZodType<bigint, string> =>
  z.string().transform((text, ctx) => {
    if (!/^\d+$/.test(text.trim()) || BigInt(text.trim()) < min || BigInt(text.trim()) > max) {
      ctx.addIssue({
        code: "custom",
        message: `${what}: an integer from ${min.toString()} to ${max.toString()}`,
      });
      return z.NEVER;
    }
    return BigInt(text.trim());
  });

const required = (name: string): { error: (issue: { input?: unknown }) => string } => ({
  error: (issue) => (issue.input === undefined ? `${name} is not set` : `${name} is invalid`),
});

const schema = z.object({
  LIQUIDATOR_RPC_URL: z
    .string(required("LIQUIDATOR_RPC_URL"))
    .refine((text) => /^https?:\/\/\S+$/.test(text), "LIQUIDATOR_RPC_URL: an http(s) URL"),
  LIQUIDATOR_ADDRESS: z
    .string(required("LIQUIDATOR_ADDRESS"))
    .refine((text) => isAddress(text), "LIQUIDATOR_ADDRESS: a base58 Solana address"),
  LIQUIDATOR_SOL_PRICE_USDC: z
    .string(required("LIQUIDATOR_SOL_PRICE_USDC"))
    .pipe(usdc("LIQUIDATOR_SOL_PRICE_USDC", true)),
  LIQUIDATOR_LOOKUP_TABLE: z
    .string()
    .refine((text) => isAddress(text), "LIQUIDATOR_LOOKUP_TABLE: a base58 Solana address")
    .optional(),
  LIQUIDATOR_KEYPAIR_PATH: z.string().min(1, "LIQUIDATOR_KEYPAIR_PATH: a file path").optional(),
  LIQUIDATOR_MAX_REPAY_USDC: z.string().pipe(usdc("LIQUIDATOR_MAX_REPAY_USDC", true)).optional(),
  LIQUIDATOR_CAP_MARGIN_BPS: z
    .string()
    .pipe(integer("LIQUIDATOR_CAP_MARGIN_BPS", 0n, MAX_CAP_MARGIN_BPS))
    .default(50n),
  LIQUIDATOR_MIN_PROFIT_USDC: z
    .string()
    .pipe(usdc("LIQUIDATOR_MIN_PROFIT_USDC", false))
    .default(0n),
  LIQUIDATOR_SALE_COST_BPS: z
    .string()
    .pipe(integer("LIQUIDATOR_SALE_COST_BPS", 0n, 10_000n))
    .default(100n),
  LIQUIDATOR_CU_PRICE_MICROLAMPORTS: z
    .string()
    .pipe(integer("LIQUIDATOR_CU_PRICE_MICROLAMPORTS", 0n, 10_000_000n))
    .default(0n),
  LIQUIDATOR_HEDGE_FIRST: z
    .enum(["true", "false"], { error: "LIQUIDATOR_HEDGE_FIRST: true or false" })
    .default("true"),
  LIQUIDATOR_TICK_MS: z
    .string()
    .pipe(integer("LIQUIDATOR_TICK_MS", 1_000n, 3_600_000n))
    .default(15_000n),
  LIQUIDATOR_RECEIPT_DIR: z
    .string()
    .min(1, "LIQUIDATOR_RECEIPT_DIR: a directory")
    .default(DEFAULT_RECEIPT_DIR),
  LIQUIDATOR_LOG_LEVEL: z
    .enum(["fatal", "error", "warn", "info", "debug", "trace"], {
      error: "LIQUIDATOR_LOG_LEVEL: fatal, error, warn, info, debug or trace",
    })
    .default("info"),
});

/** Every variable the liquidator reads (an empty string counts as unset). */
export const VARIABLES = Object.keys(schema.shape);

/** Parse the command line and the environment; throws one `ConfigError` listing every problem. */
export function readSettings(argv: readonly string[], env: NodeJS.ProcessEnv): Settings {
  const problems: string[] = [];
  let send = false;
  let once = false;
  for (const arg of argv) {
    if (arg === "--send") send = true;
    else if (arg === "--once") once = true;
    else problems.push(`unknown argument ${JSON.stringify(arg)} (accepted: --once, --send)`);
  }
  const input: Record<string, string> = {};
  for (const name of VARIABLES) {
    const value = env[name];
    if (value !== undefined && value !== "") {
      input[name] = value;
    }
  }
  const parsed = schema.safeParse(input);
  if (!parsed.success) {
    problems.push(...parsed.error.issues.map((issue) => issue.message));
  }
  if (send) {
    if (input["LIQUIDATOR_KEYPAIR_PATH"] === undefined) {
      problems.push("send mode needs LIQUIDATOR_KEYPAIR_PATH (no key is read without --send)");
    }
    if (input["LIQUIDATOR_MAX_REPAY_USDC"] === undefined) {
      problems.push("send mode needs LIQUIDATOR_MAX_REPAY_USDC");
    }
  }
  if (!parsed.success || problems.length > 0) {
    throw new ConfigError(problems);
  }
  const data = parsed.data;
  return {
    mode: send ? "send" : "simulate",
    once,
    rpcUrl: data.LIQUIDATOR_RPC_URL,
    liquidator: data.LIQUIDATOR_ADDRESS,
    keypairPath: send ? (data.LIQUIDATOR_KEYPAIR_PATH ?? null) : null,
    maxRepay: data.LIQUIDATOR_MAX_REPAY_USDC ?? null,
    capMarginBps: data.LIQUIDATOR_CAP_MARGIN_BPS,
    minProfit: data.LIQUIDATOR_MIN_PROFIT_USDC,
    saleCostBps: data.LIQUIDATOR_SALE_COST_BPS,
    solPriceAtoms: data.LIQUIDATOR_SOL_PRICE_USDC,
    microLamportsPerUnit: data.LIQUIDATOR_CU_PRICE_MICROLAMPORTS,
    hedgeFirst: data.LIQUIDATOR_HEDGE_FIRST === "true",
    lookupTable:
      data.LIQUIDATOR_LOOKUP_TABLE === undefined ? null : address(data.LIQUIDATOR_LOOKUP_TABLE),
    tickMs: Number(data.LIQUIDATOR_TICK_MS),
    receiptDir: data.LIQUIDATOR_RECEIPT_DIR,
    logLevel: data.LIQUIDATOR_LOG_LEVEL,
  };
}
