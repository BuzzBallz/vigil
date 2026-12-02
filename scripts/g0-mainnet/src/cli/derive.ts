/**
 * `derive`: print the pool, margin, trade and hedge PDAs and the two Phoenix
 * trader account addresses. Offline: no network, no key.
 */

import { loadEnv } from "../env.ts";
import { field, writeStdout } from "../output.ts";
import type { DerivedAddresses, Pda } from "../pda.ts";
import { parseCliArgs, runCli, startup } from "./common.ts";

const HELP = `Usage: pnpm run derive [--json]

Derives, from VIGIL_PROGRAM_ID, the mainnet USDC mint and VIGIL_OWNER_PUBKEY:
the pool, margin, trade and hedge PDAs of the Vigil program, and the Phoenix
trader account of the trade authority and of the hedge authority.
Fails if VIGIL_PROGRAM_ID is not the declare_id! of programs/vigil/src/lib.rs.
Offline: it reads no key and makes no network request.`;

function toJson(derived: DerivedAddresses): Record<string, unknown> {
  const pda = (value: Pda): { address: string; bump: number } => ({
    address: value.address,
    bump: value.bump,
  });
  return {
    programId: derived.programId,
    usdcMint: derived.usdcMint,
    owner: derived.owner,
    pool: pda(derived.pool),
    marginAccount: pda(derived.marginAccount),
    tradeAuthority: pda(derived.tradeAuthority),
    hedgeAuthority: pda(derived.hedgeAuthority),
    tradeTrader: pda(derived.tradeTrader),
    hedgeTrader: pda(derived.hedgeTrader),
  };
}

async function main(): Promise<number> {
  const values = parseCliArgs({
    json: { type: "boolean", default: false },
    help: { type: "boolean", default: false },
  });
  if (values.help) {
    writeStdout(HELP);
    return 0;
  }
  const { derived } = await startup(loadEnv("derive"), "g0:derive");
  if (values.json) {
    writeStdout(JSON.stringify(toJson(derived), null, 2));
    return 0;
  }
  const line = (label: string, value: Pda): string =>
    field(label, `${value.address} (bump ${value.bump})`);
  writeStdout(field("Vigil program id", `${derived.programId} (matches declare_id!)`));
  writeStdout(field("USDC mint (mainnet)", derived.usdcMint));
  writeStdout(field("owner", derived.owner));
  writeStdout("");
  writeStdout(line("pool", derived.pool));
  writeStdout(line("margin account", derived.marginAccount));
  writeStdout(line("trade authority", derived.tradeAuthority));
  writeStdout(line("hedge authority", derived.hedgeAuthority));
  writeStdout("");
  writeStdout(line("Phoenix trader account, trade", derived.tradeTrader));
  writeStdout(line("Phoenix trader account, hedge", derived.hedgeTrader));
  return 0;
}

runCli(main);
