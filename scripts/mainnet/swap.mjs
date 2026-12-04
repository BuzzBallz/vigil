#!/usr/bin/env node
// A small swap for the guarded launch: SOL, USDC and TSLAx only, through Jupiter's public API.
//
//   node scripts/mainnet/swap.mjs --from SOL --to USDC --amount 0.381
//   node scripts/mainnet/swap.mjs --from USDC --to TSLAx --amount 11 --send --keypair <path>
//
// Without --send it asks for a quote, checks it, has the cluster simulate the transaction and
// stops: nothing is signed and no key file is read. With --send and --keypair it does the same on
// a fresh quote, then signs, sends, waits for the confirmation and writes a receipt under
// docs/receipts/. Node's standard library only. The price is protected by the route itself: the
// swap program fails the transaction when the output is below the quote's minimum.

/* global process, console, fetch, Buffer, setTimeout, URLSearchParams */

import { createPrivateKey, createPublicKey, sign } from "node:crypto";
import { readFile, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const RPC = process.env.SOLANA_RPC_URL ?? "https://api.mainnet-beta.solana.com";
const JUPITER = "https://lite-api.jup.ag/swap/v1";
const DEFAULT_OWNER = "XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM";
const TOKENS = {
  SOL: { mint: "So11111111111111111111111111111111111111112", decimals: 9 },
  USDC: { mint: "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v", decimals: 6 },
  TSLAx: { mint: "XsDoVfqeBukxuZHWhdvWHBhgEHjGNst4MLodqsJHzoB", decimals: 8 },
};
const MAX_SLIPPAGE_BPS = 100;
const MAX_PRICE_IMPACT = 0.005;
const ALPHABET = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

class SwapError extends Error {}

function b58encode(bytes) {
  let number = 0n;
  for (const byte of bytes) number = (number << 8n) | BigInt(byte);
  let text = "";
  while (number > 0n) {
    text = ALPHABET[Number(number % 58n)] + text;
    number /= 58n;
  }
  for (const byte of bytes) {
    if (byte !== 0) break;
    text = "1" + text;
  }
  return text;
}

/** A decimal amount as raw units, exactly; more decimals than the token has is an error. */
function toRaw(text, decimals) {
  if (!/^\d+(\.\d+)?$/.test(text)) throw new SwapError(`--amount ${text}: a positive decimal`);
  const [whole, fraction = ""] = text.split(".");
  if (fraction.length > decimals)
    throw new SwapError(`--amount ${text}: at most ${decimals} decimals`);
  const raw =
    BigInt(whole) * 10n ** BigInt(decimals) + BigInt(fraction.padEnd(decimals, "0") || "0");
  if (raw <= 0n) throw new SwapError("--amount must be above zero");
  return raw;
}

function fromRaw(raw, decimals) {
  const value = BigInt(raw);
  const whole = value / 10n ** BigInt(decimals);
  const fraction = (value % 10n ** BigInt(decimals)).toString().padStart(decimals, "0");
  return `${whole}.${fraction}`;
}

async function rpc(method, params) {
  for (const wait of [0, 1000, 2000, 4000, 8000]) {
    if (wait > 0) await new Promise((resolve) => setTimeout(resolve, wait));
    const response = await fetch(RPC, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
    });
    if (response.status === 429) continue;
    const body = await response.json();
    if (body.error) throw new SwapError(`${method}: ${body.error.message}`);
    return body.result;
  }
  throw new SwapError(`${method}: the endpoint keeps answering 429`);
}

async function balances(owner) {
  const lamports = (await rpc("getBalance", [owner, { commitment: "confirmed" }])).value;
  const held = {};
  for (const symbol of ["USDC", "TSLAx"]) {
    const result = await rpc("getTokenAccountsByOwner", [
      owner,
      { mint: TOKENS[symbol].mint },
      { encoding: "jsonParsed", commitment: "confirmed" },
    ]);
    held[symbol] = result.value
      .reduce((sum, entry) => sum + BigInt(entry.account.data.parsed.info.tokenAmount.amount), 0n)
      .toString();
  }
  return { lamports: String(lamports), ...held };
}

function show(label, value) {
  console.log(`${label.padEnd(34)}: ${value}`);
}

function describe(held) {
  return `${fromRaw(held.lamports, 9)} SOL, ${fromRaw(held.USDC, 6)} USDC, ${fromRaw(held.TSLAx, 8)} TSLAx`;
}

function parse(argv) {
  const options = { owner: DEFAULT_OWNER, send: false, priority: "1000" };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    if (flag === "--send") options.send = true;
    else if (
      [
        "--from",
        "--to",
        "--amount",
        "--slippage-bps",
        "--keypair",
        "--owner",
        "--priority-lamports",
      ].includes(flag)
    ) {
      const value = argv[(i += 1)];
      if (value === undefined) throw new SwapError(`${flag} needs a value`);
      options[flag.slice(2).replace(/-([a-z])/g, (_, c) => c.toUpperCase())] = value;
    } else throw new SwapError(`unknown argument ${flag}`);
  }
  for (const name of ["from", "to", "amount"]) {
    if (options[name] === undefined) throw new SwapError(`--${name} is required`);
  }
  if (!TOKENS[options.from] || !TOKENS[options.to] || options.from === options.to) {
    throw new SwapError("--from and --to are two different tokens among SOL, USDC and TSLAx");
  }
  const defaultSlippage = options.from === "TSLAx" || options.to === "TSLAx" ? 50 : 30;
  options.slippageBps = Number(options.slippageBps ?? defaultSlippage);
  if (
    !Number.isInteger(options.slippageBps) ||
    options.slippageBps < 1 ||
    options.slippageBps > MAX_SLIPPAGE_BPS
  ) {
    throw new SwapError(`--slippage-bps is an integer from 1 to ${MAX_SLIPPAGE_BPS}`);
  }
  if (!/^\d+$/.test(options.priorityLamports ?? options.priority))
    throw new SwapError("--priority-lamports is an integer");
  options.priority = Number(options.priorityLamports ?? options.priority);
  if (options.priority > 100_000)
    throw new SwapError("--priority-lamports above 100,000 is refused");
  if (options.send && options.keypair === undefined)
    throw new SwapError("--send needs --keypair <path>");
  return options;
}

/** A quote and its transaction, checked: the terms asked, one signer, the owner pays. */
async function build(options) {
  const input = TOKENS[options.from];
  const output = TOKENS[options.to];
  const raw = toRaw(options.amount, input.decimals);
  const query = new URLSearchParams({
    inputMint: input.mint,
    outputMint: output.mint,
    amount: raw.toString(),
    slippageBps: String(options.slippageBps),
    swapMode: "ExactIn",
    restrictIntermediateTokens: "true",
    // Observed on 4 Dec 2026: routes through this venue quote a price the simulation then misses,
    // so the swap program refuses them (6001). Leaving it out avoids a refused run.
    excludeDexes: "DefiTuna",
  });
  const quoteResponse = await fetch(`${JUPITER}/quote?${query}`);
  if (!quoteResponse.ok)
    throw new SwapError(`the quote service answered HTTP ${quoteResponse.status}`);
  const quote = await quoteResponse.json();
  if (
    quote.inputMint !== input.mint ||
    quote.outputMint !== output.mint ||
    quote.inAmount !== raw.toString()
  ) {
    throw new SwapError("the quote is not for what was asked");
  }
  if (quote.swapMode !== "ExactIn" || quote.slippageBps !== options.slippageBps) {
    throw new SwapError("the quote's mode or slippage is not what was asked");
  }
  const impact = Number(quote.priceImpactPct);
  if (!(impact >= 0) || impact > MAX_PRICE_IMPACT) {
    throw new SwapError(`price impact ${quote.priceImpactPct} is above ${MAX_PRICE_IMPACT}`);
  }
  if (
    BigInt(quote.otherAmountThreshold) <= 0n ||
    BigInt(quote.outAmount) < BigInt(quote.otherAmountThreshold)
  ) {
    throw new SwapError("the quote's minimum is not usable");
  }
  const swapResponse = await fetch(`${JUPITER}/swap`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      quoteResponse: quote,
      userPublicKey: options.owner,
      wrapAndUnwrapSol: true,
      dynamicComputeUnitLimit: true,
      prioritizationFeeLamports: options.priority,
    }),
  });
  if (!swapResponse.ok)
    throw new SwapError(`the swap service answered HTTP ${swapResponse.status}`);
  const swap = await swapResponse.json();
  if (typeof swap.swapTransaction !== "string")
    throw new SwapError("no transaction in the swap service's answer");
  const wire = Buffer.from(swap.swapTransaction, "base64");
  // Wire: signature count, the signatures, then the message. A v0 message starts with 0x80, then
  // its header (required signatures, read-only signed, read-only unsigned) and the static keys.
  if (wire[0] !== 1) throw new SwapError(`the transaction wants ${wire[0]} signatures, not one`);
  const message = wire.subarray(65);
  const offset = message[0] === 0x80 ? 1 : 0;
  if (message[offset] !== 1)
    throw new SwapError("the message requires another signer than the owner");
  const payer = b58encode(message.subarray(offset + 4, offset + 36));
  if (message[offset + 3] >= 128 || payer !== options.owner) {
    throw new SwapError(`the fee payer is ${payer}, not the owner`);
  }
  return { input, output, raw, quote, swap, wire, message };
}

async function simulate(built, owner) {
  const result = await rpc("simulateTransaction", [
    built.wire.toString("base64"),
    {
      encoding: "base64",
      sigVerify: false,
      replaceRecentBlockhash: true,
      commitment: "confirmed",
      accounts: { encoding: "base64", addresses: [owner] },
    },
  ]);
  if (result.value.err !== null) {
    const tail = (result.value.logs ?? []).slice(-6).join("\n  ");
    throw new SwapError(`the simulation failed: ${JSON.stringify(result.value.err)}\n  ${tail}`);
  }
  return {
    lamportsAfter: BigInt(result.value.accounts[0].lamports),
    units: result.value.unitsConsumed,
  };
}

async function readSigner(path, owner) {
  const bytes = Uint8Array.from(
    JSON.parse(await readFile(path.replace(/^~(?=\/)/, process.env.HOME ?? "~"), "utf8")),
  );
  if (bytes.length !== 64) throw new SwapError("the keypair file does not hold 64 bytes");
  const key = createPrivateKey({
    key: Buffer.concat([
      Buffer.from("302e020100300506032b657004220420", "hex"),
      bytes.subarray(0, 32),
    ]),
    format: "der",
    type: "pkcs8",
  });
  const derived = createPublicKey(key).export({ format: "der", type: "spki" }).subarray(-32);
  if (b58encode(derived) !== owner || b58encode(bytes.subarray(32)) !== owner) {
    throw new SwapError("the keypair file is not the owner's: nothing was signed");
  }
  return key;
}

async function main() {
  const options = parse(process.argv.slice(2));
  console.log(`=== swap ${options.amount} ${options.from} -> ${options.to} ===`);
  show(
    "mode",
    options.send
      ? "SEND (signs and sends after every check)"
      : "DRY RUN (nothing is signed, nothing is sent)",
  );
  show("owner", options.owner);
  const before = await balances(options.owner);
  show("wallet before", describe(before));

  let built = await build(options);
  const { quote, input, output } = built;
  show(
    "quote",
    `${fromRaw(quote.inAmount, input.decimals)} ${options.from} -> ${fromRaw(quote.outAmount, output.decimals)} ${options.to}`,
  );
  show(
    "minimum received",
    `${fromRaw(quote.otherAmountThreshold, output.decimals)} ${options.to} (slippage ${options.slippageBps} bps, enforced by the swap program)`,
  );
  show("price impact", `${(Number(quote.priceImpactPct) * 100).toFixed(4)} %`);
  show("route", quote.routePlan.map((step) => step.swapInfo.label).join(" > "));
  show("priority fee", `at most ${options.priority} lamports`);
  show("transaction size", `${built.wire.length} of 1232 bytes`);

  const simulated = await simulate(built, options.owner);
  const spentSol = BigInt(before.lamports) - simulated.lamportsAfter;
  const swappedSol = options.from === "SOL" ? built.raw : 0n;
  // Beyond the SOL swapped: the fee, and the rent of token accounts the swap creates (two at most).
  const overhead = spentSol - swappedSol;
  show("simulation", `success, ${simulated.units} compute units`);
  show(
    "SOL after (simulated)",
    `${fromRaw(simulated.lamportsAfter, 9)} SOL (fees and new token accounts: ${fromRaw(overhead < 0n ? 0n : overhead, 9)} SOL)`,
  );
  if (overhead > 6_000_000n)
    throw new SwapError("the simulation takes more than 0.006 SOL beyond the amount swapped");
  if (simulated.lamportsAfter < 15_000_000n)
    throw new SwapError("the wallet would be left with less than 0.015 SOL");

  if (!options.send) {
    console.log(
      "DRY RUN: every check passed; nothing was signed, nothing was sent. Add --send --keypair <path> to sign and send.",
    );
    return;
  }

  const key = await readSigner(options.keypair, options.owner);
  built = await build(options);
  await simulate(built, options.owner);
  const signature = sign(null, built.message, key);
  const signed = Buffer.concat([Buffer.from([1]), signature, built.message]);
  const sent = await rpc("sendTransaction", [
    signed.toString("base64"),
    { encoding: "base64", skipPreflight: false, preflightCommitment: "confirmed", maxRetries: 5 },
  ]);
  if (sent !== b58encode(signature)) throw new SwapError("the endpoint answered another signature");
  show("sent", sent);
  let status = null;
  for (let attempt = 0; attempt < 45 && status === null; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 2000));
    const found = (await rpc("getSignatureStatuses", [[sent]])).value[0];
    if (
      found &&
      (found.confirmationStatus === "confirmed" || found.confirmationStatus === "finalized")
    )
      status = found;
    else if (
      (await rpc("getBlockHeight", [{ commitment: "confirmed" }])) > built.swap.lastValidBlockHeight
    )
      break;
  }
  if (status === null)
    throw new SwapError(`not confirmed: check ${sent} in an explorer before anything else`);
  if (status.err !== null)
    throw new SwapError(
      `the transaction landed and failed: ${JSON.stringify(status.err)} (only the fee was spent)`,
    );
  const after = await balances(options.owner);
  show("confirmed", `slot ${status.slot}`);
  show("wallet after", describe(after));
  const receipt = {
    schema: "vigil.swap-receipt/1",
    writtenAt: new Date().toISOString(),
    cluster: "mainnet-beta",
    owner: options.owner,
    asked: {
      from: options.from,
      to: options.to,
      amount: options.amount,
      slippageBps: options.slippageBps,
    },
    quote: {
      inAmount: built.quote.inAmount,
      outAmount: built.quote.outAmount,
      minimumOut: built.quote.otherAmountThreshold,
      priceImpactPct: built.quote.priceImpactPct,
      route: built.quote.routePlan.map((step) => step.swapInfo.label),
    },
    transaction: { signature: sent, slot: status.slot, wireBytes: signed.length },
    balancesBefore: before,
    balancesAfter: after,
    unproven: [
      "the instructions inside the transaction are Jupiter's and were not decoded here; the simulation and the result are what was checked",
    ],
  };
  const file = join(
    dirname(fileURLToPath(import.meta.url)),
    "..",
    "..",
    "docs",
    "receipts",
    `swap-${sent.slice(0, 16)}.json`,
  );
  await writeFile(file, `${JSON.stringify(receipt, null, 2)}\n`, { flag: "wx" });
  show("receipt", `docs/receipts/swap-${sent.slice(0, 16)}.json`);
}

main().catch((error) => {
  console.error(error instanceof SwapError ? `refused: ${error.message}` : error);
  process.exitCode = 1;
});
