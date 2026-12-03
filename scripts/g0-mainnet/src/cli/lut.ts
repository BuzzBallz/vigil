/**
 * `lut`: create (or extend) Vigil's address lookup table for the owner.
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
import { runLut } from "../unwind/lut-flow.ts";
import { writeJsonReceipt } from "../unwind/receipts.ts";
import { hostOf, parseCliArgs, runCli, startup } from "./common.ts";
import { parseAddressOption, parseKeypairPath } from "./unwind-options.ts";

const HELP = `Usage: pnpm run lut [--lut <existing table>] [--send --keypair <path>]

Vigil's address lookup table for the owner (VIGIL_OWNER_PUBKEY): every
account of begin_unwind, repay, end_unwind and withdraw_from_hedge except the
owner and the programs invoked at the top level. An unwind cannot fit 1,232
bytes without it; the unwind command refuses to build without it.

THE VIGIL PROGRAM IS NOT DEPLOYED YET (3 Dec 2026): the table needs the
pool, the margin account and the assets to exist, so until then this command
stops at the deployment check.

Without --send (default) this is a DRY RUN: the addresses and the reason for
each are printed, with the rent at the live rate and the transactions; the
first transaction is simulated. No key is read, nothing is signed or sent.

With --send each transaction is simulated again, signed, sent and confirmed
in turn; the table is read back and a receipt is written under docs/receipts/.
REAL FUNDS: the rent stays locked in the table until it is deactivated and
closed (recoverable); the fees are spent.

  --lut <address>   Extend this existing table with what it lacks, instead of creating one.
  --send            Sign and send (real funds).
  --keypair <path>  The owner's keypair file, read only with --send.`;

async function main(): Promise<number> {
  const values = parseCliArgs({
    lut: { type: "string" },
    send: { type: "boolean", default: false },
    keypair: { type: "string" },
    help: { type: "boolean", default: false },
  });
  if (values.help) {
    writeStdout(HELP);
    return 0;
  }
  const keypairPath = parseKeypairPath(values.send, values.keypair);
  const existing = values.lut === undefined ? null : parseAddressOption("lut", values.lut);
  const env = loadEnv("status");
  const { logger, derived } = await startup(env, "lut");
  const rpc = createSolanaRpc({ url: env.SOLANA_RPC_URL, logger });
  logger.info(
    { rpcHost: hostOf(env.SOLANA_RPC_URL), send: values.send },
    values.send ? "lookup table with --send: real funds" : "lookup table dry run",
  );
  return runLut(
    {
      programId: derived.programId,
      usdcMint: MAINNET_USDC_MINT,
      owner: env.VIGIL_OWNER_PUBKEY,
      existing,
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
        writeJsonReceipt(
          "lookup-table",
          receipt.transactions[0]?.signature ?? receipt.table,
          receipt,
        ),
      sleep: realSleep,
      now: () => new Date(),
    },
  );
}

runCli(main);
