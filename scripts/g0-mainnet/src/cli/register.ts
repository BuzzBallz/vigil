/**
 * `register`: activate the two trader accounts through Phoenix's onboarding
 * API. Dry run by default; `--send` signs and sends, with real funds.
 */

import { existsSync } from "node:fs";

import { isAddress } from "@solana/kit";
import type { Address } from "@solana/kit";

import { loadEnv } from "../env.ts";
import { ConfigError } from "../errors.ts";
import { loadFeePayerSigner } from "../keypair.ts";
import { writeStdout } from "../output.ts";
import { createPhoenixApi } from "../phoenix-api.ts";
import { writeReceipt } from "../receipt.ts";
import { runRegister } from "../register-flow.ts";
import { realSleep } from "../retry.ts";
import { assertMainnet, createSolanaRpc } from "../rpc.ts";
import { hostOf, parseCliArgs, runCli, startup } from "./common.ts";

const HELP = `Usage: pnpm run register [--send] [--fee-payer <address>]

Registers and activates the Phoenix trader account of the trade authority,
then the one of the hedge authority, through Phoenix's onboarding API.

Without --send (default) this is a DRY RUN: the transaction of each account
is built by Phoenix, checked against the allowlist, assembled and simulated,
and a summary of what would be signed and what it would cost is printed.
No key is read, nothing is signed, nothing is sent.

With --send the fee payer's keypair is read from WALLET_KEYPAIR_PATH, each
transaction is signed and sent to Phoenix, confirmed, and read back from the
chain; a receipt is written under docs/receipts/. REAL FUNDS: about 0.028 SOL
of rent per account, not recoverable today, plus 0.00001 SOL of fee.

--fee-payer   The address that pays. Defaults to VIGIL_OWNER_PUBKEY. With
              --send, the keypair must be the key of this address.

Exit code 0: everything ended as expected. 1: a refusal or a failure.
2: an account already exists in a state that needs a human decision.`;

function parseFeePayer(value: string | undefined, fallback: Address): Address {
  if (value === undefined) {
    return fallback;
  }
  if (!isAddress(value)) {
    throw new ConfigError(`--fee-payer must be a base58 Solana address, not ${value}`);
  }
  return value;
}

async function main(): Promise<number> {
  const values = parseCliArgs({
    send: { type: "boolean", default: false },
    "fee-payer": { type: "string" },
    help: { type: "boolean", default: false },
  });
  if (values.help) {
    writeStdout(HELP);
    return 0;
  }
  const send = values.send;
  // In send mode the keypair path is validated at startup, before any network call.
  const keypairPath = send ? loadEnv("register-send").WALLET_KEYPAIR_PATH : null;
  if (keypairPath !== null && !existsSync(keypairPath)) {
    throw new ConfigError("WALLET_KEYPAIR_PATH does not point to an existing file");
  }
  const env = loadEnv("register");
  const { logger, derived } = await startup(env, "g0:register");
  const feePayer = parseFeePayer(values["fee-payer"], env.VIGIL_OWNER_PUBKEY);

  const rpc = createSolanaRpc({ url: env.SOLANA_RPC_URL, logger });
  logger.info(
    { rpcHost: hostOf(env.SOLANA_RPC_URL), apiHost: hostOf(env.PHOENIX_API_BASE_URL), send },
    send ? "starting registration with --send: real funds" : "starting registration dry run",
  );
  await assertMainnet(rpc);
  const api = createPhoenixApi({ baseUrl: env.PHOENIX_API_BASE_URL, logger });

  const outcome = await runRegister(
    { derived, feePayer, send, apiBaseUrl: env.PHOENIX_API_BASE_URL },
    {
      rpc,
      api,
      logger,
      out: writeStdout,
      loadSigner: () => {
        if (keypairPath === null) {
          throw new ConfigError("the keypair is only loaded with --send");
        }
        return loadFeePayerSigner(keypairPath, feePayer, logger);
      },
      saveReceipt: (receipt) => writeReceipt(receipt),
      sleep: realSleep,
      now: () => new Date(),
    },
  );
  return outcome.exitCode;
}

runCli(main);
