/**
 * The quote service's answers, parsed and read. No I/O.
 *
 * Shapes: the Metis Swap API's OpenAPI document (`/quote`, `/swap-instructions`),
 * read on 3 Dec 2026 [R]. The service says it is no longer actively maintained
 * and superseded by its "Swap V2" [R]; these schemas are loose on unknown fields
 * and strict on every field the composition relies on, so a change of shape is a
 * refusal, never a guess. Canned answers: `test/fixtures/unwind/`.
 */

import { AccountRole, isAddress } from "@solana/kit";
import type { AccountMeta, Address, Instruction } from "@solana/kit";
import { z } from "zod";

import { base64ToBytes, bytesToHex } from "../bytes.ts";
import { QuoteServiceError } from "./errors.ts";
import { ROUTE_DISCRIMINATORS } from "./ids.ts";

const addressSchema = z
  .string()
  .refine((value) => isAddress(value), { error: "not a base58 Solana address" });

const atomsSchema = z
  .string()
  .regex(/^\d{1,20}$/, { error: "not an integer amount" })
  .transform((value) => BigInt(value));

const decimalSchema = z.string().regex(/^-?\d+(\.\d+)?$/, { error: "not a decimal number" });

const quoteSchema = z.looseObject({
  inputMint: addressSchema,
  inAmount: atomsSchema,
  outputMint: addressSchema,
  outAmount: atomsSchema,
  otherAmountThreshold: atomsSchema,
  swapMode: z.enum(["ExactIn", "ExactOut"]),
  slippageBps: z.int().min(0).max(10_000),
  platformFee: z.looseObject({ amount: z.string().optional(), feeBps: z.int() }).nullish(),
  priceImpactPct: decimalSchema,
  routePlan: z
    .array(
      z.looseObject({
        swapInfo: z.looseObject({
          ammKey: addressSchema,
          label: z.string().optional(),
          inputMint: addressSchema,
          outputMint: addressSchema,
          inAmount: atomsSchema,
          outAmount: atomsSchema,
        }),
        percent: z.int().nullish(),
      }),
    )
    .min(1),
  contextSlot: z.int().nonnegative().optional(),
});

/** The parsed quote, and the raw JSON object to send back to `/swap-instructions`. */
export interface Quote {
  readonly inputMint: Address;
  readonly outputMint: Address;
  readonly inAmount: bigint;
  readonly outAmount: bigint;
  readonly otherAmountThreshold: bigint;
  readonly swapMode: "ExactIn" | "ExactOut";
  readonly slippageBps: number;
  readonly platformFeeBps: number;
  /** As the service writes it: a fraction (0.01 = 1 %) [I], see `priceImpactBps`. */
  readonly priceImpactPct: string;
  readonly hops: readonly { readonly label: string; readonly ammKey: Address }[];
  readonly contextSlot: number | undefined;
  readonly raw: unknown;
}

function issues(error: z.ZodError): string {
  return error.issues.map((issue) => `${issue.path.join(".")}: ${issue.message}`).join("; ");
}

export function parseQuote(raw: unknown): Quote {
  if (typeof raw === "object" && raw !== null && "error" in raw) {
    throw new QuoteServiceError(`the quote service refused: ${JSON.stringify(raw).slice(0, 300)}`);
  }
  const parsed = quoteSchema.safeParse(raw);
  if (!parsed.success) {
    throw new QuoteServiceError(`quote: unexpected shape: ${issues(parsed.error)}`);
  }
  const q = parsed.data;
  return {
    inputMint: q.inputMint,
    outputMint: q.outputMint,
    inAmount: q.inAmount,
    outAmount: q.outAmount,
    otherAmountThreshold: q.otherAmountThreshold,
    swapMode: q.swapMode,
    slippageBps: q.slippageBps,
    platformFeeBps: q.platformFee?.feeBps ?? 0,
    priceImpactPct: q.priceImpactPct,
    hops: q.routePlan.map((step) => ({
      label: step.swapInfo.label ?? "unlabelled",
      ammKey: step.swapInfo.ammKey,
    })),
    contextSlot: q.contextSlot,
    raw,
  };
}

const instructionSchema = z.looseObject({
  programId: addressSchema,
  accounts: z.array(
    z.looseObject({ pubkey: addressSchema, isSigner: z.boolean(), isWritable: z.boolean() }),
  ),
  data: z.string().regex(/^[A-Za-z0-9+/]*={0,2}$/, { error: "not base64" }),
});

const swapInstructionsSchema = z.looseObject({
  computeBudgetInstructions: z.array(instructionSchema),
  setupInstructions: z.array(instructionSchema),
  swapInstruction: instructionSchema,
  cleanupInstruction: instructionSchema.nullish(),
  otherInstructions: z.array(instructionSchema),
  tokenLedgerInstruction: instructionSchema.nullish(),
  addressLookupTableAddresses: z.array(addressSchema),
  simulationError: z.unknown().optional(),
});

/** The route's instructions as kit instructions, grouped as the service returns them. */
export interface SwapInstructions {
  readonly computeBudget: readonly Instruction[];
  readonly setup: readonly Instruction[];
  readonly swap: Instruction;
  readonly cleanup: Instruction | null;
  readonly other: readonly Instruction[];
  readonly tokenLedger: Instruction | null;
  readonly lookupTables: readonly Address[];
}

function toKit(instruction: z.infer<typeof instructionSchema>): Instruction {
  const accounts: AccountMeta[] = instruction.accounts.map((meta) => ({
    address: meta.pubkey,
    role: meta.isSigner
      ? meta.isWritable
        ? AccountRole.WRITABLE_SIGNER
        : AccountRole.READONLY_SIGNER
      : meta.isWritable
        ? AccountRole.WRITABLE
        : AccountRole.READONLY,
  }));
  return { programAddress: instruction.programId, accounts, data: base64ToBytes(instruction.data) };
}

export function parseSwapInstructions(raw: unknown): SwapInstructions {
  if (typeof raw === "object" && raw !== null && "error" in raw) {
    throw new QuoteServiceError(
      `the quote service refused the swap instructions: ${JSON.stringify(raw).slice(0, 300)}`,
    );
  }
  const parsed = swapInstructionsSchema.safeParse(raw);
  if (!parsed.success) {
    throw new QuoteServiceError(`swap-instructions: unexpected shape: ${issues(parsed.error)}`);
  }
  const s = parsed.data;
  return {
    computeBudget: s.computeBudgetInstructions.map(toKit),
    setup: s.setupInstructions.map(toKit),
    swap: toKit(s.swapInstruction),
    cleanup: s.cleanupInstruction == null ? null : toKit(s.cleanupInstruction),
    other: s.otherInstructions.map(toKit),
    tokenLedger: s.tokenLedgerInstruction == null ? null : toKit(s.tokenLedgerInstruction),
    lookupTables: s.addressLookupTableAddresses,
  };
}

/** What the route instruction itself enforces, read from its data. */
export interface RouteTerms {
  readonly kind: keyof typeof ROUTE_DISCRIMINATORS;
  readonly inAmount: bigint;
  readonly quotedOutAmount: bigint;
  readonly slippageBps: number;
  readonly platformFeeBps: number;
}

const ROUTE_TAIL = 8 + 8 + 2 + 1;

/**
 * The last 19 bytes of `route` and `shared_accounts_route`:
 * `in_amount u64, quoted_out_amount u64, slippage_bps u16, platform_fee_bps u8`.
 * `null` for any other instruction.
 */
export function readRouteTerms(data: Uint8Array): RouteTerms | null {
  if (data.length < 8 + 4 + ROUTE_TAIL) {
    return null;
  }
  const discriminator = bytesToHex(data.subarray(0, 8));
  const kind = (Object.keys(ROUTE_DISCRIMINATORS) as (keyof typeof ROUTE_DISCRIMINATORS)[]).find(
    (name) => ROUTE_DISCRIMINATORS[name] === discriminator,
  );
  if (kind === undefined) {
    return null;
  }
  const view = new DataView(data.buffer, data.byteOffset + data.length - ROUTE_TAIL, ROUTE_TAIL);
  return {
    kind,
    inAmount: view.getBigUint64(0, true),
    quotedOutAmount: view.getBigUint64(8, true),
    slippageBps: view.getUint16(16, true),
    platformFeeBps: view.getUint8(18),
  };
}

/**
 * The least USDC the route can deliver without failing: `quoted_out` less the
 * slippage the instruction carries, rounded down, and never above the quote's
 * `otherAmountThreshold` [I: the route program's own rounding is not published;
 * the floor is the conservative reading].
 */
export function guaranteedMinimum(terms: RouteTerms, otherAmountThreshold: bigint): bigint {
  const floor = (terms.quotedOutAmount * BigInt(10_000 - terms.slippageBps)) / 10_000n;
  return floor < otherAmountThreshold ? floor : otherAmountThreshold;
}

/**
 * The quote's price impact in basis points, rounded up, read as a fraction
 * (0.01 = 1 %). [I] The field is named `...Pct` but the measured values only
 * fit a fraction: on 3 Dec 2026, 0.06 TSLAx gave 0.000058 then 0.00047 and
 * 2.4 TSLAx gave 0.00126, while the price per share the route paid was 0.08 %
 * lower for the larger sale; read as a percent, 0.00126 % could not explain
 * that. Reading it as a fraction is the stricter of the two.
 */
export function priceImpactBps(priceImpactPct: string): bigint {
  const negative = priceImpactPct.startsWith("-");
  const unsigned = negative ? priceImpactPct.slice(1) : priceImpactPct;
  const [whole = "0", fraction = ""] = unsigned.split(".");
  const scale = 10n ** BigInt(fraction.length);
  const numerator = BigInt(whole) * scale + BigInt(fraction === "" ? "0" : fraction);
  const bps = (numerator * 10_000n + scale - 1n) / scale;
  return negative ? -((numerator * 10_000n) / scale) : bps;
}
