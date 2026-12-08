/**
 * `hedge-cash`: the cash left in a flat hedge account comes out through
 * `withdraw_from_hedge`, debt first, the rest to the owner. Dry run by
 * default; `--send` signs with the owner's key and sends.
 */

import { MAINNET_USDC_MINT } from "../constants.ts";
import { loadEnv } from "../env.ts";
import { ConfigError } from "../errors.ts";
import { readKeyPairSigner } from "../keypair.ts";
import { writeStdout } from "../output.ts";
import { realSleep } from "../retry.ts";
import { createSolanaRpc } from "../rpc.ts";
import { createChainWriter } from "../unwind/chain.ts";
import { runHedgeCash } from "../unwind/hedge-flow.ts";
import { TSLAX_MINT } from "../unwind/ids.ts";
import { writeJsonReceipt } from "../unwind/receipts.ts";
import { hostOf, parseCliArgs, runCli, startup } from "./common.ts";
import { parseAddressOption, parseKeypairPath } from "./unwind-options.ts";

const HELP = `Usage: pnpm run hedge-cash --lut <address> [--mint <address>] [--send --keypair <path>]

Takes the cash of the owner's hedge account out with withdraw_from_hedge:
first to the debt (capped at what is owed), the rest to the owner's USDC
account. Refused unless the hedge account is flat (no position, no resting
order) and holds cash; it says what is still open.

The Vigil program is deployed on mainnet since 4 Dec 2026 (docs/launch-facts.md).
This command first checks that the program account exists on the cluster read
and stops there if it does not.

Without --send (default) this is a DRY RUN: the chain is read, the
transaction is built and simulated twice, and the split read from the
program's own event is printed. No key is read, nothing is signed or sent.

With --send the owner's keypair is read from --keypair, the transaction is
signed, sent, confirmed and read back; a receipt is written under
docs/receipts/. REAL FUNDS.

  --lut <address>    Vigil's lookup table (pnpm run lut creates it). Required.
  --mint <address>   The listed asset the instruction names (not read). Default TSLAx ${TSLAX_MINT}.
  --send             Sign and send (real funds).
  --keypair <path>   The owner's keypair file, read only with --send.`;

async function main(): Promise<number> {
  const values = parseCliArgs({
    lut: { type: "string" },
    mint: { type: "string" },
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
  const mint = values.mint === undefined ? TSLAX_MINT : parseAddressOption("mint", values.mint);
  const env = loadEnv("status");
  const { logger, derived } = await startup(env, "hedge-cash");
  const rpc = createSolanaRpc({ url: env.SOLANA_RPC_URL, logger });
  logger.info(
    { rpcHost: hostOf(env.SOLANA_RPC_URL), send: values.send },
    values.send ? "hedge cash with --send: real funds" : "hedge cash dry run",
  );
  return runHedgeCash(
    {
      programId: derived.programId,
      usdcMint: MAINNET_USDC_MINT,
      owner: env.VIGIL_OWNER_PUBKEY,
      mint,
      lookupTable,
      send: values.send,
    },
    {
      rpc,
      writer: createChainWriter({ url: env.SOLANA_RPC_URL, logger }),
      logger,
      out: writeStdout,
      loadSigner: () => {
        if (keypairPath === null) {
          throw new ConfigError("the keypair is only read with --send");
        }
        return readKeyPairSigner(keypairPath, "--keypair", logger);
      },
      saveReceipt: (receipt) =>
        writeJsonReceipt("hedge-cash", receipt.transaction.signature, receipt),
      sleep: realSleep,
      now: () => new Date(),
    },
  );
}

runCli(main);
