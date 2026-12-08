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
import { TSLAX_MINT } from "../unwind/ids.ts";
import { runLut, runLutRelease } from "../unwind/lut-flow.ts";
import { writeJsonReceipt } from "../unwind/receipts.ts";
import { hostOf, parseCliArgs, runCli, startup } from "./common.ts";
import { parseAddressOption, parseKeypairPath } from "./unwind-options.ts";

const HELP = `Usage: pnpm run lut [--lut <existing table>] [--send --keypair <path>]
       pnpm run lut --deactivate --lut <table> [--send --keypair <path>]
       pnpm run lut --close --lut <table> [--send --keypair <path>]

Vigil's address lookup table for the owner (VIGIL_OWNER_PUBKEY): every
account of begin_unwind, repay, end_unwind and withdraw_from_hedge except the
owner and the programs invoked at the top level. An unwind cannot fit 1,232
bytes without it; the unwind command refuses to build without it.

The Vigil program is deployed on mainnet since 4 Dec 2026 (docs/launch-facts.md).
The table needs the pool, the margin account and the assets to exist, so this
command first checks that the program account exists on the cluster read and
stops there if it does not.

Without --send (default) this is a DRY RUN: the addresses and the reason for
each are printed, with the rent at the live rate and the transactions; the
first transaction is simulated. No key is read, nothing is signed or sent.

With --send each transaction is simulated again, signed, sent and confirmed
in turn; the table is read back and a receipt is written under docs/receipts/.
REAL FUNDS: the rent stays locked in the table until it is deactivated and
closed (recoverable); the fees are spent.

Getting the rent back (works whether or not the program is deployed):
--deactivate first, then, 512 slots later (about 3.5 minutes), --close returns all
of the table's lamports to the owner. --close reads the SlotHashes sysvar
and says how long remains when it is too early.

  --lut <address>   Extend this existing table with what it lacks, instead of creating one;
                    with --deactivate or --close, the table to release.
  --deactivate      Deactivate the table (the first step to its rent).
  --close           Close a deactivated table: its rent goes back to the owner.
  --send            Sign and send (real funds).
  --keypair <path>  The owner's keypair file, read only with --send.`;

async function main(): Promise<number> {
  const values = parseCliArgs({
    lut: { type: "string" },
    deactivate: { type: "boolean", default: false },
    close: { type: "boolean", default: false },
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
  if (values.deactivate && values.close) {
    throw new ConfigError("give at most one of --deactivate and --close");
  }
  const release = values.deactivate ? "deactivate" : values.close ? "close" : null;
  if (release !== null && existing === null) {
    throw new ConfigError(`--${release} needs --lut <the table>`);
  }
  const env = loadEnv("status");
  const { logger, derived } = await startup(env, "lut");
  const rpc = createSolanaRpc({ url: env.SOLANA_RPC_URL, logger });
  logger.info(
    { rpcHost: hostOf(env.SOLANA_RPC_URL), send: values.send },
    values.send ? "lookup table with --send: real funds" : "lookup table dry run",
  );
  const writer = createChainWriter({ url: env.SOLANA_RPC_URL, logger });
  const loadSigner = (): ReturnType<typeof readKeyPairSigner> => {
    if (keypairPath === null) {
      throw new ConfigError("the keypair is only read with --send");
    }
    return readKeyPairSigner(keypairPath, "--keypair", logger);
  };
  if (release !== null && existing !== null) {
    return runLutRelease(
      { owner: env.VIGIL_OWNER_PUBKEY, table: existing, action: release, send: values.send },
      {
        rpc,
        writer,
        logger,
        out: writeStdout,
        loadSigner,
        saveReceipt: (receipt) =>
          writeJsonReceipt(
            `lookup-table-${receipt.action}`,
            receipt.transaction.signature,
            receipt,
          ),
        sleep: realSleep,
        now: () => new Date(),
      },
    );
  }
  return runLut(
    {
      programId: derived.programId,
      usdcMint: MAINNET_USDC_MINT,
      owner: env.VIGIL_OWNER_PUBKEY,
      existing,
      send: values.send,
      alsoMints: [TSLAX_MINT],
    },
    {
      rpc,
      writer,
      logger,
      out: writeStdout,
      loadSigner,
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
