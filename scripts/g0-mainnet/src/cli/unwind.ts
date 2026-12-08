/**
 * `unwind`: sell escrowed shares and repay the debt in one transaction.
 * Dry run by default; `--send` signs with the owner's key and sends.
 */

import { MAINNET_USDC_MINT } from "../constants.ts";
import { loadEnv } from "../env.ts";
import { ConfigError } from "../errors.ts";
import { readKeyPairSigner } from "../keypair.ts";
import { writeStdout } from "../output.ts";
import { realSleep } from "../retry.ts";
import { createSolanaRpc } from "../rpc.ts";
import { createChainWriter } from "../unwind/chain.ts";
import { DEFAULT_QUOTE_API_BASE_URL, TSLAX_MINT } from "../unwind/ids.ts";
import { createQuoteClient } from "../unwind/quote-client.ts";
import { writeJsonReceipt } from "../unwind/receipts.ts";
import { runUnwind } from "../unwind/unwind-flow.ts";
import { hostOf, parseCliArgs, runCli, startup } from "./common.ts";
import { parseAddressOption, parseIntegerOption, parseKeypairPath } from "./unwind-options.ts";

/** Ceilings no option may exceed, whatever is typed. */
const HARD_CAPS = {
  slippageBps: 300n,
  priceImpactBps: 300n,
  discountBps: 1_000n,
  microLamportsPerUnit: 200_000n,
  maxAccountsHint: 64n,
} as const;

const HELP = `Usage: pnpm run unwind --lut <address> (--amount <raw units> | --all) [options]

Sells escrowed shares of the owner's margin account and repays the debt with
the proceeds, in ONE transaction: begin_unwind, the route's swap, repay,
end_unwind. If anything fails (the price, the health check), nothing happens
and only the network fee is spent.

The Vigil program is deployed on mainnet since 4 Dec 2026 (docs/launch-facts.md).
This command first checks that the program account exists on the cluster read
and stops there if it does not.

Without --send (default) this is a DRY RUN: the chain is read, a quote is
asked, the transaction is built, checked and simulated twice, and the plan is
printed in plain words. No key is read, nothing is signed, nothing is sent.

With --send the owner's keypair is read from --keypair, the transaction is
signed, sent, confirmed and read back; a receipt is written under
docs/receipts/. REAL FUNDS.

Privacy: the quote service receives the two mints, the amount and, for the
swap instructions, the owner's public key (it names the owner's accounts).

  --lut <address>            Vigil's lookup table (pnpm run lut creates it). Required.
  --amount <raw units>       Raw units of the mint to sell (no decimals, no UI multiplier).
  --all                      Sell the whole position.
  --mint <address>           The collateral sold. Default TSLAx ${TSLAX_MINT}.
  --slippage-bps <n>         Slippage asked from the route. Default 50.
  --max-slippage-bps <n>     Refuse a route above this. Default 100, at most ${HARD_CAPS.slippageBps}.
  --max-price-impact-bps <n> Refuse a quote above this impact. Default 50, at most ${HARD_CAPS.priceImpactBps}.
  --max-discount-bps <n>     Refuse a route paying further below Vigil's own valuation.
                             Default 300, at most ${HARD_CAPS.discountBps}.
  --max-accounts <n>         Account hint passed to the quote (a hint only). Default 24.
  --cu-price <microlamports> Priority fee per compute unit. Default 0 (base fee only),
                             at most ${HARD_CAPS.microLamportsPerUnit}.
  --quote-url <url>          Default ${DEFAULT_QUOTE_API_BASE_URL}.
  --send                     Sign and send (real funds).
  --keypair <path>           The owner's keypair file, read only with --send.

Exit code 0: done (or the dry run passed). 1: a refusal or a failure.`;

async function main(): Promise<number> {
  const values = parseCliArgs({
    lut: { type: "string" },
    amount: { type: "string" },
    all: { type: "boolean", default: false },
    mint: { type: "string" },
    "slippage-bps": { type: "string", default: "50" },
    "max-slippage-bps": { type: "string", default: "100" },
    "max-price-impact-bps": { type: "string", default: "50" },
    "max-discount-bps": { type: "string", default: "300" },
    "max-accounts": { type: "string", default: "24" },
    "cu-price": { type: "string", default: "0" },
    "quote-url": { type: "string", default: DEFAULT_QUOTE_API_BASE_URL },
    send: { type: "boolean", default: false },
    keypair: { type: "string" },
    help: { type: "boolean", default: false },
  });
  if (values.help) {
    writeStdout(HELP);
    return 0;
  }
  const keypairPath = parseKeypairPath(values.send, values.keypair);
  const lookupTable = parseAddressOption("lut", values.lut);
  if (values.all === (values.amount !== undefined)) {
    throw new ConfigError("give exactly one of --amount <raw units> and --all");
  }
  const amount =
    values.amount === undefined
      ? "all"
      : parseIntegerOption("amount", values.amount, 0xffff_ffff_ffff_ffffn);
  if (amount === 0n) {
    throw new ConfigError("--amount must be above zero");
  }
  const maxSlippage = parseIntegerOption(
    "max-slippage-bps",
    values["max-slippage-bps"],
    HARD_CAPS.slippageBps,
  );
  const slippage = parseIntegerOption("slippage-bps", values["slippage-bps"], maxSlippage);
  const quoteUrl = values["quote-url"];
  if (!URL.canParse(quoteUrl) || new URL(quoteUrl).protocol !== "https:") {
    throw new ConfigError("--quote-url must be an https:// URL");
  }

  const env = loadEnv("status");
  const { logger, derived } = await startup(env, "unwind");
  const rpc = createSolanaRpc({ url: env.SOLANA_RPC_URL, logger });
  logger.info(
    { rpcHost: hostOf(env.SOLANA_RPC_URL), quoteHost: hostOf(quoteUrl), send: values.send },
    values.send ? "unwind with --send: real funds" : "unwind dry run",
  );
  return runUnwind(
    {
      programId: derived.programId,
      usdcMint: MAINNET_USDC_MINT,
      owner: env.VIGIL_OWNER_PUBKEY,
      mint: values.mint === undefined ? TSLAX_MINT : parseAddressOption("mint", values.mint),
      amount,
      slippageBps: Number(slippage),
      caps: {
        maxSlippageBps: Number(maxSlippage),
        maxPriceImpactBps: Number(
          parseIntegerOption(
            "max-price-impact-bps",
            values["max-price-impact-bps"],
            HARD_CAPS.priceImpactBps,
          ),
        ),
      },
      maxDiscountBps: Number(
        parseIntegerOption("max-discount-bps", values["max-discount-bps"], HARD_CAPS.discountBps),
      ),
      maxAccountsHint: Number(
        parseIntegerOption("max-accounts", values["max-accounts"], HARD_CAPS.maxAccountsHint),
      ),
      lookupTable,
      computeUnitPriceMicroLamports: parseIntegerOption(
        "cu-price",
        values["cu-price"],
        HARD_CAPS.microLamportsPerUnit,
      ),
      send: values.send,
    },
    {
      rpc,
      writer: createChainWriter({ url: env.SOLANA_RPC_URL, logger }),
      quotes: createQuoteClient({ baseUrl: quoteUrl, logger }),
      logger,
      out: writeStdout,
      loadSigner: () => {
        if (keypairPath === null) {
          throw new ConfigError("the keypair is only read with --send");
        }
        return readKeyPairSigner(keypairPath, "--keypair", logger);
      },
      saveReceipt: (receipt) => writeJsonReceipt("unwind", receipt.transaction.signature, receipt),
      sleep: realSleep,
      now: () => new Date(),
    },
  );
}

runCli(main);
